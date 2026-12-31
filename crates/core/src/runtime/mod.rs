//! What NovaDroid downloads from Google, and what it finds on disk.

mod catalog;
mod installer;
mod manifest;
mod system_image;

pub use catalog::{INDEX_FOLDERS, cache_file, load_cached, merge, parse as parse_index, save_cache};
pub use installer::{
    InstallProgress, InstallStage, LicenseText, ProgressSink, RuntimeInstaller, accept, extract, is_accepted,
    parse_license, required_disk_bytes,
};
pub use manifest::{RuntimeManifest, RuntimePackage, Version};
pub use system_image::{SystemImage, read_properties};
