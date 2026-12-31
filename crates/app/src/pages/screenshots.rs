//! Screenshots saved in data\screenshots.

use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Local};
use eframe::egui::{self, ColorImage, FontId, RichText, Sense, TextureHandle, Ui, vec2};
use nova_core::{log, win};

use crate::app::NovaApp;
use crate::context::Ctx;
use crate::widgets;

const SHOWN: usize = 60;

struct Shot {
    path: PathBuf,
    name: String,
    when: String,
    thumbnail: TextureHandle,
}

#[derive(Default)]
pub struct ScreenshotsPage {
    shots: Vec<Shot>,
    status: String,
    /// Counts loads, so a slow one cannot replace a newer one.
    generation: u64,
}

/// The screenshots, newest first.
fn find(folder: &Path) -> Vec<(PathBuf, SystemTime)> {
    let mut files: Vec<(PathBuf, SystemTime)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|e| e.eq_ignore_ascii_case("png")))
        .filter_map(|entry| Some((entry.path(), entry.metadata().ok()?.modified().ok()?)))
        .collect();
    files.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
    files
}

fn thumbnail(path: &Path) -> Option<ColorImage> {
    match image::open(path) {
        Ok(picture) => {
            let height = (u64::from(picture.height()) * 220 / u64::from(picture.width().max(1))).max(1) as u32;
            let small = picture.thumbnail_exact(220, height).into_rgba8();
            let size = [small.width() as usize, small.height() as usize];
            Some(ColorImage::from_rgba_unmultiplied(size, &small))
        }
        Err(error) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            log::warn_with("screenshots", format!("{name} could not be read"), error.to_string());
            None
        }
    }
}

fn reveal(file: &Path) {
    let argument = format!("/select,\"{}\"", file.display());
    if let Err(error) = std::process::Command::new("explorer.exe").raw_arg(argument).spawn() {
        log::warn_with("ui", "Explorer could not be opened", error.to_string());
    }
}

impl ScreenshotsPage {
    pub fn activated(&mut self, ctx: &mut Ctx) {
        self.generation += 1;
        let generation = self.generation;
        let folder = ctx.services.layout.screenshots_dir();
        let egui = ctx.egui.clone();
        ctx.tasks.blocking(
            move || {
                let files = find(&folder);
                let total = files.len();
                let shots: Vec<Shot> = files
                    .into_iter()
                    .take(SHOWN)
                    .filter_map(|(path, modified)| {
                        let picture = thumbnail(&path)?;
                        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        let when = win::short_date_time(DateTime::<Local>::from(modified));
                        let thumbnail = egui.load_texture(&name, picture, egui::TextureOptions::LINEAR);
                        Some(Shot { path, name, when, thumbnail })
                    })
                    .collect();
                (shots, total)
            },
            move |app: &mut NovaApp, (shots, total)| {
                let page = &mut app.pages.screenshots;
                if page.generation != generation {
                    return;
                }
                page.shots = shots;
                page.status = match total {
                    0 => "No screenshots yet.".into(),
                    total if total > SHOWN => format!("Showing the newest {SHOWN} of {total}."),
                    total => format!("{total} screenshot(s)"),
                };
            },
        );
    }

    pub fn ui(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        widgets::page(ui, "Screenshots", Some("Saved inside the portable folder, in data\\screenshots."), |ui| {
            widgets::wrap(ui, |ui| {
                if widgets::accent_button(ui, "Take screenshot now") {
                    ctx.take_screenshot(|app| app.pages.screenshots.activated(&mut app.ctx));
                }
                if widgets::button(ui, "Open folder") {
                    ctx.open_folder(&ctx.services.layout.screenshots_dir());
                }
                if widgets::button(ui, "Refresh") {
                    self.activated(ctx);
                }
            });
            if !self.status.is_empty() {
                widgets::muted(ui, &self.status);
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                for shot in &self.shots {
                    ui.push_id(&shot.name, |ui| card(ctx, ui, shot));
                }
            });
        });
    }
}

fn card(ctx: &mut Ctx, ui: &mut Ui, shot: &Shot) {
    ui.allocate_ui_with_layout(vec2(182.0, 300.0), egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_width(182.0);
        widgets::card_with(ui, 10, 6.0, |ui| {
            let (place, _) = ui.allocate_exact_size(vec2(160.0, 220.0), Sense::hover());
            let size = widgets::fit_inside(shot.thumbnail.resolution_vec2(), place.size());
            egui::Image::new(&shot.thumbnail).paint_at(ui, egui::Rect::from_center_size(place.center(), size));
            ui.vertical_centered(|ui| ui.label(RichText::new(&shot.when).font(FontId::proportional(12.0))));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if widgets::button(ui, "Show") {
                    reveal(&shot.path);
                }
                if widgets::button(ui, "Delete") {
                    let path = shot.path.clone();
                    ctx.confirm(
                        "Delete this screenshot?",
                        &shot.name,
                        "Delete",
                        move |app| match std::fs::remove_file(&path) {
                            Ok(()) => app.pages.screenshots.activated(&mut app.ctx),
                            Err(error) => app.ctx.report(error.into()),
                        },
                    );
                }
            });
        });
    });
}
