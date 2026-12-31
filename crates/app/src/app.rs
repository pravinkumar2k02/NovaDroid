//! The window: title bar, toolbar, Android or a page in the middle, and what floats above them.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, FontId, Layout, Margin, PointerButton, Rect, ResizeDirection, Response,
    RichText, Sense, Stroke, Ui, ViewportCommand, pos2, vec2,
};
use nova_core::diagnostics;
use nova_core::emulation::{EmulatorState, stage_text};
use nova_core::guest::{DEFAULT_FOLDER, FileSharing, is_bundle};
use nova_core::hardware::memory;
use nova_core::{CancellationToken, Error, log};

use crate::context::{Ctx, Dialog, Request};
use crate::native::{KeyEvent, Keyboard};
use crate::pages::{DevicePage, Pages, SettingsTab};
use crate::services::stop_all;
use crate::tasks::UiAction;
use crate::theme::{self, palette};
use crate::widgets;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageId {
    Home,
    Apps,
    Install,
    /// Not a page: asking for it opens the Settings window.
    Settings,
    KeyMapping,
    Screenshots,
    Files,
    Diagnostics,
    Setup,
}

/// The entries of the title bar's menu.
const MENU: [(PageId, &str, &str); 9] = [
    (PageId::Home, "Android screen", "\u{E80F}"),
    (PageId::Apps, "Installed apps", "\u{E71D}"),
    (PageId::Install, "Install APK", "\u{E896}"),
    (PageId::Screenshots, "Screenshots", "\u{E722}"),
    (PageId::Files, "File sharing", "\u{E8B7}"),
    (PageId::KeyMapping, "Keyboard mapping", "\u{E7FC}"),
    (PageId::Diagnostics, "Diagnostics", "\u{E9D2}"),
    (PageId::Setup, "Get Android images", "\u{E753}"),
    (PageId::Settings, "Settings", "\u{E713}"),
];

const TITLE_HEIGHT: f32 = 36.0;
const TOOLBAR_WIDTH: f32 = 44.0;
const TOAST_TIME: Duration = Duration::from_secs(6);
const FADE_SECONDS: f32 = 0.18;

/// The numbers in the status bar.
struct Stats {
    at: Instant,
    cpu: Duration,
    process: u32,
    frames: i64,
    cpu_text: String,
    ram_text: String,
    fps_text: String,
    net_text: &'static str,
    online: bool,
    checked_network: Option<Instant>,
    checking_network: bool,
    memory_warned: bool,
}

impl Default for Stats {
    fn default() -> Self {
        Self {
            at: Instant::now(),
            cpu: Duration::ZERO,
            process: 0,
            frames: 0,
            cpu_text: "CPU —".into(),
            ram_text: "RAM —".into(),
            fps_text: "FPS —".into(),
            net_text: "Internet —",
            online: false,
            checked_network: None,
            checking_network: false,
            memory_warned: false,
        }
    }
}

pub struct NovaApp {
    pub ctx: Ctx,
    pub device: DevicePage,
    pub pages: Pages,
    actions: Receiver<UiAction>,
    keyboard: Keyboard,
    current: PageId,
    navigated: Instant,
    full_screen: bool,
    /// The window was maximized when full screen began, and is maximized again after it.
    maximized_before: bool,
    /// The button that leaves full screen is showing.
    exit_shown: bool,
    muted: bool,
    rotation: i32,
    stats: Stats,
    opened: bool,
    closing: bool,
    close_confirmed: bool,
    /// The last key press was taken by a binding or a command, so its character is not typed.
    swallow_text: bool,
}

impl NovaApp {
    pub fn new(ctx: Ctx, actions: Receiver<UiAction>, keyboard: Keyboard) -> Self {
        Self {
            ctx,
            device: DevicePage::default(),
            pages: Pages::default(),
            actions,
            keyboard,
            current: PageId::Home,
            navigated: Instant::now(),
            full_screen: false,
            maximized_before: false,
            exit_shown: false,
            muted: false,
            rotation: 0,
            stats: Stats::default(),
            opened: false,
            closing: false,
            close_confirmed: false,
            swallow_text: false,
        }
    }

    /// Runs interface code, so that an error in one action does not take Android down with it.
    fn protected(&mut self, action: impl FnOnce(&mut Self)) {
        if let Err(panic) = catch_unwind(AssertUnwindSafe(|| action(self))) {
            let message = crate::panic_message(panic.as_ref());
            log::error_with("ui", "Unhandled error in the interface", &message);
            self.ctx.toast(format!("Something went wrong: {message} (details are in the logs folder)"));
        }
    }

    fn running(&self) -> bool {
        self.ctx.services.current().is_some_and(|s| s.state() == EmulatorState::Running)
    }

