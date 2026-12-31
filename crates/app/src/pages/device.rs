//! The Home page: the live Android screen, or the reason there is none.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, FontId, Margin, MouseWheelUnit, PointerButton, Pos2, Rect, RichText, Sense, Stroke, Ui, vec2,
};
use nova_core::config::InstanceConfig;
use nova_core::control::{EmulatorControl, FrameStream, TouchPoint};
use nova_core::emulation::{BootStage, EmulatorSession, EmulatorState, stage_text};
use nova_core::hardware::{VirtualizationState, describe_virtualization, plan, warnings};
use nova_core::input::{KeyMapEngine, KeyMapProfile, ScrollGesture, point_to_panel};
use nova_core::paths::PortableLayout;
use nova_core::{CancellationToken, log, text};

use crate::app::PageId;
use crate::context::Ctx;
use crate::native::{self, Modifiers};
use crate::screen::AndroidScreen;
use crate::theme::palette;
use crate::widgets;

const FINGER_SLOTS: i32 = 10;
/// The finger is lifted once the wheel has rested, so Android does not read it as a fling.
const SCROLL_REST: Duration = Duration::from_millis(180);
const MOUSE: u64 = u64::MAX;

pub fn key_map_file(layout: &PortableLayout, instance: &InstanceConfig) -> PathBuf {
    layout.key_maps_dir().join(format!("{}.json", instance.id))
}

/// How the picture currently lies, shared with the things that send touches.
#[derive(Clone, Default)]
struct Geometry {
    rotation: Rc<Cell<i32>>,
    size: Rc<Cell<(i32, i32)>>,
}

pub struct DevicePage {
    screen: AndroidScreen,
    geometry: Geometry,
    /// Where the screen was last drawn.
    bounds: Rect,
    frames: Option<FrameStream>,
    streaming: Option<Arc<EmulatorSession>>,
    prepared: Option<Arc<EmulatorSession>>,
    booting: Option<(Arc<EmulatorSession>, Instant)>,
    shown: bool,
    focused: bool,
    /// Which Android finger each held pointer is, and where it last was.
    pointers: HashMap<u64, (i32, TouchPoint)>,
    /// Mouse buttons that are down.
    buttons: Vec<PointerButton>,
    touches: HashSet<u64>,
    mapping: Option<KeyMapEngine>,
    look_centre: (i32, i32),
    look_area: (f64, f64),
    clipboard_watch: Option<CancellationToken>,
    last_clipboard: String,
    scroll: Option<ScrollGesture>,
    scroll_until: Option<Instant>,
    overlay_height: f32,
}

impl Default for DevicePage {
    fn default() -> Self {
        Self {
            screen: AndroidScreen::default(),
            geometry: Geometry::default(),
            bounds: Rect::NOTHING,
            frames: None,
            streaming: None,
            prepared: None,
            booting: None,
            shown: true,
            focused: false,
            pointers: HashMap::new(),
            buttons: Vec::new(),
            touches: HashSet::new(),
            mapping: None,
            look_centre: (0, 0),
            look_area: (0.0, 0.0),
            clipboard_watch: None,
            last_clipboard: String::new(),
            scroll: None,
            scroll_until: None,
            overlay_height: 0.0,
        }
    }
}

fn running(ctx: &Ctx) -> Option<(Arc<EmulatorSession>, Arc<EmulatorControl>)> {
    let session = ctx.services.current().filter(|s| s.state() == EmulatorState::Running)?;
    let control = session.control()?;
    Some((session, control))
}

fn is_same(a: &Option<Arc<EmulatorSession>>, b: &Arc<EmulatorSession>) -> bool {
    a.as_ref().is_some_and(|a| Arc::ptr_eq(a, b))
}

/// Sends touches given in picture pixels to the engine, which wants them in the panel's own orientation.
fn touch_sender(
    session: &EmulatorSession,
    control: Arc<EmulatorControl>,
    geometry: &Geometry,
) -> impl FnMut(TouchPoint) + 'static {
    let (width, height) = (session.hardware().width, session.hardware().height);
    let rotation = geometry.rotation.clone();
    move |point| control.touch(&[point_to_panel(point, rotation.get(), width, height)])
}

