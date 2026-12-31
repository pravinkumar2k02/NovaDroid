//! Running the Android engine: the virtual device, its processes and one instance's session.

mod adb_server;
mod avd;
mod environment;
mod instances;
mod job;
mod options;
mod process;
mod session;

pub use adb_server::AdbServer;
pub use avd::{build_config, write_avd};
pub use environment::{apply_environment, discovery_directories, find_free_port, ports_in_use};
pub use instances::{InstanceManager, is_valid_id};
pub use job::{ProcessJob, disable_power_throttling};
pub use options::{
    BootStage, EmulatorState, LaunchPorts, MAXIMUM_FRAME_RATE, MINIMUM_FRAME_RATE, attempts, engine_arguments,
    is_dns_list, stage_text, use_wifi,
};
pub use process::ProcessHandle;
pub use session::{EmulatorSession, SessionSnapshot, suggest};

pub(crate) use adb_server::CREATE_NO_WINDOW;
