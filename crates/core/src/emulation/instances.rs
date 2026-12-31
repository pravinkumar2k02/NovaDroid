//! Creates, deletes, backs up and restores Android instances. Each has its own data folder.

use std::fs::File;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Datelike as _, Local, TimeZone as _, Timelike as _};
use tokio_util::sync::CancellationToken;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::config::{ConfigStore, InstanceConfig};
use crate::paths::PortableLayout;
use crate::{Error, Result, log};

const MARKER: &str = "novadroid-backup.txt";

pub struct InstanceManager {
    layout: PortableLayout,
    store: ConfigStore,
    instances: Vec<InstanceConfig>,
}

// Ids become folder names and command line arguments, so only a safe alphabet is allowed.
pub fn is_valid_id(id: &str) -> bool {
    (1..=40).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

impl InstanceManager {
    pub fn new(layout: PortableLayout, store: ConfigStore) -> Self {
        let mut instances = store.load_instances();
        instances.retain(|i| is_valid_id(&i.id));
        Self { layout, store, instances }
    }

    pub fn instances(&self) -> &[InstanceConfig] {
        &self.instances
    }

    pub fn find(&self, id: &str) -> Option<&InstanceConfig> {
        self.instances.iter().find(|i| i.id == id)
    }

    /// Changes to an instance are kept once `save` is called.
    pub fn find_mut(&mut self, id: &str) -> Option<&mut InstanceConfig> {
        self.instances.iter_mut().find(|i| i.id == id)
    }

    pub fn save(&self) -> Result<()> {
        self.store.save_instances(&self.instances)
    }

    pub fn create(&mut self, name: &str, image_id: &str, storage_gb: i32) -> Result<InstanceConfig> {
        let name = match name.trim() {
            "" => "Android",
            name => name,
        };
        let id = (1..)
            .map(|number| format!("nova{number}"))
            .find(|id| self.find(id).is_none() && !self.layout.avd_dir(id).is_dir())
            .expect("an unused number");

        let instance = InstanceConfig {
            id,
            name: name.into(),
            image_id: image_id.into(),
            storage_gb,
            ..InstanceConfig::default()
        };
        self.instances.push(instance.clone());
        self.save()?;
        log::info("instances", format!("Created {} '{name}' from {image_id}", instance.id));
        Ok(instance)
    }

    pub fn delete(&mut self, id: &str) -> Result<()> {
        if !is_valid_id(id) {
            return Err(Error::new("Invalid instance id."));
        }
        let directory = self.layout.avd_dir(id);
        if directory.is_dir() {
            std::fs::remove_dir_all(&directory)?;
        }
        let ini = self.layout.avd_ini(id);
        if ini.is_file() {
            std::fs::remove_file(ini)?;
        }
        self.instances.retain(|i| i.id != id);
        self.save()?;
        log::info("instances", format!("Deleted {id}"));
        Ok(())
    }

    pub fn has_data(&self, instance: &InstanceConfig) -> bool {
        self.layout.avd_dir(&instance.id).join("userdata-qemu.img").is_file()
    }

    pub fn disk_usage_bytes(&self, instance: &InstanceConfig) -> i64 {
        files_under(&self.layout.avd_dir(&instance.id))
            .iter()
            .filter_map(|file| std::fs::metadata(file).ok())
            .map(|m| m.len() as i64)
            .sum()
    }

    /// Zips a stopped instance. The archive is written to a temporary name until complete.
    pub fn backup(
        &self,
        instance: &InstanceConfig,
    ) -> Result<impl FnOnce(&(dyn Fn(f64) + Send + Sync), &CancellationToken) -> Result<PathBuf> + Send + 'static> {
        if !self.has_data(instance) {
            return Err(Error::advise("This instance has no data to back up yet.", "Start it once first."));
        }
        self.ensure_not_in_use(instance)?;
        std::fs::create_dir_all(self.layout.backups_dir())?;
        let source = self.layout.avd_dir(&instance.id);
        let target = self.layout.backups_dir().join(format!(
            "{}-{}.novabackup",
            instance.id,
            Local::now().format("%Y%m%d-%H%M%S")
        ));
        let instance = instance.clone();

        // The copying takes minutes, so it runs apart from the list of instances.
        Ok(move |progress: &(dyn Fn(f64) + Send + Sync), ct: &CancellationToken| {
            let mut temporary = target.clone().into_os_string();
            temporary.push(".part");
            let temporary = PathBuf::from(temporary);
            let written = write_backup(&source, &temporary, &instance.image_id, progress, ct)
                .and_then(|()| Ok(std::fs::rename(&temporary, &target)?));
            if temporary.is_file() {
                let _ = std::fs::remove_file(&temporary);
            }
            written?;
            log::info(
                "instances",
                format!("Backed up {} to {}", instance.id, target.file_name().unwrap_or_default().to_string_lossy()),
            );
            Ok(target)
        })
    }

    /// Restores a backup. The current data is only removed after the archive has been unpacked completely.
    pub fn restore(
        &self,
        instance: &InstanceConfig,
        backup_file: &Path,
    ) -> Result<impl FnOnce(&CancellationToken) -> Result<()> + Send + 'static> {
        self.ensure_not_in_use(instance)?;
        let target = self.layout.avd_dir(&instance.id);
        let instance = instance.clone();
        let backup_file = backup_file.to_path_buf();

        Ok(move |ct: &CancellationToken| {
            let sibling = |suffix: &str| {
                let mut path = target.clone().into_os_string();
                path.push(suffix);
                PathBuf::from(path)
            };
            let staging = sibling(".restore");
            let previous = sibling(".previous");
            unpack_backup(&backup_file, &staging, &instance.image_id, ct)?;

            if previous.is_dir() {
                std::fs::remove_dir_all(&previous)?;
            }
            if target.is_dir() {
                std::fs::rename(&target, &previous)?;
            }
            if let Err(error) = std::fs::rename(&staging, &target) {
                if previous.is_dir() {
                    std::fs::rename(&previous, &target)?;
                }
                return Err(error.into());
            }
            if previous.is_dir() {
                std::fs::remove_dir_all(&previous)?;
            }
            log::info(
                "instances",
                format!(
                    "Restored {} from {}",
                    instance.id,
                    backup_file.file_name().unwrap_or_default().to_string_lossy()
                ),
            );
            Ok(())
        })
    }

    fn ensure_not_in_use(&self, instance: &InstanceConfig) -> Result<()> {
        let disk = self.layout.avd_dir(&instance.id).join("userdata-qemu.img.qcow2");
        if !disk.is_file() {
            return Ok(());
        }
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(disk)
            .map(drop)
            .map_err(|e| Error::caused("Stop this instance first.", None, e))
    }
}