    fn on_opened(&mut self) {
        if self.ctx.services.needs_setup() {
            self.navigate(PageId::Setup);
            return;
        }
        for warning in self.ctx.services.layout.location_warnings() {
            self.ctx.toast(warning);
        }
        self.navigate(PageId::Home);
        if self.ctx.services.settings.start_android_on_launch {
            if let Some(id) = self.ctx.services.selected().map(|i| i.id.clone()) {
                self.ctx.start(&id, false);
            }
        }
    }

    // ---- navigation ----

    fn navigate(&mut self, id: PageId) {
        if id == PageId::Settings {
            self.open_settings(None);
            return;
        }
        let allowed = matches!(id, PageId::Setup | PageId::Diagnostics);
        let id = if !allowed && self.ctx.services.needs_setup() { PageId::Setup } else { id };
        // Settings stays up over the new page only while it holds unsaved choices.
        if !self.pages.settings.dirty() {
            self.pages.settings.discard();
        }
        self.current = id;
        self.navigated = Instant::now();
        let home = id == PageId::Home;
        self.device.set_shown(&mut self.ctx, home);
        if home {
            self.device.activated(&mut self.ctx);
        } else {
            self.pages.activated(id, &mut self.ctx);
        }
    }

    fn open_settings(&mut self, tab: Option<SettingsTab>) {
        self.device.release_input();
        self.pages.settings.open(&mut self.ctx, tab);
    }

    /// The selected instance or some session changed.
    fn refresh(&mut self) {
        if !self.running() {
            self.rotation = 0;
            self.muted = false;
            self.stats.net_text = "Internet —";
            self.stats.checked_network = None;
            self.stats.online = false;
        }
        self.device.refresh(&mut self.ctx);
        if self.current != PageId::Home {
            self.pages.activated(self.current, &mut self.ctx);
        }
    }

    fn handle_requests(&mut self) {
        while let Some(request) = self.ctx.requests.pop_front() {
            match request {
                Request::Navigate(page) => self.navigate(page),
                Request::ShowInstall(files) => {
                    self.navigate(PageId::Install);
                    self.pages.install.enqueue(&mut self.ctx, files);
                }
                Request::StateChanged => self.refresh(),
                Request::ReloadMapping => self.device.reload_mapping(&mut self.ctx),
            }
        }
    }

    // ---- toolbar actions ----

    fn set_full_screen(&mut self, full_screen: bool) {
        if full_screen == self.full_screen {
            return;
        }
        self.full_screen = full_screen;
        self.exit_shown = false;
        if full_screen {
            self.navigate(PageId::Home);
            // A maximized window without a frame is held to the area above the taskbar even in full
            // screen, which leaves black borders. So it is restored first and maximized again after.
            self.maximized_before = self.ctx.egui.input(|i| i.viewport().maximized).unwrap_or(false);
            if self.maximized_before {
                self.ctx.egui.send_viewport_cmd(ViewportCommand::Maximized(false));
            }
        }
        self.ctx.egui.send_viewport_cmd(ViewportCommand::Fullscreen(full_screen));
        // Saying again that there is no frame makes the drop shadow follow the new mode. The shadow
        // is drawn with a black line along the top, which full screen must not have.
        self.ctx.egui.send_viewport_cmd(ViewportCommand::Decorations(false));
        if full_screen {
            self.ctx.toast("To leave full screen, move the mouse to the top edge or press F11.");
        } else if self.maximized_before {
            self.ctx.egui.send_viewport_cmd(ViewportCommand::Maximized(true));
        }
    }

