//! Google's own list of Android images, so a new Android version shows up in NovaDroid as soon as
//! Google publishes it. Finished releases only: betas, previews and canaries are left out.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;
use roxmltree::Node;

use super::{RuntimePackage, Version};
use crate::paths::PortableLayout;
use crate::{Result, config};

const OLDEST_API: u32 = 28;

pub const INDEX_FOLDERS: [&str; 3] = ["sys-img/android/", "sys-img/google_apis/", "sys-img/google_apis_playstore/"];

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("a valid pattern")
}

// "android-37.0" is a release. "android-38.0-beta1", "android-CANARY" and "android-36-ext19" do not match.
// Google marks some betas as stable, so the name is what has to be checked.
static PACKAGE_PATH: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^system-images;(android-([0-9]{2})(?:\.([0-9]))?);(default|google_apis|google_apis_playstore)(_ps16k)?;x86_64$",
    )
});
static ARCHIVE_NAME: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[A-Za-z0-9._-]+\.zip$"));
static SHA1_TEXT: LazyLock<Regex> = LazyLock::new(|| pattern("^[0-9a-f]{40}$"));

pub fn cache_file(layout: &PortableLayout) -> PathBuf {
    layout.config_dir().join("android-versions.json")
}

/// The list as it was when Google was last asked; empty before the first time.
pub fn load_cached(layout: &PortableLayout) -> Vec<RuntimePackage> {
    config::load(&cache_file(layout)).unwrap_or_default()
}

pub fn save_cache(layout: &PortableLayout, images: &[RuntimePackage]) -> Result<()> {
    config::save(&cache_file(layout), images)
}

fn child<'a, 'i>(node: Option<Node<'a, 'i>>, name: &str) -> Option<Node<'a, 'i>> {
    node?.children().find(|c| c.is_element() && c.tag_name().name() == name)
}

/// All the text inside an element.
pub(super) fn text_of(node: Node) -> String {
    node.descendants().filter(Node::is_text).filter_map(|t| t.text()).collect()
}

/// The images in one of Google's index files that an engine of the given version can run.
pub fn parse(
    index_xml: &str,
    index_folder: &str,
    engine: Version,
) -> std::result::Result<Vec<RuntimePackage>, roxmltree::Error> {
    let document = roxmltree::Document::parse(index_xml)?;
    let mut result = Vec::new();

    for package in
        document.root_element().children().filter(|n| n.is_element() && n.tag_name().name() == "remotePackage")
    {
        let id = package.attribute("path").unwrap_or_default();
        let Some(found) = PACKAGE_PATH.captures(id) else { continue };
        if package.attribute("obsolete") == Some("true") {
            continue;
        }
        let package_node = Some(package);
        if let Some(channel) = child(package_node, "channelRef").and_then(|c| c.attribute("ref")) {
            if channel != "channel-0" {
                continue;
            }
        }
        let api: u32 = found[2].parse().unwrap_or(0);
        if api < OLDEST_API || needed_engine(package) > engine {
            continue;
        }

        let archive = child(package_node, "archives")
            .and_then(|archives| {
                archives
                    .children()
                    .filter(|a| a.is_element() && a.tag_name().name() == "archive")
                    .find(|a| child(Some(*a), "host-os").is_none_or(|os| text_of(os) == "windows"))
            })
            .and_then(|a| child(Some(a), "complete"));
        let value = |name: &str| child(archive, name).map(text_of).unwrap_or_default();
        let file = value("url");
        let sha1 = value("checksum");
        let license = child(package_node, "uses-license").and_then(|l| l.attribute("ref")).unwrap_or_default();
        let Ok(size) = value("size").trim().parse::<i64>() else { continue };
        if size <= 0 || !ARCHIVE_NAME.is_match(&file) || !SHA1_TEXT.is_match(&sha1) || license.is_empty() {
            continue;
        }

        let minor: u32 = found.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        let version = version_name(api, minor);
        let flavor = &found[4];
        let large_pages = found.get(5).is_some();
        let (name, mut description) = match flavor {
            "default" => (
                format!("Android {version}, open source (AOSP)"),
                "Plain Android with no Google apps or services.".to_string(),
            ),
            "google_apis" => (
                format!("Android {version} with Google APIs"),
                "Adds Google Play services, without the Play Store.".to_string(),
            ),
            _ => (
                format!("Android {version} with Google Play"),
                "Has the Play Store and Google sign-in; some apps reject emulators.".to_string(),
            ),
        };
        if large_pages {
            description.push_str(" Uses 16 KB memory pages, which some older apps do not support.");
        }

        let suffix = found.get(5).map_or("", |m| m.as_str());
        let folder = format!("android/system-images/{}/{flavor}{suffix}", &found[1]);
        let revision: Vec<String> = child(package_node, "revision")
            .map(|r| r.children().filter(Node::is_element).map(text_of).collect())
            .unwrap_or_default();

        result.push(RuntimePackage {
            id: id.to_string(),
            version,
            name,
            description,
            revision: revision.join("."),
            url: format!("{index_folder}{file}"),
            size,
            sha1,
            license_id: license.to_string(),
            license_index: format!("{index_folder}sys-img2-3.xml"),
            installed_marker: format!("{folder}/x86_64/system.img"),
            extract_to: folder,
        });
    }

    // The 16 KB page variant is only offered where there is no ordinary one.
    let ids: HashSet<String> = result.iter().map(|p| p.id.clone()).collect();
    result.retain(|p| !(p.id.contains("_ps16k;") && ids.contains(&p.id.replace("_ps16k;", ";"))));
    Ok(result)
}

/// The images shipped with NovaDroid plus those Google lists, newest first. Where both know an image,
/// Google's download details are used and NovaDroid's wording is kept.
pub fn merge(known: &[RuntimePackage], published: &[RuntimePackage]) -> Vec<RuntimePackage> {
    let mut result: HashMap<String, RuntimePackage> = known.iter().map(|p| (p.id.clone(), p.clone())).collect();
    for package in published {
        let mut package = package.clone();
        if let Some(existing) = result.get(&package.id) {
            package.name.clone_from(&existing.name);
            package.description.clone_from(&existing.description);
        }
        result.insert(package.id.clone(), package);
    }

    let mut list: Vec<RuntimePackage> = result.into_values().collect();
    list.sort_by(|a, b| api_of(&b.id).cmp(&api_of(&a.id)).then_with(|| a.id.cmp(&b.id)));
    list
}

/// API level times ten, plus the point release.
fn api_of(id: &str) -> u32 {
    PACKAGE_PATH.captures(id).map_or(0, |found| {
        let major: u32 = found[2].parse().unwrap_or(0);
        let minor: u32 = found.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        major * 10 + minor
    })
}

fn version_name(api: u32, minor: u32) -> String {
    let major = match api {
        28 => "9".to_string(),
        29 => "10".to_string(),
        30 => "11".to_string(),
        31 => "12".to_string(),
        32 => "12L".to_string(),
        _ => (api - 20).to_string(), // API 33 is Android 13, and so on.
    };
    if minor > 0 { format!("{major}.{minor}") } else { major }
}

fn needed_engine(package: Node) -> Version {
    let minimum = child(Some(package), "dependencies")
        .and_then(|d| {
            d.children().find(|c| {
                c.is_element() && c.tag_name().name() == "dependency" && c.attribute("path") == Some("emulator")
            })
        })
        .and_then(|d| child(Some(d), "min-revision"));
    let part = |name: &str| child(minimum, name).map(text_of).and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    Version(part("major"), part("minor"), part("micro"), -1)
}
