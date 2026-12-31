use std::path::PathBuf;

use chrono::DateTime;

use super::axml::Manifest;
use super::{TempFolder, write, zip_of};
use crate::config;
use crate::diagnostics::{parse_probe, parse_validated};
use crate::guest::is_valid_package_name;
use crate::guest::{
    ApkInfo, AppInfo, CommandResult, DeviceProfile, check_compatibility, extract_bundle, inspect, interpret_install,
    is_bundle, normalize_path, parse_binary_xml, parse_df, parse_listing, quote,
};

// ---- Compiled XML ----

#[test]
fn reads_the_manifest_elements_and_attributes() {
    let xml = Manifest {
        package: "com.example.app",
        version_name: "2.5",
        version_code: 42,
        min_sdk: 24,
        split: Some("config.en"),
        ..Default::default()
    }
    .xml();
    let elements = parse_binary_xml(&xml).unwrap();
    let manifest: Vec<_> = elements.iter().filter(|e| e.name == "manifest").collect();
    assert_eq!(manifest.len(), 1);
    assert_eq!(manifest[0].depth, 1);
    for (key, value) in
        [("package", "com.example.app"), ("versionName", "2.5"), ("versionCode", "42"), ("split", "config.en")]
    {
        assert_eq!(manifest[0].attributes[key], value, "{key}");
    }
    let sdk: Vec<_> = elements.iter().filter(|e| e.name == "uses-sdk").collect();
    assert_eq!((sdk.len(), sdk[0].depth, sdk[0].attributes["minSdkVersion"].as_str()), (1, 2, "24"));
}

#[test]
fn rejects_input_that_is_not_compiled_xml() {
    assert!(parse_binary_xml(&[]).is_err());
    assert!(parse_binary_xml(b"<manifest/>").is_err());
}

#[test]
fn every_truncation_of_a_valid_file_is_rejected_or_harmless() {
    let valid = Manifest::default().xml();
    for length in 0..valid.len() {
        // Hostile or damaged input must end in a clean result, never a crash or an endless loop.
        let _ = parse_binary_xml(&valid[..length]);
    }
}

#[test]
fn random_bytes_never_escape_as_a_crash() {
    let valid = Manifest::default().xml();
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut random = move |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % limit as u64) as usize
    };
    for _ in 0..5000 {
        let mut damaged = valid.clone();
        for _ in 0..6 {
            let at = 8 + random(damaged.len() - 8);
            damaged[at] = random(256) as u8;
        }
        let _ = parse_binary_xml(&damaged);
    }
}

// ---- APK files ----

fn put(temp: &TempFolder, name: &str, content: &[u8]) -> PathBuf {
    let path = temp.join(name);
    write(&path, content);
    path
}

#[test]
fn reads_package_version_sdk_and_native_code() {
    let temp = TempFolder::new();
    let apk = Manifest {
        package: "com.example.game",
        min_sdk: 26,
        library_abis: &["arm64-v8a", "x86_64"],
        ..Default::default()
    }
    .apk();
    let info = inspect(&put(&temp, "app.apk", &apk)).unwrap();
    assert_eq!(info.package_name, "com.example.game");
    assert_eq!(info.version_name, "1.0");
    assert_eq!(info.min_sdk, 26);
    assert_eq!(info.abis, ["arm64-v8a", "x86_64"]);
    assert_eq!(info.split_name, None);
}

#[test]
fn reports_split_parts() {
    let temp = TempFolder::new();
    let apk = Manifest { split: Some("config.xxhdpi"), ..Default::default() }.apk();
    let info = inspect(&put(&temp, "part.apk", &apk)).unwrap();
    assert_eq!(info.split_name.as_deref(), Some("config.xxhdpi"));
}

