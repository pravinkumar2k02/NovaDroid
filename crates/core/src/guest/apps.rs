//! Install, list, launch and remove apps through Android's own package manager.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde::Deserialize;
use tokio_util::sync::CancellationToken;

use super::apk::is_valid_package_name;
use super::{AdbClient, ApkInfo, DeviceProfile, check_compatibility, extract_bundle, inspect, is_bundle, quote};
use crate::config::{self, ConfigFile};
use crate::paths::PortableLayout;
use crate::win::compare_ignore_case;
use crate::{Error, Result, log};

const REMOTE_HELPER: &str = "/data/local/tmp/nova-helper.jar";

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppInfo {
    pub package: String,
    pub label: String,
    pub activity: String,
    pub version: String,
    pub system: bool,
    pub apk_bytes: i64,
    /// Code plus data as Android reports it, or -1 when it did not say.
    pub total_bytes: i64,
    pub icon: String,
}

impl Default for AppInfo {
    fn default() -> Self {
        Self {
            package: String::new(),
            label: String::new(),
            activity: String::new(),
            version: String::new(),
            system: false,
            apk_bytes: 0,
            total_bytes: -1,
            icon: String::new(),
        }
    }
}

impl ConfigFile for AppInfo {
    const NAMES: &'static [&'static str] =
        &["package", "label", "activity", "version", "system", "apkBytes", "totalBytes", "icon"];
}

#[derive(Clone, Debug, PartialEq)]
pub struct InstallResult {
    pub success: bool,
    pub title: String,
    pub detail: String,
    pub package_name: Option<String>,
}

impl InstallResult {
    fn failed(title: impl Into<String>, detail: impl Into<String>, package: Option<&str>) -> Self {
        Self { success: false, title: title.into(), detail: detail.into(), package_name: package.map(str::to_string) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageInfo {
    pub total_bytes: i64,
    pub used_bytes: i64,
    pub free_bytes: i64,
}

/// Success is only reported when the package manager says so.
pub fn interpret_install(exit_code: i32, output: &str, package: &str) -> InstallResult {
    static FAILURE_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new("INSTALL_[A-Z0-9_]+").expect("a valid pattern"));

    if exit_code == 0 && output.split('\n').any(|line| line.trim() == "Success") {
        return InstallResult {
            success: true,
            title: "Installed".into(),
            detail: format!("{package} is ready to use."),
            package_name: Some(package.into()),
        };
    }

    let code = FAILURE_CODE.find(output).map_or("", |m| m.as_str());
    let (title, detail): (&str, String) = match code {
        "INSTALL_FAILED_INSUFFICIENT_STORAGE" => (
            "Not enough storage",
            "Remove some apps or files in Android, or create an instance with more storage.".into(),
        ),
        "INSTALL_FAILED_NO_MATCHING_ABIS" => {
            ("Unsupported processor architecture", "The app has no code for this instance's processor.".into())
        }
        "INSTALL_FAILED_OLDER_SDK" => {
            ("Needs a newer Android version", "The app requires a newer Android than this instance runs.".into())
        }
        "INSTALL_FAILED_DEPRECATED_SDK_VERSION" => {
            ("App is too old", "Android blocks apps built for very old versions.".into())
        }
        "INSTALL_FAILED_UPDATE_INCOMPATIBLE" => (
            "Signature differs from the installed copy",
            "Uninstall the existing app first (its data will be removed), then install again.".into(),
        ),
        "INSTALL_FAILED_VERSION_DOWNGRADE" => {
            ("A newer version is installed", "Uninstall it first if you really want the older one.".into())
        }
        "INSTALL_FAILED_MISSING_SPLIT" | "INSTALL_FAILED_MISSING_SHARED_LIBRARY" => (
            "Missing dependencies",
            "The app needs additional split APKs or a library that this image does not include.".into(),
        ),
        "INSTALL_FAILED_VERIFICATION_FAILURE" | "INSTALL_FAILED_VERIFICATION_TIMEOUT" => {
            ("Blocked by verification", "Android's package verifier rejected the app.".into())
        }
        "INSTALL_FAILED_TEST_ONLY" => ("Test-only build", "This APK is marked for testing only.".into()),
        code if code.starts_with("INSTALL_PARSE_FAILED") => {
            ("Invalid APK", "Android could not read the package; it may be damaged or unsigned.".into())
        }
        _ => ("Installation failed", {
            let trimmed = output.trim();
            if trimmed.is_empty() {
                "Android gave no reason.".into()
            } else {
                // The end of the output is where the reason is.
                let skip = trimmed.chars().count().saturating_sub(400);
                trimmed.chars().skip(skip).collect()
            }
        }),
    };
    let detail = if code.is_empty() { detail } else { format!("{detail} ({code})") };
    InstallResult::failed(title, detail, Some(package))
}

pub fn parse_app_list(output: &str) -> Result<Vec<AppInfo>> {
    let lines: Vec<&str> = output.split('\n').map(str::trim).collect();
    if !lines.contains(&"END") {
        const MESSAGE: &str = "Android did not return the app list.";
        return Err(match lines.iter().find(|l| l.starts_with("ERR")) {
            Some(reason) => Error::advise(MESSAGE, *reason),
            None => Error::new(MESSAGE),
        });
    }

    let mut apps = Vec::new();
    for line in lines.iter().filter(|l| l.starts_with('{')) {
        match config::parse::<AppInfo>(line) {
            Ok(app) => apps.extend(app),
            Err(error) => log::warn_with("apps", "An app entry could not be read", error),
        }
    }
    apps.sort_by(|a, b| a.system.cmp(&b.system).then_with(|| compare_ignore_case(&a.label, &b.label)));
    Ok(apps)
}

/// Total, used and free bytes of the data partition from `df -k /data`.
pub fn parse_df(output: &str) -> Option<StorageInfo> {
    let line = output.split('\n').map(str::trim).filter(|l| l.contains("/data")).next_back()?;
    let parts: Vec<&str> = line.split(' ').filter(|p| !p.is_empty()).collect();
    if parts.len() < 4 {
        return None;
    }
    let kib = |text: &str| text.parse::<i64>().ok().map(|n| n.saturating_mul(1024));
    Some(StorageInfo { total_bytes: kib(parts[1])?, used_bytes: kib(parts[2])?, free_bytes: kib(parts[3])? })
}

fn require_package(package: &str) -> Result<&str> {
    if is_valid_package_name(package) {
        Ok(package)
    } else {
        Err(Error::new(format!("'{package}' is not a valid package name.")))
    }
}

/// A folder name nothing else is using.
fn unique_name() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("bundle-{time:024x}{:08x}", COUNTER.fetch_add(1, Ordering::SeqCst) ^ u64::from(std::process::id()))
}

pub struct AppManager {
    layout: PortableLayout,
    adb: AdbClient,
    device: DeviceProfile,
    helper_pushed: AtomicBool,
}

impl AppManager {
    pub fn new(layout: PortableLayout, adb: AdbClient, device: DeviceProfile) -> Self {
        Self { layout, adb, device, helper_pushed: AtomicBool::new(false) }
    }

