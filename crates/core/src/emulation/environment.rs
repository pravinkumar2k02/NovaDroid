//! Environment for every child process, pointing Android tooling at folders inside the portable
//! directory instead of the Windows user profile, and at a private adb server.

use std::collections::HashSet;
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::process::Command;

use windows::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_BASIC_LISTENER};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};

use crate::paths::PortableLayout;
use crate::{Error, Result};

pub fn apply_environment(command: &mut Command, layout: &PortableLayout, adb_server_port: u16) -> std::io::Result<()> {
    let home = layout.user_dir().join("home");
    std::fs::create_dir_all(layout.engine_temp_dir())?;
    std::fs::create_dir_all(&home)?;

    command
        .env("ANDROID_SDK_ROOT", layout.android_dir())
        .env("ANDROID_HOME", layout.android_dir())
        .env("ANDROID_AVD_HOME", layout.avd_home())
        .env("ANDROID_USER_HOME", layout.user_dir())
        .env("ANDROID_EMULATOR_HOME", layout.user_dir())
        .env("ANDROID_ADB_SERVER_PORT", adb_server_port.to_string())
        // Do not let our adb server attach to emulators belonging to other tools.
        .env("ADB_LOCAL_TRANSPORT_MAX_PORT", "5553")
        .env("TEMP", layout.engine_temp_dir())
        .env("TMP", layout.engine_temp_dir())
        .env("LOCALAPPDATA", layout.local_app_data_dir())
        .env("USERPROFILE", &home)
        .env("HOME", &home)
        .env_remove("ANDROID_SERIAL");
    Ok(())
}

/// Where the engine may announce itself and its access token.
pub fn discovery_directories(layout: &PortableLayout) -> Vec<PathBuf> {
    let mut folders =
        vec![layout.engine_temp_dir().join("avd").join("running"), layout.user_dir().join("avd").join("running")];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        folders.push(PathBuf::from(local).join("Temp").join("avd").join("running"));
    }
    folders
}

/// Every TCP port something is listening on, over IPv4 or IPv6.
pub fn ports_in_use() -> HashSet<u16> {
    let mut ports = HashSet::new();
    // A row of the IPv4 table is five 32-bit numbers with the port third. An IPv6 row is the address
    // (16 bytes), scope id, port, remote address (16), remote scope, remote port and state.
    for (family, row_size, port_offset) in [(AF_INET, 20usize, 8usize), (AF_INET6, 56, 20)] {
        let mut size = 0u32;
        let mut table: Vec<u32> = Vec::new();
        for _ in 0..4 {
            let pointer = (!table.is_empty()).then(|| table.as_mut_ptr().cast());
            // SAFETY: `table` holds at least `size` bytes whenever its pointer is passed.
            let result =
                unsafe { GetExtendedTcpTable(pointer, &mut size, false, family.0.into(), TCP_TABLE_BASIC_LISTENER, 0) };
            if result == 0 && !table.is_empty() {
                break;
            }
            table = vec![0; (size as usize + 1024) / 4];
            size = (table.len() * 4) as u32;
        }
        // SAFETY: viewing a u32 buffer as bytes is always valid.
        let bytes: &[u8] = unsafe { std::slice::from_raw_parts(table.as_ptr().cast(), table.len() * 4) };
        let count = table.first().copied().unwrap_or(0) as usize;
        for row in bytes.get(4..).unwrap_or_default().chunks_exact(row_size).take(count) {
            // The port is in network byte order in the low two bytes.
            ports.insert(u16::from_be_bytes([row[port_offset], row[port_offset + 1]]));
        }
    }
    ports
}

/// The first port from `first` where `width` consecutive ports are free.
pub fn find_free_port(first: u16, step: u16, width: u16) -> Result<u16> {
    let used = ports_in_use();
    let free = |port: u16| !used.contains(&port) && TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok();
    (first..first.saturating_add(2000))
        .step_by(step.max(1).into())
        .find(|&port| (port..port + width).all(free))
        .ok_or_else(|| {
            Error::advise("No free local network port was found.", "Close other emulators or restart the PC.")
        })
}