#[test]
fn non_apks_get_plain_errors() {
    let temp = TempFolder::new();
    let message = |path: PathBuf| inspect(&path).unwrap_err().message();
    assert!(message(put(&temp, "text.apk", b"hello")).contains("not a valid APK"));
    let no_manifest = put(&temp, "empty.apk", &zip_of(&[("classes.dex", &[1])]));
    assert!(message(no_manifest).contains("AndroidManifest.xml"));

    let truncated = Manifest::default().xml();
    let broken = put(&temp, "broken.apk", &zip_of(&[("AndroidManifest.xml", &truncated[..40])]));
    assert!(inspect(&broken).is_err());
    assert!(inspect(&temp.join("missing.apk")).is_err());
}

#[test]
fn manifests_with_unsafe_package_names_are_refused() {
    let temp = TempFolder::new();
    let apk = Manifest { package: "com.example; rm -rf /", ..Default::default() }.apk();
    assert!(inspect(&put(&temp, "evil.apk", &apk)).is_err());
}

#[test]
fn package_names_are_checked_before_they_reach_a_shell() {
    for (name, valid) in [
        ("com.example.app", true),
        ("a", true),
        ("com.example.app_2", true),
        ("", false),
        (".hidden", false),
        ("com example", false),
        ("com.example;reboot", false),
        ("com.example/../x", false),
        ("com.example.\"quote\"", false),
    ] {
        assert_eq!(is_valid_package_name(name), valid, "{name}");
    }
}

fn plain() -> DeviceProfile {
    DeviceProfile { api_level: 36, abis: vec!["x86_64".into()] }
}

fn with_translation() -> DeviceProfile {
    DeviceProfile { api_level: 36, abis: vec!["x86_64".into(), "arm64-v8a".into()] }
}

fn info(min_sdk: i32, abis: &[&str], size_bytes: i64) -> ApkInfo {
    ApkInfo {
        path: "x.apk".into(),
        package_name: "com.example".into(),
        version_name: "1".into(),
        version_code: 1,
        min_sdk,
        split_name: None,
        abis: abis.iter().map(|a| a.to_string()).collect(),
        size_bytes,
    }
}

#[test]
fn apps_that_need_a_newer_android_are_explained() {
    let problem = check_compatibility(&info(40, &[], 1_000_000), &plain(), i64::MAX).unwrap();
    assert_eq!(problem.title, "Needs a newer Android version");
    assert!(problem.explanation.contains("API 40"));
    assert!(check_compatibility(&info(36, &[], 1_000_000), &plain(), i64::MAX).is_none());
}

#[test]
fn architecture_problems_suggest_the_right_fix() {
    let check =
        |abis: &[&str], device: DeviceProfile| check_compatibility(&info(21, abis, 1_000_000), &device, i64::MAX);
    assert!(check(&[], plain()).is_none()); // pure Java or Kotlin
    assert!(check(&["x86_64", "arm64-v8a"], plain()).is_none());
    assert!(check(&["arm64-v8a"], with_translation()).is_none());

    let arm = check(&["arm64-v8a"], plain()).unwrap();
    assert_eq!(arm.title, "Unsupported processor architecture");
    assert!(arm.explanation.contains("Google APIs or Google Play image"));
    assert!(check(&["armeabi-v7a"], with_translation()).unwrap().explanation.contains("32-bit"));
}

#[test]
fn storage_is_checked_with_room_for_unpacking() {
    let apk = info(21, &[], 100_000_000);
    assert_eq!(check_compatibility(&apk, &plain(), 100_000_000).unwrap().title, "Not enough storage");
    assert!(check_compatibility(&apk, &plain(), 2_000_000_000).is_none());
}

#[test]
fn bundles_are_recognised_by_extension() {
    for (name, bundle) in
        [("game.apks", true), ("GAME.XAPK", true), ("game.apkm", true), ("game.apk", false), ("game.zip", false)]
    {
        assert_eq!(is_bundle(name.as_ref()), bundle, "{name}");
    }
}