fn send_paste(control: &EmulatorControl) {
    control.key("Control", true);
    control.key_press("v");
    control.key("Control", false);
}

impl DevicePage {
    /// Whether key presses go to Android.
    pub fn focused(&self) -> bool {
        self.focused
    }

    pub fn frames_received(&self) -> i64 {
        self.frames.as_ref().map_or(0, FrameStream::frames_received)
    }

    pub fn set_shown(&mut self, ctx: &mut Ctx, shown: bool) {
        self.shown = shown;
        if !shown {
            self.release_input();
        }
        self.refresh(ctx);
    }

    pub fn activated(&mut self, ctx: &mut Ctx) {
        self.refresh(ctx);
        if running(ctx).is_some() {
            self.focused = true;
        }
    }

    pub fn refresh(&mut self, ctx: &mut Ctx) {
        let session = ctx.services.current();
        match running(ctx) {
            Some((running, control)) if self.shown => {
                if !is_same(&self.streaming, &running) {
                    self.start_stream(ctx, running, control);
                }
            }
            _ => self.stop_stream(ctx),
        }

        if let Some((ready, control)) = running(ctx) {
            if !is_same(&self.prepared, &ready) {
                self.prepare(ctx, ready, control);
            }
        }
        let stale = self
            .prepared
            .as_ref()
            .is_some_and(|prepared| prepared.state() != EmulatorState::Running || !is_same(&session, prepared));
        if stale {
            // The instance stopped or another one was selected.
            if let Some(watch) = self.clipboard_watch.take() {
                watch.cancel();
            }
            self.prepared = None;
            self.set_mapping(None);
        }

        let state = session.as_ref().map_or(EmulatorState::Stopped, |s| s.state());
        if matches!(state, EmulatorState::Starting | EmulatorState::Booting) {
            if let Some(session) = session {
                if !self.booting.as_ref().is_some_and(|(booting, _)| Arc::ptr_eq(booting, &session)) {
                    self.booting = Some((session, Instant::now()));
                }
            }
        } else {
            self.booting = None;
        }
        if state != EmulatorState::Running {
            self.screen.clear();
        }
    }

    // ---- display ----

    fn start_stream(&mut self, ctx: &mut Ctx, session: Arc<EmulatorSession>, control: Arc<EmulatorControl>) {
        self.stop_stream(ctx);
        let map = ctx.services.layout.engine_temp_dir().join(format!("screen-{}.raw", session.instance().id));
        let sink = self.screen.sink(ctx.egui.clone());
        let mut frames = FrameStream::new(control, map);
        {
            let _runtime = ctx.tasks.runtime().enter();
            frames.start(session.hardware().width, session.hardware().height, sink);
        }
        self.frames = Some(frames);
        self.streaming = Some(session);
    }

    fn stop_stream(&mut self, ctx: &mut Ctx) {
        if let Some(frames) = self.frames.take() {
            ctx.tasks.runtime().spawn(frames.close());
        }
        if self.streaming.take().is_some_and(|s| s.state() != EmulatorState::Running) {
            self.screen.clear();
        }
    }

    fn prepare(&mut self, ctx: &mut Ctx, session: Arc<EmulatorSession>, control: Arc<EmulatorControl>) {
        // Lets the Rotate button turn apps that follow the device's orientation.
        if let Some(adb) = session.adb() {
            ctx.tasks.runtime().spawn(async move {
                if let Err(error) = adb.shell("settings put system accelerometer_rotation 1").await {
                    log::warn_with("display", "Auto-rotate could not be enabled", error.detail());
                }
            });
        }

        // Copies text copied inside Android to the Windows clipboard, when sharing is on.
        if let Some(watch) = self.clipboard_watch.take() {
            watch.cancel();
        }
        let watch = CancellationToken::new();
        self.clipboard_watch = Some(watch.clone());
        let tasks = ctx.tasks.clone();
        ctx.tasks.runtime().spawn(async move {
            let posted = tasks.clone();
            let outcome = control
                .watch_clipboard(&watch, move |text| {
                    posted.post(move |app| app.device.android_copied(&mut app.ctx, text));
                })
                .await;
            if let Err(error) = outcome {
                if !watch.is_cancelled() {
                    log::debug("clipboard", error.message());
                }
            }
        });

        self.prepared = Some(session);
        if self.shown {
            self.focused = true;
        }
    }

