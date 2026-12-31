use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use chrono::{Local, TimeDelta};
use sha1::{Digest as _, Sha1};
use tokio_util::sync::CancellationToken;

use super::{TempFolder, read, write, zip_of};
use crate::config::AppSettings;
use crate::control::map_file_uri;
use crate::paths::PortableLayout;
use crate::runtime::{
    InstallStage, LicenseText, RuntimeInstaller, RuntimeManifest, RuntimePackage, SystemImage, Version, accept,
    extract, is_accepted, merge, parse_index, parse_license, required_disk_bytes,
};

// ---- The list shipped with NovaDroid ----

fn shipped() -> RuntimeManifest {
    let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    RuntimeManifest::load(&PortableLayout::new(repository)).unwrap()
}

#[test]
fn every_package_is_pinned_with_a_size_and_checksum() {
    let manifest = shipped();
    assert!(manifest.repository_base.starts_with("https://"));
    assert!(!manifest.components.is_empty());
    assert!(!manifest.images.is_empty());
    for package in manifest.components.iter().chain(&manifest.images) {
        let id = &package.id;
        assert!(!package.name.trim().is_empty(), "{id}");
        assert!(package.size > 0, "{id}");
        assert!(package.sha1.len() == 40 && package.sha1.bytes().all(|b| b"0123456789abcdef".contains(&b)), "{id}");
        assert!(package.url.ends_with(".zip"), "{id}");
        assert!(!package.url.starts_with('/') && !package.url.contains(".."), "{id}");
        assert!(!package.license_id.is_empty(), "{id}");
        assert!(package.license_index.ends_with(".xml"), "{id}");
        // The marker proves the package unpacked where we said it would.
        assert!(package.installed_marker.starts_with(&format!("{}/", package.extract_to)), "{id}");
        assert!(!package.extract_to.contains(".."), "{id}");
    }
}

#[test]
fn image_ids_are_unique_and_match_the_directory_layout() {
    let images = shipped().images;
    let unique: std::collections::HashSet<&String> = images.iter().map(|i| &i.id).collect();
    assert_eq!(unique.len(), images.len());
    for image in &images {
        let parts: Vec<&str> = image.id.split(';').collect();
        assert_eq!((parts.len(), parts[0]), (4, "system-images"));
        assert_eq!(image.extract_to, format!("android/system-images/{}/{}", parts[1], parts[2]));
        assert_eq!(image.installed_marker, format!("{}/{}/system.img", image.extract_to, parts[3]));
        assert!(!image.version.is_empty(), "{}", image.id);
    }
}

#[test]
fn nothing_is_installed_in_an_empty_folder() {
    let temp = TempFolder::new();
    let manifest = shipped();
    let layout = temp.layout();
    let first = manifest.images[0].clone();
    assert_eq!(manifest.missing(&layout, &first.id).len(), manifest.components.len() + 1);
    assert_eq!(manifest.missing(&layout, "system-images;unknown").len(), manifest.components.len());

    write(&layout.root().join(&first.installed_marker), "x");
    assert!(manifest.missing(&layout, &first.id).iter().all(|p| p.id != first.id));
}

#[test]
fn a_missing_or_empty_manifest_is_explained() {
    let temp = TempFolder::new();
    let layout = temp.layout();
    assert!(RuntimeManifest::load(&layout).unwrap_err().message().contains("runtime-manifest.json"));
    write(&layout.runtime_manifest(), "{}");
    assert!(RuntimeManifest::load(&layout).is_err());
}

#[test]
fn versions_compare_by_number() {
    assert!(Version::parse("37.3.10") > Version::parse("37.3.9"));
    assert!(Version::parse("9.0") < Version::parse("10.0"));
    assert_eq!(Version::parse("37"), None);
    assert_eq!(Version::parse("a.b"), None);
}

// ---- Licences ----

const REPOSITORY: &str = "<sdk:sdk-repository xmlns:sdk=\"http://schemas.android.com/sdk/android/repo/repository2/03\"><license id=\"android-sdk-license\" type=\"text\">\r\n  Terms and conditions.\r\n</license><license id=\"other\" type=\"text\">Other terms</license></sdk:sdk-repository>";

#[test]
fn the_licence_text_is_taken_from_google() {
    let license = parse_license(REPOSITORY, "android-sdk-license").unwrap();
    assert_eq!(license.id, "android-sdk-license");
    assert_eq!(license.text, "Terms and conditions.");
    assert!(parse_license(REPOSITORY, "missing").is_err());
}