    /// Full screen has no toolbar, so a way out appears when the mouse reaches the top edge.
    fn exit_button(&mut self, ctx: &egui::Context) {
        const EDGE: f32 = 3.0;
        const BAND: f32 = 60.0;
        let top = ctx.content_rect().top();
        let (pointer, held) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.any_down()));
        // It stays while the mouse is close enough to travel to it. A drag does not bring it up.
        let reach = if self.exit_shown { BAND } else { EDGE };
        self.exit_shown = pointer.is_some_and(|p| p.y <= top + reach) && (self.exit_shown || !held);
        if !self.exit_shown {
            return;
        }
        let colors = if ctx.global_style().visuals.dark_mode { &theme::DARK } else { &theme::LIGHT };
        egui::Area::new(egui::Id::unique("exit-full-screen"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_TOP, vec2(0.0, 8.0))
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(vec2(180.0, 36.0), Sense::CLICK);
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Exit full screen"));
                let fill = if response.hovered() { colors.card_hover } else { colors.card };
                ui.painter().rect_filled(rect, 18.0, fill);
                let font = FontId::proportional(14.0);
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Exit full screen (F11)", font, colors.text);
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.set_full_screen(false);
                }
            });
    }

    fn toggle_power(&mut self) {
        let services = &self.ctx.services;
        let Some(id) = services.selected().map(|i| i.id.clone()).filter(|_| !services.needs_setup()) else {
            self.navigate(PageId::Setup);
            return;
        };
        if services.is_active(&id) {
            self.ctx.stop(&id);
        } else {
            self.navigate(PageId::Home);
            self.ctx.start(&id, false);
        }
    }

    pub fn restart(&mut self) {
        let Some(id) = self.ctx.services.selected().map(|i| i.id.clone()) else { return };
        self.navigate(PageId::Home);
        let again = id.clone();
        self.ctx.stop_then(&id, move |app| app.ctx.start(&again, false));
    }

    fn press(&self, key: &str) {
        if let Some(control) = self.ctx.control() {
            control.key_press(key);
        }
    }

    fn rotate(&mut self) {
        let Some(control) = self.ctx.control() else { return };
        self.rotation = if self.rotation == 0 { 1 } else { 0 };
        let rotation = self.rotation;
        self.ctx.guard(async move { control.set_rotation(rotation).await }, |_, ()| {});
    }

    fn toggle_mute(&mut self) {
        let Some(session) = self.ctx.services.current() else { return };
        if session.set_muted(!self.muted) {
            self.muted = !self.muted;
        } else {
            self.ctx.toast("Android has not played any sound yet.");
        }
    }

    // ---- keyboard ----

    /// Whether key presses belong to Android or to the key editor rather than to the window's own controls.
    fn keyboard_taken(&self) -> bool {
        if !self.ctx.dialogs.is_empty() || self.closing || self.pages.settings.is_open() {
            return false;
        }
        match self.current {
            PageId::Home => self.device.focused() && self.running(),
            PageId::KeyMapping => self.pages.key_mapping.capturing(),
            _ => false,
        }
    }

    fn handle_keys(&mut self) {
        let events = self.keyboard.drain();
        if events.is_empty() || !self.ctx.dialogs.is_empty() || self.closing || self.pages.settings.is_open() {
            return;
        }
        let mut text = String::new();
        for event in events {
            match event {
                KeyEvent::Down { name, modifiers } => {
                    self.device.type_text(&mut self.ctx, &std::mem::take(&mut text));
                    self.swallow_text = true;
                    if name == "F11" {
                        self.set_full_screen(!self.full_screen);
                    } else if name == "F12" && self.current == PageId::Home {
                        self.device.toggle_mapping(&mut self.ctx);
                    } else if self.current == PageId::KeyMapping && self.pages.key_mapping.capturing() {
                        self.pages.key_mapping.capture(&mut self.ctx, &name);
                        self.handle_requests();
                    } else if self.current == PageId::Home && self.device.focused() {
                        self.swallow_text = self.device.key_down(&mut self.ctx, &name, modifiers);
                    } else {
                        self.swallow_text = false;
                    }
                }
                KeyEvent::Up { name } => {
                    if self.current == PageId::Home && self.device.focused() {
                        self.device.key_up(&name);
                    }
                }
                KeyEvent::Char(c) => {
                    if self.current == PageId::Home && self.device.focused() && !self.swallow_text && !c.is_control() {
                        text.push(c);
                    }
                }
            }
        }
        self.device.type_text(&mut self.ctx, &text);
    }

    // ---- drag and drop ----

    fn handle_drop(&mut self, files: Vec<PathBuf>) {
        let files: Vec<PathBuf> = files.into_iter().filter(|f| f.is_file()).collect();
        if files.is_empty() {
            return;
        }
        let apps: Vec<PathBuf> = files
            .iter()
            .filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("apk")) || is_bundle(f))
            .cloned()
            .collect();
        if !apps.is_empty() {
            self.ctx.requests.push_back(Request::ShowInstall(apps));
            return;
        }

        let Some(adb) =
            self.ctx.services.current().filter(|s| s.state() == EmulatorState::Running).and_then(|s| s.adb())
        else {
            self.ctx.report(Error::new("Start Android before dropping files onto it."));
            return;
        };
        let count = files.len();
        self.ctx.toast(format!("Copying {count} file(s) to Android…"));
        self.ctx.guard(async move { FileSharing::new(adb).send(&files, DEFAULT_FOLDER).await }, move |app, ()| {
            app.ctx.toast(format!("{count} file(s) copied to Android's Download folder."));
        });
    }

    // ---- statistics ----

    fn update_stats(&mut self) {
        let elapsed = self.stats.at.elapsed();
        if elapsed < Duration::from_secs(1) {
            return;
        }
        self.stats.at = Instant::now();
        let session = self.ctx.services.current();
        let engine = session.as_ref().and_then(|s| s.engine_process());
        let (Some(session), Some(engine)) = (session, engine) else {
            self.stats.cpu_text = "CPU —".into();
            self.stats.ram_text = "RAM —".into();
            self.stats.fps_text = "FPS —".into();
            self.stats.process = 0;
            return;
        };

        let Some(cpu) = engine.cpu_time() else { return };
        if engine.id() == self.stats.process {
            let processors = f64::from(self.ctx.services.host.logical_processors.max(1));
            let share = cpu.saturating_sub(self.stats.cpu).as_secs_f64() / elapsed.as_secs_f64() / processors;
            self.stats.cpu_text = format!("CPU {:.0}%", share.clamp(0.0, 1.0) * 100.0);
        }
        self.stats.cpu = cpu;
        self.stats.process = engine.id();
        if let Some(memory) = engine.working_set() {
            self.stats.ram_text = format!("RAM {:.1} GB", memory as f64 / 1e9);
        }

        let frames = self.device.frames_received();
        self.stats.fps_text = if self.current == PageId::Home && frames >= self.stats.frames {
            format!("FPS {:.0}", (frames - self.stats.frames) as f64 / elapsed.as_secs_f64().max(0.1))
        } else {
            "FPS —".into()
        };
        self.stats.frames = frames;

        let available = memory().1;
        if available > 0 && available < 700 && !self.stats.memory_warned {
            self.stats.memory_warned = true;
            self.ctx.toast("Windows is running low on memory. Close other programs or lower this instance's RAM.");
        } else if available > 1500 {
            self.stats.memory_warned = false;
        }

        // Right after boot Android needs a few seconds to validate its connection, so look again soon until it does.
        let interval = Duration::from_secs(if self.stats.online { 15 } else { 4 });
        if session.state() == EmulatorState::Running
            && !self.stats.checking_network
            && self.stats.checked_network.is_none_or(|at| at.elapsed() > interval)
        {
            let Some(adb) = session.adb() else { return };
            self.stats.checking_network = true;
            self.ctx.tasks.spawn(
                async move { diagnostics::is_validated(&adb, &CancellationToken::new()).await },
                |app, result| {
                    match result {
                        Ok(online) => {
                            app.stats.online = online;
                            app.stats.net_text = if online { "Internet connected" } else { "Internet not connected" };
                        }
                        Err(error) => log::debug("network", error.message()),
                    }
                    app.stats.checking_network = false;
                    app.stats.checked_network = Some(Instant::now());
                },
            );
        }
    }

    // ---- closing ----

    fn handle_close(&mut self) {
        if !self.ctx.egui.input(|i| i.viewport().close_requested()) {
            return;
        }
        if self.close_confirmed || !self.ctx.services.any_running() {
            return;
        }
        self.ctx.egui.send_viewport_cmd(ViewportCommand::CancelClose);
        self.closing = true;
        self.device.set_shown(&mut self.ctx, false);
        let sessions = self.ctx.services.sessions.values().cloned().collect();
        self.ctx.tasks.spawn(stop_all(sessions), |app, ()| {
            app.close_confirmed = true;
            app.ctx.egui.send_viewport_cmd(ViewportCommand::Close);
        });
    }

    // ---- drawing ----

    fn title_bar(&mut self, ui: &mut Ui) {
        let colors = palette(ui);
        let maximized = ui.input(|i| i.viewport().maximized).unwrap_or(false);
        let frame = egui::Frame::new().fill(colors.sidebar).inner_margin(Margin { left: 10, ..Margin::ZERO });
        egui::Panel::top("title-bar")
            .resizable(false)
            .exact_size(TITLE_HEIGHT)
            .show_separator_line(false)
            .frame(frame)
            .show(ui, |ui| {
                // Behind everything else, so only the empty parts of the bar move the window.
                let bar = ui.interact(ui.max_rect(), egui::Id::unique("title-drag"), Sense::click_and_drag());
                if bar.double_clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                } else if bar.drag_started_by(PointerButton::Primary) {
                    ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
                }
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let (mark, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                    widgets::gradient(ui.painter(), mark, 6.0, 1.0);
                    let star = FontId::proportional(13.0);
                    ui.painter().text(mark.center(), Align2::CENTER_CENTER, "✦", star, Color32::WHITE);
                    ui.add_space(4.0);
                    ui.label(RichText::new("NovaDroid").font(FontId::new(14.0, theme::semibold())));
                    ui.label(RichText::new(env!("CARGO_PKG_VERSION")).size(11.0).color(colors.muted));
                    ui.add_space(14.0);
                    let running = self.running();
                    if widgets::tool_button(ui, "\u{E80F}", "Android home", running, false) {
                        self.navigate(PageId::Home);
                        self.press("GoHome");
                    }
                    if widgets::tool_button(ui, "\u{E7C4}", "Android recent apps", running, false) {
                        self.navigate(PageId::Home);
                        self.press("AppSwitch");
                    }
                    if self.ctx.services.instances.instances().len() > 1 {
                        ui.add_space(8.0);
                        ui.spacing_mut().interact_size.y = 26.0;
                        self.instance_box(ui);
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        self.caption_buttons(ui, maximized);
                        ui.add_space(6.0);
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let menu = bar_button(ui, "\u{E700}", "Menu");
                        self.menu(&menu);
                        if bar_button(ui, "\u{E897}", "About NovaDroid").clicked() {
                            self.open_settings(Some(SettingsTab::About));
                        }
                        ui.add_space(10.0);
                        self.status(ui);
                    });
                });
            });
    }

    /// Minimize, maximize and close, as Windows draws them. Called from right to left.
    fn caption_buttons(&mut self, ui: &mut Ui, maximized: bool) {
        let colors = palette(ui);
        let button = |ui: &mut Ui, glyph: &str, name: &str, hover: Color32| {
            let (rect, response) = ui.allocate_exact_size(vec2(44.0, TITLE_HEIGHT), Sense::CLICK);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            let mut color = colors.text;
            if response.hovered() {
                ui.painter().rect_filled(rect, 0.0, hover);
                if hover != colors.card_hover {
                    color = Color32::WHITE;
                }
            }
            let font = FontId::new(10.0, theme::icons());
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, font, color);
            response.clicked()
        };
        if button(ui, "\u{E8BB}", "Close", Color32::from_rgb(0xC4, 0x2B, 0x1C)) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        let (glyph, name) = if maximized { ("\u{E923}", "Restore") } else { ("\u{E922}", "Maximize") };
        if button(ui, glyph, name, colors.card_hover) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }
        if button(ui, "\u{E921}", "Minimize", colors.card_hover) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
        }
    }

    fn menu(&mut self, button: &Response) {
        egui::Popup::menu(button).width(230.0).show(|ui| {
            let entry = |ui: &mut Ui, enabled: bool, glyph: &str, title: &str| {
                let content = (widgets::icon_text(glyph, 14.0), title);
                ui.add_enabled(enabled, egui::Button::new(content).min_size(vec2(0.0, 30.0))).clicked()
            };
            for (page, title, glyph) in MENU {
                if entry(ui, true, glyph, title) {
                    self.ctx.navigate(page);
                }
            }
            ui.separator();
            let state = self.ctx.services.current().map(|s| s.state());
            let powered =
                matches!(state, Some(EmulatorState::Running | EmulatorState::Booting | EmulatorState::Starting));
            if entry(ui, true, "\u{E7E8}", if powered { "Stop Android" } else { "Start Android" }) {
                self.toggle_power();
            }
            if entry(ui, self.running(), "\u{E72C}", "Restart Android") {
                self.restart();
            }
            if entry(ui, true, "\u{E740}", "Full screen (F11)") {
                self.set_full_screen(true);
            }
        });
    }

    /// What Android is doing, written from right to left as far as there is room.
    fn status(&self, ui: &mut Ui) {
        let colors = palette(ui);
        let session = self.ctx.services.current();
        let state = session.as_ref().map_or(EmulatorState::Stopped, |s| s.state());
        let (text, color) = match (state, &session) {
            (EmulatorState::Running, Some(s)) => {
                (format!("Android {} is running", s.image().android_release), colors.good)
            }
            (EmulatorState::Starting | EmulatorState::Booting, Some(s)) => {
                (stage_text(s.stage()).to_string(), colors.warn)
            }
            (EmulatorState::Stopping, _) => ("Shutting down".into(), colors.warn),
            (EmulatorState::Failed, _) => ("Android stopped with an error".into(), colors.bad),
            _ => ("Android is off".into(), colors.muted),
        };
        ui.spacing_mut().item_spacing.x = 14.0;
        let room = ui.available_width();
        if state == EmulatorState::Running {
            let number = |ui: &mut Ui, text: &str, tip: &str| {
                ui.label(RichText::new(text).size(11.5).color(colors.muted)).on_hover_text(tip);
            };
            if room > 390.0 {
                number(ui, self.stats.net_text, "Android's own view of its internet connection");
            }
            if room > 560.0 {
                number(ui, &self.stats.fps_text, "Frames received per second. A still screen produces none.");
                number(ui, &self.stats.ram_text, "Memory used by the Android engine");
                number(ui, &self.stats.cpu_text, "Share of all processor threads used by the Android engine");
            }
        }
        if room > 190.0 {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add(egui::Label::new(RichText::new(text).size(12.0)).truncate());
            let (dot, _) = ui.allocate_exact_size(vec2(9.0, 16.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, color);
        }
    }

    fn instance_box(&mut self, ui: &mut Ui) {
        let services = &self.ctx.services;
        let instances = services.instances.instances();
        let names: Vec<String> = instances
            .iter()
            .map(|i| format!("{}{}", if services.is_active(&i.id) { "● " } else { "" }, i.name))
            .collect();
        let selected = services.selected().and_then(|s| instances.iter().position(|i| i.id == s.id));
        if let Some(index) = widgets::combo(ui, "instance", selected, &names, "", 190.0) {
            let id = instances[index].id.clone();
            self.ctx.select(&id);
            if self.current != PageId::Home {
                self.ctx.navigate(self.current);
            }
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let colors = palette(ui);
        let frame = egui::Frame::new().fill(colors.sidebar).inner_margin(Margin::symmetric(3, 4));
        egui::Panel::right("toolbar")
            .resizable(false)
            .exact_size(TOOLBAR_WIDTH)
            .show_separator_line(false)
            .frame(frame)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let running = self.running();
                // All 19 buttons and both dividers stay in view: a short window makes them lower.
                let height = ((ui.available_height() - 20.0) / 19.0 - 1.0).clamp(26.0, 34.0).floor();
                let tool = move |ui: &mut Ui, glyph: &str, tip: &str, enabled: bool, on: bool| {
                    widgets::tool_button_sized(ui, height, glyph, tip, enabled, on)
                };

                // Android's own buttons stay at the bottom, where they can always be reached.
                egui::Panel::bottom("toolbar-android").frame(egui::Frame::NONE).show_separator_line(false).show(
                    ui,
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        if tool(ui, "\u{E713}", "Settings", true, self.pages.settings.is_open()) {
                            self.open_settings(None);
                        }
                        if tool(ui, "\u{E72B}", "Back", running, false) {
                            self.navigate(PageId::Home);
                            self.press("GoBack");
                        }
                        if tool(ui, "\u{E80F}", "Home", running, false) {
                            self.navigate(PageId::Home);
                            self.press("GoHome");
                        }
                        if tool(ui, "\u{E7C4}", "Recent apps", running, false) {
                            self.navigate(PageId::Home);
                            self.press("AppSwitch");
                        }
                    },
                );

                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let divider = |ui: &mut Ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(38.0, 9.0), Sense::hover());
                        ui.painter().hline(
                            (rect.center().x - 11.0)..=(rect.center().x + 11.0),
                            rect.center().y,
                            Stroke::new(1.0, colors.stroke),
                        );
                    };
                    let state = self.ctx.services.current().map(|s| s.state());
                    let powered = matches!(
                        state,
                        Some(EmulatorState::Running | EmulatorState::Booting | EmulatorState::Starting)
                    );

                    if tool(ui, "\u{E740}", "Full screen (F11)", true, self.full_screen) {
                        self.set_full_screen(!self.full_screen);
                    }
                    if tool(ui, "\u{E995}", "Volume up", running, false) {
                        self.press("AudioVolumeUp");
                    }
                    if tool(ui, "\u{E993}", "Volume down", running, false) {
                        self.press("AudioVolumeDown");
                    }
                    if tool(ui, "\u{E74F}", "Mute Android sound", running, self.muted) {
                        self.toggle_mute();
                    }
                    divider(ui);
                    let mapping = self.device.mapping_on();
                    if tool(ui, "\u{E765}", "Keyboard mapping on/off (F12)", running, mapping) {
                        self.navigate(PageId::Home);
                        self.device.toggle_mapping(&mut self.ctx);
                    }
                    for (page, tip, glyph) in [
                        (PageId::KeyMapping, "Edit keyboard mapping", "\u{E7FC}"),
                        (PageId::Install, "Install APK", "\u{E896}"),
                    ] {
                        if tool(ui, glyph, tip, true, self.current == page) {
                            self.ctx.navigate(page);
                        }
                    }
                    if tool(ui, "\u{E722}", "Take screenshot", running, false) {
                        self.ctx.take_screenshot(|_| {});
                    }
                    for (page, tip, glyph) in [
                        (PageId::Screenshots, "Screenshots", "\u{E8B9}"),
                        (PageId::Files, "File sharing", "\u{E8B7}"),
                        (PageId::Apps, "Installed apps", "\u{E71D}"),
                    ] {
                        if tool(ui, glyph, tip, true, self.current == page) {
                            self.ctx.navigate(page);
                        }
                    }
                    if tool(ui, "\u{E8C8}", "Instances", true, false) {
                        self.open_settings(Some(SettingsTab::Instances));
                    }
                    divider(ui);
                    if tool(ui, "\u{E7AD}", "Rotate screen", running, false) {
                        self.rotate();
                    }
                    if tool(ui, "\u{E72C}", "Restart Android", running, false) {
                        self.restart();
                    }
                    if tool(ui, "\u{E7E8}", "Start or stop Android", true, powered) {
                        self.toggle_power();
                    }
                });
            });
    }

    fn page(&mut self, ui: &mut Ui) {
        if self.current == PageId::Home {
            let area = ui.available_rect_before_wrap();
            self.device.ui(&mut self.ctx, ui);
            if self.ctx.services.settings.show_fps && self.running() {
                frame_counter(ui, area, &self.stats.fps_text);
            }
            return;
        }
        // Pages fade in.
        let progress = (self.navigated.elapsed().as_secs_f32() / FADE_SECONDS).min(1.0);
        if progress < 1.0 {
            ui.multiply_opacity(1.0 - (1.0 - progress).powi(3));
            ui.ctx().request_repaint();
        }
        if !self.ctx.services.needs_setup() {
            egui::Frame::new().inner_margin(Margin { left: 14, top: 10, ..Margin::ZERO }).show(ui, |ui| {
                if widgets::button(ui, "←  Back to Android") {
                    self.ctx.navigate(PageId::Home);
                }
            });
        }
        self.pages.ui(self.current, &mut self.ctx, ui);
    }

    fn show_toast(&mut self, ctx: &egui::Context, area: egui::Rect) {
        let Some((text, since)) = &self.ctx.toast else { return };
        let Some(left) = TOAST_TIME.checked_sub(since.elapsed()) else {
            self.ctx.toast = None;
            return;
        };
        ctx.request_repaint_after(left);
        let colors = if ctx.global_style().visuals.dark_mode { &theme::DARK } else { &theme::LIGHT };
        egui::Area::new(egui::Id::unique("toast"))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos2(area.center().x, area.bottom() - 20.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(colors.card_hover)
                    .stroke(Stroke::new(1.0, colors.stroke))
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(16, 10))
                    .shadow(egui::Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(96) })
                    .show(ui, |ui| {
                        ui.set_max_width((area.width() - 72.0).min(588.0));
                        widgets::body(ui, text);
                    });
            });
    }

    fn show_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.ctx.dialogs.front_mut() else { return };
        // None: still open. Some(None): cancelled.
        let mut answer: Option<Option<String>> = None;
        let colors = if ctx.global_style().visuals.dark_mode { &theme::DARK } else { &theme::LIGHT };
        let frame = egui::Frame::new()
            .fill(colors.window)
            .stroke(Stroke::new(1.0, colors.stroke))
            .corner_radius(12)
            .inner_margin(Margin::same(22));
        egui::Modal::new(egui::Id::unique("dialog")).frame(frame).show(ctx, |ui| dialog_body(ui, dialog, &mut answer));

        let (enter, escape) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
                i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            )
        });
        if enter {
            answer = Some(Some(dialog.input.clone().unwrap_or_default()));
        } else if escape {
            answer = Some(None);
        }

        if let Some(answer) = answer {
            if let Some(mut dialog) = self.ctx.dialogs.pop_front() {
                if let Some(then) = dialog.then.take() {
                    then(self, answer);
                }
            }
            ctx.request_repaint();
        }
    }

    fn show_closing(&self, ctx: &egui::Context) {
        if !self.closing {
            return;
        }
        egui::Modal::new(egui::Id::unique("closing"))
            .backdrop_color(Color32::from_rgba_unmultiplied(0x0F, 0x11, 0x17, 0xD0))
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                ui.set_width(260.0);
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 14.0;
                    widgets::busy_bar(ui, 260.0);
                    widgets::colored(ui, "Shutting down Android safely…", Color32::WHITE);
                });
            });
    }

    fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if !self.opened {
            self.opened = true;
            self.on_opened();
        }

        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| Some(f.path().to_path_buf())).collect());
        if !dropped.is_empty() && !self.closing {
            self.handle_drop(dropped);
        }

        if !self.full_screen {
            self.title_bar(ui);
            self.toolbar(ui);
        }
        let colors = palette(ui);
        let area = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(colors.window))
            .show(ui, |ui| self.page(ui))
            .response
            .rect;

        self.show_toast(&ctx, area);
        if self.full_screen && !self.closing {
            self.exit_button(&ctx);
        }
        if !self.closing {
            self.pages.settings.show(&mut self.ctx, &ctx);
        }
        self.show_dialog(&ctx);
        self.show_closing(&ctx);
        if !self.full_screen && !ctx.input(|i| i.viewport().maximized).unwrap_or(false) {
            resize_edges(&ctx);
        }
        self.handle_requests();
    }
}