    fn android_copied(&mut self, ctx: &mut Ctx, text: String) {
        if !ctx.services.settings.share_clipboard || text.is_empty() || text == self.last_clipboard {
            return;
        }
        ctx.set_clipboard_text(&text);
        self.last_clipboard = text;
    }

    // ---- fingers ----

    fn send(&mut self, ctx: &Ctx, point: TouchPoint) {
        if let Some((session, control)) = running(ctx) {
            touch_sender(&session, control, &self.geometry)(point);
        }
    }

    /// Key map bindings use the low finger numbers, so pointers take the high ones while mapping.
    fn free_finger(&mut self) -> Option<i32> {
        let used: HashSet<i32> = self.pointers.values().map(|(finger, _)| *finger).collect();
        if self.scroll.as_ref().is_some_and(ScrollGesture::active) {
            self.end_scroll();
        }
        match &self.mapping {
            None => (0..FINGER_SLOTS).find(|i| !used.contains(i)),
            Some(mapping) => {
                (mapping.profile().bindings.len() as i32..=FINGER_SLOTS - 2).rev().find(|i| !used.contains(i))
            }
        }
    }

    fn looking(&self) -> bool {
        self.mapping.as_ref().is_some_and(KeyMapEngine::mouse_look_active)
    }

    /// `button` is None for a finger on a touch screen.
    fn press(&mut self, ctx: &Ctx, pointer: u64, position: Pos2, button: Option<PointerButton>) {
        self.focused = true;
        let Some((_, control)) = running(ctx) else { return };
        if self.looking() {
            return;
        }
        match button {
            Some(PointerButton::Secondary) => return control.key_press("GoBack"),
            Some(PointerButton::Middle) => return control.key_press("GoHome"),
            Some(PointerButton::Primary) | None => {}
            Some(_) => return,
        }
        let ((x, y), inside) = self.screen.map(self.bounds, position);
        if !inside || self.pointers.contains_key(&pointer) {
            return;
        }
        let Some(finger) = self.free_finger() else { return };
        let touch = TouchPoint { id: finger, x, y, down: true };
        self.pointers.insert(pointer, (finger, touch));
        self.send(ctx, touch);
    }

    fn drag(&mut self, ctx: &Ctx, pointer: u64, position: Pos2) {
        if self.looking() {
            return;
        }
        let Some(&(finger, last)) = self.pointers.get(&pointer) else { return };
        let ((x, y), _) = self.screen.map(self.bounds, position);
        if x == last.x && y == last.y {
            return;
        }
        let touch = TouchPoint { id: finger, x, y, down: true };
        self.pointers.insert(pointer, (finger, touch));
        self.send(ctx, touch);
    }

    fn lift(&mut self, ctx: &Ctx, pointer: u64) {
        if let Some((_, last)) = self.pointers.remove(&pointer) {
            self.send(ctx, TouchPoint { down: false, ..last });
        }
    }

    fn wheel(&mut self, ctx: &Ctx, position: Pos2, notches: egui::Vec2) {
        let Some((session, control)) = running(ctx) else { return };
        if self.looking() {
            return;
        }
        let ((x, y), inside) = self.screen.map(self.bounds, position);
        if !inside {
            return;
        }
        if self.scroll.is_none() {
            let Some(finger) = self.free_finger() else { return };
            self.scroll = Some(ScrollGesture::new(finger, touch_sender(&session, control, &self.geometry)));
        }
        if let Some(scroll) = &mut self.scroll {
            let (width, height) = self.screen.picture;
            scroll.scroll(x, y, f64::from(notches.x), f64::from(notches.y), width, height);
        }
        self.scroll_until = Some(Instant::now() + SCROLL_REST);
        ctx.egui.request_repaint_after(SCROLL_REST);
    }

    fn end_scroll(&mut self) {
        self.scroll_until = None;
        if let Some(mut scroll) = self.scroll.take() {
            scroll.end();
        }
    }

