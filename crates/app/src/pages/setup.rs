//! First run: check the PC, pick an Android image, read and accept Google's licence, download.
//! Opening the page reads Google's list of versions; nothing is downloaded until the user asks.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use eframe::egui::{self, Ui};
use nova_core::hardware::{describe_virtualization, recommend};
use nova_core::runtime::{
    self, InstallProgress, InstallStage, LicenseText, RuntimeInstaller, RuntimePackage, accept, is_accepted,
    required_disk_bytes,
};
use nova_core::{CancellationToken, Error, log, text, win};

use crate::app::{NovaApp, PageId};
use crate::context::Ctx;
use crate::services::Services;
use crate::theme::palette;
use crate::widgets;

const LICENCE_NOTE: &str = "NovaDroid does not include the Android engine or Android itself. Your PC downloads them \
directly from Google, under Google's licence terms (some Android versions have their own). Read them: the Android SDK \
licence grants use of these files for developing applications for compatible implementations of Android, and does not \
allow passing them on to others.";

#[derive(Default)]
pub struct SetupPage {
    image_id: String,
    licenses: Vec<LicenseText>,
    license_text: String,
    accept: bool,
    status: String,
    list_status: String,
    user_chose: bool,
    list_checked: Option<Instant>,
    /// The download that is running.
    work: Option<CancellationToken>,
    progress: Arc<Mutex<Option<InstallProgress>>>,
    fetching_license: bool,
    installed: HashSet<String>,
    missing: Vec<RuntimePackage>,
}

/// Something already downloaded, otherwise the newest version that comes as plain Android.
fn default_image_id(services: &Services) -> String {
    let images = &services.manifest.images;
    images
        .iter()
        .find(|i| i.is_installed(&services.layout))
        .or_else(|| images.iter().find(|i| i.id.contains(";default;")))
        .or_else(|| images.first())
        .map(|i| i.id.clone())
        .unwrap_or_default()
}

fn flavor_of(image_id: &str) -> &str {
    image_id.split(';').nth(2).unwrap_or_default()
}

impl SetupPage {
    fn chosen_version(&self, services: &Services) -> String {
        services.manifest.images.iter().find(|i| i.id == self.image_id).map(|i| i.version.clone()).unwrap_or_default()
    }

    /// Looks at the disk again: what is installed and what the choice still needs.
    fn recheck(&mut self, ctx: &Ctx) {
        let services = &ctx.services;
        if !services.manifest.images.iter().any(|i| i.id == self.image_id) {
            self.image_id = default_image_id(services);
        }
        self.installed = services
            .manifest
            .images
            .iter()
            .filter(|i| i.is_installed(&services.layout))
            .map(|i| i.id.clone())
            .collect();
        self.missing = services.manifest.missing(&services.layout, &self.image_id);
    }

    pub fn activated(&mut self, ctx: &mut Ctx) {
        if self.work.is_some() {
            return;
        }
        ctx.services.refresh_host();
        ctx.services.refresh_images();
        self.recheck(ctx);
        self.check_for_new_versions(ctx);
    }

    fn check_for_new_versions(&mut self, ctx: &mut Ctx) {
        if self.list_checked.is_some_and(|at| at.elapsed() < Duration::from_secs(3600)) {
            return;
        }
        self.list_checked = Some(Instant::now());
        self.list_status = "Checking Google for new Android versions…".into();
        let layout = ctx.services.layout.clone();
        let manifest = ctx.services.manifest.clone();
        ctx.tasks.spawn(
            async move {
                let installer = RuntimeInstaller::new(layout.clone(), manifest)?;
                let published = installer.fetch_images(&CancellationToken::new()).await?;
                runtime::save_cache(&layout, &published)?;
                Ok::<_, Error>(published)
            },
            |app: &mut NovaApp, result| {
                let page = &mut app.pages.setup;
                match result {
                    Ok(published) => {
                        app.ctx.services.manifest.add(&published);
                        page.list_status =
                            "This is Google's current list. New versions appear here when Google releases them.".into();
                        if page.work.is_some() {
                            return;
                        }
                        if !page.user_chose {
                            page.image_id = default_image_id(&app.ctx.services);
                        }
                        page.recheck(&app.ctx);
                    }
                    Err(error) => {
                        log::warn_with("setup", "The list of Android versions could not be refreshed", error.detail());
                        page.list_status =
                            "Google's list could not be reached, so the newest versions may be missing.".into();
                        page.list_checked = None;
                    }
                }
            },
        );
    }

