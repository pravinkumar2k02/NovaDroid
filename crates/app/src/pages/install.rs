//! Pick or drop APK files and see exactly what Android said about each one.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::{self, FontId, RichText, Ui};
use nova_core::emulation::EmulatorState;
use nova_core::guest::{AppInfo, AppManager, InstallResult};
use nova_core::{CancellationToken, log};

use crate::app::{NovaApp, PageId};
use crate::context::Ctx;
use crate::theme::{self, palette};
use crate::widgets;

struct Job {
    id: u64,
    files: Vec<PathBuf>,
    /// What the installer is doing, updated from its thread.
    stage: Arc<Mutex<Option<String>>>,
    running: bool,
    result: Option<InstallResult>,
}

#[derive(Default)]
pub struct InstallPage {
    /// Newest first.
    jobs: Vec<Job>,
    queue: VecDeque<u64>,
    next_id: u64,
    working: bool,
    together: bool,
    hint: String,
}

impl InstallPage {
    pub fn activated(&mut self, ctx: &mut Ctx) {
        self.hint = match ctx.services.current().filter(|s| s.state() == EmulatorState::Running) {
            Some(session) => {
                let instance = session.instance();
                let name = ctx.services.instances.find(&instance.id).map_or(instance.name, |i| i.name.clone());
                let image = session.image();
                format!("Installing into {name} ({}, {}).", image.display_name(), image.abis.join(", "))
            }
            None if !self.queue.is_empty() => "Waiting for Android to start. Press the power button.".into(),
            None => "Start Android first; files chosen now wait until it is ready.".into(),
        };
        self.run(ctx);
    }

    pub fn enqueue(&mut self, ctx: &mut Ctx, files: Vec<PathBuf>) {
        // Several ordinary APKs are separate apps unless the user says they belong together.
        let groups: Vec<Vec<PathBuf>> = if self.together && files.len() > 1 {
            vec![files]
        } else {
            files.into_iter().map(|file| vec![file]).collect()
        };
        for files in groups {
            self.next_id += 1;
            let job = Job { id: self.next_id, files, stage: Default::default(), running: false, result: None };
            self.jobs.insert(0, job);
            self.queue.push_back(self.next_id);
        }
        self.activated(ctx);
    }

    /// Installs the next waiting job, one at a time, while Android is running.
    fn run(&mut self, ctx: &mut Ctx) {
        if self.working || self.queue.is_empty() {
            return;
        }
        let Some(manager) = ctx.services.apps_for(ctx.services.current().as_ref()) else { return };
        let Some(id) = self.queue.pop_front() else { return };
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else { return };

        job.running = true;
        self.working = true;
        let files = job.files.clone();
        let stage = job.stage.clone();
        let egui = ctx.egui.clone();
        ctx.tasks.spawn(
            async move {
                let report = move |text: &str| {
                    *stage.lock().unwrap_or_else(PoisonError::into_inner) = Some(format!("{text}…"));
                    egui.request_repaint();
                };
                manager.install(&files, &report, &CancellationToken::new()).await
            },
            move |app: &mut NovaApp, outcome| {
                let result = outcome.unwrap_or_else(|error| {
                    log::error_with("apps", "Installation failed unexpectedly", error.detail());
                    InstallResult {
                        success: false,
                        title: "Installation failed".into(),
                        detail: error.message(),
                        package_name: None,
                    }
                });
                let page = &mut app.pages.install;
                page.working = false;
                if let Some(job) = page.jobs.iter_mut().find(|j| j.id == id) {
                    job.running = false;
                    job.result = Some(result);
                }
                page.run(&mut app.ctx);
            },
        );
    }

    pub fn ui(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        let subtitle = "Only install apps from sources you trust. Bundles (.apks, .xapk, .apkm) are supported; \
                        apps that need Google services require a Google image.";
        widgets::page(ui, "Install APK", Some(subtitle), |ui| {
            drop_area(ctx, ui);
            widgets::checkbox(ui, &mut self.together, "Selected files are parts of one app (split APKs)");
            if !self.hint.is_empty() {
                widgets::muted(ui, &self.hint);
            }
            widgets::column(ui, 8.0, |ui| {
                for job in &self.jobs {
                    ui.push_id(job.id, |ui| show_job(ctx, ui, job));
                }
            });
        });
    }
}

fn drop_area(ctx: &mut Ctx, ui: &mut Ui) {
    let colors = palette(ui);
    egui::Frame::new()
        .fill(colors.card)
        .stroke(egui::Stroke::new(1.0, colors.stroke))
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(24, 34))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.label(RichText::new("Drop .apk files anywhere on this window").font(FontId::proportional(16.0)));
                if widgets::accent_button(ui, "Choose APK files…") {
                    ctx.pick_files(
                        "Choose Android apps",
                        Some(("Android packages", &["apk", "apks", "xapk", "apkm"])),
                        |app, files| app.ctx.requests.push_back(crate::context::Request::ShowInstall(files)),
                    );
                }
            });
        });
}

fn show_job(ctx: &mut Ctx, ui: &mut Ui, job: &Job) {
    let colors = palette(ui);
    let name =
        job.files.iter().map(|f| f.file_name().unwrap_or_default().to_string_lossy()).collect::<Vec<_>>().join(", ");
    widgets::card(ui, 8.0, |ui| {
        ui.add(egui::Label::new(RichText::new(name).family(theme::semibold())).wrap());
        if job.running {
            widgets::busy_bar(ui, ui.available_width());
        }
        match &job.result {
            Some(result) => {
                let mark = if result.success { "✓" } else { "✗" };
                let color = if result.success { colors.good } else { colors.bad };
                widgets::colored(ui, &format!("{mark} {}. {}", result.title, result.detail), color);
                if let (true, Some(package)) = (result.success, &result.package_name) {
                    if widgets::accent_button(ui, "Open app") {
                        open(ctx, package.clone());
                    }
                }
            }
            None => {
                let stage = job.stage.lock().unwrap_or_else(PoisonError::into_inner).clone();
                widgets::body(ui, stage.as_deref().unwrap_or("Waiting"));
            }
        }
    });
}

fn open(ctx: &mut Ctx, package: String) {
    let Some(manager): Option<AppManager> = ctx.services.apps_for(ctx.services.current().as_ref()) else { return };
    ctx.guard(
        async move {
            let app = manager.list().await?.into_iter().find(|a| a.package == package).unwrap_or_else(|| AppInfo {
                package: package.clone(),
                label: package.clone(),
                ..Default::default()
            });
            manager.launch(&app).await
        },
        |app, ()| app.ctx.navigate(PageId::Home),
    );
}