    fn pointer_events(&mut self, ctx: &Ctx, ui: &Ui) {
        let layer = ui.layer_id();
        let blocked = !ctx.dialogs.is_empty() || egui::Popup::is_any_open(&ctx.egui);
        let bounds = self.bounds;
        let on_screen = move |p: Pos2| !blocked && bounds.contains(p) && ctx.egui.layer_id_at(p) == Some(layer);
        let (events, latest) = ui.input(|i| (i.events.clone(), i.pointer.latest_pos()));

        for event in events {
            match event {
                egui::Event::Touch { id, phase, pos, .. } => match phase {
                    egui::TouchPhase::Start => {
                        if on_screen(pos) {
                            self.touches.insert(id.0);
                            self.press(ctx, id.0, pos, None);
                        }
                    }
                    egui::TouchPhase::Move => {
                        if self.touches.contains(&id.0) {
                            self.drag(ctx, id.0, pos);
                        }
                    }
                    egui::TouchPhase::End | egui::TouchPhase::Cancel => {
                        if self.touches.remove(&id.0) {
                            self.lift(ctx, id.0);
                        }
                    }
                },
                // A touch screen also pretends to be a mouse; its own events above are the real ones.
                egui::Event::PointerButton { pos, button, pressed, .. } if self.touches.is_empty() => {
                    if pressed {
                        // Only the first button down is a press, and only the last one up a release.
                        if !self.buttons.contains(&button) {
                            self.buttons.push(button);
                            if self.buttons.len() == 1 && on_screen(pos) {
                                self.press(ctx, MOUSE, pos, Some(button));
                            }
                        }
                    } else {
                        self.buttons.retain(|held| *held != button);
                        if self.buttons.is_empty() {
                            self.lift(ctx, MOUSE);
                        }
                    }
                }
                egui::Event::PointerMoved(pos) if self.touches.is_empty() => self.drag(ctx, MOUSE, pos),
                egui::Event::MouseWheel { unit, delta, .. } => {
                    if let Some(position) = latest.filter(|p| on_screen(*p)) {
                        let notches = if unit == MouseWheelUnit::Point { delta / 50.0 } else { delta };
                        self.wheel(ctx, position, notches);
                    }
                }
                _ => {}
            }
        }
    }

    // ---- keyboard ----

    /// Returns whether the key was used, so that its character is not typed as well.
    pub fn key_down(&mut self, ctx: &mut Ctx, name: &str, modifiers: Modifiers) -> bool {
        let Some((_, control)) = running(ctx) else { return false };

        if let Some(mapping) = &mut self.mapping {
            let look = mapping.profile().mouse_look.clone();
            if mapping.mouse_look_active() && (name == "Escape" || name == look.toggle_key) {
                mapping.stop_mouse_look();
                return true;
            }
            if look.enabled && name == look.toggle_key {
                self.start_mouse_look(ctx);
                return true;
            }
            if !(modifiers.ctrl || modifiers.alt || modifiers.win) && mapping.key_down(name) {
                return true;
            }
        }

        // Alt and Windows combinations belong to Windows.
        if modifiers.alt || modifiers.win {
            return false;
        }

        if modifiers.ctrl {
            if name == "V" {
                self.paste(ctx, control);
                return true;
            }
            let letter = match name {
                "A" => "a",
                "C" => "c",
                "X" => "x",
                "Z" => "z",
                "Y" => "y",
                _ => return false,
            };
            control.key("Control", true);
            control.key_press(letter);
            control.key("Control", false);
            return true;
        }

        let key = match name {
            "Return" => "Enter",
            "Back" => "Backspace",
            "Delete" => "Delete",
            "Tab" => "Tab",
            "Escape" => "GoBack",
            "Left" => "ArrowLeft",
            "Right" => "ArrowRight",
            "Up" => "ArrowUp",
            "Down" => "ArrowDown",
            "Home" => "Home",
            "End" => "End",
            "PageUp" => "PageUp",
            "PageDown" => "PageDown",
            _ => return false,
        };
        if modifiers.shift {
            control.key("Shift", true);
        }
        control.key_press(key);
        if modifiers.shift {
            control.key("Shift", false);
        }
        true
    }

    pub fn key_up(&mut self, name: &str) {
        if let Some(mapping) = &mut self.mapping {
            mapping.key_up(name);
        }
    }

