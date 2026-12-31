//! Turns a profile plus manual overrides into the virtual hardware for one instance, always leaving
//! headroom for Windows.

use super::HostInfo;
use crate::config::{InstanceConfig, PerformanceProfile};
use crate::text;

pub const MINIMUM_RAM_MB: i32 = 2048;
const RESERVED_FOR_WINDOWS_MB: i64 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VirtualHardware {
    pub cpu_cores: i32,
    pub ram_mb: i32,
    pub width: i32,
    pub height: i32,
    pub density: i32,
    pub profile: PerformanceProfile,
}

pub fn recommend(host: &HostInfo) -> PerformanceProfile {
    if host.total_ram_mb < 7600 || host.logical_processors <= 4 {
        PerformanceProfile::Low
    } else if host.total_ram_mb >= 15500 && host.logical_processors >= 12 && host.has_discrete_gpu() {
        PerformanceProfile::High
    } else {
        PerformanceProfile::Balanced
    }
}

pub fn max_cores(host: &HostInfo) -> i32 {
    let usable = if host.logical_processors <= 2 { 1 } else { host.logical_processors - 2 };
    usable.max(1)
}

pub fn max_ram_mb(host: &HostInfo) -> i32 {
    (host.total_ram_mb / 2).min(host.total_ram_mb - RESERVED_FOR_WINDOWS_MB).max(MINIMUM_RAM_MB.into()) as i32
}

pub fn plan(instance: &InstanceConfig, host: &HostInfo) -> VirtualHardware {
    let profile = match instance.profile {
        PerformanceProfile::Auto => recommend(host),
        chosen => chosen,
    };
    // Landscape screens at a density that makes them 720dp tall, so Android uses its tablet layout
    // (Android switches at 600dp) instead of looking like a phone.
    let half = host.logical_processors / 2;
    let (cores, ram, width, height, density) = match profile {
        PerformanceProfile::Low => (2, 2048, 960, 540, 120),
        PerformanceProfile::High => (half.clamp(4, 8), 6144, 1920, 1080, 240),
        _ => (half.clamp(2, 4), 3072, 1280, 720, 160),
    };

    VirtualHardware {
        cpu_cores: instance.cpu_cores.unwrap_or(cores).clamp(1, max_cores(host)),
        ram_mb: instance.ram_mb.unwrap_or(ram).clamp(MINIMUM_RAM_MB, max_ram_mb(host)),
        width: instance.width.unwrap_or(width).clamp(320, 2560),
        height: instance.height.unwrap_or(height).clamp(480, 3840),
        density: instance.density.unwrap_or(density).clamp(120, 640),
        profile,
    }
}

/// Reasons to warn before starting; an empty list means nothing stands in the way.
pub fn warnings(hardware: &VirtualHardware, host: &HostInfo) -> Vec<String> {
    let gb = |mb: i64| text::short(mb as f64 / 1024.0);
    let mut warnings = Vec::new();
    if host.total_ram_mb < i64::from(MINIMUM_RAM_MB) + RESERVED_FOR_WINDOWS_MB {
        warnings.push(format!(
            "This PC has {} GB of RAM. Android needs at least 2 GB of its own, so expect heavy swapping.",
            gb(host.total_ram_mb)
        ));
    } else if host.available_ram_mb > 0 && host.available_ram_mb < i64::from(hardware.ram_mb) + 1024 {
        warnings.push(format!(
            "Only {} GB of RAM is free right now and Android is set to use {} GB. Close other programs or choose the Low profile.",
            gb(host.available_ram_mb),
            gb(hardware.ram_mb.into())
        ));
    }
    if host.on_battery {
        warnings.push("The PC is running on battery. Windows lowers processor speed on battery, so Android boots and runs noticeably slower.".into());
    }
    warnings
}
