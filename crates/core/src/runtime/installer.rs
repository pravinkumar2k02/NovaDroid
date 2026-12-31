//! The compliant first-run acquisition: show Google's licence, then download each package from
//! Google over HTTPS, check it against the published checksum and unpack it inside the portable folder.

use std::fs::File;
use std::future::Future;
use std::io::{Read as _, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use chrono::{Local, TimeZone as _};
use sha1::{Digest as _, Sha1};
use sha2::Sha256;
use tokio_util::sync::CancellationToken;

use super::{RuntimeManifest, RuntimePackage};
use crate::config::{AppSettings, LicenseAcceptance};
use crate::paths::PortableLayout;
use crate::{Error, Result, log};

const INDEX_TIMEOUT: Duration = Duration::from_secs(45);
const STALL_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LicenseText {
    pub id: String,
    pub text: String,
}

impl LicenseText {
    pub fn new(id: impl Into<String>, text: impl Into<String>) -> Self {
        Self { id: id.into(), text: text.into() }
    }

    pub fn sha256(&self) -> String {
        hex(&Sha256::digest(self.text.as_bytes()))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallStage {
    Downloading,
    Verifying,
    Extracting,
    Done,
}

#[derive(Clone, Debug)]
pub struct InstallProgress {
    pub package: RuntimePackage,
    pub stage: InstallStage,
    pub completed: i64,
    pub total: i64,
    pub index: usize,
    pub count: usize,
}

pub type ProgressSink = Arc<dyn Fn(InstallProgress) + Send + Sync>;

/// Why one attempt at a download failed.
enum Failure {
    /// Worth another try: the network or the disk hiccuped.
    Transient(String),
    Final(Error),
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::Transient(error.to_string())
    }
}

impl From<reqwest::Error> for Failure {
    fn from(error: reqwest::Error) -> Self {
        let mut text = error.to_string();
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            text = cause.to_string();
            source = cause.source();
        }
        Self::Transient(text)
    }
}

/// Runs `future` unless the user cancels first.
async fn unless_cancelled<T>(
    ct: &CancellationToken,
    future: impl Future<Output = T>,
) -> std::result::Result<T, Failure> {
    tokio::select! {
        _ = ct.cancelled() => Err(Failure::Final(Error::Cancelled)),
        value = future => Ok(value),
    }
}

/// Dropped connections are common behind VPNs and proxies; try a few times before giving up.
async fn with_retries<T, F, Fut>(
    what: String,
    attempts: u32,
    ct: &CancellationToken,
    mut action: F,
) -> std::result::Result<T, Failure>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = std::result::Result<T, Failure>>,
{
    let mut attempt = 1;
    loop {
        match action().await {
            Err(Failure::Transient(reason)) if attempt < attempts => {
                log::warn("runtime", format!("{what} failed (attempt {attempt} of {attempts}): {reason}"));
                unless_cancelled(ct, tokio::time::sleep(Duration::from_secs(2 * u64::from(attempt)))).await?;
                attempt += 1;
            }
            other => return other,
        }
    }
}

pub struct RuntimeInstaller {
    layout: PortableLayout,
    manifest: RuntimeManifest,
    http: reqwest::Client,
}

impl RuntimeInstaller {
    pub fn new(layout: PortableLayout, manifest: RuntimeManifest) -> Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent("NovaDroid/0.1")
            .build()
            .map_err(|e| Error::Other(format!("Downloading is not available: {e}")))?;
        Ok(Self::with_client(layout, manifest, client))
    }

    pub fn with_client(layout: PortableLayout, manifest: RuntimeManifest, http: reqwest::Client) -> Self {
        Self { layout, manifest, http }
    }

    fn resolve(&self, relative: &str) -> Result<url::Url> {
        url::Url::parse(&self.manifest.repository_base)
            .and_then(|base| base.join(relative))
            .map_err(|e| Error::Other(format!("\"{relative}\" is not a download address: {e}")))
    }

    pub async fn fetch_licenses(
        &self,
        packages: &[RuntimePackage],
        ct: &CancellationToken,
    ) -> Result<Vec<LicenseText>> {
        let mut indexes: Vec<&str> = Vec::new();
        for package in packages {
            if !indexes.contains(&package.license_index.as_str()) {
                indexes.push(&package.license_index);
            }
        }

        let mut result: Vec<LicenseText> = Vec::new();
        for index in indexes {
            let xml = match self.get_index(index, ct).await {
                Ok(xml) => xml,
                Err(Failure::Final(error)) => return Err(error),
                Err(Failure::Transient(reason)) => {
                    return Err(Error::caused(
                        "Google's download server could not be reached, so the licence cannot be shown.",
                        Some("Check the internet connection (and any proxy or firewall) and try again.".into()),
                        reason,
                    ));
                }
            };
            for package in packages.iter().filter(|p| p.license_index == index) {
                if !result.iter().any(|l| l.id == package.license_id) {
                    result.push(parse_license(&xml, &package.license_id)?);
                }
            }
        }
        Ok(result)
    }

    /// Asks Google which released Android images exist that this engine can run.
    pub async fn fetch_images(&self, ct: &CancellationToken) -> Result<Vec<RuntimePackage>> {
        const UNREADABLE: &str = "Google's list of Android versions could not be read.";
        const ADVICE: &str = "Check the internet connection and try again.";
        let mut result = Vec::new();
        for folder in super::INDEX_FOLDERS {
            let xml = match self.get_index(&format!("{folder}sys-img2-3.xml"), ct).await {
                Ok(xml) => xml,
                Err(Failure::Final(error)) => return Err(error),
                Err(Failure::Transient(reason)) => return Err(Error::caused(UNREADABLE, Some(ADVICE.into()), reason)),
            };
            let images = super::parse_index(&xml, folder, self.manifest.engine_version())
                .map_err(|e| Error::caused(UNREADABLE, Some(ADVICE.into()), e))?;
            result.extend(images);
        }
        Ok(result)
    }

    async fn get_index(&self, relative: &str, ct: &CancellationToken) -> std::result::Result<String, Failure> {
        let url = self.resolve(relative).map_err(Failure::Final)?;
        with_retries(format!("index {relative}"), 4, ct, || async {
            let request = async {
                self.http.get(url.clone()).timeout(INDEX_TIMEOUT).send().await?.error_for_status()?.text().await
            };
            Ok(unless_cancelled(ct, request).await??)
        })
        .await
    }

    /// Downloads and unpacks. Licences must have been accepted by the caller's user first.
    pub async fn install(
        &self,
        packages: &[RuntimePackage],
        settings: &AppSettings,
        licenses: &[LicenseText],
        progress: Option<ProgressSink>,
        ct: &CancellationToken,
    ) -> Result<()> {
        let refused = || Error::new("The licence has not been accepted.");
        for license in licenses.iter().filter(|l| packages.iter().any(|p| p.license_id == l.id)) {
            if !is_accepted(settings, license) {
                return Err(refused());
            }
        }
        if packages.iter().any(|p| licenses.iter().all(|l| l.id != p.license_id)) {
            return Err(refused());
        }

        self.layout.ensure_directories()?;
        let free = crate::win::free_space(self.layout.root())? as i64;
        let needed = required_disk_bytes(packages);
        if free < needed {
            return Err(Error::advise(
                format!(
                    "About {:.1} GB of free space is needed but only {:.1} GB is available.",
                    needed as f64 / 1e9,
                    free as f64 / 1e9
                ),
                "Free some space or move the NovaDroid folder to a larger drive.",
            ));
        }

        for (index, package) in packages.iter().enumerate() {
            let report = {
                let progress = progress.clone();
                let package = package.clone();
                let count = packages.len();
                Arc::new(move |stage: InstallStage, completed: i64, total: i64| {
                    if let Some(sink) = &progress {
                        sink(InstallProgress { package: package.clone(), stage, completed, total, index, count });
                    }
                })
            };

            let file_name = package.url.rsplit(['/', '\\']).next().unwrap_or_default();
            let archive = self.layout.downloads_dir().join(file_name);
            self.download(&package.url, &archive, package, &*report, ct).await?;

            report(InstallStage::Verifying, 0, package.size);
            let actual = {
                let (archive, ct) = (archive.clone(), ct.clone());
                blocking(move || sha1_of(&archive, &ct)).await?
            };
            if !actual.eq_ignore_ascii_case(&package.sha1) {
                std::fs::remove_file(&archive)?;
                return Err(Error::advise(
                    format!("The download of {} is damaged (checksum mismatch).", package.name),
                    "Try again. If it keeps failing, a proxy or security product may be altering downloads.",
                ));
            }

            let destination = self.layout.root().join(&package.extract_to);
            {
                let (archive, ct, report) = (archive.clone(), ct.clone(), report.clone());
                blocking(move || {
                    extract(&archive, &destination, |done, total| report(InstallStage::Extracting, done, total), &ct)
                })
                .await?;
            }
            std::fs::remove_file(&archive)?;

            if !package.is_installed(&self.layout) {
                return Err(Error::new(format!(
                    "{} unpacked but {} is missing.",
                    package.name, package.installed_marker
                )));
            }
            report(InstallStage::Done, package.size, package.size);
            log::info("runtime", format!("Installed {} revision {}", package.id, package.revision));
        }
        Ok(())
    }

    async fn download(
        &self,
        relative: &str,
        target: &Path,
        package: &RuntimePackage,
        report: &(dyn Fn(InstallStage, i64, i64) + Send + Sync),
        ct: &CancellationToken,
    ) -> Result<()> {
        let url = self.resolve(relative)?;
        let attempts = with_retries(format!("download of {}", package.id), 6, ct, || {
            self.download_once(&url, target, package, report, ct)
        })
        .await;
        match attempts {
            Ok(()) => Ok(()),
            Err(Failure::Final(error)) => Err(error),
            Err(Failure::Transient(reason)) => Err(Error::caused(
                format!("The download of {} was interrupted.", package.name),
                Some("Try again; NovaDroid continues from where it stopped.".into()),
                reason,
            )),
        }
    }

    async fn download_once(
        &self,
        url: &url::Url,
        target: &Path,
        package: &RuntimePackage,
        report: &(dyn Fn(InstallStage, i64, i64) + Send + Sync),
        ct: &CancellationToken,
    ) -> std::result::Result<(), Failure> {
        let length = |file: &Path| std::fs::metadata(file).ok().filter(|m| m.is_file()).map(|m| m.len() as i64);
        if length(target) == Some(package.size) {
            return Ok(());
        }

        let mut partial = target.as_os_str().to_os_string();
        partial.push(".part");
        let partial = PathBuf::from(partial);
        let mut existing = length(&partial).unwrap_or(0);
        if existing > package.size {
            std::fs::remove_file(&partial)?;
            existing = 0;
        }

        if existing < package.size {
            let mut request = self.http.get(url.clone());
            if existing > 0 {
                request = request.header(reqwest::header::RANGE, format!("bytes={existing}-"));
            }
            let mut response = unless_cancelled(ct, request.send()).await??.error_for_status()?;
            let resumed = response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
            if !resumed {
                existing = 0;
            }

            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true);
            if resumed {
                options.append(true);
            } else {
                options.truncate(true);
            }
            let mut file = options.open(&partial)?;
            let mut done = existing;
            let mut last_report = Instant::now();
            loop {
                let chunk = unless_cancelled(ct, tokio::time::timeout(STALL_TIMEOUT, response.chunk())).await?;
                let chunk = chunk.map_err(|_| Failure::Transient("The download stopped arriving.".into()))??;
                let Some(chunk) = chunk else { break };
                file.write_all(&chunk)?;
                done += chunk.len() as i64;
                if last_report.elapsed() < Duration::from_millis(200) && done < package.size {
                    continue;
                }
                last_report = Instant::now();
                report(InstallStage::Downloading, done, package.size);
            }
        }

        // A connection that closed early is retried; the partial file is kept and resumed.
        if length(&partial) != Some(package.size) {
            return Err(Failure::Transient("The connection closed before the whole file arrived.".into()));
        }
        std::fs::rename(&partial, target)?;
        Ok(())
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(|e| Error::Other(e.to_string()))?
}