    pub fn device(&self) -> &DeviceProfile {
        &self.device
    }

    pub async fn install(
        &self,
        files: &[PathBuf],
        progress: &(dyn Fn(&str) + Send + Sync),
        ct: &CancellationToken,
    ) -> Result<InstallResult> {
        let mut work_directory = None;
        let outcome = self.try_install(files, &mut work_directory, progress, ct).await;
        if let Some(folder) = work_directory {
            let _ = std::fs::remove_dir_all(folder);
        }
        match outcome {
            Err(Error::Expected { message, suggestion, .. }) => {
                Ok(InstallResult::failed(message, suggestion.unwrap_or_default(), None))
            }
            Err(Error::Io(error)) => Ok(InstallResult::failed("The file could not be read", error.to_string(), None)),
            other => other,
        }
    }

    async fn try_install(
        &self,
        files: &[PathBuf],
        work_directory: &mut Option<PathBuf>,
        progress: &(dyn Fn(&str) + Send + Sync),
        ct: &CancellationToken,
    ) -> Result<InstallResult> {
        progress("Checking the package");
        let mut apks = files.to_vec();
        if files.len() == 1 && is_bundle(&files[0]) {
            let folder = self.layout.temp_dir().join(unique_name());
            *work_directory = Some(folder.clone());
            let (bundle, device) = (files[0].clone(), self.device.clone());
            apks = blocking(move || extract_bundle(&bundle, &folder, &device)).await?;
        }

        let paths = apks.clone();
        let infos: Vec<ApkInfo> = blocking(move || paths.iter().map(|p| inspect(p)).collect()).await?;
        let Some(first) = infos.first() else { return Err(Error::new("No file was chosen.")) };
        let package = first.package_name.clone();
        if infos.iter().any(|i| i.package_name != package) {
            return Ok(InstallResult::failed(
                "These files belong to different apps",
                "Install one app at a time.",
                None,
            ));
        }
        if infos.iter().all(|i| i.split_name.is_some()) {
            return Ok(InstallResult::failed(
                "Missing dependencies",
                "This is only one part of a split app. Select the base APK together with its parts, or use the .apks/.xapk bundle.",
                Some(&package),
            ));
        }

        let free = self.storage(ct).await?.map_or(i64::MAX, |s| s.free_bytes);
        for info in &infos {
            if let Some(problem) = check_compatibility(info, &self.device, free) {
                return Ok(InstallResult::failed(problem.title, problem.explanation, Some(&package)));
            }
        }

        progress(&format!("Installing {package}"));
        let mut arguments: Vec<OsString> =
            vec![if apks.len() == 1 { "install" } else { "install-multiple" }.into(), "-r".into()];
        arguments.extend(apks.into_iter().map(PathBuf::into_os_string));
        let result = self.adb.run_with(&arguments, Duration::from_secs(10 * 60), ct).await?;
        let outcome = interpret_install(result.exit_code, &result.combined(), &package);
        let summary =
            if outcome.success { "success".into() } else { format!("{} - {}", outcome.title, outcome.detail) };
        log::info("apps", format!("Install {package}: {summary}"));
        Ok(outcome)
    }