#[test]
fn bundles_keep_only_the_kinds_of_parts_the_device_can_use() {
    let temp = TempFolder::new();
    let bundle = put(
        &temp,
        "app.apks",
        &zip_of(&[
            ("base.apk", &[1]),
            ("split_config.arm64_v8a.apk", &[2]),
            ("split_config.x86_64.apk", &[3]),
            ("split_config.armeabi_v7a.apk", &[4]),
            ("split_config.en.apk", &[5]),
            ("toc.pb", &[6]),
        ]),
    );

    let files = extract_bundle(&bundle, &temp.join("work"), &plain()).unwrap();
    let contents: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();
    assert_eq!(contents, [vec![1], vec![3], vec![5]]);
}

#[test]
fn bundle_entry_names_are_never_used_as_paths() {
    let temp = TempFolder::new();
    let bundle = put(&temp, "evil.apks", &zip_of(&[("../../escaped.apk", &[1])]));
    let work = temp.join("a/b/work");

    let files = extract_bundle(&bundle, &work, &plain()).unwrap();
    assert!(files.iter().all(|f| f.starts_with(&work)));
    assert!(!temp.join("escaped.apk").exists());
    assert!(!temp.join("a/escaped.apk").exists());
}

#[test]
fn bundles_with_nothing_installable_are_refused() {
    let temp = TempFolder::new();
    let empty = put(&temp, "empty.apks", &zip_of(&[("readme.txt", &[1])]));
    assert!(extract_bundle(&empty, &temp.join("w1"), &plain()).is_err());
    let not_zip = put(&temp, "bad.apks", b"nope");
    assert!(extract_bundle(&not_zip, &temp.join("w2"), &plain()).is_err());
}

// ---- What Android answers ----

#[test]
fn success_needs_both_the_exit_code_and_the_word() {
    assert!(interpret_install(0, "Performing Streamed Install\nSuccess\n", "a.b").success);
    assert!(!interpret_install(1, "Success", "a.b").success);
    assert!(!interpret_install(0, "Performing Streamed Install\n", "a.b").success);
}

#[test]
fn failure_codes_become_readable_titles() {
    for (code, title) in [
        ("INSTALL_FAILED_INSUFFICIENT_STORAGE", "Not enough storage"),
        ("INSTALL_FAILED_NO_MATCHING_ABIS", "Unsupported processor architecture"),
        ("INSTALL_FAILED_OLDER_SDK", "Needs a newer Android version"),
        ("INSTALL_FAILED_UPDATE_INCOMPATIBLE", "Signature differs from the installed copy"),
        ("INSTALL_FAILED_VERSION_DOWNGRADE", "A newer version is installed"),
        ("INSTALL_FAILED_MISSING_SPLIT", "Missing dependencies"),
        ("INSTALL_PARSE_FAILED_NO_CERTIFICATES", "Invalid APK"),
        ("INSTALL_FAILED_SOMETHING_NEW", "Installation failed"),
    ] {
        let output = format!("adb: failed to install x.apk: Failure [{code}: details]");
        let result = interpret_install(1, &output, "a.b");
        assert!(!result.success);
        assert_eq!(result.title, title);
        assert!(result.detail.contains(code));
    }
}

#[test]
fn unknown_failures_show_androids_own_words() {
    let result = interpret_install(1, "something odd happened", "a.b");
    assert_eq!(result.title, "Installation failed");
    assert!(result.detail.contains("something odd happened"));
    assert!(interpret_install(1, "", "a.b").detail.contains("no reason"));
}

#[test]
fn free_space_is_read_from_df() {
    let parsed = parse_df(
        "Filesystem 1K-blocks Used Available Use% Mounted on\n/dev/block/dm-5 8123456 412345 7700000 5% /data\n",
    )
    .unwrap();
    assert_eq!(
        (parsed.total_bytes, parsed.used_bytes, parsed.free_bytes),
        (8_123_456 * 1024, 412_345 * 1024, 7_700_000 * 1024)
    );
    assert!(parse_df("df: /data: No such file").is_none());
}