    fn choose(&mut self, ctx: &Ctx, image_id: String) {
        self.user_chose = true;
        self.image_id = image_id;
        self.licenses.clear();
        self.license_text.clear();
        self.status.clear();
        self.accept = false;
        self.recheck(ctx);
    }

    fn show_license(&mut self, ctx: &mut Ctx) {
        self.fetching_license = true;
        self.status = "Fetching the licence from Google…".into();
        let layout = ctx.services.layout.clone();
        let manifest = ctx.services.manifest.clone();
        let missing = self.missing.clone();
        ctx.tasks.spawn(
            async move {
                RuntimeInstaller::new(layout, manifest)?.fetch_licenses(&missing, &CancellationToken::new()).await
            },
            |app: &mut NovaApp, result| {
                let page = &mut app.pages.setup;
                page.fetching_license = false;
                match result {
                    Ok(licenses) => {
                        page.license_text = licenses
                            .iter()
                            .map(|l| format!("[{}]\n\n{}", l.id, l.text))
                            .collect::<Vec<_>>()
                            .join("\n\n————\n\n");
                        page.accept = licenses.iter().all(|l| is_accepted(&app.ctx.services.settings, l));
                        page.licenses = licenses;
                        page.status.clear();
                    }
                    Err(error) => {
                        log::warn_with("setup", "The licence could not be fetched", error.detail());
                        page.status = error.full_message();
                    }
                }
            },
        );
    }

    fn install(&mut self, ctx: &mut Ctx) {
        let cancel = CancellationToken::new();
        self.work = Some(cancel.clone());
        *self.progress.lock().unwrap_or_else(PoisonError::into_inner) = None;
        if self.missing.is_empty() {
            ctx.tasks.post(|app| app.pages.setup.finish(&mut app.ctx, Ok(())));
            return;
        }

        for license in &self.licenses {
            accept(&mut ctx.services.settings, license);
        }
        ctx.save_settings();

        let latest = self.progress.clone();
        let egui = ctx.egui.clone();
        let sink: runtime::ProgressSink = Arc::new(move |progress| {
            *latest.lock().unwrap_or_else(PoisonError::into_inner) = Some(progress);
            egui.request_repaint();
        });
        let layout = ctx.services.layout.clone();
        let manifest = ctx.services.manifest.clone();
        let settings = ctx.services.settings.clone();
        let missing = self.missing.clone();
        let licenses = self.licenses.clone();
        ctx.tasks.spawn(
            async move {
                let installer = RuntimeInstaller::new(layout, manifest)?;
                installer.install(&missing, &settings, &licenses, Some(sink), &cancel).await
            },
            |app: &mut NovaApp, result| app.pages.setup.finish(&mut app.ctx, result),
        );
    }

    fn finish(&mut self, ctx: &mut Ctx, result: nova_core::Result<()>) {
        self.work = None;
        let outcome = result.and_then(|()| self.create_instance(ctx));
        match outcome {
            Ok(()) => {}
            Err(Error::Cancelled) => {
                self.status = "Cancelled. A partial download is kept and resumed next time.".into();
            }
            Err(error) => {
                log::error_with("setup", "Setup failed", error.detail());
                self.status = error.full_message();
            }
        }
        *self.progress.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.recheck(ctx);
    }

