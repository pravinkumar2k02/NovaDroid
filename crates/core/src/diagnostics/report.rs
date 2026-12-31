//! Readiness checks for this PC and folder, and a support bundle the user can review.

use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use chrono::Local;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::{Check, CheckState};
use crate::hardware::{HostInfo, VirtualizationState, describe_virtualization, windows_build};
use crate::paths::PortableLayout;
use crate::runtime::SystemImage;
use crate::win::{computer_name, user_name, user_profile};
use crate::{Result, text};

const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

pub fn checks(layout: &PortableLayout, host: &HostInfo) -> Vec<Check> {
    let images = SystemImage::scan(layout);
    let installed = |file: PathBuf| {
        let found = file.is_file();
        (found, if found { "Installed" } else { "Not downloaded yet" })
    };
    let engine = installed(layout.emulator_exe());
    let adb = installed(layout.adb_exe());
    let helper = layout.helper_jar().is_file();
    let gb = |mb: i64| text::short(mb as f64 / 1024.0);

    let mut checks = vec![
        Check::new(
            "Processor architecture",
            host.is_engine_supported(),
            if host.is_engine_supported() {
                format!("{}: {}", host.architecture.name(), host.cpu_name)
            } else {
                format!("{} is not supported by the engine.", host.architecture.name())
            },
        ),
        Check::new("Windows version", windows_build() >= 17763, host.windows_version.clone()),
        Check::new(
            "Hardware virtualization",
            host.virtualization == VirtualizationState::Available,
            describe_virtualization(host.virtualization),
        ),
        Check::new(
            "Memory",
            host.total_ram_mb >= 7600,
            format!("{} GB installed, {} GB free", gb(host.total_ram_mb), gb(host.available_ram_mb)),
        ),
        Check::new(
            "Free disk space",
            host.free_disk_gb >= 4.0,
            format!("{:.1} GB free on the NovaDroid drive", host.free_disk_gb),
        ),
        Check::new(
            "Graphics adapter",
            !host.gpus.is_empty(),
            if host.gpus.is_empty() {
                "None reported; software rendering will be used.".to_string()
            } else {
                host.gpus.join(", ")
            },
        ),
        Check::new("Android engine", engine.0, engine.1),
        Check::new("Android debug bridge", adb.0, adb.1),
        Check::new(
            "System images",
            !images.is_empty(),
            if images.is_empty() {
                "None downloaded yet".to_string()
            } else {
                images.iter().map(SystemImage::display_name).collect::<Vec<_>>().join(", ")
            },
        ),
        Check::new(
            "Guest helper",
            helper,
            if helper { "assets\\nova-helper.jar" } else { "assets\\nova-helper.jar is missing" },
        ),
    ];

    let warnings = layout.location_warnings();
    checks.push(Check::new(
        "Folder location",
        warnings.is_empty(),
        if warnings.is_empty() { "No problems found".to_string() } else { warnings.join(" ") },
    ));
    checks
}

pub fn summary(layout: &PortableLayout, host: &HostInfo, app_version: &str) -> String {
    let mut lines = vec![
        format!("NovaDroid {app_version}"),
        format!("Generated {}", text::iso(Local::now().fixed_offset())),
        format!("{}, {}", host.windows_version, host.architecture.name()),
        String::new(),
    ];
    for check in checks(layout, host) {
        let mark = if check.state == CheckState::Pass { "ok" } else { "!!" };
        lines.push(format!("[{mark}] {}: {}", check.name, check.detail));
    }
    lines.iter().map(|line| format!("{line}\r\n")).collect()
}

fn replace_ignore_case(text: &str, needle: &str, replacement: &str) -> String {
    let needle: Vec<char> = needle.chars().flat_map(char::to_uppercase).collect();
    if needle.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        // How many bytes of `rest` spell the needle, if it starts here.
        let mut wanted = needle.iter().copied().peekable();
        let mut length = 0;
        for c in rest.chars() {
            if wanted.peek().is_none() || !c.to_uppercase().all(|u| wanted.next_if_eq(&u).is_some()) {
                break;
            }
            length += c.len_utf8();
        }
        if wanted.peek().is_none() {
            out.push_str(replacement);
            rest = &rest[length..];
        } else {
            let mut chars = rest.chars();
            out.extend(chars.next());
            rest = chars.as_str();
        }
    }
    out
}

/// Removes the Windows account and computer names before a file leaves the folder.
pub fn redact(text: &str, user_profile: &str, user_name: &str, machine_name: &str) -> String {
    let mut text = text.to_string();
    if user_profile.len() > 3 {
        for form in [user_profile.to_string(), user_profile.replace('\\', "\\\\"), user_profile.replace('\\', "/")] {
            text = replace_ignore_case(&text, &form, "%USERPROFILE%");
        }
    }
    // Very short names would match inside ordinary words.
    if user_name.chars().count() >= 4 {
        text = replace_ignore_case(&text, user_name, "<user>");
    }
    if machine_name.chars().count() >= 4 {
        text = replace_ignore_case(&text, machine_name, "<computer>");
    }
    text
}

fn read_end(file: &Path) -> std::io::Result<String> {
    // The engine may still be writing its log.
    let mut stream = File::open(file)?;
    if stream.metadata()?.len() > MAX_FILE_BYTES {
        stream.seek(SeekFrom::End(-(MAX_FILE_BYTES as i64)))?;
    }
    let mut bytes = Vec::new();
    stream.take(MAX_FILE_BYTES).read_to_end(&mut bytes)?;
    let content = String::from_utf8_lossy(&bytes);
    Ok(content.strip_prefix('\u{feff}').unwrap_or(&content).to_string())
}

/// Zips the logs, crash reports and settings. No Android data, APKs or screenshots are included.
pub fn export(layout: &PortableLayout, host: &HostInfo, app_version: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(layout.data_dir())?;
    let target = layout.data_dir().join(format!("novadroid-diagnostics-{}.zip", Local::now().format("%Y%m%d-%H%M%S")));
    let (profile, user, machine) = (user_profile(), user_name(), computer_name());

    let mut zip = ZipWriter::new(File::create_new(&target)?);
    let mut add = |name: String, content: &str| -> Result<()> {
        zip.start_file(name, SimpleFileOptions::default())?;
        zip.write_all(redact(content, &profile, &user, &machine).as_bytes())?;
        Ok(())
    };

    add("system.txt".into(), &summary(layout, host, app_version))?;
    for (folder, prefix) in
        [(layout.logs_dir(), "logs/"), (layout.crash_dir(), "logs/crashes/"), (layout.config_dir(), "config/")]
    {
        let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_file())
            .collect();
        files.sort();
        for file in files {
            let name = format!("{prefix}{}", file.file_name().unwrap_or_default().to_string_lossy());
            match read_end(&file) {
                Ok(content) => add(name, &content)?,
                Err(error) => add(format!("{name}.unreadable.txt"), &error.to_string())?,
            }
        }
    }
    zip.finish()?;
    Ok(target)
}
