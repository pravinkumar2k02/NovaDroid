//! Talking to the Android that is running: adb, apps, APK files and shared files.

mod adb;
mod apk;
mod apps;
mod axml;
mod files;

pub use adb::{AdbClient, CommandResult, quote};
#[cfg(test)]
pub(crate) use apk::is_valid_package_name;
pub use apk::{ApkInfo, ApkProblem, DeviceProfile, check_compatibility, extract_bundle, inspect, is_bundle};
pub use apps::{AppInfo, AppManager, InstallResult, StorageInfo, interpret_install, parse_app_list, parse_df};
pub use axml::{AxmlElement, Malformed, parse as parse_binary_xml};
pub use files::{DEFAULT_FOLDER, FileSharing, ROOT_FOLDER, RemoteFile, normalize_path, parse_listing};
