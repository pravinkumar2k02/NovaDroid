use crate::config::{GpuMode, InstanceConfig, NetworkMode};
use crate::win::computer_name;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmulatorState {
    #[default]
    Stopped,
    Starting,
    Booting,
    Running,
    Stopping,
    Failed,
}

/// Real, observed milestones of a boot. No percentages are invented.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum BootStage {
    #[default]
    Preparing,
    LaunchingEngine,
    VirtualMachine,
    GuestKernel,
    AndroidServices,
    Ready,
}

impl BootStage {
    pub const ALL: [BootStage; 6] = [
        Self::Preparing,
        Self::LaunchingEngine,
        Self::VirtualMachine,
        Self::GuestKernel,
        Self::AndroidServices,
        Self::Ready,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaunchPorts {
    pub console: u16,
    pub grpc: u16,
}

pub fn use_wifi(instance: &InstanceConfig) -> bool {
    match instance.network {
        NetworkMode::WiFi => true,
        NetworkMode::MobileData => false,
        NetworkMode::Auto => {
            let machine = computer_name().to_lowercase();
            instance.wifi_failed_on_machine.as_ref().is_none_or(|m| m.to_lowercase() != machine)
        }
    }
}

pub const MINIMUM_FRAME_RATE: i32 = 20;
pub const MAXIMUM_FRAME_RATE: i32 = 120;

pub fn engine_arguments(
    instance: &InstanceConfig,
    ports: LaunchPorts,
    wifi: bool,
    hardware_graphics: bool,
    accelerate: bool,
    wipe_data: bool,
) -> Vec<String> {
    let mut args: Vec<String> = [
        "-avd",
        &instance.id,
        "-no-window",
        "-no-metrics",
        "-no-boot-anim",
        "-grpc",
        &ports.grpc.to_string(),
        "-grpc-use-token",
        "-ports",
        &format!("{},{}", ports.console, ports.console + 1),
        // The engine's own "auto" picks software rendering when it has no window, so choose explicitly.
        "-gpu",
        if hardware_graphics { "host" } else { "swiftshader_indirect" },
        "-accel",
        if accelerate { "auto" } else { "off" },
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let mut add = |arg: &str| args.push(arg.to_string());

    if let Some(rate) = instance.frame_rate {
        add("-vsync-rate");
        add(&rate.clamp(MINIMUM_FRAME_RATE, MAXIMUM_FRAME_RATE).to_string());
    }
    if instance.cold_boot {
        add("-no-snapshot");
    }
    if wipe_data {
        add("-wipe-data");
    }
    if !instance.audio {
        add("-no-audio");
    }
    // Host microphone stays closed unless the user turned it on for this instance.
    if instance.microphone && instance.audio {
        add("-allow-host-audio");
    }
    if let Some(dns) = &instance.dns_servers {
        if !dns.trim().is_empty() && is_dns_list(dns) {
            add("-dns-server");
            add(&dns.replace(' ', ""));
        }
    }

    // Bluetooth emulation is never needed; without Wi-Fi the guest goes online over simulated mobile data.
    add("-feature");
    add(if wifi { "-BluetoothEmulation" } else { "-VirtioWifi,-BluetoothEmulation" });
    args
}

/// The configurations to try, in order, as (virtual Wi-Fi, hardware graphics). Auto settings fall
/// back (virtual Wi-Fi to mobile data, then hardware to software graphics) when the engine itself
/// dies during boot.
pub fn attempts(instance: &InstanceConfig) -> Vec<(bool, bool)> {
    let wifi = use_wifi(instance);
    let hardware = instance.gpu != GpuMode::Software;
    let mut attempts = vec![(wifi, hardware)];
    if wifi && instance.network == NetworkMode::Auto {
        attempts.push((false, hardware));
    }
    if hardware && instance.gpu == GpuMode::Auto {
        attempts.push((instance.network == NetworkMode::WiFi, false));
    }
    attempts
}

pub fn is_dns_list(value: &str) -> bool {
    value.split(',').map(str::trim).filter(|part| !part.is_empty()).all(|part| part.parse::<std::net::IpAddr>().is_ok())
}

pub fn stage_text(stage: BootStage) -> &'static str {
    match stage {
        BootStage::Preparing => "Preparing the virtual device",
        BootStage::LaunchingEngine => "Starting the engine",
        BootStage::VirtualMachine => "Virtual machine running",
        BootStage::GuestKernel => "Android kernel is up",
        BootStage::AndroidServices => "Starting Android services",
        BootStage::Ready => "Android is ready",
    }
}
