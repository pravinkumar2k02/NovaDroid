//! Unit tests, and the helpers they share.

mod emulation;
mod guest;
mod input;
mod planning;
mod runtime;
mod storage;

use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::config::InstanceConfig;
use crate::hardware::{Architecture, HostInfo, VirtualizationState};
use crate::paths::PortableLayout;
use crate::runtime::SystemImage;

/// A scratch folder that disappears with the test.
pub struct TempFolder {
    pub root: PathBuf,
}

impl TempFolder {
    pub fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let root = std::env::temp_dir().join(format!(
            "novadroid-tests-{time:x}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    pub fn join(&self, path: &str) -> PathBuf {
        path.split('/').fold(self.root.clone(), |folder, part| folder.join(part))
    }

    pub fn layout(&self) -> PortableLayout {
        PortableLayout::new(self.join("NovaDroidPortable"))
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub fn host() -> HostInfo {
    HostInfo {
        cpu_name: "Test CPU".into(),
        logical_processors: 12,
        total_ram_mb: 16384,
        available_ram_mb: 8000,
        gpus: vec!["Intel(R) Graphics".into()],
        windows_version: "Windows 11 (build 26200)".into(),
        architecture: Architecture::X64,
        virtualization: VirtualizationState::Available,
        free_disk_gb: 100.0,
        on_battery: false,
    }
}

pub fn instance() -> InstanceConfig {
    InstanceConfig {
        id: "nova1".into(),
        name: "Test".into(),
        image_id: "system-images;android-36;default;x86_64".into(),
        ..Default::default()
    }
}

pub fn instance_with(change: impl FnOnce(&mut InstanceConfig)) -> InstanceConfig {
    let mut instance = instance();
    change(&mut instance);
    instance
}

pub fn image(tag: &str) -> SystemImage {
    SystemImage {
        id: format!("system-images;android-36;{tag};x86_64"),
        api_directory: "android-36".into(),
        tag: tag.into(),
        abi: "x86_64".into(),
        api_level: 36,
        abis: vec!["x86_64".into()],
        android_release: "16".into(),
    }
}

pub fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

pub fn write(path: &Path, content: impl AsRef<[u8]>) {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(path, content).unwrap();
}

pub fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// Builds the compiled-XML manifest format that Android uses inside APK files.
pub mod axml {
    const NO_STRING: u32 = 0xFFFF_FFFF;

    pub struct Manifest<'a> {
        pub package: &'a str,
        pub version_name: &'a str,
        pub version_code: u32,
        pub min_sdk: u32,
        pub split: Option<&'a str>,
        pub library_abis: &'a [&'a str],
    }

    impl Default for Manifest<'_> {
        fn default() -> Self {
            Self {
                package: "com.example.app",
                version_name: "1.0",
                version_code: 1,
                min_sdk: 21,
                split: None,
                library_abis: &[],
            }
        }
    }

    impl Manifest<'_> {
        pub fn xml(&self) -> Vec<u8> {
            // Attribute names that carry resource ids come first, as the Android build tools write them.
            let mut strings: Vec<&str> = vec![
                "minSdkVersion",
                "versionCode",
                "versionName",
                "package",
                "manifest",
                "uses-sdk",
                self.package,
                self.version_name,
            ];
            let mut attributes: Vec<(u32, u32, u8, u32)> =
                vec![(3, 6, 0x03, 6), (1, NO_STRING, 0x10, self.version_code), (2, 7, 0x03, 7)];
            if let Some(split) = self.split {
                let name = strings.len() as u32;
                strings.push("split");
                let value = strings.len() as u32;
                strings.push(split);
                attributes.push((name, value, 0x03, value));
            }

            let mut body = string_pool(&strings);
            body.extend(resource_map(&[0x0101_020c, 0x0101_021b, 0x0101_021c]));
            body.extend(start_element(4, &attributes));
            body.extend(start_element(5, &[(0, NO_STRING, 0x10, self.min_sdk)]));
            body.extend(end_element(5));
            body.extend(end_element(4));

            let mut file = Vec::new();
            file.extend(3u16.to_le_bytes());
            file.extend(8u16.to_le_bytes());
            file.extend((8 + body.len() as u32).to_le_bytes());
            file.extend(body);
            file
        }

        pub fn apk(&self) -> Vec<u8> {
            let xml = self.xml();
            let libraries: Vec<String> =
                self.library_abis.iter().map(|abi| format!("lib/{abi}/libnative.so")).collect();
            let mut entries: Vec<(&str, &[u8])> = vec![("AndroidManifest.xml", &xml)];
            entries.extend(libraries.iter().map(|name| (name.as_str(), &[1u8, 2, 3][..])));
            super::zip_of(&entries)
        }
    }

    fn words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn chunk(kind: u16, header_size: u16, size: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(kind.to_le_bytes());
        bytes.extend(header_size.to_le_bytes());
        bytes.extend(size.to_le_bytes());
        bytes
    }

    fn string_pool(strings: &[&str]) -> Vec<u8> {
        let mut data = Vec::new();
        let mut offsets = Vec::new();
        for text in strings {
            offsets.push(data.len() as u32);
            let units: Vec<u16> = text.encode_utf16().collect();
            data.extend((units.len() as u16).to_le_bytes());
            data.extend(units.iter().flat_map(|u| u.to_le_bytes()));
            data.extend([0, 0]);
        }
        while data.len() % 4 != 0 {
            data.push(0);
        }

        let header_size = 28;
        let start = header_size + 4 * strings.len() as u32;
        let mut bytes = chunk(0x0001, header_size as u16, start + data.len() as u32);
        // count, styles, flags (UTF-16), strings start, styles start
        bytes.extend(words(&[strings.len() as u32, 0, 0, start, 0]));
        bytes.extend(words(&offsets));
        bytes.extend(data);
        bytes
    }

    fn resource_map(ids: &[u32]) -> Vec<u8> {
        let mut bytes = chunk(0x0180, 8, 8 + 4 * ids.len() as u32);
        bytes.extend(words(ids));
        bytes
    }

    fn start_element(name: u32, attributes: &[(u32, u32, u8, u32)]) -> Vec<u8> {
        let mut bytes = chunk(0x0102, 16, 36 + 20 * attributes.len() as u32);
        // line, comment, namespace, name
        bytes.extend(words(&[1, NO_STRING, NO_STRING, name]));
        for value in [20u16, 20, attributes.len() as u16, 0, 0, 0] {
            bytes.extend(value.to_le_bytes());
        }
        for &(name, raw, kind, value) in attributes {
            bytes.extend(words(&[NO_STRING, name, raw]));
            bytes.extend(8u16.to_le_bytes());
            bytes.extend([0, kind]);
            bytes.extend(value.to_le_bytes());
        }
        bytes
    }

    fn end_element(name: u32) -> Vec<u8> {
        let mut bytes = chunk(0x0103, 16, 24);
        bytes.extend(words(&[1, NO_STRING, NO_STRING, name]));
        bytes
    }
}
