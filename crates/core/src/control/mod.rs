//! The engine's local gRPC control interface and the screen it shares with us.

mod client;
mod frames;
mod sound;

pub use client::{EmulatorControl, TouchPoint};
#[cfg(test)]
pub(crate) use frames::create_map_file;
pub use frames::{FrameInfo, FrameStream, map_file_uri};
pub use sound::Sound;
