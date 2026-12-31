use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::paths::PortableLayout;

/// A system image found on disk under android\system-images.
#[derive(Clone, Debug, PartialEq)]
pub struct SystemImage {
    pub id: String,
    pub api_directory: String,
    pub tag: String,
    pub abi: String,
    pub api_level: i32,
    pub abis: Vec<String>,
    pub android_release: String,
}

impl SystemImage {
    pub fn has_play_store(&self) -> bool {
        self.tag.to_ascii_lowercase().contains("playstore")
    }

    /// Path relative to the SDK root, in the form config.ini expects.
    pub fn sys_dir(&self) -> String {
        format!("system-images\\{}\\{}\\{}\\", self.api_directory, self.tag, self.abi)
    }

    pub fn flavor(&self) -> &str {
        match self.tag.as_str() {
            "default" => "Open source (AOSP)",
            "google_apis" | "google_apis_ps16k" => "Google APIs",
            "google_apis_playstore" | "google_apis_playstore_ps16k" => "Google Play",
            other => other,
        }
    }

    pub fn display_name(&self) -> String {
        format!("Android {} · {}", self.android_release, self.flavor())
    }

    pub fn scan(layout: &PortableLayout) -> Vec<SystemImage> {
        let mut result = Vec::new();
        for api_dir in directories(&layout.system_images_dir()) {
            for tag_dir in directories(&api_dir) {
                for abi_dir in directories(&tag_dir) {
                    if abi_dir.join("system.img").is_file() {
                        result.push(read(&abi_dir, &name(&api_dir), &name(&tag_dir), &name(&abi_dir)));
                    }
                }
            }
        }
        result.sort_by(|a, b| b.api_level.cmp(&a.api_level).then_with(|| a.tag.cmp(&b.tag)));
        result
    }
}

fn directories(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    found.sort();
    found
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn read(directory: &Path, api_dir: &str, tag: &str, abi: &str) -> SystemImage {
    let props = read_properties(&directory.join("build.prop"));
    let first = |keys: [&str; 2]| keys.iter().find_map(|k| props.get(*k));

    let api = first(["ro.system.build.version.sdk", "ro.build.version.sdk"])
        .and_then(|t| t.trim().parse::<i32>().ok())
        .unwrap_or_else(|| {
            api_dir.replace("android-", "").split(['.', '-']).next().and_then(|t| t.parse().ok()).unwrap_or(0)
        });

    let abis = first(["ro.system.product.cpu.abilist", "ro.product.cpu.abilist"])
        .map_or(abi, String::as_str)
        .split(',')
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(str::to_string)
        .collect();

    let mut release = first(["ro.system.build.version.release", "ro.build.version.release"])
        .cloned()
        .unwrap_or_else(|| api.to_string());
    // API 32 reports itself as "12", the same as API 31.
    if api == 32 {
        release = "12L".into();
    }
    // Point releases such as android-37.1 report the same number as the release before them.
    if let Some((before, minor)) = api_dir.split_once('.') {
        if !before.is_empty() && minor != "0" && !release.contains('.') {
            release = format!("{release}.{minor}");
        }
    }

    SystemImage {
        id: format!("system-images;{api_dir};{tag};{abi}"),
        api_directory: api_dir.into(),
        tag: tag.into(),
        abi: abi.into(),
        api_level: api,
        abis,
        android_release: release,
    }
}

/// The `key=value` lines of a properties file; lines starting with '#' are comments.
pub fn read_properties(file: &Path) -> HashMap<String, String> {
    let Ok(bytes) = std::fs::read(file) else { return HashMap::new() };
    let text = String::from_utf8_lossy(&bytes);
    text.strip_prefix('\u{feff}')
        .unwrap_or(&text)
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('=').filter(|(key, _)| !key.is_empty()))
        .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
        .collect()
}
