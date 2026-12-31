//! A handle on a process that may not be our direct child, such as the engine the launcher starts.

use std::os::windows::io::{AsHandle as _, AsRawHandle as _, FromRawHandle as _, OwnedHandle, RawHandle};
use std::process::Child;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{FILETIME, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};

use crate::win::from_wide;

#[derive(Clone, Debug)]
pub struct ProcessHandle {
    handle: Arc<OwnedHandle>,
    id: u32,
}

impl ProcessHandle {
    pub fn of_child(child: &Child) -> std::io::Result<Self> {
        Ok(Self { handle: Arc::new(child.as_handle().try_clone_to_owned()?), id: child.id() })
    }

    pub fn open(id: u32) -> Option<Self> {
        let access =
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
        // SAFETY: opening by id; the handle returned is owned by nobody else.
        let handle = unsafe { OpenProcess(access, false, id) }.ok()?;
        // SAFETY: `handle` is a valid handle this function has just been given ownership of.
        let owned = unsafe { OwnedHandle::from_raw_handle(handle.0) };
        Some(Self { handle: Arc::new(owned), id })
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn raw(&self) -> RawHandle {
        self.handle.as_raw_handle()
    }

    fn win(&self) -> HANDLE {
        HANDLE(self.raw())
    }

    /// The exit code, once the process has ended.
    pub fn exit_code(&self) -> Option<u32> {
        // SAFETY: the handle is open for as long as `self` lives.
        unsafe {
            if WaitForSingleObject(self.win(), 0) != WAIT_OBJECT_0 {
                return None;
            }
            let mut code = 0u32;
            GetExitCodeProcess(self.win(), &mut code).ok()?;
            Some(code)
        }
    }

    pub fn has_exited(&self) -> bool {
        self.exit_code().is_some()
    }

    /// True if the process ended within `time`.
    pub async fn exits_within(&self, time: Duration) -> bool {
        let started = Instant::now();
        while !self.has_exited() {
            if started.elapsed() >= time {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        true
    }

    pub async fn wait(&self) -> u32 {
        loop {
            if let Some(code) = self.exit_code() {
                return code;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    pub fn kill(&self) -> bool {
        // SAFETY: the handle is open; failure (no right, already gone) is reported to the caller.
        unsafe { TerminateProcess(self.win(), 1) }.is_ok()
    }

    /// Processor time used so far, over all cores.
    pub fn cpu_time(&self) -> Option<Duration> {
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: the handle is open and all four destinations are valid.
        unsafe { GetProcessTimes(self.win(), &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        Some(Duration::from_nanos((ticks(kernel) + ticks(user)) * 100))
    }

    pub fn working_set(&self) -> Option<u64> {
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: `counters` is valid for `size` bytes.
        unsafe { K32GetProcessMemoryInfo(self.win(), &mut counters, size) }
            .as_bool()
            .then_some(counters.WorkingSetSize as u64)
    }
}

/// Ids of running processes whose program name starts with `prefix`, ignoring case.
pub(crate) fn processes_named(prefix: &str) -> Vec<u32> {
    let mut found = Vec::new();
    // SAFETY: the snapshot handle is wrapped at once so it is closed, and `entry` carries its size.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
        let _owned = OwnedHandle::from_raw_handle(snapshot.0);
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            if from_wide(&entry.szExeFile).to_ascii_lowercase().starts_with(prefix) {
                found.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
    }
    found
}
