//! Moves files between Windows and Android's shared storage. Only /sdcard is reachable from here.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio_util::sync::CancellationToken;

use super::{AdbClient, quote};
use crate::win::compare_ignore_case;
use crate::{Error, Result};

pub const ROOT_FOLDER: &str = "/sdcard";
pub const DEFAULT_FOLDER: &str = "/sdcard/Download";
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteFile {
    pub name: String,
    pub path: String,
    pub is_directory: bool,
    pub size: i64,
    pub modified: DateTime<Utc>,
}

/// Resolves "." and ".." and keeps the result inside the shared storage.
pub fn normalize_path(remote_path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in remote_path.split('/').filter(|p| !p.is_empty()) {
        match part {
            "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let result = format!("/{}", parts.join("/"));
    if result == ROOT_FOLDER || result.starts_with(&format!("{ROOT_FOLDER}/")) { result } else { ROOT_FOLDER.into() }
}

/// Reads the `type|size|seconds|name` lines, folders first.
pub fn parse_listing(output: &str, folder: &str) -> Vec<RemoteFile> {
    let mut entries: Vec<RemoteFile> = output
        .split('\n')
        .filter_map(|line| {
            let parts: Vec<&str> = line.trim_end_matches('\r').splitn(4, '|').collect();
            let [kind, size, seconds, name] = parts[..] else { return None };
            Some(RemoteFile {
                name: name.into(),
                path: format!("{folder}/{name}"),
                is_directory: kind == "directory",
                size: size.parse().ok()?,
                modified: DateTime::from_timestamp(seconds.parse().ok()?, 0)?,
            })
        })
        .collect();
    entries.sort_by(|a, b| b.is_directory.cmp(&a.is_directory).then_with(|| compare_ignore_case(&a.name, &b.name)));
    entries
}

#[derive(Clone, Debug)]
pub struct FileSharing {
    adb: AdbClient,
}

impl FileSharing {
    pub fn new(adb: AdbClient) -> Self {
        Self { adb }
    }

    pub async fn list(&self, folder: &str) -> Result<Vec<RemoteFile>> {
        let folder = normalize_path(folder);
        // The glob stays outside the quotes so the shell expands it; the folder itself stays quoted.
        let command = format!(
            "cd {} && for f in * .[!.]*; do [ -e \"$f\" ] && stat -c '%F|%s|%Y|%n' \"$f\"; done; true",
            quote(&folder)
        );
        let result = self.adb.shell(&command).await?;
        if !result.succeeded() {
            return Err(Error::advise(
                format!("The Android folder {folder} could not be opened."),
                result.combined().trim(),
            ));
        }
        Ok(parse_listing(&result.output, &folder))
    }

    pub async fn send(&self, local_paths: &[PathBuf], folder: &str) -> Result<()> {
        let folder = normalize_path(folder);
        for path in local_paths {
            let arguments: [OsString; 3] = ["push".into(), path.into(), format!("{folder}/").into()];
            let result = self.adb.run_with(&arguments, TRANSFER_TIMEOUT, &CancellationToken::new()).await?;
            if !result.succeeded() {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                return Err(Error::advise(
                    format!("'{name}' could not be copied to Android."),
                    result.combined().trim(),
                ));
            }
        }
        Ok(())
    }

    pub async fn receive(&self, remote_path: &str, local_folder: &Path) -> Result<()> {
        let source = normalize_path(remote_path);
        std::fs::create_dir_all(local_folder)?;
        let arguments: [OsString; 3] = ["pull".into(), source.clone().into(), local_folder.into()];
        let result = self.adb.run_with(&arguments, TRANSFER_TIMEOUT, &CancellationToken::new()).await?;
        if !result.succeeded() {
            return Err(Error::advise(format!("{source} could not be copied from Android."), result.combined().trim()));
        }
        Ok(())
    }
}