/// A button of the title bar that may open something; it never takes the keyboard from Android.
fn bar_button(ui: &mut Ui, glyph: &str, name: &str) -> Response {
    let colors = palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(34.0, 28.0), Sense::CLICK);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if response.hovered() {
        ui.painter().rect_filled(rect, 6.0, colors.card_hover);
    }
    let font = FontId::new(15.0, theme::icons());
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, font, colors.text);
    response.on_hover_text(name)
}

/// Frames per second over the top of the Android picture.
fn frame_counter(ui: &Ui, area: Rect, text: &str) {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(12.0), Color32::WHITE);
    let size = galley.size() + vec2(16.0, 8.0);
    // In the middle: Android's clock and icons are in the corners.
    let at = Rect::from_min_size(pos2(area.center().x - size.x / 2.0, area.top() + 6.0), size);
    ui.painter().rect_filled(at, 6.0, Color32::from_black_alpha(170));
    ui.painter().galley(at.min + vec2(8.0, 4.0), galley, Color32::WHITE);
}

/// The window has no frame of its own, so its edges are made draggable here.
fn resize_edges(ctx: &egui::Context) {
    const EDGE: f32 = 4.0;
    const CORNER: f32 = 10.0;
    let window = ctx.content_rect();
    let (left, top, right, bottom) = (window.left(), window.top(), window.right(), window.bottom());
    let area = |x1: f32, y1: f32, x2: f32, y2: f32| Rect::from_min_max(pos2(x1, y1), pos2(x2, y2));
    use CursorIcon::{ResizeHorizontal, ResizeNeSw, ResizeNwSe, ResizeVertical};
    let edges = [
        (ResizeDirection::North, area(left + CORNER, top, right - CORNER, top + EDGE), ResizeVertical),
        (ResizeDirection::South, area(left + CORNER, bottom - EDGE, right - CORNER, bottom), ResizeVertical),
        (ResizeDirection::West, area(left, top + CORNER, left + EDGE, bottom - CORNER), ResizeHorizontal),
        (ResizeDirection::East, area(right - EDGE, top + CORNER, right, bottom - CORNER), ResizeHorizontal),
        (ResizeDirection::NorthWest, area(left, top, left + CORNER, top + EDGE), ResizeNwSe),
        (ResizeDirection::NorthEast, area(right - CORNER, top, right, top + EDGE), ResizeNeSw),
        (ResizeDirection::SouthWest, area(left, bottom - CORNER, left + CORNER, bottom), ResizeNeSw),
        (ResizeDirection::SouthEast, area(right - CORNER, bottom - CORNER, right, bottom), ResizeNwSe),
    ];
    for (index, (direction, rect, cursor)) in edges.into_iter().enumerate() {
        egui::Area::new(egui::Id::unique(("resize", index)))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .constrain(false)
            .show(ctx, |ui| {
                let (_, response) = ui.allocate_exact_size(rect.size(), Sense::drag());
                if response.hovered() {
                    ui.ctx().set_cursor_icon(cursor);
                }
                if response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
                    ui.ctx().send_viewport_cmd(ViewportCommand::BeginResize(direction));
                }
            });
    }
}

