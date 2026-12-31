//! Human-readable JSON configuration with atomic writes. The files are the ones NovaDroid has always
//! written: camelCase names, enum values as words, comments and trailing commas tolerated.

use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset, Local, NaiveDateTime, TimeZone as _};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::paths::PortableLayout;
use crate::{Result, log};

/// An enum stored by name; names are matched ignoring case, and plain numbers are accepted too.
macro_rules! config_enum {
    ($name:ident { $($variant:ident),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum $name {
            #[default]
            $($variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn name(self) -> &'static str {
                match self {
                    $($name::$variant => stringify!($variant)),+
                }
            }
        }

        impl ::serde::Serialize for $name {
            fn serialize<S: ::serde::Serializer>(&self, serializer: S) -> ::std::result::Result<S::Ok, S::Error> {
                serializer.serialize_str(self.name())
            }
        }

        impl<'de> ::serde::Deserialize<'de> for $name {
            fn deserialize<D: ::serde::Deserializer<'de>>(deserializer: D) -> ::std::result::Result<Self, D::Error> {
                let value = <::serde_json::Value as ::serde::Deserialize>::deserialize(deserializer)?;
                let found = match &value {
                    ::serde_json::Value::String(text) => $name::ALL.iter().find(|v| v.name().eq_ignore_ascii_case(text.trim())),
                    ::serde_json::Value::Number(number) => number.as_u64().and_then(|n| $name::ALL.get(n as usize)),
                    _ => None,
                };
                found.copied().ok_or_else(|| ::serde::de::Error::custom(format!("{value} is not a {}", stringify!($name))))
            }
        }
    };
}
pub(crate) use config_enum;

config_enum!(PerformanceProfile { Auto, Low, Balanced, High });
config_enum!(GpuMode { Auto, Hardware, Software });
config_enum!(CameraMode { None, Emulated, Webcam });
config_enum!(NetworkMode { Auto, WiFi, MobileData });
config_enum!(AppTheme { Dark, Light });

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub theme: AppTheme,
    pub selected_instance_id: Option<String>,
    pub share_clipboard: bool,
    pub start_android_on_launch: bool,
    /// The window waits for the monitor before showing a frame, which stops tearing.
    /// Like show_fps, saved only once changed, so earlier files are written back as they were.
    #[serde(skip_serializing_if = "is_true")]
    pub vsync: bool,
    /// Frames per second are shown over the Android picture.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub show_fps: bool,
    pub accepted_licenses: Vec<LicenseAcceptance>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: AppTheme::Dark,
            selected_instance_id: None,
            share_clipboard: true,
            start_android_on_launch: false,
            vsync: true,
            show_fps: false,
            accepted_licenses: Vec::new(),
        }
    }
}

/// Records which licence text the user agreed to, and when.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LicenseAcceptance {
    pub license_id: String,
    pub text_sha256: String,
    #[serde(serialize_with = "write_time", deserialize_with = "read_time")]
    pub accepted_at: DateTime<FixedOffset>,
}

fn is_true(value: &bool) -> bool {
    *value
}

fn write_time<S: Serializer>(time: &DateTime<FixedOffset>, serializer: S) -> std::result::Result<S::Ok, S::Error> {
    serializer.serialize_str(&crate::text::iso(*time))
}

fn read_time<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<DateTime<FixedOffset>, D::Error> {
    let text = String::deserialize(deserializer)?;
    if let Ok(time) = DateTime::parse_from_rfc3339(&text) {
        return Ok(time);
    }
    NaiveDateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M:%S%.f")
        .ok()
        .and_then(|naive| Local.from_local_datetime(&naive).earliest())
        .map(|time| time.fixed_offset())
        .ok_or_else(|| D::Error::custom(format!("{text} is not a date and time")))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InstanceConfig {
    pub id: String,
    pub name: String,
    /// Package id of the system image, for example system-images;android-36;default;x86_64.
    pub image_id: String,
    pub profile: PerformanceProfile,

    // Manual overrides. None means "use the profile's value".
    pub cpu_cores: Option<i32>,
    pub ram_mb: Option<i32>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub density: Option<i32>,
    /// Refresh rate of the Android screen. None means the engine's usual 60.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_rate: Option<i32>,

    pub storage_gb: i32,
    pub gpu: GpuMode,
    pub hardware_acceleration: bool,
    pub audio: bool,
    pub microphone: bool,
    pub camera: CameraMode,
    pub network: NetworkMode,
    pub dns_servers: Option<String>,
    pub cold_boot: bool,

    /// Set to the machine name when virtual Wi-Fi crashed here, so Auto goes straight to mobile data.
    /// Moving the folder to another PC retries Wi-Fi.
    pub wifi_failed_on_machine: Option<String>,
}

impl Default for InstanceConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            image_id: String::new(),
            profile: PerformanceProfile::Auto,
            cpu_cores: None,
            ram_mb: None,
            width: None,
            height: None,
            density: None,
            frame_rate: None,
            storage_gb: 8,
            gpu: GpuMode::Auto,
            hardware_acceleration: true,
            audio: true,
            microphone: false,
            camera: CameraMode::None,
            network: NetworkMode::Auto,
            dns_servers: None,
            cold_boot: true,
            wifi_failed_on_machine: None,
        }
    }
}

