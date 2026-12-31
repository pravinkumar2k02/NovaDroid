//! Copy files between Windows and Android's shared storage, and see where the space goes.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Local;
use eframe::egui::{self, RichText, Ui};
use nova_core::emulation::{EmulatorSession, EmulatorState};
use nova_core::guest::{DEFAULT_FOLDER, FileSharing, ROOT_FOLDER, RemoteFile, StorageInfo};
use nova_core::paths::PortableLayout;
use nova_core::{CancellationToken, log, text, win};

use crate::app::NovaApp;
use crate::context::Ctx;
use crate::widgets;

const SHOWN: usize = 300;

#[derive(Default)]
enum Storage {
    #[default]
    NotRunning,
    Measuring,
    Known {
        report: Option<StorageInfo>,
        largest: Vec<(String, i64)>,
    },
    Failed(String),
}

#[derive(Default)]
pub struct FilesPage {
    current: Option<String>,
    path: String,
    status: String,
    entries: Vec<RemoteFile>,
    android: Storage,
    folders: Vec<(&'static str, i64)>,
    loaded_for: Option<Arc<EmulatorSession>>,
    loading: bool,
}

fn sharing(ctx: &Ctx) -> Option<FileSharing> {
    let session = ctx.services.current().filter(|s| s.state() == EmulatorState::Running)?;
    session.adb().map(FileSharing::new)
}

/// Bytes in a folder, skipping whatever cannot be read.
fn size_of(folder: &Path) -> i64 {
    let Ok(entries) = std::fs::read_dir(folder) else { return 0 };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => size_of(&entry.path()),
            _ => entry.metadata().map_or(0, |m| m.len() as i64),
        })
        .sum()
}

fn folder_sizes(layout: &PortableLayout) -> Vec<(&'static str, i64)> {
    [
        ("Android engine", layout.runtime_dir()),
        ("System images", layout.system_images_dir()),
        ("Instances (apps and files)", layout.avd_home()),
        ("Backups", layout.backups_dir()),
        ("Screenshots", layout.screenshots_dir()),
        ("Downloads in progress", layout.downloads_dir()),
        ("Logs", layout.logs_dir()),
    ]
    .into_iter()
    .map(|(name, path)| (name, size_of(&path)))
    .collect()
}

impl FilesPage {
    fn folder(&self) -> String {
        self.current.clone().unwrap_or_else(|| DEFAULT_FOLDER.into())
    }

    pub fn activated(&mut self, ctx: &mut Ctx) {
        let session = ctx.services.current();
        if sharing(ctx).is_none() {
            self.loaded_for = None;
            self.entries.clear();
            self.android = Storage::NotRunning;
            self.path.clear();
            self.status = "Start Android to browse its files.".into();
        } else if let Some(session) = session {
            if !self.loaded_for.as_ref().is_some_and(|s| Arc::ptr_eq(s, &session)) {
                self.loaded_for = Some(session);
                self.list(ctx);
                self.storage(ctx);
            }
        }
        let layout = ctx.services.layout.clone();
        ctx.tasks.blocking(move || folder_sizes(&layout), |app: &mut NovaApp, sizes| app.pages.files.folders = sizes);
    }

    fn list(&mut self, ctx: &mut Ctx) {
        if self.loading {
            return;
        }
        let Some(sharing) = sharing(ctx) else { return };
        self.loading = true;
        let folder = self.folder();
        self.path = folder.clone();
        self.status = "Reading…".into();
        ctx.tasks.spawn(async move { sharing.list(&folder).await }, |app: &mut NovaApp, result| {
            let page = &mut app.pages.files;
            page.loading = false;
            match result {
                Ok(mut entries) => {
                    let total = entries.len();
                    entries.truncate(SHOWN);
                    page.entries = entries;
                    page.status = if total == 0 {
                        "This folder is empty.".into()
                    } else if total > SHOWN {
                        format!("Showing {SHOWN} of {total} items.")
                    } else {
                        String::new()
                    };
                }
                Err(error) => {
                    log::warn_with("files", "Listing failed", error.detail());
                    page.entries.clear();
                    page.status = error.message();
                }
            }
        });
    }

