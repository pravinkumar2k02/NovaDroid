use std::fs::File;
use std::io::Read as _;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use super::{TempFolder, host, instance_with, read, write};
use crate::config::{
    AppSettings, AppTheme, CameraMode, ConfigStore, GpuMode, InstanceConfig, LicenseAcceptance, NetworkMode,
};
use crate::diagnostics::{CheckState, checks, export, redact};
use crate::hardware::{Architecture, VirtualizationState};
use crate::log::{self, Level};
use crate::paths::PortableLayout;
use crate::{Error, config};

#[test]
fn everything_lives_under_the_root() {
    let temp = TempFolder::new();
    let layout = PortableLayout::new(format!("{}\\", temp.join("NovaDroid").display()));
    assert!(!layout.root().to_string_lossy().ends_with('\\'));

    let paths = [
        layout.runtime_dir(),
        layout.emulator_exe(),
        layout.adb_exe(),
        layout.android_dir(),
        layout.system_images_dir(),
        layout.assets_dir(),
        layout.helper_jar(),
        layout.runtime_manifest(),
        layout.settings_file(),
        layout.instances_file(),
        layout.key_maps_dir(),
        layout.data_dir(),
        layout.avd_home(),
        layout.user_dir(),
        layout.temp_dir(),
        layout.engine_temp_dir(),
        layout.downloads_dir(),
        layout.shared_dir(),
        layout.screenshots_dir(),
        layout.backups_dir(),
        layout.logs_dir(),
        layout.crash_dir(),
        layout.avd_dir("nova1"),
        layout.avd_ini("nova1"),
    ];
    assert!(paths.iter().all(|p| p.starts_with(layout.root()) && p != layout.root()));
}

#[test]
fn the_portable_folder_is_created_on_demand() {
    let temp = TempFolder::new();
    let layout = temp.layout();
    layout.ensure_directories().unwrap();
    for name in ["runtime", "android", "assets", "config", "data", "logs"] {
        assert!(layout.root().join(name).is_dir(), "{name}");
    }
    assert!(layout.android_dir().join("platforms").is_dir()); // the engine insists on these
    layout.ensure_directories().unwrap(); // and it is safe to repeat
}

#[test]
fn moving_the_folder_moves_every_path() {
    let temp = TempFolder::new();
    let before = PortableLayout::new(temp.join("A"));
    let after = PortableLayout::new(temp.join("B"));
    assert_eq!(
        before.avd_dir("x").strip_prefix(before.root()).unwrap(),
        after.avd_dir("x").strip_prefix(after.root()).unwrap()
    );
    assert!(after.avd_dir("x").starts_with(after.root()));
}

#[test]
fn risky_locations_are_reported_before_they_cause_trouble() {
    let warnings = |path: &str| PortableLayout::new(path).location_warnings();
    let plain: Vec<String> =
        warnings("C:\\NovaDroid").into_iter().filter(|w| !w.contains("drive is formatted")).collect();
    assert!(plain.is_empty(), "{plain:?}");
    let has = |path: &str, text: &str| warnings(path).iter().any(|w| w.contains(text));
    assert!(has("C:\\Users\\x\\OneDrive\\NovaDroid", "cloud-synced"));
    assert!(has("C:\\Dropbox\\NovaDroid", "cloud-synced"));
    assert!(has("C:\\Users\\José\\NovaDroid", "non-English"));
    assert!(has(&format!("C:\\{}", "a".repeat(120)), "very long"));
}

#[test]
fn the_root_can_be_overridden_for_tests() {
    let temp = TempFolder::new();
    assert_eq!(PortableLayout::locate_with(Some(temp.root.clone().into())).root(), temp.root);
    let exe = std::env::current_exe().unwrap();
    assert_eq!(PortableLayout::locate_with(None).root(), exe.parent().unwrap());
}

// ---- Configuration ----

#[test]
fn new_devices_default_to_the_safest_choices() {
    let instance = InstanceConfig::default();
    assert!(!instance.microphone);
    assert_eq!(instance.camera, CameraMode::None);
    assert!(instance.hardware_acceleration);
    assert!(AppSettings::default().share_clipboard);
    assert!(!AppSettings::default().start_android_on_launch);
}