/// The property names of a file type, so they can be matched whatever their capitalisation.
pub trait ConfigFile: DeserializeOwned {
    const NAMES: &'static [&'static str];
}

impl ConfigFile for AppSettings {
    const NAMES: &'static [&'static str] = &[
        "theme",
        "selectedInstanceId",
        "shareClipboard",
        "startAndroidOnLaunch",
        "vsync",
        "showFps",
        "acceptedLicenses",
        "licenseId",
        "textSha256",
        "acceptedAt",
    ];
}

impl ConfigFile for Vec<InstanceConfig> {
    const NAMES: &'static [&'static str] = &[
        "id",
        "name",
        "imageId",
        "profile",
        "cpuCores",
        "ramMb",
        "width",
        "height",
        "density",
        "frameRate",
        "storageGb",
        "gpu",
        "hardwareAcceleration",
        "audio",
        "microphone",
        "camera",
        "network",
        "dnsServers",
        "coldBoot",
        "wifiFailedOnMachine",
    ];
}

/// Loads and saves the two files that hold the user's choices.
#[derive(Clone, Debug)]
pub struct ConfigStore {
    settings_file: PathBuf,
    instances_file: PathBuf,
}

impl ConfigStore {
    pub fn new(layout: &PortableLayout) -> Self {
        Self { settings_file: layout.settings_file(), instances_file: layout.instances_file() }
    }

    pub fn load_settings(&self) -> AppSettings {
        load(&self.settings_file).unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        save(&self.settings_file, settings)
    }

    pub fn load_instances(&self) -> Vec<InstanceConfig> {
        load(&self.instances_file).unwrap_or_default()
    }

    pub fn save_instances(&self, instances: &[InstanceConfig]) -> Result<()> {
        save(&self.instances_file, &instances)
    }
}

/// None when the file does not exist or is not usable.
pub fn load<T: ConfigFile>(file: &Path) -> Option<T> {
    if !file.is_file() {
        return None;
    }
    let parsed =
        std::fs::read(file).map_err(|e| e.to_string()).and_then(|bytes| parse::<T>(&String::from_utf8_lossy(&bytes)));
    match parsed {
        Ok(value) => value,
        Err(error) => {
            // Keep the broken file for inspection instead of silently overwriting it.
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let backup = format!("{}.corrupt-{}", file.display(), Local::now().format("%Y%m%d%H%M%S"));
            let _ = std::fs::copy(file, &backup);
            let backup_name = Path::new(&backup).file_name().unwrap_or_default().to_string_lossy().into_owned();
            log::error_with(
                "config",
                format!("{name} is not valid JSON; defaults are used and the original was saved as {backup_name}"),
                error,
            );
            None
        }
    }
}

/// Ok(None) for a file holding just `null`.
pub(crate) fn parse<T: ConfigFile>(text: &str) -> std::result::Result<Option<T>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut value: Value = serde_json::from_str(&strict(text)).map_err(|e| e.to_string())?;
    if value.is_null() {
        return Ok(None);
    }
    normalize(&mut value, T::NAMES);
    serde_json::from_value(value).map(Some).map_err(|e| e.to_string())
}

/// Gives properties their usual capitalisation and drops nulls, which mean "not set".
fn normalize(value: &mut Value, names: &[&str]) {
    match value {
        Value::Object(map) => {
            let old = std::mem::take(map);
            for (key, mut child) in old {
                if child.is_null() {
                    continue;
                }
                normalize(&mut child, names);
                let key = names.iter().find(|n| n.eq_ignore_ascii_case(&key)).map_or(key, |n| n.to_string());
                map.insert(key, child);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| normalize(item, names)),
        _ => {}
    }
}

/// Removes comments and trailing commas, which strict JSON does not allow.
fn strict(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    // Where a comma that may turn out to be trailing sits in `out`.
    let mut comma: Option<usize> = None;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                comma = None;
                out.push(c);
                let mut escaped = false;
                for inner in chars.by_ref() {
                    out.push(inner);
                    if escaped {
                        escaped = false;
                    } else if inner == '\\' {
                        escaped = true;
                    } else if inner == '"' {
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'/') => {
                while chars.peek().is_some_and(|&n| n != '\n') {
                    chars.next();
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut star = false;
                for inner in chars.by_ref() {
                    if star && inner == '/' {
                        break;
                    }
                    star = inner == '*';
                }
                out.push(' ');
            }
            ',' => {
                comma = Some(out.len());
                out.push(c);
            }
            '}' | ']' => {
                if let Some(at) = comma.take() {
                    out.replace_range(at..at + 1, " ");
                }
                out.push(c);
            }
            c => {
                if !c.is_whitespace() {
                    comma = None;
                }
                out.push(c);
            }
        }
    }
    out
}

pub fn to_json<T: Serialize + ?Sized>(value: &T) -> Result<String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| crate::Error::Other(e.to_string()))?;
    // Line breaks inside strings are escaped, so every one here is layout.
    Ok(text.replace('\n', "\r\n"))
}

pub fn save<T: Serialize + ?Sized>(file: &Path, value: &T) -> Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut temp = file.as_os_str().to_os_string();
    temp.push(".tmp");
    std::fs::write(&temp, to_json(value)?)?;
    std::fs::rename(&temp, file)?;
    Ok(())
}