    async fn ensure_helper(&self, ct: &CancellationToken) -> Result<()> {
        if self.helper_pushed.load(Ordering::SeqCst) {
            return Ok(());
        }
        if !self.layout.helper_jar().is_file() {
            return Err(Error::advise("assets\\nova-helper.jar is missing.", "Unzip NovaDroid again."));
        }
        let arguments: [OsString; 3] = ["push".into(), self.layout.helper_jar().into(), REMOTE_HELPER.into()];
        let push = self.adb.run_with(&arguments, Duration::from_secs(60), ct).await?;
        if !push.succeeded() {
            return Err(Error::advise("The helper could not be copied to Android.", push.combined().trim()));
        }
        self.helper_pushed.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Runs the small program NovaDroid puts on Android and returns what it printed.
    pub async fn run_helper(&self, arguments: &str, ct: &CancellationToken) -> Result<String> {
        self.ensure_helper(ct).await?;
        let command = format!("CLASSPATH={REMOTE_HELPER} app_process / com.novadroid.helper.NovaHelper {arguments}");
        Ok(self.adb.shell_with(&command, Duration::from_secs(60), ct).await?.output)
    }

    pub async fn list(&self) -> Result<Vec<AppInfo>> {
        parse_app_list(&self.run_helper("apps", &CancellationToken::new()).await?)
    }

    pub async fn launch(&self, app: &AppInfo) -> Result<()> {
        let package = require_package(&app.package)?;
        let result = if app.activity.is_empty() {
            self.adb.shell(&format!("monkey -p {package} -c android.intent.category.LAUNCHER 1")).await?
        } else {
            let component = format!("{package}/{}", app.activity);
            self.adb.shell(&format!("am start -n {}", quote(&component))).await?
        };
        let combined = result.combined();
        if !result.succeeded() || combined.contains("Error:") || combined.contains("No activities found") {
            return Err(Error::advise(format!("{} could not be opened.", app.label), combined.trim()));
        }
        Ok(())
    }

    pub async fn stop(&self, package: &str) -> Result<()> {
        self.adb.shell(&format!("am force-stop {}", require_package(package)?)).await?;
        Ok(())
    }

    pub async fn uninstall(&self, package: &str) -> Result<()> {
        let arguments = ["uninstall", require_package(package)?];
        let never = CancellationToken::new();
        let result = self.adb.run_with(&arguments, Duration::from_secs(2 * 60), &never).await?;
        if !result.combined().contains("Success") {
            return Err(Error::advise(
                format!("{package} could not be removed."),
                format!("Apps that are part of the system image cannot be uninstalled. {}", result.combined().trim()),
            ));
        }
        log::info("apps", format!("Uninstalled {package}"));
        Ok(())
    }

    pub async fn is_running(&self, package: &str) -> Result<bool> {
        let result = self.adb.shell(&format!("pidof {}", require_package(package)?)).await?;
        Ok(result.succeeded() && !result.output.trim().is_empty())
    }

    pub async fn storage(&self, ct: &CancellationToken) -> Result<Option<StorageInfo>> {
        let df = self.adb.shell_with("df -k /data", Duration::from_secs(30), ct).await?;
        Ok(parse_df(&df.output))
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(|e| Error::Other(e.to_string()))?
}