#[test]
fn acceptance_is_tied_to_the_exact_text() {
    let mut settings = AppSettings::default();
    let license = LicenseText::new("android-sdk-license", "version one");
    assert!(!is_accepted(&settings, &license));

    accept(&mut settings, &license);
    accept(&mut settings, &license);
    assert!(is_accepted(&settings, &license));
    assert_eq!(settings.accepted_licenses.len(), 1);
    let age = Local::now().fixed_offset() - settings.accepted_licenses[0].accepted_at;
    assert!(age.abs() < TimeDelta::minutes(1));

    // Google changing the terms means the user is asked again.
    assert!(!is_accepted(&settings, &LicenseText::new("android-sdk-license", "version two")));
}

// ---- Downloading ----

/// A stand-in for Google's server, answering on this PC.
struct FakeGoogle {
    base: String,
    requests: Arc<Mutex<Vec<(String, Option<String>)>>>,
}

impl FakeGoogle {
    fn serve(files: Vec<(&'static str, Vec<u8>)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/repo/", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                let path = line.split(' ').nth(1).unwrap_or_default().to_string();
                let mut range = None;
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("range") {
                            range = Some(value.trim().to_string());
                        }
                    }
                }
                seen.lock().unwrap().push((path.clone(), range.clone()));

                let from = range.and_then(|r| r.strip_prefix("bytes=")?.strip_suffix('-')?.parse::<usize>().ok());
                let (status, body) = match files.iter().find(|(name, _)| format!("/repo/{name}") == path) {
                    None => ("404 Not Found", &[][..]),
                    Some((_, bytes)) => match from {
                        None => ("200 OK", &bytes[..]),
                        Some(from) => ("206 Partial Content", &bytes[from..]),
                    },
                };
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let stream = reader.get_mut();
                let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(body));
            }
        });
        Self { base, requests }
    }

    fn requests(&self) -> Vec<(String, Option<String>)> {
        self.requests.lock().unwrap().clone()
    }
}

const TOOL_PATH: &str = "tool/tool.exe";

struct Setup {
    layout: PortableLayout,
    google: FakeGoogle,
    package: RuntimePackage,
    installer: RuntimeInstaller,
    settings: AppSettings,
    licenses: Vec<LicenseText>,
    archive: Vec<u8>,
}

fn prepare(temp: &TempFolder, wrong_sha1: Option<&str>, accepted: bool) -> Setup {
    let layout = temp.layout();
    let archive = zip_of(&[(TOOL_PATH, b"tool"), ("tool/readme.txt", b"hello")]);
    let sha1: String = Sha1::digest(&archive).iter().map(|b| format!("{b:02x}")).collect();
    let package = RuntimePackage {
        id: "tool".into(),
        name: "Test tool".into(),
        url: "tool.zip".into(),
        size: archive.len() as i64,
        sha1: wrong_sha1.map_or(sha1, str::to_string),
        license_id: "lic".into(),
        license_index: "lic.xml".into(),
        extract_to: "runtime".into(),
        installed_marker: format!("runtime/{TOOL_PATH}"),
        ..Default::default()
    };
    let google = FakeGoogle::serve(vec![
        ("tool.zip", archive.clone()),
        ("lic.xml", b"<repo><license id=\"lic\">Test terms</license></repo>".to_vec()),
    ]);
    let manifest =
        RuntimeManifest { repository_base: google.base.clone(), components: vec![package.clone()], images: Vec::new() };
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let installer = RuntimeInstaller::with_client(layout.clone(), manifest, client);
    let license = LicenseText::new("lic", "Test terms");
    let mut settings = AppSettings::default();
    if accepted {
        accept(&mut settings, &license);
    }
    Setup { layout, google, package, installer, settings, licenses: vec![license], archive }
}

impl Setup {
    async fn install(&self) -> crate::Result<()> {
        let packages = std::slice::from_ref(&self.package);
        self.installer.install(packages, &self.settings, &self.licenses, None, &CancellationToken::new()).await
    }
}

fn is_empty(folder: PathBuf) -> bool {
    std::fs::read_dir(folder).unwrap().next().is_none()
}

#[tokio::test(flavor = "multi_thread")]
async fn licence_text_is_fetched_before_anything_is_downloaded() {
    let temp = TempFolder::new();
    let s = prepare(&temp, None, true);
    let licenses =
        s.installer.fetch_licenses(std::slice::from_ref(&s.package), &CancellationToken::new()).await.unwrap();
    assert_eq!(licenses.len(), 1);
    assert_eq!(licenses[0].text, "Test terms");
    assert!(s.google.requests().iter().all(|(path, _)| !path.ends_with(".zip")));
}