    fn create_instance(&mut self, ctx: &mut Ctx) -> nova_core::Result<()> {
        ctx.services.refresh_images();
        let existing = ctx.services.instances.instances().iter().find(|i| i.image_id == self.image_id);
        let id = match existing {
            Some(instance) => instance.id.clone(),
            None => {
                let image = ctx.services.images.iter().find(|i| i.id == self.image_id).ok_or_else(|| {
                    Error::advise("The downloaded image could not be read.", "Try the download again.")
                })?;
                let number = ctx.services.instances.instances().len() + 1;
                let name =
                    if number == 1 { image.display_name() } else { format!("{} {number}", image.display_name()) };
                ctx.services.instances.create(&name, &self.image_id, 8)?.id
            }
        };
        self.status = "Ready.".into();
        ctx.select(&id);
        ctx.navigate(PageId::Home);
        ctx.toast("Setup finished. Press 'Start Android'.");
        Ok(())
    }

    fn progress_text(progress: &InstallProgress) -> String {
        let what = match progress.stage {
            InstallStage::Downloading => {
                format!("Downloading {} of {}", text::size(progress.completed), text::size(progress.total))
            }
            InstallStage::Verifying => "Checking the download".into(),
            InstallStage::Extracting => "Unpacking".into(),
            InstallStage::Done => "Done".into(),
        };
        format!("Package {} of {}: {}. {what}.", progress.index + 1, progress.count, progress.package.name)
    }

    pub fn ui(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        widgets::page(ui, "Set up NovaDroid", Some("One download, kept entirely inside this folder."), |ui| {
            self.this_pc(ctx, ui);
            self.choose_android(ctx, ui);
            self.licence(ctx, ui);
            self.download(ctx, ui);
        });
    }

    fn this_pc(&self, ctx: &Ctx, ui: &mut Ui) {
        let host = &ctx.services.host;
        let warn = palette(ui).warn;
        widgets::card(ui, 8.0, |ui| {
            widgets::heading(ui, "1. This PC");
            widgets::column(ui, 4.0, |ui| {
                widgets::body(
                    ui,
                    &format!(
                        "{} ({} threads), {} GB RAM",
                        host.cpu_name,
                        host.logical_processors,
                        text::short(host.total_ram_mb as f64 / 1024.0)
                    ),
                );
                widgets::body(
                    ui,
                    &format!("{} · {} · {}", host.gpus.join(", "), host.windows_version, host.architecture.name()),
                );
                widgets::body(ui, &format!("{:.1} GB free on this drive", host.free_disk_gb));
                widgets::body(ui, describe_virtualization(host.virtualization));
                widgets::muted(ui, &format!("Recommended performance profile: {}", recommend(host).name()));
                if !host.is_engine_supported() {
                    widgets::colored(
                        ui,
                        "This processor architecture is not supported: Google's engine only runs on 64-bit Intel and AMD Windows.",
                        warn,
                    );
                }
                for warning in ctx.services.layout.location_warnings() {
                    widgets::colored(ui, &warning, warn);
                }
            });
        });
    }

