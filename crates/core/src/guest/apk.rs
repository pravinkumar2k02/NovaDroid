//! Checks an APK before it is handed to Android, so failures can be explained plainly.

use std::fs::File;
use std::io::{BufReader, ErrorKind, Read as _};
use std::path::{Path, PathBuf};

use zip::ZipArchive;
use zip::result::ZipError;

use super::axml;
use crate::{Error, Result};

const MAX_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct ApkInfo {
    pub path: PathBuf,
    pub package_name: String,
    pub version_name: String,
    pub version_code: i64,
    pub min_sdk: i32,
    pub split_name: Option<String>,
    pub abis: Vec<String>,
    pub size_bytes: i64,
}

/// What the target Android instance can accept.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceProfile {
    pub api_level: i32,
    pub abis: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ApkProblem {
    pub title: String,
    pub explanation: String,
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Whether a zip failure means the file is damaged, rather than that it could not be read.
fn damaged(error: &ZipError) -> bool {
    match error {
        ZipError::Io(io) => {
            matches!(io.kind(), ErrorKind::InvalidData | ErrorKind::InvalidInput | ErrorKind::UnexpectedEof)
        }
        _ => true,
    }
}

fn not_an_apk(path: &Path, error: ZipError) -> Error {
    if damaged(&error) {
        Error::caused(
            format!("'{}' is not a valid APK.", file_name(path)),
            Some("The file is damaged or is not an Android app. Download it again from a source you trust.".into()),
            error,
        )
    } else {
        error.into()
    }
}

pub fn inspect(path: &Path) -> Result<ApkInfo> {
    if !path.is_file() {
        return Err(Error::new(format!("The file '{}' no longer exists.", file_name(path))));
    }
    let invalid = |detail: &str| {
        Error::advise(
            format!("'{}' is not a valid APK. {detail}", file_name(path)),
            "Choose an Android app package (.apk).",
        )
    };

    let mut zip = ZipArchive::new(BufReader::new(File::open(path)?)).map_err(|e| not_an_apk(path, e))?;
    let mut data = Vec::new();
    {
        let entry = match zip.by_name("AndroidManifest.xml") {
            Ok(entry) => entry,
            Err(ZipError::FileNotFound) => return Err(invalid("It has no AndroidManifest.xml.")),
            Err(error) => return Err(not_an_apk(path, error)),
        };
        if entry.size() > MAX_MANIFEST_BYTES {
            return Err(invalid("Its manifest is implausibly large."));
        }
        entry.take(MAX_MANIFEST_BYTES).read_to_end(&mut data).map_err(|e| not_an_apk(path, ZipError::Io(e)))?;
    }

    let elements = axml::parse(&data)
        .map_err(|_| not_an_apk(path, ZipError::InvalidArchive("The compiled XML is malformed.".into())))?;
    let manifest = elements
        .iter()
        .find(|e| e.name == "manifest" && e.depth == 1)
        .ok_or_else(|| invalid("Its manifest has no <manifest> element."))?;
    let package_name = manifest.attributes.get("package").cloned().unwrap_or_default();
    if !is_valid_package_name(&package_name) {
        return Err(invalid("It has no valid package name."));
    }

    let number = |value: Option<&String>| value.and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0);
    let uses_sdk = elements.iter().find(|e| e.name == "uses-sdk" && e.depth == 2);
    let min_sdk = i32::try_from(number(uses_sdk.and_then(|e| e.attributes.get("minSdkVersion")))).unwrap_or(0);
    let version_code = number(manifest.attributes.get("versionCode"));

    let mut abis: Vec<String> = zip
        .file_names()
        .filter_map(|name| name.ok())
        .filter_map(|name| {
            let parts: Vec<&str> = name.split('/').collect();
            (parts.len() == 3 && parts[0] == "lib" && parts[2].ends_with(".so")).then(|| parts[1].to_string())
        })
        .collect();
    abis.sort();
    abis.dedup();

    Ok(ApkInfo {
        path: path.to_path_buf(),
        package_name,
        version_name: manifest.attributes.get("versionName").cloned().unwrap_or_default(),
        version_code,
        min_sdk: min_sdk.max(1),
        split_name: manifest.attributes.get("split").cloned(),
        abis,
        size_bytes: std::fs::metadata(path)?.len() as i64,
    })
}

