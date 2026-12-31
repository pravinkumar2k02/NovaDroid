use std::net::{Ipv4Addr, TcpListener};
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::AsRawHandle as _;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use super::{TempFolder, image, instance, instance_with, read, write, zip_of};
use crate::Result;
use crate::config::{CameraMode, ConfigStore, GpuMode, InstanceConfig, NetworkMode, PerformanceProfile};
use crate::emulation::{
    BootStage, InstanceManager, LaunchPorts, ProcessJob, apply_environment, attempts, build_config, engine_arguments,
    find_free_port, is_dns_list, is_valid_id, ports_in_use, stage_text, suggest, use_wifi, write_avd,
};
use crate::hardware::VirtualHardware;
use crate::paths::PortableLayout;
use crate::win::computer_name;

const PORTS: LaunchPorts = LaunchPorts { console: 5700, grpc: 8700 };

struct Attempt {
    wifi: bool,
    hardware: bool,
    accelerate: bool,
    wipe: bool,
}

impl Default for Attempt {
    fn default() -> Self {
        Self { wifi: true, hardware: true, accelerate: true, wipe: false }
    }
}

fn build_with(instance: InstanceConfig, attempt: Attempt) -> Vec<String> {
    engine_arguments(&instance, PORTS, attempt.wifi, attempt.hardware, attempt.accelerate, attempt.wipe)
}

fn build(change: impl FnOnce(&mut InstanceConfig)) -> Vec<String> {
    build_with(instance_with(change), Attempt::default())
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn after<'a>(args: &'a [String], flag: &str) -> &'a str {
    &args[args.iter().position(|a| a == flag).unwrap() + 1]
}

#[test]
fn the_engine_is_locked_down_by_default() {
    let args = build(|_| {});
    assert!(has(&args, "-no-window")); // our own window shows the screen
    assert!(has(&args, "-no-metrics")); // no telemetry leaves the PC
    assert!(has(&args, "-grpc-use-token")); // the control port needs a secret
    assert_eq!(after(&args, "-ports"), "5700,5701");
    assert_eq!(after(&args, "-grpc"), "8700");
    assert!(!has(&args, "-allow-host-audio")); // the microphone stays closed
}

#[test]
fn the_microphone_needs_an_explicit_opt_in() {
    assert!(has(&build(|i| i.microphone = true), "-allow-host-audio"));
    let silent = build(|i| {
        i.microphone = true;
        i.audio = false;
    });
    assert!(!has(&silent, "-allow-host-audio"));
    assert!(has(&build(|i| i.audio = false), "-no-audio"));
}

#[test]
fn graphics_and_acceleration_follow_the_attempt() {
    let with = |attempt| build_with(instance(), attempt);
    assert_eq!(after(&with(Attempt::default()), "-gpu"), "host");
    assert_eq!(after(&with(Attempt { hardware: false, ..Default::default() }), "-gpu"), "swiftshader_indirect");
    assert_eq!(after(&with(Attempt::default()), "-accel"), "auto");
    assert_eq!(after(&with(Attempt { accelerate: false, ..Default::default() }), "-accel"), "off");
}

#[test]
fn wifi_and_bluetooth_features_are_chosen_per_attempt() {
    assert_eq!(after(&build(|_| {}), "-feature"), "-BluetoothEmulation");
    let mobile = build_with(instance(), Attempt { wifi: false, ..Default::default() });
    assert_eq!(after(&mobile, "-feature"), "-VirtioWifi,-BluetoothEmulation");
}

#[test]
fn optional_flags_appear_only_when_asked() {
    assert!(has(&build_with(instance(), Attempt { wipe: true, ..Default::default() }), "-wipe-data"));
    assert!(!has(&build(|_| {}), "-wipe-data"));
    assert!(has(&build(|i| i.cold_boot = true), "-no-snapshot"));
    assert!(!has(&build(|i| i.cold_boot = false), "-no-snapshot"));
}

#[test]
fn a_chosen_frame_rate_sets_the_screen_refresh() {
    assert!(!has(&build(|_| {}), "-vsync-rate"));
    let rate = |value| after(&build(|i| i.frame_rate = Some(value)), "-vsync-rate").to_string();
    assert_eq!(rate(30), "30");
    assert_eq!(rate(1), "20"); // hand-edited files cannot ask for the impossible
    assert_eq!(rate(1000), "120");
}

#[test]
fn dns_servers_must_be_addresses() {
    let dns = |value: &str| build(|i| i.dns_servers = Some(value.into()));
    assert_eq!(after(&dns("8.8.8.8, 1.1.1.1"), "-dns-server"), "8.8.8.8,1.1.1.1");
    assert!(!has(&dns("8.8.8.8; calc.exe"), "-dns-server"));
    assert!(!has(&dns("  "), "-dns-server"));
    assert!(!is_dns_list("dns.google"));
    assert!(is_dns_list("2001:4860:4860::8888"));
}