    pub fn type_text(&mut self, ctx: &mut Ctx, text: &str) {
        if text.is_empty() {
            return;
        }
        let Some((_, control)) = running(ctx) else { return };
        if text.is_ascii() {
            control.text(text);
            return;
        }
        // The virtual keyboard only knows plain ASCII; other characters are pasted.
        self.last_clipboard = text.to_string();
        let text = text.to_string();
        ctx.guard(
            async move {
                control.set_clipboard(&text).await?;
                send_paste(&control);
                Ok(())
            },
            |_, ()| {},
        );
    }

    fn paste(&mut self, ctx: &mut Ctx, control: Arc<EmulatorControl>) {
        let text = if ctx.services.settings.share_clipboard { ctx.clipboard_text() } else { None };
        if let Some(text) = &text {
            self.last_clipboard = text.clone();
        }
        ctx.guard(
            async move {
                if let Some(text) = text {
                    control.set_clipboard(&text).await?;
                }
                send_paste(&control);
                Ok(())
            },
            |_, ()| {},
        );
    }

    // ---- key mapping ----

    pub fn mapping_on(&self) -> bool {
        self.mapping.is_some()
    }

    pub fn toggle_mapping(&mut self, ctx: &mut Ctx) {
        if self.mapping.is_some() {
            self.set_mapping(None);
            return;
        }
        let Some((session, control)) = running(ctx) else { return };
        let profile = KeyMapProfile::load(&key_map_file(&ctx.services.layout, &session.instance()));
        let size = self.geometry.size.clone();
        let engine = KeyMapEngine::new(profile, touch_sender(&session, control, &self.geometry), move || {
            let (width, height) = size.get();
            (width.max(1), height.max(1))
        });
        self.set_mapping(Some(engine));
        self.focused = true;
    }

    /// Picks up edits made in the key mapping page.
    pub fn reload_mapping(&mut self, ctx: &mut Ctx) {
        if self.mapping.is_none() {
            return;
        }
        self.set_mapping(None);
        self.toggle_mapping(ctx);
    }

    fn set_mapping(&mut self, mapping: Option<KeyMapEngine>) {
        if self.mapping.is_none() && mapping.is_none() {
            return;
        }
        self.release_input();
        self.mapping = mapping;
    }

    fn start_mouse_look(&mut self, ctx: &Ctx) {
        let Some(mapping) = &mut self.mapping else { return };
        let area = self.screen.picture_area(self.bounds);
        if area.width() <= 0.0 {
            return;
        }
        let scale = ctx.egui.pixels_per_point();
        let centre = area.center();
        self.look_centre =
            ctx.window.client_to_screen((centre.x * scale).round() as i32, (centre.y * scale).round() as i32);
        self.look_area = (f64::from(area.width() * scale), f64::from(area.height() * scale));
        native::set_cursor_position(self.look_centre.0, self.look_centre.1);
        mapping.start_mouse_look();
    }

    /// Turns the pointer's distance from the centre into a drag, then puts it back.
    fn follow_mouse(&mut self, scale: f32) {
        let Some(mapping) = &mut self.mapping else { return };
        if !mapping.mouse_look_active() {
            return;
        }
        let Some((x, y)) = native::cursor_position() else { return };
        let (dx, dy) = (f64::from(x - self.look_centre.0), f64::from(y - self.look_centre.1));
        let scale = f64::from(scale);
        if (dx.abs() < scale && dy.abs() < scale) || self.look_area.0 <= 0.0 {
            return;
        }
        mapping.mouse_move(dx / self.look_area.0, dy / self.look_area.1);
        native::set_cursor_position(self.look_centre.0, self.look_centre.1);
    }

    /// Lifts every finger so nothing stays pressed when attention moves elsewhere.
    pub fn release_input(&mut self) {
        let held: Vec<TouchPoint> = self.pointers.drain().map(|(_, (_, last))| last).collect();
        if let Some(prepared) = self.prepared.clone() {
            if let Some(control) = prepared.control() {
                let mut send = touch_sender(&prepared, control, &self.geometry);
                for last in held {
                    send(TouchPoint { down: false, ..last });
                }
            }
        }
        self.buttons.clear();
        self.touches.clear();
        self.end_scroll();
        if let Some(mapping) = &mut self.mapping {
            mapping.stop_mouse_look();
            mapping.release_all();
        }
    }