fn sha1_of(file: &Path, ct: &CancellationToken) -> Result<String> {
    let mut stream = File::open(file)?;
    let mut hasher = Sha1::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        if ct.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

pub fn parse_license(repository_xml: &str, license_id: &str) -> Result<LicenseText> {
    let document = roxmltree::Document::parse(repository_xml)
        .map_err(|e| Error::Other(format!("Google's repository could not be read: {e}")))?;
    document
        .root_element()
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "license" && n.attribute("id") == Some(license_id))
        .map(|element| LicenseText::new(license_id, super::catalog::text_of(element).trim()))
        .ok_or_else(|| {
            Error::advise(
                format!("Google's repository no longer lists the licence '{license_id}'."),
                "A newer NovaDroid release may be needed.",
            )
        })
}

pub fn is_accepted(settings: &AppSettings, license: &LicenseText) -> bool {
    let sha256 = license.sha256();
    settings.accepted_licenses.iter().any(|a| a.license_id == license.id && a.text_sha256 == sha256)
}

pub fn accept(settings: &mut AppSettings, license: &LicenseText) {
    if !is_accepted(settings, license) {
        settings.accepted_licenses.push(LicenseAcceptance {
            license_id: license.id.clone(),
            text_sha256: license.sha256(),
            accepted_at: Local::now().fixed_offset(),
        });
    }
}

