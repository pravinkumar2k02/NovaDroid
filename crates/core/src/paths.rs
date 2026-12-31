//! Every file NovaDroid creates lives under one root folder so the folder can be moved or carried on
//! an external drive. All paths are derived from the root at run time; nothing absolute is stored in
//! configuration.

use std::path::{Path, PathBuf};

pub const ROOT_OVERRIDE_VARIABLE: &str = "NOVADROID_ROOT";

#[derive(Clone, Debug)]
pub struct PortableLayout {
    root: PathBuf,
}

impl PortableLayout {
    pub fn new(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref();
        let full = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
        let mut text = full.to_string_lossy().into_owned();
        // "D:\" keeps its separator; anything longer loses a trailing one.
        while text.len() > 3 && (text.ends_with('\\') || text.ends_with('/')) {
            text.pop();
        }
        Self { root: PathBuf::from(text) }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn runtime_dir(&self) -> PathBuf {
        self.root.join("runtime")
    }
    pub fn emulator_dir(&self) -> PathBuf {
        self.runtime_dir().join("emulator")
    }
    pub fn emulator_exe(&self) -> PathBuf {
        self.emulator_dir().join("emulator.exe")
    }
    pub fn platform_tools_dir(&self) -> PathBuf {
        self.runtime_dir().join("platform-tools")
    }
    pub fn adb_exe(&self) -> PathBuf {
        self.platform_tools_dir().join("adb.exe")
    }

    /// Acts as ANDROID_SDK_ROOT for the emulator.
    pub fn android_dir(&self) -> PathBuf {
        self.root.join("android")
    }
    pub fn system_images_dir(&self) -> PathBuf {
        self.android_dir().join("system-images")
    }

    pub fn assets_dir(&self) -> PathBuf {
        self.root.join("assets")
    }
    pub fn helper_jar(&self) -> PathBuf {
        self.assets_dir().join("nova-helper.jar")
    }
    pub fn runtime_manifest(&self) -> PathBuf {
        self.assets_dir().join("runtime-manifest.json")
    }

    pub fn config_dir(&self) -> PathBuf {
        self.root.join("config")
    }
    pub fn settings_file(&self) -> PathBuf {
        self.config_dir().join("settings.json")
    }
    pub fn instances_file(&self) -> PathBuf {
        self.config_dir().join("instances.json")
    }
    pub fn key_maps_dir(&self) -> PathBuf {
        self.config_dir().join("keymaps")
    }

    pub fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }
    pub fn avd_home(&self) -> PathBuf {
        self.data_dir().join("avd")
    }
    pub fn user_dir(&self) -> PathBuf {
        self.data_dir().join("user")
    }
    pub fn temp_dir(&self) -> PathBuf {
        self.data_dir().join("tmp")
    }
    pub fn local_app_data_dir(&self) -> PathBuf {
        self.temp_dir().join("local")
    }
    /// TEMP as seen by the engine. It only accepts shared-memory files from inside here.
    pub fn engine_temp_dir(&self) -> PathBuf {
        self.local_app_data_dir().join("Temp")
    }
    pub fn downloads_dir(&self) -> PathBuf {
        self.data_dir().join("downloads")
    }
    pub fn shared_dir(&self) -> PathBuf {
        self.data_dir().join("shared")
    }
    pub fn screenshots_dir(&self) -> PathBuf {
        self.data_dir().join("screenshots")
    }
    pub fn backups_dir(&self) -> PathBuf {
        self.data_dir().join("backups")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }
    pub fn crash_dir(&self) -> PathBuf {
        self.logs_dir().join("crashes")
    }

    pub fn avd_dir(&self, instance_id: &str) -> PathBuf {
        self.avd_home().join(format!("{instance_id}.avd"))
    }
    pub fn avd_ini(&self, instance_id: &str) -> PathBuf {
        self.avd_home().join(format!("{instance_id}.ini"))
    }

    pub fn ensure_directories(&self) -> std::io::Result<()> {
        for dir in [
            self.runtime_dir(),
            self.android_dir(),
            self.system_images_dir(),
            self.assets_dir(),
            self.config_dir(),
            self.key_maps_dir(),
            self.data_dir(),
            self.avd_home(),
            self.user_dir(),
            self.temp_dir(),
            self.downloads_dir(),
            self.shared_dir(),
            self.screenshots_dir(),
            self.backups_dir(),
            self.logs_dir(),
            self.crash_dir(),
            // The emulator refuses an SDK root that has no platforms/platform-tools folders.
            self.android_dir().join("platforms"),
            self.android_dir().join("platform-tools"),
        ] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    /// The folder that holds NovaDroid.exe. `NOVADROID_ROOT` overrides it for development and tests.
    pub fn locate() -> Self {
        Self::locate_with(std::env::var_os(ROOT_OVERRIDE_VARIABLE))
    }

    pub(crate) fn locate_with(overridden: Option<std::ffi::OsString>) -> Self {
        if let Some(overridden) = overridden {
            if !overridden.to_string_lossy().trim().is_empty() {
                return Self::new(overridden);
            }
        }
        let folder = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        Self::new(folder)
    }

    /// Problems with the chosen location that the user should hear about before they bite.
    pub fn location_warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        let root = self.root.to_string_lossy();
        if !root.is_ascii() {
            warnings.push("The folder path contains non-English characters. The Android engine may fail to start; move NovaDroid to a plain path such as D:\\NovaDroid.".to_string());
        }
        if root.encode_utf16().count() > 110 {
            warnings.push("The folder path is very long and some Android files may exceed Windows path limits. Move NovaDroid closer to the drive root.".to_string());
        }
        let lower = root.to_lowercase();
        if lower.contains("onedrive") || lower.contains("dropbox") {
            warnings.push("NovaDroid is inside a cloud-synced folder. Android disks are several gigabytes and syncing them while running can corrupt them.".to_string());
        }
        // Network or unusual drives give no format information: nothing to warn about.
        if let Some(format) = crate::win::drive_format(&self.root) {
            if format.to_ascii_uppercase().starts_with("FAT") {
                warnings.push(format!(
                    "The drive is formatted as {format}, which cannot hold files over 4 GB. Use an NTFS or exFAT drive."
                ));
            }
        }
        warnings
    }
}
