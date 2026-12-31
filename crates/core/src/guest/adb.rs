//! Talks to one emulator through NovaDroid's private adb server.

use std::ffi::OsStr;
use std::os::windows::process::CommandExt as _;
use std::process::Stdio;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::emulation::{CREATE_NO_WINDOW, apply_environment};
use crate::paths::PortableLayout;
use crate::{Error, Result};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandResult {
    pub exit_code: i32,
    pub output: String,
    pub error: String,
}

impl CommandResult {
    pub fn new(exit_code: i32, output: impl Into<String>, error: impl Into<String>) -> Self {
        Self { exit_code, output: output.into(), error: error.into() }
    }

    pub fn succeeded(&self) -> bool {
        self.exit_code == 0
    }

    pub fn combined(&self) -> String {
        if self.error.trim().is_empty() { self.output.clone() } else { format!("{}\n{}", self.output, self.error) }
    }
}

/// Single-quotes a value for the Android shell so it can never be read as a command.
pub fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[derive(Clone, Debug)]
pub struct AdbClient {
    layout: PortableLayout,
    server_port: u16,
    serial: String,
}

impl AdbClient {
    pub fn new(layout: PortableLayout, server_port: u16, serial: impl Into<String>) -> Self {
        Self { layout, server_port, serial: serial.into() }
    }

    pub fn serial(&self) -> &str {
        &self.serial
    }

    pub fn server_port(&self) -> u16 {
        self.server_port
    }

    pub async fn run<S: AsRef<OsStr>>(&self, arguments: &[S]) -> Result<CommandResult> {
        self.run_with(arguments, DEFAULT_TIMEOUT, &CancellationToken::new()).await
    }

    pub async fn run_with<S: AsRef<OsStr>>(
        &self,
        arguments: &[S],
        timeout: Duration,
        ct: &CancellationToken,
    ) -> Result<CommandResult> {
        let mut command = std::process::Command::new(self.layout.adb_exe());
        command
            .args(["-P", &self.server_port.to_string(), "-s", &self.serial])
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        apply_environment(&mut command, &self.layout, self.server_port)?;
        let child = tokio::process::Command::from(command)
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| Error::caused("adb could not be started.", None, e))?;

        // Dropping the wait (on time out or cancellation) ends the process.
        tokio::select! {
            _ = ct.cancelled() => Err(Error::Cancelled),
            finished = tokio::time::timeout(timeout, child.wait_with_output()) => match finished {
                Err(_) => Ok(CommandResult::new(-1, "", "Android did not answer in time.")),
                Ok(output) => {
                    let output = output?;
                    Ok(CommandResult::new(
                        output.status.code().unwrap_or(-1),
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr),
                    ))
                }
            },
        }
    }

    /// Runs a command line in the Android shell. Quote untrusted values with `quote`.
    pub async fn shell(&self, command: &str) -> Result<CommandResult> {
        self.run(&["shell", command]).await
    }

    pub async fn shell_with(&self, command: &str, timeout: Duration, ct: &CancellationToken) -> Result<CommandResult> {
        self.run_with(&["shell", command], timeout, ct).await
    }

    pub async fn get_prop(&self, name: &str) -> Result<String> {
        let command = format!("getprop {}", quote(name));
        let result = self.shell_with(&command, Duration::from_secs(10), &CancellationToken::new()).await?;
        Ok(if result.succeeded() { result.output.trim().to_string() } else { String::new() })
    }
}
