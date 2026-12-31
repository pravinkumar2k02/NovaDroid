//! Everything NovaDroid does apart from drawing its window.

pub mod config;
pub mod control;
pub mod diagnostics;
pub mod emulation;
mod error;
pub mod guest;
pub mod hardware;
pub mod input;
pub mod log;
pub mod paths;
pub mod runtime;
pub mod text;
pub mod win;

pub use error::{Error, Result};
pub use tokio_util::sync::CancellationToken;

/// The engine's control interface, generated from `proto/emulator_controller.proto`.
pub mod proto {
    #![allow(clippy::all)]
    tonic::include_proto!("android.emulation.control");
}

#[cfg(test)]
mod tests;
