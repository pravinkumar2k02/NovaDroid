//! A Windows job that kills its processes when closed, so NovaDroid never leaves an engine or
//! helper running in the background, even if NovaDroid itself crashes.

use std::os::windows::io::RawHandle;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows::Win32::System::Threading::{
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling,
    SetProcessInformation,
};
use windows::core::{BOOL, PCWSTR};

use crate::log;

pub struct ProcessJob {
    handle: HANDLE,
}

// SAFETY: a job handle is a kernel object that any thread may use.
unsafe impl Send for ProcessJob {}
// SAFETY: as above; the calls on it are thread safe.
unsafe impl Sync for ProcessJob {}

impl ProcessJob {
    pub fn new() -> std::io::Result<Self> {
        // SAFETY: an unnamed job with default security; the handle is owned by the returned value.
        let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(std::io::Error::other)?;
        let job = Self { handle };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `limits` matches the information class and its size.
        unsafe {
            SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(std::io::Error::other)?;
        Ok(job)
    }

    /// Puts a running process (and everything it starts later) under this job.
    pub fn add(&self, process: RawHandle, process_id: u32) {
        // SAFETY: the caller owns `process` for the duration of the call.
        if let Err(error) = unsafe { AssignProcessToJobObject(self.handle, HANDLE(process)) } {
            log::warn("process", format!("Process {process_id} could not be added to the job ({})", error.message()));
        }
    }

    pub fn contains(&self, process: RawHandle) -> bool {
        let mut inside = BOOL(0);
        // SAFETY: the caller owns `process`; `inside` is a valid destination.
        unsafe { IsProcessInJob(HANDLE(process), Some(self.handle), &mut inside) }.is_ok() && inside.as_bool()
    }
}

impl Drop for ProcessJob {
    fn drop(&mut self) {
        // SAFETY: the handle was created by `new` and is closed exactly once.
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

/// Windows 11 slows window-less processes (EcoQoS), especially on battery, which made Android boot
/// several times slower in testing. This opts one of our own processes out.
pub fn disable_power_throttling(process: RawHandle, process_id: u32) {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };
    // SAFETY: `state` matches the information class and its size; the caller owns `process`.
    let result = unsafe {
        SetProcessInformation(
            HANDLE(process),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    };
    if result.is_err() {
        log::debug("process", format!("Power throttling could not be changed for {process_id}"));
    }
}