#[test]
fn settings_and_instances_round_trip_as_readable_json() {
    let temp = TempFolder::new();
    let layout = temp.layout();
    let store = ConfigStore::new(&layout);
    let instance = instance_with(|i| {
        i.gpu = GpuMode::Software;
        i.network = NetworkMode::MobileData;
        i.width = Some(1080);
    });
    store.save_instances(&[instance]).unwrap();
    let settings =
        AppSettings { theme: AppTheme::Light, selected_instance_id: Some("nova1".into()), ..Default::default() };
    store.save_settings(&settings).unwrap();

    let text = read(&layout.instances_file());
    assert!(text.contains("\"gpu\": \"Software\"")); // names, not numbers, so a person can edit it
    assert!(text.contains("\"network\": \"MobileData\""));
    assert!(!layout.config_dir().join("instances.json.tmp").exists());

    let loaded = store.load_instances();
    assert_eq!(loaded.len(), 1);
    assert_eq!(
        (loaded[0].gpu, loaded[0].network, loaded[0].width, loaded[0].height),
        (GpuMode::Software, NetworkMode::MobileData, Some(1080), None)
    );
    assert_eq!(store.load_settings(), settings);
}

#[test]
fn frame_rate_and_display_choices_are_saved_once_changed() {
    let temp = TempFolder::new();
    let layout = temp.layout();
    let store = ConfigStore::new(&layout);
    store.save_instances(&[instance_with(|_| {})]).unwrap();
    store.save_settings(&AppSettings::default()).unwrap();
    assert!(!read(&layout.instances_file()).contains("frameRate"));
    assert!(!read(&layout.settings_file()).contains("vsync"));
    assert!(!read(&layout.settings_file()).contains("showFps"));

    store.save_instances(&[instance_with(|i| i.frame_rate = Some(30))]).unwrap();
    let settings = AppSettings { vsync: false, show_fps: true, ..Default::default() };
    store.save_settings(&settings).unwrap();
    assert!(read(&layout.instances_file()).contains("\"frameRate\": 30"));
    assert_eq!(store.load_instances()[0].frame_rate, Some(30));
    assert_eq!(store.load_settings(), settings);
}

#[test]
fn hand_edited_files_are_forgiven() {
    let temp = TempFolder::new();
    let layout = temp.layout();
    write(&layout.settings_file(), "{ // dark is nicer\n \"THEME\": \"light\", \"shareClipboard\": false, }");
    let settings = ConfigStore::new(&layout).load_settings();
    assert_eq!(settings.theme, AppTheme::Light);
    assert!(!settings.share_clipboard);
}

#[test]
fn comment_marks_inside_text_are_kept() {
    let instances = config::parse::<Vec<InstanceConfig>>(
        "\u{feff}[ /* first */ {\"Id\": \"a\", \"name\": \"http://x, /* not a comment */ \\\" ,]\", \"width\": null,}, ]",
    )
    .unwrap()
    .unwrap();
    assert_eq!(instances[0].name, "http://x, /* not a comment */ \" ,]");
    assert_eq!(instances[0].width, None);
    assert_eq!(instances[0].storage_gb, 8);
}

