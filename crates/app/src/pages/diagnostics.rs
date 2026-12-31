//! What works on this PC, what the network can reach, and what was logged.

use eframe::egui::{self, FontId, RichText, Ui, vec2};
use nova_core::diagnostics::{self, Check, CheckState};
use nova_core::{CancellationToken, log};

use crate::app::NovaApp;
use crate::context::Ctx;
use crate::theme::{self, palette};
use crate::widgets;

#[derive(Default)]
pub struct DiagnosticsPage {
    system: Vec<Check>,
    network: Vec<Check>,
    checking: bool,
    log: String,
    problems_only: bool,
    exported: String,
}

impl DiagnosticsPage {
    pub fn activated(&mut self, ctx: &mut Ctx) {
        self.check_system(ctx);
        self.show_log();
    }

    fn check_system(&mut self, ctx: &mut Ctx) {
        ctx.services.refresh_host();
        self.system = diagnostics::checks(&ctx.services.layout, &ctx.services.host);
    }

    fn show_log(&mut self) {
        self.log = log::snapshot()
            .iter()
            .filter(|e| !self.problems_only || e.level >= log::Level::Warn)
            .map(|e| format!("{} {:<5} {}: {}", e.time.format("%H:%M:%S"), e.level.name(), e.category, e.message))
            .collect::<Vec<_>>()
            .join("\r\n");
    }

    fn check_network(&mut self, ctx: &mut Ctx) {
        self.checking = true;
        self.network.clear();
        let session = ctx.services.current();
        let guest = ctx.services.apps_for(session.as_ref()).zip(session.and_then(|s| s.adb()));
        ctx.tasks.spawn(
            async move {
                let cancel = CancellationToken::new();
                let mut checks = diagnostics::check_host(&cancel).await?;
                match guest {
                    Some((apps, adb)) => checks.extend(diagnostics::check_guest(&adb, &apps, &cancel).await?),
                    None => checks.push(Check {
                        name: "Android network".into(),
                        state: CheckState::NotRun,
                        detail: "Start Android to check its connection.".into(),
                    }),
                }
                Ok::<_, nova_core::Error>(checks)
            },
            |app: &mut NovaApp, result| {
                let page = &mut app.pages.diagnostics;
                page.checking = false;
                match result {
                    Ok(checks) => page.network = checks,
                    Err(error) => app.ctx.report(error),
                }
            },
        );
    }

    fn export(&mut self, ctx: &mut Ctx) {
        let layout = ctx.services.layout.clone();
        let host = ctx.services.host.clone();
        ctx.tasks.blocking(
            move || diagnostics::export(&layout, &host, crate::VERSION),
            |app: &mut NovaApp, result| match result {
                Ok(file) => {
                    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    app.pages.diagnostics.exported = format!(
                        "Saved data\\{name}. Look through it before sharing; account and computer names are removed, \
                         but apps can write anything to logs."
                    );
                    app.ctx.open_folder(&app.ctx.services.layout.data_dir());
                }
                Err(error) => app.ctx.report(error),
            },
        );
    }

    pub fn ui(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        let subtitle = format!(
            "NovaDroid {}. Everything stays on this PC; nothing is sent anywhere automatically.",
            crate::VERSION
        );
        widgets::page(ui, "Diagnostics", Some(&subtitle), |ui| {
            widgets::card(ui, 10.0, |ui| {
                widgets::heading(ui, "This PC and folder");
                widgets::column(ui, 6.0, |ui| self.system.iter().for_each(|check| line(ui, check)));
                if widgets::button(ui, "Check again") {
                    self.check_system(ctx);
                }
            });
            widgets::card(ui, 10.0, |ui| {
                widgets::heading(ui, "Network");
                widgets::muted(ui, "Contacts connectivitycheck.gstatic.com from Windows and from Android.");
                if widgets::accent_button_if(ui, !self.checking, "Run network checks") {
                    self.check_network(ctx);
                }
                widgets::column(ui, 6.0, |ui| {
                    if self.checking {
                        widgets::busy_bar(ui, ui.available_width());
                    }
                    self.network.iter().for_each(|check| line(ui, check));
                });
            });
            widgets::card(ui, 10.0, |ui| {
                widgets::heading(ui, "Log");
                if widgets::checkbox(ui, &mut self.problems_only, "Warnings and errors only").changed() {
                    self.show_log();
                }
                log_box(ui, &self.log);
                widgets::wrap(ui, |ui| {
                    if widgets::button(ui, "Refresh") {
                        self.show_log();
                    }
                    if widgets::button(ui, "Open logs folder") {
                        ctx.open_folder(&ctx.services.layout.logs_dir());
                    }
                    if widgets::button(ui, "Export diagnostics…") {
                        self.export(ctx);
                    }
                });
                if !self.exported.is_empty() {
                    widgets::muted(ui, &self.exported);
                }
            });
        });
    }
}

fn log_box(ui: &mut Ui, log: &str) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        egui::ScrollArea::both()
            .id_salt("log")
            .max_height(244.0)
            .min_scrolled_height(244.0)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                let text = RichText::new(log).font(FontId::monospace(12.0));
                ui.add(egui::Label::new(text).extend().selectable(true));
            });
    });
}

fn line(ui: &mut Ui, check: &Check) {
    let colors = palette(ui);
    let (mark, color) = match check.state {
        CheckState::Pass => ("✓", colors.good),
        CheckState::Fail => ("✗", colors.bad),
        CheckState::NotRun => ("–", colors.muted),
    };
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.allocate_ui(vec2(20.0, 18.0), |ui| {
            ui.set_width(20.0);
            ui.label(RichText::new(mark).family(theme::semibold()).color(color));
        });
        ui.allocate_ui(vec2(200.0, 18.0), |ui| {
            ui.set_width(200.0);
            widgets::body(ui, &check.name);
        });
        ui.vertical(|ui| widgets::muted(ui, &check.detail));
    });
}