#[test]
fn failed_starts_fall_back_in_order() {
    assert_eq!(attempts(&instance()), [(true, true), (false, true), (false, false)]);
    assert_eq!(attempts(&instance_with(|i| i.gpu = GpuMode::Software)), [(true, false), (false, false)]);
    assert_eq!(attempts(&instance_with(|i| i.network = NetworkMode::WiFi)), [(true, true), (true, false)]);
    let fixed = instance_with(|i| {
        i.network = NetworkMode::MobileData;
        i.gpu = GpuMode::Hardware;
    });
    assert_eq!(attempts(&fixed), [(false, true)]);
}

#[test]
fn wifi_is_skipped_on_a_machine_where_it_failed() {
    let failed_here = instance_with(|i| i.wifi_failed_on_machine = Some(computer_name()));
    assert!(!use_wifi(&failed_here));
    // A moved folder tries again.
    assert!(use_wifi(&instance_with(|i| i.wifi_failed_on_machine = Some("SOME-OTHER-PC".into()))));
    let forced = instance_with(|i| {
        i.wifi_failed_on_machine = Some(computer_name());
        i.network = NetworkMode::WiFi;
    });
    assert!(use_wifi(&forced));
}

#[test]
fn every_boot_stage_has_text() {
    assert!(BootStage::ALL.iter().all(|&stage| !stage_text(stage).trim().is_empty()));
}

#[test]
fn engine_output_becomes_advice() {
    for (log, advice) in [
        ("WHPX: failed to initialise", "Windows Hypervisor Platform"),
        ("qemu: Not enough memory to start", "short of memory"),
        ("No space left on device", "drive is full"),
        ("Failed to initialize EGL", "Software"),
        ("qcow2: Could not open 'userdata'", "damaged"),
    ] {
        assert!(suggest(log).unwrap().contains(advice), "{log}");
    }
}

#[test]
fn unknown_engine_output_gives_no_advice() {
    assert_eq!(suggest("all good"), None);
}

// ---- The virtual device files ----

fn hardware(
    cores: i32,
    ram: i32,
    width: i32,
    height: i32,
    density: i32,
    profile: PerformanceProfile,
) -> VirtualHardware {
    VirtualHardware { cpu_cores: cores, ram_mb: ram, width, height, density, profile }
}

fn low() -> VirtualHardware {
    hardware(2, 2048, 540, 960, 240, PerformanceProfile::Low)
}

#[test]
fn config_carries_the_virtual_hardware() {
    let text = build_config(
        &instance_with(|i| i.storage_gb = 16),
        &image("default"),
        &hardware(4, 3072, 720, 1280, 320, PerformanceProfile::Balanced),
    );
    for expected in [
        "hw.ramSize=3072",
        "hw.cpu.ncore=4",
        "hw.lcd.width=720",
        "hw.lcd.height=1280",
        "hw.lcd.density=320",
        "disk.dataPartition.size=16G",
        "PlayStore.enabled=false",
        "hw.camera.back=none",
        "hw.audioInput=no",
        "hw.audioOutput=yes",
        "abi.type=x86_64",
        "image.sysdir.1=system-images\\android-36\\default\\x86_64\\",
    ] {
        assert!(text.contains(&format!("{expected}\r\n")), "{expected}");
    }
}

#[test]
fn privacy_sensitive_devices_are_off_unless_chosen() {
    let config = |instance: InstanceConfig| build_config(&instance, &image("default"), &low());
    let defaults = config(instance());
    assert!(defaults.contains("hw.audioInput=no"));
    assert!(defaults.contains("hw.camera.back=none"));
    assert!(defaults.contains("hw.camera.front=none"));

    let chosen = config(instance_with(|i| {
        i.microphone = true;
        i.camera = CameraMode::Webcam;
    }));
    assert!(chosen.contains("hw.audioInput=yes"));
    assert!(chosen.contains("hw.camera.back=webcam0"));
    assert!(config(instance_with(|i| i.camera = CameraMode::Emulated)).contains("hw.camera.back=emulated"));
}

#[test]
fn play_images_are_marked_and_names_cannot_break_the_file() {
    let instance = instance_with(|i| i.name = "Mine=\r\nhw.ramSize=1".into());
    let text = build_config(&instance, &image("google_apis_playstore"), &low());
    assert!(text.contains("PlayStore.enabled=true"));
    assert_eq!(text.matches("hw.ramSize=").count(), 1);
}