#[test]
fn files_written_by_earlier_versions_are_read_unchanged() {
    // Exactly what the .NET version of NovaDroid wrote, line endings included.
    let instances = "[\r\n  {\r\n    \"id\": \"nova1\",\r\n    \"name\": \"Mine \\u0027A\\u0027\",\r\n    \"imageId\": \"system-images;android-36;default;x86_64\",\r\n    \"profile\": \"High\",\r\n    \"cpuCores\": null,\r\n    \"ramMb\": 4096,\r\n    \"width\": 1080,\r\n    \"height\": 1920,\r\n    \"density\": 420,\r\n    \"storageGb\": 16,\r\n    \"gpu\": \"Hardware\",\r\n    \"hardwareAcceleration\": false,\r\n    \"audio\": false,\r\n    \"microphone\": true,\r\n    \"camera\": \"Webcam\",\r\n    \"network\": \"WiFi\",\r\n    \"dnsServers\": \"1.1.1.1\",\r\n    \"coldBoot\": false,\r\n    \"wifiFailedOnMachine\": \"PC\"\r\n  }\r\n]";
    let temp = TempFolder::new();
    let layout = temp.layout();
    write(&layout.instances_file(), instances);
    let store = ConfigStore::new(&layout);
    let loaded = store.load_instances();
    assert_eq!(loaded[0].name, "Mine 'A'");
    assert_eq!(loaded[0].ram_mb, Some(4096));
    store.save_instances(&loaded).unwrap();
    assert_eq!(read(&layout.instances_file()), instances.replace("\\u0027", "'"));

    let settings = "{\r\n  \"theme\": \"Dark\",\r\n  \"selectedInstanceId\": null,\r\n  \"shareClipboard\": true,\r\n  \"startAndroidOnLaunch\": false,\r\n  \"acceptedLicenses\": [\r\n    {\r\n      \"licenseId\": \"android-sdk-license\",\r\n      \"textSha256\": \"ab\",\r\n      \"acceptedAt\": \"2026-12-30T14:05:00.1234567+05:30\"\r\n    }\r\n  ]\r\n}";
    write(&layout.settings_file(), settings);
    let loaded = store.load_settings();
    let accepted: &LicenseAcceptance = &loaded.accepted_licenses[0];
    assert_eq!(accepted.license_id, "android-sdk-license");
    store.save_settings(&loaded).unwrap();
    assert_eq!(read(&layout.settings_file()), settings);
}

#[test]
fn a_missing_file_gives_defaults() {
    let temp = TempFolder::new();
    let store = ConfigStore::new(&temp.layout());
    assert!(store.load_instances().is_empty());
    assert_eq!(store.load_settings().theme, AppTheme::Dark);
}

#[test]
fn a_corrupt_file_is_kept_not_overwritten() {
    let temp = TempFolder::new();
    let layout = temp.layout();
    write(&layout.instances_file(), "{ this is not json");

    assert!(ConfigStore::new(&layout).load_instances().is_empty());
    let kept: Vec<_> = std::fs::read_dir(layout.config_dir())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("instances.json.corrupt-"))
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(read(&kept[0].path()), "{ this is not json");
}

// ---- Logging. The log is shared by the whole program, so these tests take turns. ----

static LOG_TESTS: Mutex<()> = Mutex::new(());

#[test]
fn entries_are_written_locally_as_one_json_object_per_line() {
    let _turn = LOG_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
    let temp = TempFolder::new();
    log::initialize(&temp.join("logs"));
    let marker = "unit-test-entry";
    let seen = Arc::new(Mutex::new(None));
    let listener = {
        let seen = seen.clone();
        log::subscribe(move |entry| {
            if entry.message.contains(marker) {
                *seen.lock().unwrap() = Some(entry.level);
            }
        })
    };
    log::warn_with("test", marker, "boom");
    log::unsubscribe(listener);

    assert_eq!(*seen.lock().unwrap(), Some(Level::Warn));
    assert!(log::snapshot().iter().any(|e| e.message == marker));
    let text = read(&log::current_file().unwrap());
    let line = text.lines().find(|l| l.contains(marker)).unwrap();
    assert!(line.starts_with("{\"Time\":"));
    assert!(line.contains("boom"));
}

#[test]
fn access_tokens_never_reach_the_log() {
    let _turn = LOG_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
    let temp = TempFolder::new();
    log::initialize(&temp.join("logs"));
    log::warn_with(
        "input",
        "The token `Bearer QBJY/Sz5yOzVMO3lU3poPTlN9X/9x+wsB==` is invalid",
        "Bearer abc123.def-456",
    );

    let text = read(&log::current_file().unwrap());
    assert!(!text.contains("QBJY"));
    assert!(!text.contains("abc123"));
    assert!(text.contains("Bearer ***"));
}

#[test]
fn old_logs_are_cleaned_up() {
    let _turn = LOG_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
    let temp = TempFolder::new();
    let old = temp.join("logs/novadroid-20200101.log");
    let recent = temp.join("logs/novadroid-20991231.log");
    write(&old, "x");
    write(&recent, "x");
    let long_ago = SystemTime::now() - Duration::from_secs(40 * 24 * 60 * 60);
    File::options().write(true).open(&old).unwrap().set_modified(long_ago).unwrap();

    log::initialize(&temp.join("logs"));
    assert!(!old.exists());
    assert!(recent.exists());
}