    fn storage(&mut self, ctx: &mut Ctx) {
        let Some(manager) = ctx.services.apps_for(ctx.services.current().as_ref()) else { return };
        self.android = Storage::Measuring;
        ctx.tasks.spawn(
            async move {
                let report = manager.storage(&CancellationToken::new()).await?;
                let apps = manager.list().await?;
                Ok::<_, nova_core::Error>((report, apps))
            },
            |app: &mut NovaApp, result| {
                app.pages.files.android = match result {
                    Ok((report, mut apps)) => {
                        apps.retain(|a| a.total_bytes > 0);
                        apps.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));
                        let largest = apps.into_iter().take(10).map(|a| (a.label, a.total_bytes)).collect();
                        Storage::Known { report, largest }
                    }
                    Err(error) => {
                        log::warn_with("files", "Storage could not be measured", error.detail());
                        Storage::Failed(error.message())
                    }
                };
            },
        );
    }

    fn send(&mut self, ctx: &mut Ctx) {
        if sharing(ctx).is_none() {
            return;
        }
        ctx.pick_files("Choose files to copy to Android", None, |app, files| {
            let Some(sharing) = sharing(&app.ctx) else { return };
            let folder = app.pages.files.folder();
            app.pages.files.status = format!("Copying {} file(s)…", files.len());
            app.ctx.guard(async move { sharing.send(&files, &folder).await }, |app, ()| {
                app.pages.files.list(&mut app.ctx);
                app.pages.files.storage(&mut app.ctx);
            });
        });
    }

    fn receive(&mut self, ctx: &mut Ctx, entry: RemoteFile) {
        if sharing(ctx).is_none() {
            return;
        }
        let shared = ctx.services.layout.shared_dir();
        if let Err(error) = std::fs::create_dir_all(&shared) {
            ctx.report(error.into());
            return;
        }
        let picking = ctx.file_dialog(&format!("Save {} to", entry.name)).set_directory(&shared).pick_folder();
        ctx.tasks.spawn(picking, move |app: &mut NovaApp, folder| {
            let Some(folder) = folder else { return };
            let destination: PathBuf = folder.path().to_path_buf();
            if destination.join(&entry.name).is_file() {
                let message = format!("{} already exists in that folder.", entry.name);
                app.ctx.confirm("Replace the file?", &message, "Replace", move |app| copy(app, entry, destination));
            } else {
                copy(app, entry, destination);
            }
        });
    }

    pub fn ui(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        let subtitle = "Android's shared storage (/sdcard). Windows files are only visible to Android if you copy \
                        them across.";
        widgets::page(ui, "File sharing", Some(subtitle), |ui| {
            self.browser(ctx, ui);
            self.android_storage(ui);
            self.folder_space(ctx, ui);
        });
    }

    fn browser(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        widgets::card(ui, 10.0, |ui| {
            widgets::wrap(ui, |ui| {
                if widgets::button(ui, "Up") {
                    let folder = self.folder();
                    if folder != ROOT_FOLDER {
                        let parent = folder.rsplit_once('/').map_or(ROOT_FOLDER, |(parent, _)| parent);
                        self.current = Some(parent.to_string());
                        self.list(ctx);
                    }
                }
                if widgets::button(ui, "Refresh") {
                    self.list(ctx);
                }
                if widgets::accent_button(ui, "Send files to this folder…") {
                    self.send(ctx);
                }
                if widgets::button(ui, "Open Windows shared folder") {
                    ctx.open_folder(&ctx.services.layout.shared_dir());
                }
            });
            if !self.path.is_empty() {
                widgets::strong(ui, &self.path);
            }
            if !self.status.is_empty() {
                widgets::muted(ui, &self.status);
            }
            let (mut open, mut save) = (None, None);
            widgets::column(ui, 4.0, |ui| {
                for entry in &self.entries {
                    ui.push_id(&entry.path, |ui| {
                        widgets::split_row(
                            ui,
                            |ui| {
                                if widgets::button(ui, "Save to Windows…") {
                                    save = Some(entry.clone());
                                }
                            },
                            |ui| {
                                if entry.is_directory {
                                    if widgets::button(ui, &format!("📁 {}", entry.name)) {
                                        open = Some(entry.path.clone());
                                    }
                                } else {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        ui.add(egui::Label::new(RichText::new(&entry.name)).truncate());
                                        let when = win::short_date_time(entry.modified.with_timezone(&Local));
                                        widgets::muted(ui, &format!("{} · {when}", text::size(entry.size)));
                                    });
                                }
                            },
                        );
                    });
                }
            });
            if let Some(folder) = open {
                self.current = Some(folder);
                self.list(ctx);
            }
            if let Some(entry) = save {
                self.receive(ctx, entry);
            }
        });
    }

    fn android_storage(&self, ui: &mut Ui) {
        widgets::card(ui, 8.0, |ui| {
            widgets::heading(ui, "Android storage");
            widgets::column(ui, 4.0, |ui| match &self.android {
                Storage::NotRunning => widgets::muted(ui, "Start Android to see its storage."),
                Storage::Measuring => widgets::muted(ui, "Measuring…"),
                Storage::Failed(message) => widgets::muted(ui, message),
                Storage::Known { report, largest } => {
                    if let Some(report) = report {
                        widgets::body(
                            ui,
                            &format!(
                                "{} used of {} · {} free",
                                text::size(report.used_bytes),
                                text::size(report.total_bytes),
                                text::size(report.free_bytes)
                            ),
                        );
                        let fraction = report.used_bytes as f64 / report.total_bytes.max(1) as f64;
                        widgets::progress_bar(ui, fraction, ui.available_width());
                    }
                    if !largest.is_empty() {
                        widgets::muted(
                            ui,
                            "Largest apps (program plus data). Uninstall them on the Installed apps page.",
                        );
                    }
                    for (label, bytes) in largest {
                        widgets::body(ui, &format!("{label}: {}", text::size(*bytes)));
                    }
                }
            });
        });
    }

    fn folder_space(&self, ctx: &mut Ctx, ui: &mut Ui) {
        widgets::card(ui, 8.0, |ui| {
            widgets::heading(ui, "Space used by the NovaDroid folder");
            widgets::column(ui, 4.0, |ui| {
                if self.folders.is_empty() {
                    return;
                }
                for (name, bytes) in &self.folders {
                    widgets::body(ui, &format!("{name}: {}", text::size(*bytes)));
                }
                widgets::muted(ui, &format!("Total: {}", text::size(self.folders.iter().map(|f| f.1).sum())));
                if widgets::button(ui, "Open NovaDroid folder") {
                    ctx.open_folder(ctx.services.layout.root());
                }
            });
        });
    }
}

fn copy(app: &mut NovaApp, entry: RemoteFile, destination: PathBuf) {
    let Some(sharing) = sharing(&app.ctx) else { return };
    app.pages.files.status = format!("Copying {}…", entry.name);
    let (source, target) = (entry.path.clone(), destination.clone());
    app.ctx.guard(async move { sharing.receive(&source, &target).await }, move |app, ()| {
        app.pages.files.status = format!("Saved {} to {}", entry.name, destination.display());
    });
}
