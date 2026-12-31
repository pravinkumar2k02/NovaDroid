//! NovaDroid's own adb server, on a private port and owned by this process.

use std::os::windows::io::AsRawHandle as _;
use std::os::windows::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use super::{ProcessJob, apply_environment, find_free_port, ports_in_use};
use crate::paths::PortableLayout;
use crate::{Error, Result, log};

pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct AdbServer {
    layout: PortableLayout,
    port: AtomicU16,
    state: Mutex<Option<(Child, ProcessJob)>>,
}

impl AdbServer {
    pub fn new(layout: PortableLayout) -> Self {
        Self { layout, port: AtomicU16::new(0), state: Mutex::new(None) }
    }

    pub fn port(&self) -> u16 {
        self.port.load(Ordering::SeqCst)
    }

    pub async fn ensure_started(&self, ct: &CancellationToken) -> Result<()> {
        let mut state = tokio::select! {
            _ = ct.cancelled() => return Err(Error::Cancelled),
            state = self.state.lock() => state,
        };
        if let Some((process, _)) = state.as_mut() {
            if matches!(process.try_wait(), Ok(None)) {
                return Ok(());
            }
        }
        if !self.layout.adb_exe().is_file() {
            return Err(Error::advise(
                "adb.exe is missing.",
                "Run the setup step again to download the platform tools.",
            ));
        }

        let port = find_free_port(15037, 1, 1)?;
        self.port.store(port, Ordering::SeqCst);
        let job = ProcessJob::new()?;
        let mut command = Command::new(self.layout.adb_exe());
        command
            .args(["-P", &port.to_string(), "nodaemon", "server"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        apply_environment(&mut command, &self.layout, port)?;
        let process = command.spawn().map_err(|e| Error::caused("The adb server could not be started.", None, e))?;
        job.add(process.as_raw_handle(), process.id());
        let (process, _) = state.insert((process, job));

        for _ in 0..50 {
            if ports_in_use().contains(&port) {
                log::info("adb", format!("Private adb server listening on port {port}"));
                return Ok(());
            }
            if !matches!(process.try_wait(), Ok(None)) {
                break;
            }
            tokio::select! {
                _ = ct.cancelled() => return Err(Error::Cancelled),
                _ = tokio::time::sleep(Duration::from_millis(200)) => {}
            }
        }

        Err(Error::advise(
            "The adb server did not start.",
            "A security product may be blocking adb.exe. See logs for details.",
        ))
    }

    /// Ends the server. A later `ensure_started` starts a fresh one.
    pub async fn shutdown(&self) {
        if let Some((mut process, job)) = self.state.lock().await.take() {
            drop(job);
            let _ = tokio::task::spawn_blocking(move || process.wait()).await;
        }
    }
}