fn files_under(folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![folder.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(entry.path()),
                Ok(_) => files.push(entry.path()),
                Err(_) => {}
            }
        }
    }
    files.sort();
    files
}

/// The file's own date, in local time as the zip format expects, so that a restore can put it back.
fn zip_time(file: &Path) -> Option<zip::DateTime> {
    let modified: DateTime<Local> = std::fs::metadata(file).ok()?.modified().ok()?.into();
    zip::DateTime::from_date_and_time(
        modified.year().try_into().ok()?,
        modified.month() as u8,
        modified.day() as u8,
        modified.hour() as u8,
        modified.minute() as u8,
        modified.second() as u8,
    )
    .ok()
}

fn file_time(time: zip::DateTime) -> Option<SystemTime> {
    let (year, month, day) = (time.year().into(), time.month().into(), time.day().into());
    let (hour, minute, second) = (time.hour().into(), time.minute().into(), time.second().into());
    Local.with_ymd_and_hms(year, month, day, hour, minute, second).earliest().map(SystemTime::from)
}

fn write_backup(
    source: &Path,
    temporary: &Path,
    image_id: &str,
    progress: &(dyn Fn(f64) + Send + Sync),
    ct: &CancellationToken,
) -> Result<()> {
    let files: Vec<PathBuf> = files_under(source)
        .into_iter()
        .filter(|f| !f.to_string_lossy().to_ascii_lowercase().contains(".lock"))
        .collect();
    let size = |file: &Path| std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
    let total = files.iter().map(|f| size(f)).sum::<u64>().max(1);

    let mut zip = ZipWriter::new(std::io::BufWriter::new(File::create_new(temporary)?));
    let fastest =
        SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).compression_level(Some(1));
    let mut done = 0u64;
    for file in &files {
        if ct.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let relative = file.strip_prefix(source).map_err(|e| Error::Other(e.to_string()))?;
        let name = relative.to_string_lossy().replace('\\', "/");
        // Disk images pass 4 GB, which needs the large-file form of the zip format.
        let mut options = fastest.large_file(size(file) >= u32::MAX.into());
        if let Some(time) = zip_time(file) {
            options = options.last_modified_time(time);
        }
        zip.start_file(name, options)?;
        std::io::copy(&mut File::open(file)?, &mut zip)?;
        done += size(file);
        progress(done as f64 / total as f64);
    }
    zip.start_file(MARKER, fastest)?;
    zip.write_all(format!("{image_id}\r\n").as_bytes())?;
    zip.finish()?.flush()?;
    Ok(())
}

fn unpack_backup(backup: &Path, staging: &Path, image_id: &str, ct: &CancellationToken) -> Result<()> {
    let mut zip = ZipArchive::new(BufReader::new(File::open(backup)?))?;
    {
        let marker = zip.by_name(MARKER).map_err(|_| Error::new("This file is not a NovaDroid backup."))?;
        let mut line = String::new();
        BufReader::new(marker).read_line(&mut line)?;
        let made_with = line.trim_start_matches('\u{feff}').trim();
        if made_with != image_id {
            return Err(Error::advise(
                "The backup was made with a different Android image.",
                format!("Create an instance using {made_with} and restore into that one."),
            ));
        }
    }

    if staging.is_dir() {
        std::fs::remove_dir_all(staging)?;
    }
    std::fs::create_dir_all(staging)?;
    for index in 0..zip.len() {
        if ct.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut entry = zip.by_index(index)?;
        // Entries that would land outside the destination folder are refused.
        let relative = entry.enclosed_name().ok_or_else(|| {
            let name = String::from_utf8_lossy(entry.name_raw()).into_owned();
            Error::new(format!("The archive contains an unsafe path: {name}"))
        })?;
        if relative == Path::new(MARKER) {
            continue;
        }
        let target = staging.join(relative);
        if entry.is_dir() {
            std::fs::create_dir_all(target)?;
            continue;
        }
        if let Some(folder) = target.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let modified = entry.last_modified().and_then(file_time);
        let mut file = File::create(target)?;
        std::io::copy(&mut entry, &mut file)?;
        if let Some(modified) = modified {
            // The data is back either way; a date that cannot be set is not worth failing for.
            let _ = file.set_modified(modified);
        }
    }
    Ok(())
}
