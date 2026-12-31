use std::path::Path;

use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Foundation::{ERROR_SUCCESS, FreeLibrary};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, DISPLAY_DEVICE_MIRRORING_DRIVER, DISPLAY_DEVICEW, ENUM_CURRENT_SETTINGS, EnumDisplayDevicesW,
    EnumDisplaySettingsW,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::{
    GlobalMemoryStatusEx, IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64,
    IMAGE_FILE_MACHINE_I386, MEMORYSTATUSEX, OSVERSIONINFOW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, IsWow64Process2};
use windows::core::{PCWSTR, s, w};

use crate::log;
use crate::win::{free_space, from_wide};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Architecture {
    #[default]
    X64,
    Arm64,
    X86,
    Other,
}

impl Architecture {
    pub fn name(self) -> &'static str {
        match self {
            Self::X64 => "X64",
            Self::Arm64 => "Arm64",
            Self::X86 => "X86",
            Self::Other => "Unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VirtualizationState {
    /// Windows Hypervisor Platform answers and a hypervisor is running.
    #[default]
    Available,
    /// The Windows Hypervisor Platform feature is not turned on.
    FeatureDisabled,
    /// The feature is present but no hypervisor is running (often disabled in firmware).
    HypervisorNotRunning,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HostInfo {
    pub cpu_name: String,
    pub logical_processors: i32,
    pub total_ram_mb: i64,
    pub available_ram_mb: i64,
    pub gpus: Vec<String>,
    pub windows_version: String,
    pub architecture: Architecture,
    pub virtualization: VirtualizationState,
    pub free_disk_gb: f64,
    pub on_battery: bool,
}

impl HostInfo {
    pub fn has_discrete_gpu(&self) -> bool {
        self.gpus.iter().any(|gpu| {
            let gpu = gpu.to_lowercase();
            ["nvidia", "radeon rx", "radeon pro", "arc(tm) a", "arc(tm) b"].iter().any(|mark| gpu.contains(mark))
        })
    }

    pub fn is_engine_supported(&self) -> bool {
        self.architecture == Architecture::X64
    }

    pub fn detect(data_root: &Path) -> Self {
        let (total, available) = memory();
        let free_disk_gb = match free_space(data_root) {
            Ok(bytes) => bytes as f64 / 1e9,
            Err(error) => {
                log::warn_with("hardware", "Free disk space could not be read", error.to_string());
                0.0
            }
        };

        Self {
            cpu_name: cpu_name_from_registry(),
            logical_processors: std::thread::available_parallelism().map_or(1, |n| n.get()) as i32,
            total_ram_mb: total,
            available_ram_mb: available,
            gpus: gpu_names(),
            windows_version: describe_windows(),
            architecture: os_architecture(),
            virtualization: detect_virtualization(),
            free_disk_gb,
            on_battery: is_on_battery(),
        }
    }
}

/// Total and available physical memory in MB.
pub fn memory() -> (i64, i64) {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: `status` carries its own size, as the call requires.
    match unsafe { GlobalMemoryStatusEx(&mut status) } {
        Ok(()) => ((status.ullTotalPhys / (1024 * 1024)) as i64, (status.ullAvailPhys / (1024 * 1024)) as i64),
        Err(_) => (0, 0),
    }
}

pub fn is_on_battery() -> bool {
    let mut power = SYSTEM_POWER_STATUS::default();
    // SAFETY: `power` is a valid destination.
    unsafe { GetSystemPowerStatus(&mut power) }.is_ok() && power.ACLineStatus == 0
}

pub fn detect_virtualization() -> VirtualizationState {
    type GetCapability = unsafe extern "system" fn(i32, *mut i32, u32, *mut u32) -> i32;

    // SAFETY: the library is loaded from System32 only, the function is called with the signature
    // Windows documents for it, and the library is released after the call.
    unsafe {
        let Ok(library) = LoadLibraryExW(w!("WinHvPlatform.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else {
            return VirtualizationState::FeatureDisabled;
        };
        let state = match GetProcAddress(library, s!("WHvGetCapability")) {
            Some(address) => {
                let get_capability: GetCapability = std::mem::transmute(address);
                let mut present = 0i32;
                let mut written = 0u32;
                // WHvCapabilityCodeHypervisorPresent = 0
                let result = get_capability(0, &mut present, size_of::<i32>() as u32, &mut written);
                if result == 0 && present != 0 {
                    VirtualizationState::Available
                } else {
                    VirtualizationState::HypervisorNotRunning
                }
            }
            None => VirtualizationState::Unknown,
        };
        let _ = FreeLibrary(library);
        state
    }
}

pub fn describe_virtualization(state: VirtualizationState) -> &'static str {
    match state {
        VirtualizationState::Available => "Hardware acceleration is available (Windows Hypervisor Platform).",
        VirtualizationState::FeatureDisabled => {
            "Windows Hypervisor Platform is off. An administrator can enable it under 'Turn Windows features on or off' and restart. NovaDroid never changes Windows settings itself."
        }
        VirtualizationState::HypervisorNotRunning => {
            "No hypervisor is running. Turn on CPU virtualization (Intel VT-x or AMD-V) in the PC's firmware settings, enable 'Windows Hypervisor Platform' in Windows features, then restart."
        }
        VirtualizationState::Unknown => "Virtualization support could not be determined.",
    }
}

fn cpu_name_from_registry() -> String {
    let mut buffer = [0u16; 256];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: `buffer` is passed with its size in bytes.
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let name = from_wide(&buffer).trim().to_string();
    if result == ERROR_SUCCESS && !name.is_empty() { name } else { "Unknown processor".into() }
}

fn gpu_names() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for index in 0..16 {
        let mut device = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        // SAFETY: `device` carries its own size, as the call requires.
        if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), index, &mut device, 0) }.as_bool() {
            break;
        }
        if device.StateFlags.0 & DISPLAY_DEVICE_MIRRORING_DRIVER.0 != 0 {
            continue;
        }
        let name = from_wide(&device.DeviceString);
        if !name.trim().is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The Windows build number, for example 26100.
pub fn windows_build() -> u32 {
    let mut version = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    // SAFETY: `version` carries its own size, as the call requires.
    let _ = unsafe { RtlGetVersion(&mut version) };
    version.dwBuildNumber
}

fn describe_windows() -> String {
    let build = windows_build();
    let name = if build >= 22000 { "Windows 11" } else { "Windows 10" };
    format!("{name} (build {build})")
}

pub fn os_architecture() -> Architecture {
    let mut process = IMAGE_FILE_MACHINE::default();
    let mut native = IMAGE_FILE_MACHINE::default();
    // SAFETY: both destinations are valid for the duration of the call.
    if unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, Some(&mut native)) }.is_err() {
        return Architecture::X64;
    }
    match native {
        IMAGE_FILE_MACHINE_AMD64 => Architecture::X64,
        IMAGE_FILE_MACHINE_ARM64 => Architecture::Arm64,
        IMAGE_FILE_MACHINE_I386 => Architecture::X86,
        _ => Architecture::Other,
    }
}

/// How often the main monitor refreshes, in Hz. 60 when Windows does not say.
pub fn display_refresh_rate() -> i32 {
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    // SAFETY: the structure says its own size; None means the monitor this program is on.
    let read = unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut mode) };
    match mode.dmDisplayFrequency {
        // 0 and 1 mean "the hardware's default".
        rate if read.as_bool() && rate > 1 => rate as i32,
        _ => 60,
    }
}