#[test]
fn writing_never_touches_user_data() {
    let temp = TempFolder::new();
    let layout = temp.layout();
    let avd = layout.avd_dir("nova1");
    write(&avd.join("userdata-qemu.img"), "precious");

    write_avd(&layout, &instance(), &image("default"), &low()).unwrap();

    assert_eq!(read(&avd.join("userdata-qemu.img")), "precious");
    // Always where the folder is now.
    assert!(read(&layout.avd_ini("nova1")).contains(&format!("path={}", avd.display())));
    assert!(avd.join("config.ini").is_file());
}

// ---- Instances ----

fn manager(temp: &TempFolder) -> (InstanceManager, PortableLayout) {
    let layout = temp.layout();
    layout.ensure_directories().unwrap();
    (InstanceManager::new(layout.clone(), ConfigStore::new(&layout)), layout)
}

fn give_data(layout: &PortableLayout, instance: &InstanceConfig, content: &str) {
    write(&layout.avd_dir(&instance.id).join("userdata-qemu.img"), content);
}

fn data_of(layout: &PortableLayout, instance: &InstanceConfig) -> String {
    read(&layout.avd_dir(&instance.id).join("userdata-qemu.img"))
}

fn backup(manager: &InstanceManager, instance: &InstanceConfig) -> Result<std::path::PathBuf> {
    manager.backup(instance)?(&|_| {}, &CancellationToken::new())
}

fn restore(manager: &InstanceManager, instance: &InstanceConfig, file: &std::path::Path) -> Result<()> {
    manager.restore(instance, file)?(&CancellationToken::new())
}

#[test]
fn ids_are_safe_as_folder_names_and_arguments() {
    for (id, valid) in [
        ("nova1", true),
        ("my-phone_2", true),
        ("", false),
        ("../evil", false),
        ("a b", false),
        ("nova1;calc", false),
        ("a\\b", false),
    ] {
        assert_eq!(is_valid_id(id), valid, "{id}");
    }
}

#[test]
fn creating_numbers_instances_and_persists_them() {
    let temp = TempFolder::new();
    let (mut manager, layout) = manager(&temp);
    let first = manager.create("  Phone  ", "img", 8).unwrap();
    let second = manager.create("", "img", 16).unwrap();
    assert_eq!((first.id.as_str(), first.name.as_str(), first.storage_gb), ("nova1", "Phone", 8));
    assert_eq!((second.id.as_str(), second.name.as_str(), second.storage_gb), ("nova2", "Android", 16));

    let reloaded = InstanceManager::new(layout.clone(), ConfigStore::new(&layout));
    assert_eq!(reloaded.instances().iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["nova1", "nova2"]);
}

#[test]
fn leftover_folders_are_not_reused() {
    let temp = TempFolder::new();
    let (mut manager, layout) = manager(&temp);
    std::fs::create_dir_all(layout.avd_dir("nova1")).unwrap();
    assert_eq!(manager.create("x", "img", 8).unwrap().id, "nova2");
}

#[test]
fn deleting_removes_the_data_and_the_entry() {
    let temp = TempFolder::new();
    let (mut manager, layout) = manager(&temp);
    let instance = manager.create("x", "img", 8).unwrap();
    give_data(&layout, &instance, "data");
    write(&layout.avd_ini(&instance.id), "ini");

    manager.delete(&instance.id).unwrap();
    assert!(!layout.avd_dir(&instance.id).exists());
    assert!(!layout.avd_ini(&instance.id).exists());
    assert!(manager.instances().is_empty());
    assert!(manager.delete("../elsewhere").is_err());
}

#[test]
fn backup_and_restore_bring_back_the_old_data() {
    let temp = TempFolder::new();
    let (mut manager, layout) = manager(&temp);
    let instance = manager.create("x", "img", 8).unwrap();
    give_data(&layout, &instance, "version one");
    write(&layout.avd_dir(&instance.id).join("x.lock"), "lock files stay out");
    let disk = layout.avd_dir(&instance.id).join("userdata-qemu.img");
    let written = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 24 * 60 * 60);
    std::fs::File::options().write(true).open(&disk).unwrap().set_modified(written).unwrap();

    let file = backup(&manager, &instance).unwrap();
    assert!(file.to_string_lossy().ends_with(".novabackup"));
    assert!(!std::path::PathBuf::from(format!("{}.part", file.display())).exists());
    {
        let zip = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
        assert!(zip.file_names().all(|name| !name.unwrap().contains(".lock")));
    }

    give_data(&layout, &instance, "version two");
    restore(&manager, &instance, &file).unwrap();

    assert_eq!(data_of(&layout, &instance), "version one");
    // The file keeps its date (zip stores it to the nearest two seconds).
    let restored = std::fs::metadata(&disk).unwrap().modified().unwrap();
    let off = written.duration_since(restored).unwrap_or_else(|later| later.duration());
    assert!(off.as_secs() <= 2, "{off:?}");
    assert!(!std::path::PathBuf::from(format!("{}.previous", layout.avd_dir(&instance.id).display())).exists());
    assert!(!layout.avd_dir(&instance.id).join("novadroid-backup.txt").exists());
}