#[tokio::test(flavor = "multi_thread")]
async fn install_downloads_verifies_and_unpacks() {
    let temp = TempFolder::new();
    let s = prepare(&temp, None, true);
    let stages = Arc::new(Mutex::new(Vec::new()));
    let sink = {
        let stages = stages.clone();
        Arc::new(move |p: crate::runtime::InstallProgress| stages.lock().unwrap().push(p.stage))
    };

    let packages = std::slice::from_ref(&s.package);
    s.installer.install(packages, &s.settings, &s.licenses, Some(sink), &CancellationToken::new()).await.unwrap();

    assert!(s.package.is_installed(&s.layout));
    assert_eq!(read(&s.layout.runtime_dir().join("tool").join("tool.exe")), "tool");
    assert!(is_empty(s.layout.downloads_dir())); // the archive is not kept
    assert!(!s.layout.root().join("runtime.staging").exists());
    assert!(stages.lock().unwrap().contains(&InstallStage::Done));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_corrupt_download_is_rejected_and_removed() {
    let temp = TempFolder::new();
    let s = prepare(&temp, Some(&"a".repeat(40)), true);
    let error = s.install().await.unwrap_err();
    assert!(error.message().contains("damaged"));
    assert!(!s.package.is_installed(&s.layout));
    assert!(is_empty(s.layout.downloads_dir()));
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_downloaded_without_accepted_licence() {
    let temp = TempFolder::new();
    let mut s = prepare(&temp, None, false);
    assert!(s.install().await.is_err());
    s.licenses.clear();
    assert!(s.install().await.is_err());
    assert!(s.google.requests().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_download_continues_where_it_stopped() {
    let temp = TempFolder::new();
    let s = prepare(&temp, None, true);
    let half = s.archive.len() / 2;
    write(&s.layout.downloads_dir().join("tool.zip.part"), &s.archive[..half]);

    s.install().await.unwrap();

    let downloads: Vec<_> = s.google.requests().into_iter().filter(|(path, _)| path.ends_with(".zip")).collect();
    assert_eq!(downloads.len(), 1);
    assert_eq!(downloads[0].1.as_deref(), Some(format!("bytes={half}-").as_str()));
    assert!(s.package.is_installed(&s.layout));
}

#[test]
fn archives_cannot_write_outside_their_folder() {
    let temp = TempFolder::new();
    let archive = temp.join("evil.zip");
    write(&archive, zip_of(&[("fine.txt", &[1]), ("../escaped.txt", &[2])]));
    let destination = temp.join("out/runtime");

    assert!(extract(&archive, &destination, |_, _| {}, &CancellationToken::new()).is_err());
    assert!(!temp.join("out/escaped.txt").exists());
    assert!(!temp.join("escaped.txt").exists());
    assert!(!destination.join("fine.txt").exists()); // nothing half-installed
}

#[test]
fn extraction_replaces_each_top_level_item_and_keeps_other_files() {
    let temp = TempFolder::new();
    let destination = temp.join("runtime");
    write(&destination.join("tool").join("old.txt"), "old");
    write(&destination.join("other.txt"), "keep");
    let archive = temp.join("new.zip");
    write(&archive, zip_of(&[("tool/new.txt", b"new")]));

    extract(&archive, &destination, |_, _| {}, &CancellationToken::new()).unwrap();

    assert!(destination.join("tool").join("new.txt").is_file());
    assert!(!destination.join("tool").join("old.txt").exists());
    assert_eq!(read(&destination.join("other.txt")), "keep");
    assert!(!temp.join("runtime.staging").exists());
}

#[test]
fn disk_space_estimate_covers_unpacking() {
    assert_eq!(required_disk_bytes(&[RuntimePackage { size: 1000, ..Default::default() }]), 4000);
}

// ---- What is on disk ----

#[test]
fn system_images_are_found_by_their_folders() {
    let temp = TempFolder::new();
    let layout = temp.layout();
    let folder = layout.system_images_dir().join("android-36").join("google_apis_playstore").join("x86_64");
    write(&folder.join("system.img"), "");
    write(
        &folder.join("build.prop"),
        "# comment\nro.system.build.version.sdk=36\nro.system.build.version.release=16\nro.system.product.cpu.abilist=x86_64,arm64-v8a,x86\n",
    );
    // No system.img, so not an image.
    std::fs::create_dir_all(layout.system_images_dir().join("android-35").join("default").join("x86_64")).unwrap();

    let images = SystemImage::scan(&layout);
    assert_eq!(images.len(), 1);
    let image = &images[0];
    assert_eq!(image.id, "system-images;android-36;google_apis_playstore;x86_64");
    assert_eq!(image.api_level, 36);
    assert_eq!(image.abis, ["x86_64", "arm64-v8a", "x86"]);
    assert!(image.has_play_store());
    assert_eq!(image.display_name(), "Android 16 · Google Play");
    assert_eq!(image.sys_dir(), "system-images\\android-36\\google_apis_playstore\\x86_64\\");
}

#[test]
fn images_without_build_prop_fall_back_to_their_folder_name() {
    let temp = TempFolder::new();
    let layout = temp.layout();
    write(&layout.system_images_dir().join("android-34").join("default").join("x86_64").join("system.img"), "");

    let images = SystemImage::scan(&layout);
    assert_eq!(images.len(), 1);
    assert_eq!(
        (images[0].api_level, images[0].android_release.as_str(), images[0].has_play_store()),
        (34, "34", false)
    );
    assert_eq!(images[0].abis, ["x86_64"]);
    assert!(SystemImage::scan(&PortableLayout::new(temp.join("nothing"))).is_empty());
}

#[test]
fn the_screen_file_is_named_to_the_engine_as_an_address() {
    assert_eq!(
        map_file_uri(r"D:\Nova Droid [2]\data\screen-nova1.raw".as_ref()),
        "file:///D:/Nova%20Droid%20%5B2%5D/data/screen-nova1.raw"
    );
}

// ---- Google's list of Android versions ----

const FOLDER: &str = "sys-img/google_apis/";

struct Entry {
    api: &'static str,
    tag: &'static str,
    channel: &'static str,
    needs: &'static str,
    file: &'static str,
    extra: &'static str,
}

impl Default for Entry {
    fn default() -> Self {
        Self {
            api: "android-37.0",
            tag: "google_apis",
            channel: "channel-0",
            needs: "36",
            file: "image.zip",
            extra: "",
        }
    }
}

fn parse(entries: &[Entry]) -> Vec<RuntimePackage> {
    let mut xml = String::from("<repository>");
    for e in entries {
        xml.push_str(&format!(
            r#"<remotePackage path="system-images;{};{};x86_64" {}>
  <revision><major>2</major></revision>
  <uses-license ref="android-sdk-license"/>
  <dependencies><dependency path="emulator"><min-revision><major>{}</major></min-revision></dependency></dependencies>
  <channelRef ref="{}"/>
  <archives><archive><complete><size>1000</size><checksum type="sha1">{}</checksum><url>{}</url></complete></archive></archives>
</remotePackage>"#,
            e.api,
            e.tag,
            e.extra,
            e.needs,
            e.channel,
            "a".repeat(40),
            e.file
        ));
    }
    xml.push_str("</repository>");
    parse_index(&xml, FOLDER, Version::parse("37.3.10").unwrap()).unwrap()
}

#[test]
fn a_new_release_is_listed_with_everything_needed_to_install_it() {
    let images = parse(&[Entry::default()]);
    assert_eq!(images.len(), 1);
    let image = &images[0];
    assert_eq!(image.version, "17");
    assert_eq!(image.name, "Android 17 with Google APIs");
    assert_eq!(image.revision, "2");
    assert_eq!(image.url, "sys-img/google_apis/image.zip");
    assert_eq!(image.license_index, "sys-img/google_apis/sys-img2-3.xml");
    assert_eq!(image.installed_marker, "android/system-images/android-37.0/google_apis/x86_64/system.img");
}

#[test]
fn betas_previews_and_very_old_versions_are_left_out() {
    for api in ["android-38.0-beta1", "android-CANARY", "android-36-ext19", "android-27"] {
        assert!(parse(&[Entry { api, ..Default::default() }]).is_empty(), "{api}");
    }
}

#[test]
fn unusable_entries_are_left_out() {
    let images = parse(&[
        Entry { channel: "channel-3", ..Default::default() },
        Entry { api: "android-36", extra: "obsolete=\"true\"", ..Default::default() },
        Entry { api: "android-39", needs: "99", ..Default::default() },
        Entry { api: "android-35", file: "../../outside.zip", ..Default::default() },
    ]);
    assert!(images.is_empty(), "{images:?}");
}

#[test]
fn the_large_page_variant_is_only_used_when_there_is_no_ordinary_one() {
    let images = parse(&[
        Entry::default(),
        Entry { tag: "google_apis_ps16k", ..Default::default() },
        Entry { api: "android-37.1", tag: "google_apis_ps16k", ..Default::default() },
    ]);
    let ids: Vec<&str> = images.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        ["system-images;android-37.0;google_apis;x86_64", "system-images;android-37.1;google_apis_ps16k;x86_64"]
    );
    assert_eq!(images[1].version, "17.1");
}

#[test]
fn new_versions_are_added_newest_first_and_known_ones_keep_their_wording() {
    let known = RuntimePackage {
        id: "system-images;android-36;google_apis;x86_64".into(),
        name: "Shipped name".into(),
        url: "old.zip".into(),
        ..Default::default()
    };
    let merged = merge(&[known], &parse(&[Entry { api: "android-36", ..Default::default() }, Entry::default()]));
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].version, "17");
    assert_eq!(merged[1].name, "Shipped name");
    assert_eq!(merged[1].url, "sys-img/google_apis/image.zip");
}