#[test]
fn the_helper_line_becomes_an_app() {
    let line = r#"{"package":"com.a.b","totalBytes":123456,"label":"Café","activity":"com.a.b.Main","version":"2.1","system":false,"apkBytes":5000,"icon":"AAA="}"#;
    let app = config::parse::<AppInfo>(line).unwrap().unwrap();
    assert_eq!(
        (app.package.as_str(), app.label.as_str(), app.activity.as_str(), app.version.as_str()),
        ("com.a.b", "Café", "com.a.b.Main", "2.1")
    );
    assert_eq!((app.total_bytes, app.apk_bytes, app.system), (123_456, 5000, false));

    let without_size = config::parse::<AppInfo>(r#"{"package":"x","label":"X"}"#).unwrap().unwrap();
    assert_eq!(without_size.total_bytes, -1);
}

#[test]
fn only_shared_storage_is_reachable() {
    for (input, expected) in [
        ("/sdcard", "/sdcard"),
        ("/sdcard/Download", "/sdcard/Download"),
        ("/sdcard/Download/", "/sdcard/Download"),
        ("/sdcard/../sdcard/Pictures", "/sdcard/Pictures"),
        ("/sdcard/Download/../../etc", "/sdcard"),
        ("/data/data/com.example", "/sdcard"),
        ("/sdcardevil", "/sdcard"),
        ("", "/sdcard"),
        ("/sdcard/a/./b", "/sdcard/a/b"),
    ] {
        assert_eq!(normalize_path(input), expected, "{input}");
    }
}

#[test]
fn listing_puts_folders_first_and_skips_noise() {
    let entries = parse_listing(
        "regular file|1234|1700000100|b.txt\ndirectory|4096|1700000000|Pictures\nstat: junk line\nregular file|5|1700000200|a|b.txt\r\ndirectory|4096|1700000000|alpha\n",
        "/sdcard",
    );
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["alpha", "Pictures", "a|b.txt", "b.txt"]);
    assert!(entries[0].is_directory);
    assert_eq!(entries[1].path, "/sdcard/Pictures");
    let b = entries.iter().find(|e| e.name == "b.txt").unwrap();
    assert_eq!(b.size, 1234);
    assert_eq!(b.modified, DateTime::from_timestamp(1_700_000_100, 0).unwrap());
}

#[test]
fn values_can_never_become_commands() {
    for (value, expected) in [
        ("plain", "'plain'"),
        ("it's", "'it'\\''s'"),
        ("; rm -rf /", "'; rm -rf /'"),
        ("$(reboot)", "'$(reboot)'"),
        ("", "''"),
    ] {
        assert_eq!(quote(value), expected);
    }
}

#[test]
fn combined_output_keeps_both_streams() {
    assert_eq!(CommandResult::new(0, "out", "").combined(), "out");
    assert_eq!(CommandResult::new(1, "out", "err").combined(), "out\nerr");
    assert!(!CommandResult::new(1, "", "").succeeded());
}

const HEALTHY: &str = "Active default network: 100
NetworkAgentInfo{network{100}  handle{1} ni{WIFI CONNECTED} Score{60} capabilities{INTERNET&NOT_METERED&VALIDATED}}
NetworkAgentInfo{network{101}  handle{2} ni{MOBILE} capabilities{INTERNET}}";

#[test]
fn validated_means_the_active_network_is_validated() {
    assert!(parse_validated(HEALTHY));
    assert!(!parse_validated(&HEALTHY.replace("&VALIDATED", "")));
    assert!(!parse_validated(&HEALTHY.replace("Active default network: 100", "Active default network: 101")));
    assert!(!parse_validated("Active default network: none"));
    assert!(!parse_validated(""));
}

#[test]
fn probe_output_is_summarised() {
    let (dns, code, error) = parse_probe("DNS 142.250.1.1 23\nHTTP 204 150\n");
    assert_eq!(dns.as_deref(), Some("resolved to 142.250.1.1 in 23 ms"));
    assert_eq!((code, error), (Some(204), None));

    let (dns, _, error) = parse_probe("ERR java.net.UnknownHostException: gstatic");
    assert_eq!(dns, None);
    assert!(error.unwrap().contains("UnknownHostException"));
}
