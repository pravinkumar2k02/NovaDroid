//! Apps inside the selected instance: open, stop and uninstall.

use std::sync::Arc;

use base64::Engine as _;
use eframe::egui::{self, Align2, Color32, ColorImage, FontId, Sense, TextureHandle, Ui, vec2};
use nova_core::emulation::EmulatorSession;
use nova_core::guest::{AppInfo, AppManager};
use nova_core::{Result, log, text};

use crate::app::{NovaApp, PageId};
use crate::context::Ctx;
use crate::widgets;

struct App {
    info: AppInfo,
    icon: Option<TextureHandle>,
}

#[derive(Default)]
pub struct AppsPage {
    apps: Vec<App>,
    loaded_for: Option<Arc<EmulatorSession>>,
    loading: bool,
    filter: String,
    show_system: bool,
    /// Shown instead of the count: not running, reading, or what went wrong.
    notice: Option<String>,
}

fn icon(ctx: &Ctx, info: &AppInfo) -> Option<TextureHandle> {
    if info.icon.is_empty() {
        return None;
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(&info.icon)
        .map_err(|e| e.to_string())
        .and_then(|bytes| image::load_from_memory(&bytes).map_err(|e| e.to_string()));
    match decoded {
        Ok(picture) => {
            let picture = picture.into_rgba8();
            let size = [picture.width() as usize, picture.height() as usize];
            let picture = ColorImage::from_rgba_unmultiplied(size, &picture);
            Some(ctx.egui.load_texture(&info.package, picture, egui::TextureOptions::LINEAR))
        }
        Err(error) => {
            log::debug("ui", format!("Icon of {} could not be decoded: {error}", info.package));
            None
        }
    }
}

/// Runs something on an app of the selected instance, if it is running.
fn with_manager<T: Send + 'static, F>(
    ctx: &mut Ctx,
    work: impl FnOnce(AppManager) -> F,
    then: impl FnOnce(&mut NovaApp, T) + Send + 'static,
) where
    F: Future<Output = Result<T>> + Send + 'static,
{
    if let Some(manager) = ctx.services.apps_for(ctx.services.current().as_ref()) {
        ctx.guard(work(manager), then);
    }
}

impl AppsPage {
    pub fn activated(&mut self, ctx: &mut Ctx) {
        self.load(ctx, false);
    }

    fn load(&mut self, ctx: &mut Ctx, force: bool) {
        let session = ctx.services.current();
        let Some(manager) = ctx.services.apps_for(session.as_ref()) else {
            self.apps.clear();
            self.loaded_for = None;
            self.notice = Some("Start Android to see its apps.".into());
            return;
        };
        let Some(session) = session else { return };
        let loaded = self.loaded_for.as_ref().is_some_and(|s| Arc::ptr_eq(s, &session));
        if self.loading || (!force && loaded) {
            return;
        }
        self.loading = true;
        self.notice = Some("Reading the app list from Android…".into());
        ctx.tasks.spawn(async move { manager.list().await }, move |app: &mut NovaApp, result| {
            let page = &mut app.pages.apps;
            page.loading = false;
            match result {
                Ok(apps) => {
                    page.apps = apps.into_iter().map(|info| App { icon: icon(&app.ctx, &info), info }).collect();
                    page.loaded_for = Some(session);
                    page.notice = None;
                }
                Err(error) => {
                    log::warn_with("ui", "The app list could not be read", error.detail());
                    page.notice = Some(format!("The app list could not be read: {}", error.message()));
                }
            }
        });
    }

    fn shown(&self) -> Vec<usize> {
        let wanted = self.filter.trim().to_lowercase();
        (0..self.apps.len())
            .filter(|&i| {
                let app = &self.apps[i].info;
                (self.show_system || !app.system)
                    && (wanted.is_empty()
                        || app.label.to_lowercase().contains(&wanted)
                        || app.package.to_lowercase().contains(&wanted))
            })
            .collect()
    }

    pub fn ui(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        widgets::page(ui, "Installed apps", Some("Apps inside the selected Android instance."), |ui| {
            widgets::wrap(ui, |ui| {
                widgets::text_box(ui, &mut self.filter, "Search", 240.0, 200);
                widgets::checkbox(ui, &mut self.show_system, "Show system apps");
                if widgets::button(ui, "Refresh") {
                    self.load(ctx, true);
                }
            });
            let shown = self.shown();
            let status = self.notice.clone().unwrap_or_else(|| {
                if !shown.is_empty() {
                    format!("{} app(s)", shown.len())
                } else if self.apps.is_empty() {
                    String::new()
                } else {
                    "No apps match. Apps you install appear here; tick 'Show system apps' to see the built-in ones."
                        .into()
                }
            });
            if !status.is_empty() {
                widgets::muted(ui, &status);
            }
            widgets::column(ui, 8.0, |ui| {
                for index in shown {
                    ui.push_id(&self.apps[index].info.package, |ui| row(ctx, ui, &self.apps[index]));
                }
            });
        });
    }
}

fn row(ctx: &mut Ctx, ui: &mut Ui, app: &App) {
    let info = &app.info;
    widgets::card_with(ui, 12, 0.0, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (place, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
            match &app.icon {
                Some(texture) => egui::Image::new(texture).paint_at(ui, place),
                None => {
                    ui.painter().rect_filled(place, 10.0, Color32::from_rgb(112, 128, 144));
                    let initial = info.label.chars().next().map_or("?".into(), |c| c.to_uppercase().to_string());
                    ui.painter().text(
                        place.center(),
                        Align2::CENTER_CENTER,
                        initial,
                        FontId::proportional(14.0),
                        Color32::WHITE,
                    );
                }
            }
            widgets::split_row(
                ui,
                |ui| buttons(ctx, ui, info),
                |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        widgets::strong(ui, &info.label);
                        let version = if info.version.is_empty() {
                            "no version".to_string()
                        } else {
                            format!("version {}", info.version)
                        };
                        let size = if info.total_bytes >= 0 { info.total_bytes } else { info.apk_bytes };
                        widgets::muted(
                            ui,
                            &format!(
                                "{}  ·  {version}  ·  {}{}",
                                info.package,
                                text::size(size),
                                if info.system { "  ·  system" } else { "" }
                            ),
                        );
                    });
                },
            );
        });
    });
}

/// Buttons are added from the right edge inwards.
fn buttons(ctx: &mut Ctx, ui: &mut Ui, info: &AppInfo) {
    if !info.system && widgets::button(ui, "Uninstall") {
        let package = info.package.clone();
        ctx.confirm(
            &format!("Uninstall {}?", info.label),
            "The app and its data are removed from this instance.",
            "Uninstall",
            move |app| {
                with_manager(
                    &mut app.ctx,
                    |manager| async move { manager.uninstall(&package).await },
                    |app, ()| app.pages.apps.load(&mut app.ctx, true),
                );
            },
        );
    }
    if widgets::button(ui, "Force stop") {
        let (package, label) = (info.package.clone(), info.label.clone());
        with_manager(
            ctx,
            |manager| async move { manager.stop(&package).await },
            move |app, ()| app.ctx.toast(format!("{label} was stopped.")),
        );
    }
    if widgets::accent_button(ui, "Open") {
        let target = info.clone();
        with_manager(
            ctx,
            |manager| async move { manager.launch(&target).await },
            |app, ()| app.ctx.navigate(PageId::Home),
        );
    }
}
