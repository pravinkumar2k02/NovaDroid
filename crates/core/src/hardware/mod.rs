//! The PC NovaDroid is running on, and what of it Android gets.

mod audio;
mod host;
mod planner;
mod playback;

pub use audio::{AudioSessionState, read_audio, set_mute, set_volume};
pub use host::{
    Architecture, HostInfo, VirtualizationState, describe_virtualization, detect_virtualization, display_refresh_rate,
    is_on_battery, memory, os_architecture, windows_build,
};
pub use planner::{MINIMUM_RAM_MB, VirtualHardware, max_cores, max_ram_mb, plan, recommend, warnings};
pub use playback::{Player, PlayerFeed, SAMPLE_RATE};