    // ---- drawing ----

    pub fn ui(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.bounds = rect;
        self.screen.present(&ctx.egui);
        self.geometry.rotation.set(self.screen.rotation);
        self.geometry.size.set(self.screen.picture);

        // A control elsewhere that takes the keyboard takes it from Android.
        if ctx.egui.memory(|m| m.focused()).is_some() || egui::Popup::is_any_open(&ctx.egui) {
            if self.focused {
                self.release_input();
                self.focused = false;
            }
        }
        if running(ctx).is_some() {
            self.pointer_events(ctx, ui);
        }
        if self.scroll_until.is_some_and(|at| Instant::now() >= at) {
            self.end_scroll();
        } else if self.scroll_until.is_some() {
            ctx.egui.request_repaint_after(SCROLL_REST);
        }
        self.follow_mouse(ctx.egui.pixels_per_point());
        if self.looking() && ui.rect_contains_pointer(rect) {
            ctx.egui.set_cursor_icon(egui::CursorIcon::None);
        }

        self.screen.paint(ui.painter(), rect);
        self.badge(ui, rect);

        let session = ctx.services.current();
        let state = session.as_ref().map_or(EmulatorState::Stopped, |s| s.state());
        if state != EmulatorState::Running {
            self.overlay(ctx, ui, rect, session, state);
        }
    }

    fn badge(&self, ui: &Ui, rect: Rect) {
        let Some(mapping) = &self.mapping else { return };
        let look = &mapping.profile().mouse_look;
        let mut label = "Keyboard mapping on · F12 to turn off".to_string();
        if look.enabled {
            label.push_str(&format!(" · {} captures the mouse", look.toggle_key));
        }
        let galley = ui.painter().layout_no_wrap(label, FontId::proportional(12.0), Color32::WHITE);
        let area = Rect::from_min_size(rect.min + vec2(10.0, 10.0), galley.size() + vec2(20.0, 10.0));
        ui.painter().rect_filled(area, 8.0, palette(ui).accent.gamma_multiply(0.85));
        ui.painter().galley(area.min + vec2(10.0, 5.0), galley, Color32::WHITE);
    }

    fn overlay(
        &mut self,
        ctx: &mut Ctx,
        ui: &mut Ui,
        rect: Rect,
        session: Option<Arc<EmulatorSession>>,
        state: EmulatorState,
    ) {
        let colors = palette(ui);
        let mut area = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        area.set_clip_rect(rect);
        egui::ScrollArea::vertical().id_salt("overlay").auto_shrink([false, false]).show(&mut area, |ui| {
            // Centred, unless it is taller than the window.
            let top = ((rect.height() - self.overlay_height) / 2.0).max(24.0);
            ui.add_space(top);
            let height = widgets::centred_width(ui, (460.0f32).min(rect.width() - 48.0), |ui| {
                let card = egui::Frame::new()
                    .fill(colors.card)
                    .stroke(Stroke::new(1.0, colors.stroke))
                    .corner_radius(12)
                    .inner_margin(Margin::same(24))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        match (state, &session) {
                            (EmulatorState::Starting | EmulatorState::Booting, Some(s)) => {
                                self.booting_view(ctx, ui, s)
                            }
                            (EmulatorState::Stopping, _) => widgets::column(ui, 14.0, |ui| {
                                widgets::heading(ui, "Shutting down");
                                widgets::busy_bar(ui, ui.available_width());
                                widgets::muted(ui, "Android is closing its files.");
                            }),
                            (EmulatorState::Failed, Some(s)) => failed_view(ctx, ui, s),
                            _ => off_view(ctx, ui),
                        }
                    });
                card.response.rect.height()
            });
            ui.add_space(24.0);
            if (height - self.overlay_height).abs() > 0.5 {
                self.overlay_height = height;
                ui.ctx().request_repaint();
            }
        });
    }

    fn booting_view(&self, ctx: &mut Ctx, ui: &mut Ui, session: &Arc<EmulatorSession>) {
        let instance = session.instance();
        let name = ctx.services.instances.find(&instance.id).map_or(instance.name.clone(), |i| i.name.clone());
        widgets::column(ui, 14.0, |ui| {
            widgets::heading(ui, &format!("Starting {name}"));
            widgets::busy_bar(ui, ui.available_width());
            widgets::column(ui, 6.0, |ui| {
                for stage in BootStage::ALL {
                    let done = stage < session.stage();
                    let current = stage == session.stage();
                    let mark = if done {
                        "✓"
                    } else if current {
                        "●"
                    } else {
                        "○"
                    };
                    let mut line = RichText::new(format!("{mark}  {}", stage_text(stage)));
                    if current {
                        line = line.family(crate::theme::semibold());
                    } else if !done {
                        line = line.color(palette(ui).text.gamma_multiply(0.5));
                    }
                    ui.label(line);
                }
            });
            let elapsed = self.booting.as_ref().map_or(0, |(_, since)| since.elapsed().as_secs());
            widgets::muted(ui, &format!("Elapsed {}:{:02}", elapsed / 60, elapsed % 60));
            ui.ctx().request_repaint_after(Duration::from_secs(1));
            widgets::muted(
                ui,
                "The first start after setup or a data reset takes several minutes while Android prepares itself.",
            );
            if widgets::button(ui, "Cancel") {
                ctx.stop(&instance.id);
            }
        });
    }
}