    fn choose_android(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        let busy = self.work.is_some();
        let chosen = self.chosen_version(&ctx.services);
        let mut versions: Vec<String> = Vec::new();
        for image in &ctx.services.manifest.images {
            if !versions.contains(&image.version) {
                versions.push(image.version.clone());
            }
        }
        let labels: Vec<String> = versions
            .iter()
            .map(|version| {
                let installed = ctx
                    .services
                    .manifest
                    .images
                    .iter()
                    .any(|i| &i.version == version && self.installed.contains(&i.id));
                format!("Android {version}{}", if installed { "  (installed)" } else { "" })
            })
            .collect();
        let images: Vec<RuntimePackage> =
            ctx.services.manifest.images.iter().filter(|i| i.version == chosen).cloned().collect();

        widgets::card(ui, 10.0, |ui| {
            widgets::heading(ui, "2. Choose Android");
            let mut choice = None;
            ui.add_enabled_ui(!busy, |ui| {
                widgets::field(ui, "Android version", None, |ui| {
                    let selected = versions.iter().position(|v| *v == chosen);
                    if let Some(index) = widgets::combo(ui, "android-version", selected, &labels, "", 240.0) {
                        // Keep the same kind of image (AOSP, Google APIs, Google Play) when the version changes.
                        let flavor = flavor_of(&self.image_id);
                        let mut of_version =
                            ctx.services.manifest.images.iter().filter(|i| i.version == versions[index]);
                        choice = of_version
                            .clone()
                            .find(|i| flavor_of(&i.id) == flavor)
                            .or_else(|| of_version.next())
                            .map(|i| i.id.clone());
                    }
                });
                for image in &images {
                    let installed = self.installed.contains(&image.id);
                    let title = if installed {
                        format!("{}  (installed)", image.name)
                    } else {
                        format!("{}  ·  {} download", image.name, text::size(image.size))
                    };
                    ui.horizontal_top(|ui| {
                        if ui.add(egui::RadioButton::new(image.id == self.image_id, "")).clicked()
                            && image.id != self.image_id
                        {
                            choice = Some(image.id.clone());
                        }
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.set_max_width(700.0f32.min(ui.available_width()));
                            let title = egui::RichText::new(title).family(crate::theme::semibold());
                            if ui.add(egui::Label::new(title).wrap().sense(egui::Sense::click())).clicked()
                                && image.id != self.image_id
                            {
                                choice = Some(image.id.clone());
                            }
                            widgets::muted(ui, &image.description);
                        });
                    });
                }
            });
            widgets::muted(ui, &self.list_status);
            if let Some(image_id) = choice {
                self.choose(ctx, image_id);
            }
        });
    }

    fn licence(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        let busy = self.work.is_some();
        let nothing_to_download = self.missing.is_empty();
        widgets::card(ui, 10.0, |ui| {
            widgets::heading(ui, "3. Licence");
            widgets::body(ui, LICENCE_NOTE);
            let enabled = !busy && !self.fetching_license && !nothing_to_download;
            if widgets::button_if(ui, enabled, "Show licence") {
                self.show_license(ctx);
            }
            egui::Frame::group(ui.style()).show(ui, |ui| {
                let licence =
                    egui::ScrollArea::vertical().id_salt("licence").max_height(204.0).min_scrolled_height(204.0);
                licence.auto_shrink([false, false]).show(ui, |ui| {
                    if self.license_text.is_empty() {
                        widgets::muted(ui, "Press 'Show licence' to read Google's terms.");
                    } else {
                        ui.add(egui::Label::new(&self.license_text).wrap().selectable(true));
                    }
                });
            });
            ui.add_enabled(
                !busy && !self.licenses.is_empty(),
                egui::Checkbox::new(&mut self.accept, "I have read the licence and I accept it"),
            );
        });
    }

    fn download(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        let busy = self.work.is_some();
        let nothing_to_download = self.missing.is_empty();
        let root = ctx.services.layout.root().to_path_buf();
        let destination = if nothing_to_download {
            "Everything needed for this choice is already here.".to_string()
        } else {
            format!(
                "Downloads {} into {} (drive {}). Allow about {} of free space while unpacking.",
                text::size(self.missing.iter().map(|p| p.size).sum()),
                root.display(),
                win::drive_root(&root).display(),
                text::size(required_disk_bytes(&self.missing))
            )
        };
        let progress = self.progress.lock().unwrap_or_else(PoisonError::into_inner).clone();

        widgets::card(ui, 10.0, |ui| {
            widgets::heading(ui, "4. Download");
            widgets::muted(ui, &destination);
            widgets::wrap(ui, |ui| {
                let ready = !busy && (nothing_to_download || (!self.licenses.is_empty() && self.accept));
                let label = if nothing_to_download { "Create an Android instance" } else { "Download and install" };
                if widgets::accent_button_if(ui, ready, label) {
                    self.install(ctx);
                }
                if busy && widgets::button(ui, "Cancel") {
                    if let Some(work) = &self.work {
                        work.cancel();
                    }
                }
            });
            if busy && !nothing_to_download {
                let fraction = progress
                    .as_ref()
                    .map_or(0.0, |p| if p.total > 0 { p.completed as f64 / p.total as f64 } else { 0.0 });
                widgets::progress_bar(ui, fraction, ui.available_width());
            }
            let status = match &progress {
                Some(progress) if busy => Self::progress_text(progress),
                _ => self.status.clone(),
            };
            if !status.is_empty() {
                widgets::muted(ui, &status);
            }
        });
    }
}