pub(crate) fn is_valid_package_name(name: &str) -> bool {
    (1..=255).contains(&name.len())
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.')
        && !name.starts_with('.')
}

/// Returns the first reason this APK cannot run on the device, or None.
pub fn check_compatibility(apk: &ApkInfo, device: &DeviceProfile, free_bytes: i64) -> Option<ApkProblem> {
    let problem = |title: &str, explanation: String| Some(ApkProblem { title: title.into(), explanation });
    if apk.min_sdk > device.api_level {
        return problem(
            "Needs a newer Android version",
            format!("The app requires Android API {}; this instance provides API {}.", apk.min_sdk, device.api_level),
        );
    }

    if !apk.abis.is_empty() && !apk.abis.iter().any(|abi| device.abis.contains(abi)) {
        let arm = apk.abis.iter().any(|a| a.starts_with("arm"));
        let only32 = apk.abis.iter().all(|a| matches!(a.as_str(), "armeabi" | "armeabi-v7a" | "x86"));
        let advice = if only32 {
            "It only contains 32-bit code, and this Android image runs 64-bit apps only."
        } else if arm && !device.abis.iter().any(|a| a == "arm64-v8a") {
            "It only contains ARM code. Create an instance with a Google APIs or Google Play image, which can translate 64-bit ARM apps."
        } else {
            "None of its processor architectures match this instance."
        };
        return problem(
            "Unsupported processor architecture",
            format!(
                "The app is built for {}; this instance supports {}. {advice}",
                apk.abis.join(", "),
                device.abis.join(", ")
            ),
        );
    }

    // Android needs room for the APK plus extracted and compiled code.
    if free_bytes < apk.size_bytes * 2 + 50 * 1024 * 1024 {
        return problem(
            "Not enough storage",
            format!(
                "The app needs about {:.0} MB but the instance has {:.0} MB free.",
                (apk.size_bytes * 2) as f64 / 1e6,
                free_bytes as f64 / 1e6
            ),
        );
    }
    None
}

pub fn is_bundle(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| matches!(e.as_str(), "apks" | "xapk" | "apkm"))
}

/// Unpacks a split-app bundle, leaving out processor-specific parts the device cannot use.
pub fn extract_bundle(bundle: &Path, work_directory: &Path, device: &DeviceProfile) -> Result<Vec<PathBuf>> {
    let unreadable = |error: ZipError| {
        if damaged(&error) {
            Error::caused(format!("'{}' is not a readable app bundle.", file_name(bundle)), None, error)
        } else {
            error.into()
        }
    };
    let mut result = Vec::new();
    let mut zip = ZipArchive::new(BufReader::new(File::open(bundle)?)).map_err(unreadable)?;
    std::fs::create_dir_all(work_directory)?;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(unreadable)?;
        let full_name = entry.name().map_err(unreadable)?.to_ascii_lowercase();
        if !full_name.ends_with(".apk") {
            continue;
        }
        let name = full_name.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
        let abi = ["arm64_v8a", "armeabi_v7a", "armeabi", "x86_64", "x86"]
            .into_iter()
            .find(|abi| name.contains(&format!("config.{abi}.")));
        if let Some(abi) = abi {
            let wanted = if abi == "x86_64" { abi.to_string() } else { abi.replace('_', "-") };
            if !device.abis.contains(&wanted) {
                continue;
            }
        }

        // Our own file names: entry names inside an untrusted archive are never used as paths.
        let target = work_directory.join(format!("part{}.apk", result.len()));
        std::io::copy(&mut entry, &mut File::create(&target)?).map_err(|e| unreadable(ZipError::Io(e)))?;
        result.push(target);
    }

    if result.is_empty() {
        return Err(Error::new(format!("'{}' contains no installable APKs for this instance.", file_name(bundle))));
    }
    Ok(result)
}