fn dialog_body(ui: &mut Ui, dialog: &mut Dialog, answer: &mut Option<Option<String>>) {
    let width = if dialog.input.is_some() { 376.0 } else { 416.0 };
    ui.set_width(width);
    ui.spacing_mut().item_spacing.y = 16.0;
    widgets::heading(ui, &dialog.title);
    if let Some(input) = &mut dialog.input {
        let response = widgets::text_box(ui, input, "", width, 60);
        if dialog.focus_input {
            dialog.focus_input = false;
            response.request_focus();
            // The whole text is selected, so typing replaces it.
            let mut state = egui::text_edit::TextEditState::load(ui.ctx(), response.id).unwrap_or_default();
            let all = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(input.chars().count()),
            );
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), response.id);
        }
    } else {
        egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| widgets::body(ui, &dialog.message));
    }
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if let Some(cancel) = &dialog.cancel {
            if widgets::button(ui, cancel) {
                *answer = Some(None);
            }
        }
        if widgets::accent_button(ui, &dialog.confirm) {
            *answer = Some(Some(dialog.input.clone().unwrap_or_default()));
        }
    });
}

impl eframe::App for NovaApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(action) = self.actions.try_recv() {
            self.protected(action);
        }
        self.protected(|app| {
            app.handle_requests();
            app.handle_close();
            app.handle_keys();
            // Nothing may stay pressed once attention has moved elsewhere.
            let elsewhere = app.ctx.egui.input(|i| i.viewport().focused) == Some(false);
            if elsewhere || !app.ctx.dialogs.is_empty() || app.pages.settings.is_open() {
                app.device.release_input();
            }
            if !app.closing {
                app.update_stats();
            }
        });
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.protected(|app| app.draw(ui));
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        // While Android has the keyboard, the window's own controls must not react to the keys.
        if self.keyboard_taken() {
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                        | egui::Event::Ime(_)
                )
            });
        }
    }

    fn on_exit(&mut self) {
        self.device.set_shown(&mut self.ctx, false);
        let sessions: Vec<_> = self.ctx.services.sessions.values().cloned().collect();
        let adb = self.ctx.services.adb.clone();
        self.ctx.tasks.runtime().block_on(async move {
            if !sessions.is_empty() && tokio::time::timeout(Duration::from_secs(60), stop_all(sessions)).await.is_err()
            {
                log::warn("app", "Stopping Android on exit took too long");
            }
            // Ending the adb server too: nothing is left in the background.
            adb.shutdown().await;
        });
    }
}