// ---- The diagnostics report ----

#[test]
fn account_names_are_removed_from_paths() {
    for text in [
        "opened C:\\Users\\jane.doe\\NovaDroid\\x.log",
        "opened C:\\\\Users\\\\jane.doe\\\\NovaDroid\\\\x.log",
        "opened C:/Users/jane.doe/NovaDroid/x.log",
    ] {
        let result = redact(text, "C:\\Users\\jane.doe", "jane.doe", "LAPTOP-123");
        assert!(!result.contains("jane"), "{result}");
        assert!(result.contains("%USERPROFILE%"));
    }
}

#[test]
fn names_are_removed_anywhere_but_tiny_ones_are_left_alone() {
    assert_eq!(redact("login as ALICE on Desk-01", "C:\\x", "alice", "desk-01"), "login as <user> on <computer>");
    // "al" would also match inside "also".
    assert_eq!(redact("also", "C:\\Users\\al", "al", "pc"), "also");
}

#[test]
fn the_bundle_holds_logs_and_settings_but_never_user_data() {
    let temp = TempFolder::new();
    let layout = temp.layout();
    layout.ensure_directories().unwrap();
    let profile = std::env::var("USERPROFILE").unwrap();
    write(&layout.logs_dir().join("novadroid-20991231.log"), format!("from {profile}\\x"));
    write(&layout.crash_dir().join("crash.txt"), "crashed");
    write(&layout.settings_file(), "{}");
    write(&layout.screenshots_dir().join("private.png"), [1]);
    write(&layout.shared_dir().join("secret.docx"), [1]);
    write(&layout.backups_dir().join("all-my-data.novabackup"), [1]);
    write(&layout.avd_dir("nova1").join("userdata-qemu.img"), [1]);

    let file = export(&layout, &host(), "9.9.9").unwrap();
    let mut zip = zip::ZipArchive::new(File::open(file).unwrap()).unwrap();
    let names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();

    for expected in ["system.txt", "logs/novadroid-20991231.log", "logs/crashes/crash.txt", "config/settings.json"] {
        assert!(names.iter().any(|n| n == expected), "{expected}");
    }
    assert!(!names.iter().any(|n| ["png", "docx", "novabackup", "userdata"].iter().any(|p| n.contains(p))));

    let mut content = |name: &str| {
        let mut text = String::new();
        zip.by_name(name).unwrap().read_to_string(&mut text).unwrap();
        text
    };
    let log = content("logs/novadroid-20991231.log");
    assert!(!log.to_lowercase().contains(&profile.to_lowercase()));
    assert!(log.contains("%USERPROFILE%"));
    assert!(content("system.txt").contains("NovaDroid 9.9.9"));
}

#[test]
fn checks_say_what_is_missing() {
    let temp = TempFolder::new();
    let layout = temp.layout();
    layout.ensure_directories().unwrap();
    let find = |host: &crate::hardware::HostInfo, name: &str| {
        checks(&layout, host).into_iter().find(|c| c.name == name).unwrap()
    };

    assert_eq!(find(&host(), "Android engine").state, CheckState::Fail);
    assert_eq!(find(&host(), "System images").state, CheckState::Fail);
    assert_eq!(find(&host(), "Hardware virtualization").state, CheckState::Pass);

    let mut arm = host();
    arm.architecture = Architecture::Arm64;
    assert_eq!(find(&arm, "Processor architecture").state, CheckState::Fail);

    let mut off = host();
    off.virtualization = VirtualizationState::FeatureDisabled;
    let check = find(&off, "Hardware virtualization");
    assert_eq!(check.state, CheckState::Fail);
    assert!(check.detail.contains("Windows Hypervisor Platform"));

    write(&layout.emulator_exe(), "");
    assert_eq!(find(&host(), "Android engine").state, CheckState::Pass);
}

#[test]
fn errors_carry_advice_separately() {
    assert_eq!(Error::new("It broke").full_message(), "It broke");
    assert_eq!(Error::advise("It broke", "Try again").full_message(), "It broke\n\nTry again");
    assert!(Error::caused("outer", None, "inner").detail().contains("inner"));
}