/// Download plus unpacked size; system images expand to roughly three times the archive.
pub fn required_disk_bytes(packages: &[RuntimePackage]) -> i64 {
    packages.iter().map(|p| p.size * 4).sum()
}

/// The place inside `folder` an archive entry belongs, or None if it would land outside.
fn inside(folder: &Path, entry: &str) -> Option<PathBuf> {
    if entry.starts_with(['/', '\\']) || entry.contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in entry.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    if parts.is_empty() {
        return None;
    }
    debug_assert!(parts.iter().all(|p| Path::new(p).components().all(|c| matches!(c, Component::Normal(_)))));
    Some(parts.iter().fold(folder.to_path_buf(), |path, part| path.join(part)))
}

fn entry_time(time: zip::DateTime) -> Option<SystemTime> {
    let local = Local
        .with_ymd_and_hms(
            time.year().into(),
            time.month().into(),
            time.day().into(),
            time.hour().into(),
            time.minute().into(),
            time.second().into(),
        )
        .earliest()?;
    Some(local.into())
}

/// Unpacks into a staging folder first so an interrupted extraction never looks installed.
pub fn extract(archive: &Path, destination: &Path, progress: impl Fn(i64, i64), ct: &CancellationToken) -> Result<()> {
    let mut staging = destination.as_os_str().to_os_string();
    staging.push(".staging");
    let staging = PathBuf::from(staging);
    if staging.is_dir() {
        std::fs::remove_dir_all(&staging)?;
    }
    std::fs::create_dir_all(&staging)?;

    {
        let mut zip = zip::ZipArchive::new(std::io::BufReader::new(File::open(archive)?))?;
        let mut total = 0i64;
        for index in 0..zip.len() {
            total += zip.by_index_raw(index)?.size() as i64;
        }
        let mut done = 0i64;
        for index in 0..zip.len() {
            if ct.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let mut entry = zip.by_index(index)?;
            let name = entry.name()?.into_owned();
            let target = inside(&staging, &name)
                .ok_or_else(|| Error::new(format!("The archive contains an unsafe path: {name}")))?;
            if name.ends_with(['/', '\\']) {
                std::fs::create_dir_all(&target)?;
                continue;
            }

            if let Some(folder) = target.parent() {
                std::fs::create_dir_all(folder)?;
            }
            let mut file = File::create(&target)?;
            std::io::copy(&mut entry, &mut file)?;
            if let Some(time) = entry.last_modified().and_then(entry_time) {
                let _ = file.set_modified(time);
            }
            done += entry.size() as i64;
            progress(done, total);
        }
    }

    std::fs::create_dir_all(destination)?;
    for item in std::fs::read_dir(&staging)? {
        let item = item?;
        let target = destination.join(item.file_name());
        if target.is_dir() {
            std::fs::remove_dir_all(&target)?;
        } else if target.is_file() {
            std::fs::remove_file(&target)?;
        }
        std::fs::rename(item.path(), &target)?;
    }
    std::fs::remove_dir_all(&staging)?;
    Ok(())
}