fn off_view(ctx: &mut Ctx, ui: &mut Ui) {
    let instance = ctx.services.selected().cloned().filter(|_| !ctx.services.needs_setup());
    let Some(instance) = instance else {
        widgets::column(ui, 12.0, |ui| {
            widgets::heading(ui, "Finish setting up");
            widgets::body(ui, "NovaDroid needs to download the Android engine and a system image into this folder.");
            if widgets::accent_button(ui, "Open setup") {
                ctx.navigate(PageId::Setup);
            }
        });
        return;
    };

    let image = ctx.services.image_for(&instance).map(|i| i.display_name());
    let hardware = plan(&instance, &ctx.services.host);
    widgets::column(ui, 10.0, |ui| {
        widgets::heading(ui, &instance.name);
        widgets::muted(ui, image.as_deref().unwrap_or("System image not installed"));
        widgets::muted(
            ui,
            &format!(
                "{} profile · {} cores · {} GB RAM · {}×{}",
                hardware.profile.name(),
                hardware.cpu_cores,
                text::short(f64::from(hardware.ram_mb) / 1024.0),
                hardware.width,
                hardware.height
            ),
        );
        let warn = palette(ui).warn;
        for warning in warnings(&hardware, &ctx.services.host) {
            widgets::colored(ui, &warning, warn);
        }
        let virtualization = ctx.services.host.virtualization;
        if virtualization != VirtualizationState::Available && instance.hardware_acceleration {
            widgets::body(ui, describe_virtualization(virtualization));
        }
        if widgets::accent_button_if(ui, image.is_some(), "Start Android") {
            ctx.start(&instance.id, false);
        }
    });
}

fn failed_view(ctx: &mut Ctx, ui: &mut Ui, session: &Arc<EmulatorSession>) {
    let instance = session.instance();
    let message = session.snapshot().failure_message.unwrap_or_else(|| "No details were reported.".into());
    widgets::column(ui, 14.0, |ui| {
        widgets::heading(ui, "Android could not run");
        let failure = egui::ScrollArea::vertical().id_salt("failure").max_height(220.0).min_scrolled_height(220.0);
        failure.show(ui, |ui| widgets::body(ui, &message));
        widgets::wrap(ui, |ui| {
            if widgets::accent_button(ui, "Try again") {
                ctx.start(&instance.id, false);
            }
            if widgets::button(ui, "Open logs folder") {
                ctx.open_folder(&ctx.services.layout.logs_dir());
            }
            if widgets::button(ui, "Reset Android data") {
                let id = instance.id.clone();
                ctx.confirm(
                    "Reset Android data?",
                    &format!("Every app and file inside '{}' will be erased. This cannot be undone.", instance.name),
                    "Erase and start",
                    move |app| app.ctx.start(&id, true),
                );
            }
        });
    });
}