#[test]
fn a_backup_from_another_image_leaves_current_data_alone() {
    let temp = TempFolder::new();
    let (mut manager, layout) = manager(&temp);
    let original = manager.create("x", "image-a", 8).unwrap();
    give_data(&layout, &original, "backed up");
    let file = backup(&manager, &original).unwrap();

    let other = manager.create("y", "image-b", 8).unwrap();
    give_data(&layout, &other, "current");
    let error = restore(&manager, &other, &file).unwrap_err();
    assert!(error.message().contains("different Android image"));
    assert_eq!(data_of(&layout, &other), "current");
}

#[test]
fn other_zip_files_are_not_backups() {
    let temp = TempFolder::new();
    let (mut manager, layout) = manager(&temp);
    let instance = manager.create("x", "img", 8).unwrap();
    give_data(&layout, &instance, "current");
    let impostor = temp.join("impostor.novabackup");
    write(&impostor, zip_of(&[("userdata-qemu.img", &[1, 2, 3])]));

    assert!(restore(&manager, &instance, &impostor).is_err());
    assert_eq!(data_of(&layout, &instance), "current");
}

#[test]
fn backup_needs_data_and_a_stopped_instance() {
    let temp = TempFolder::new();
    let (mut manager, layout) = manager(&temp);
    let instance = manager.create("x", "img", 8).unwrap();
    assert!(backup(&manager, &instance).is_err());

    give_data(&layout, &instance, "data");
    let _in_use = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .share_mode(0)
        .open(layout.avd_dir(&instance.id).join("userdata-qemu.img.qcow2"))
        .unwrap();
    let error = backup(&manager, &instance).unwrap_err();
    assert!(error.message().contains("Stop this instance"));
}

// ---- Processes ----

#[test]
fn environment_is_redirected_into_the_portable_folder() {
    let temp = TempFolder::new();
    let layout = temp.layout();
    let mut command = Command::new("cmd.exe");
    command.env("ANDROID_SERIAL", "someone-elses-phone");

    apply_environment(&mut command, &layout, 15037).unwrap();
    let value = |name: &str| {
        command.get_envs().find(|(key, _)| *key == name).and_then(|(_, value)| value).map(std::path::PathBuf::from)
    };

    assert_eq!(value("ANDROID_SDK_ROOT"), Some(layout.android_dir()));
    assert_eq!(value("ANDROID_AVD_HOME"), Some(layout.avd_home()));
    assert_eq!(value("ANDROID_ADB_SERVER_PORT"), Some("15037".into()));
    for name in ["TEMP", "LOCALAPPDATA", "USERPROFILE"] {
        assert!(value(name).unwrap().starts_with(layout.root()), "{name}");
    }
    assert_eq!(value("ANDROID_SERIAL"), None);
    assert!(layout.engine_temp_dir().is_dir());
}

#[test]
fn free_ports_can_be_bound_and_skip_busy_ones() {
    let port = find_free_port(25000, 2, 2).unwrap();
    assert!((25000..27000).contains(&port));
    for port in [port, port + 1] {
        TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
    }

    let _busy = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
    assert_ne!(find_free_port(port, 1, 1).unwrap(), port);
    assert!(ports_in_use().contains(&port));
}

#[test]
fn closing_the_job_ends_its_processes() {
    let mut child = Command::new("ping.exe").args(["-n", "120", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
    let job = ProcessJob::new().unwrap();
    job.add(child.as_raw_handle(), child.id());
    let inside = job.contains(child.as_raw_handle());
    let early = child.try_wait().unwrap();

    drop(job);
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() && started.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let ended = child.try_wait().unwrap().is_some();
    if !ended {
        let _ = child.kill();
    }

    assert!(inside);
    assert!(early.is_none());
    assert!(ended, "the process outlived its job");
}

/// The engine deletes the file it is told to write frames into and makes a new one, if it may.
/// It must not: the window would keep showing the first picture.
#[test]
fn the_frame_file_cannot_be_replaced_while_it_is_in_use() {
    let temp = TempFolder::new();
    let path = temp.join("screen.raw");
    let file = crate::control::create_map_file(&path, 64).unwrap();

    assert!(std::fs::remove_file(&path).is_err());
    std::fs::OpenOptions::new().read(true).write(true).open(&path).expect("the engine can still write it");

    drop(file);
    std::fs::remove_file(&path).unwrap();
}
