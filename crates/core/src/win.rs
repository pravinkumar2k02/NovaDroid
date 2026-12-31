//! Small wrappers around the Windows calls used in more than one place.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt as _;
use std::path::Path;

use chrono::{DateTime, Datelike as _, Local, Timelike as _};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{
    CSTR_EQUAL, CSTR_LESS_THAN, CompareStringEx, DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx,
    LINGUISTIC_IGNORECASE, NORM_LINGUISTIC_CASING, TIME_NOSECONDS,
};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumeInformationW};
use windows::core::PCWSTR;

/// A zero-terminated UTF-16 copy for Windows calls.
pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

pub fn from_wide(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// Sorts names the way the user's language does, ignoring case.
pub fn compare_ignore_case(a: &str, b: &str) -> Ordering {
    let a_wide: Vec<u16> = a.encode_utf16().collect();
    let b_wide: Vec<u16> = b.encode_utf16().collect();
    let fallback = || a.to_lowercase().cmp(&b.to_lowercase());
    if a_wide.is_empty() || b_wide.is_empty() {
        return fallback();
    }
    // SAFETY: both slices are valid for their lengths; a null locale name means the user's default.
    let result = unsafe {
        CompareStringEx(
            PCWSTR::null(),
            LINGUISTIC_IGNORECASE | NORM_LINGUISTIC_CASING,
            &a_wide,
            &b_wide,
            None,
            None,
            None,
        )
    };
    match result {
        CSTR_LESS_THAN => Ordering::Less,
        CSTR_EQUAL => Ordering::Equal,
        r if r.0 == 0 => fallback(),
        _ => Ordering::Greater,
    }
}

/// Short date and time in the user's own format, for example "31-12-2026 14:05".
pub fn short_date_time(time: DateTime<Local>) -> String {
    let system = SYSTEMTIME {
        wYear: time.year() as u16,
        wMonth: time.month() as u16,
        wDayOfWeek: time.weekday().num_days_from_sunday() as u16,
        wDay: time.day() as u16,
        wHour: time.hour() as u16,
        wMinute: time.minute() as u16,
        wSecond: time.second() as u16,
        wMilliseconds: 0,
    };
    let mut date = [0u16; 64];
    let mut clock = [0u16; 64];
    // SAFETY: the buffers are passed with their lengths and `system` outlives both calls.
    unsafe {
        GetDateFormatEx(PCWSTR::null(), DATE_SHORTDATE, Some(&system), PCWSTR::null(), Some(&mut date), PCWSTR::null());
        GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, Some(&system), PCWSTR::null(), Some(&mut clock));
    }
    format!("{} {}", from_wide(&date), from_wide(&clock))
}

/// Bytes this user may still write on the drive holding `path`.
pub fn free_space(path: &Path) -> std::io::Result<u64> {
    let root = drive_root(path);
    let wide_root = wide(&root);
    let mut free = 0u64;
    // SAFETY: `wide_root` is zero terminated and `free` is a valid destination.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide_root.as_ptr()), Some(&mut free), None, None) }
        .map_err(std::io::Error::other)?;
    Ok(free)
}

/// The file system of the drive holding `path`, for example "NTFS".
pub fn drive_format(path: &Path) -> Option<String> {
    let wide_root = wide(drive_root(path));
    let mut name = [0u16; 64];
    // SAFETY: `wide_root` is zero terminated and `name` is passed with its length.
    unsafe { GetVolumeInformationW(PCWSTR(wide_root.as_ptr()), None, None, None, None, Some(&mut name)) }.ok()?;
    Some(from_wide(&name))
}

/// "C:\" for a path on drive C, "\\server\share\" for a network path.
pub fn drive_root(path: &Path) -> std::path::PathBuf {
    match path.components().next() {
        Some(std::path::Component::Prefix(prefix)) => {
            let mut root = prefix.as_os_str().to_os_string();
            root.push("\\");
            root.into()
        }
        _ => path.to_path_buf(),
    }
}

pub fn computer_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_default()
}

pub fn user_name() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

pub fn user_profile() -> String {
    std::env::var("USERPROFILE").unwrap_or_default()
}
