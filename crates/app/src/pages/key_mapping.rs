//! Visual editor: drag markers onto a picture of the Android screen and give them keys.

use eframe::egui::{
    self, Align2, Color32, ColorImage, CursorIcon, FontId, Rect, Sense, Stroke, TextureHandle, Ui, pos2, vec2,
};
use nova_core::hardware::plan;
use nova_core::input::{BindingKind, KeyBinding, KeyMapProfile};
use nova_core::log;

use super::device::key_map_file;
use crate::app::NovaApp;
use crate::context::{Ctx, Request};
use crate::theme;
use crate::widgets;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Marker {
    Binding(usize),
    Look,
}

/// Which key is waiting to be pressed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Toggle,
    Key(usize),
    Up(usize),
    Down(usize),
    Left(usize),
    Right(usize),
}

pub struct KeyMappingPage {
    profile: KeyMapProfile,
    instance: Option<String>,
    selected: Option<Marker>,
    capture: Option<Slot>,
    hint: String,
    background: Option<TextureHandle>,
}

impl Default for KeyMappingPage {
    fn default() -> Self {
        Self {
            profile: KeyMapProfile::game_preset(),
            instance: None,
            selected: None,
            capture: None,
            hint: String::new(),
            background: None,
        }
    }
}

impl KeyMappingPage {
    pub fn activated(&mut self, ctx: &mut Ctx) {
        let selected = ctx.services.selected();
        if selected.map(|i| &i.id) != self.instance.as_ref() {
            self.instance = selected.map(|i| i.id.clone());
            self.selected = None;
            self.profile = selected.map_or_else(KeyMapProfile::game_preset, |instance| {
                KeyMapProfile::load(&key_map_file(&ctx.services.layout, instance))
            });
        }
        self.capture = None;
        self.refresh_picture(ctx);
    }

    pub fn capturing(&self) -> bool {
        self.capture.is_some()
    }

    /// The key the user pressed for the waiting slot.
    pub fn capture(&mut self, ctx: &mut Ctx, key: &str) {
        let Some(slot) = self.capture.take() else { return };
        // Escape cancels; F11 and F12 belong to NovaDroid itself.
        if matches!(key, "Escape" | "F11" | "F12") {
            return;
        }
        let key = key.to_string();
        let bindings = &mut self.profile.bindings;
        match slot {
            Slot::Toggle => self.profile.mouse_look.toggle_key = key,
            Slot::Key(i) => assign(bindings, i, |b| b.key = key),
            Slot::Up(i) => assign(bindings, i, |b| b.up = key),
            Slot::Down(i) => assign(bindings, i, |b| b.down = key),
            Slot::Left(i) => assign(bindings, i, |b| b.left = key),
            Slot::Right(i) => assign(bindings, i, |b| b.right = key),
        }
        self.changed(ctx);
    }

    fn changed(&mut self, ctx: &mut Ctx) {
        self.capture = None;
        let Some(instance) = self.instance.as_deref().and_then(|id| ctx.services.instances.find(id)) else { return };
        match self.profile.save(&key_map_file(&ctx.services.layout, instance)) {
            Ok(()) => {
                ctx.requests.push_back(Request::ReloadMapping);
                self.hint = "Saved. Drag a marker to move it.".into();
            }
            Err(error) => {
                log::warn_with("keymap", "The key map could not be saved", error.detail());
                self.hint = format!("Could not save: {}", error.message());
            }
        }
    }

    fn add(&mut self, ctx: &mut Ctx, binding: KeyBinding) {
        if self.profile.bindings.len() >= 9 {
            self.hint = "Nine bindings is the most Android can hold down at once.".into();
            return;
        }
        self.profile.bindings.push(binding);
        self.selected = Some(Marker::Binding(self.profile.bindings.len() - 1));
        self.changed(ctx);
    }

    fn refresh_picture(&mut self, ctx: &mut Ctx) {
        let Some(control) = ctx.control() else {
            self.background = None;
            self.hint = "Start Android and press 'Refresh picture' to place keys over your game.".into();
            return;
        };
        let egui = ctx.egui.clone();
        ctx.tasks.spawn(
            async move {
                let png = control.screenshot_png().await.map_err(|e| e.message())?;
                let picture = image::load_from_memory(&png).map_err(|e| e.to_string())?.into_rgba8();
                let size = [picture.width() as usize, picture.height() as usize];
                Ok::<_, String>(ColorImage::from_rgba_unmultiplied(size, &picture))
            },
            move |app: &mut NovaApp, result| match result {
                Ok(picture) => {
                    app.pages.key_mapping.background =
                        Some(egui.load_texture("keymap", picture, egui::TextureOptions::LINEAR));
                }
                Err(error) => log::warn_with("keymap", "No screenshot for the editor", error),
            },
        );
    }

    fn editor_size(&self, ctx: &Ctx) -> egui::Vec2 {
        let aspect = match &self.background {
            Some(picture) if picture.resolution()[1] > 0 => {
                picture.resolution()[0] as f32 / picture.resolution()[1] as f32
            }
            _ => self
                .instance
                .as_deref()
                .and_then(|id| ctx.services.instances.find(id))
                .map(|instance| plan(instance, &ctx.services.host))
                .map_or(9.0 / 16.0, |h| h.width as f32 / h.height.max(1) as f32),
        };
        let height = 520.0;
        let width = height * aspect;
        if width > 780.0 { vec2(780.0, 780.0 / aspect) } else { vec2(width, height) }
    }

    pub fn ui(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        let subtitle = "Keys only turn into touches while mapping is switched on with F12 on the Home page. Ordinary \
                        typing is never affected.";
        widgets::page(ui, "Keyboard mapping", Some(subtitle), |ui| {
            self.commands(ctx, ui);
            self.look_settings(ctx, ui);
            if !self.hint.is_empty() {
                widgets::muted(ui, &self.hint);
            }
            self.canvas(ctx, ui);
            self.editor(ctx, ui);
        });
    }

    fn commands(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        let tap = |kind, key: &str, x, y| KeyBinding { kind, key: key.into(), x, y, ..Default::default() };
        widgets::wrap(ui, |ui| {
            if widgets::button(ui, "Add tap key") {
                self.add(ctx, tap(BindingKind::Tap, "E", 0.5, 0.5));
            }
            if widgets::button(ui, "Add joystick (WASD)") {
                self.add(ctx, tap(BindingKind::Joystick, "", 0.2, 0.7));
            }
            if widgets::button(ui, "Add swipe") {
                self.add(ctx, tap(BindingKind::Swipe, "Q", 0.5, 0.6));
            }
            if widgets::button(ui, "Game preset") {
                self.profile = KeyMapProfile::game_preset();
                self.selected = None;
                self.changed(ctx);
            }
            if widgets::button(ui, "Clear all") {
                self.profile.bindings.clear();
                self.profile.mouse_look.enabled = false;
                self.selected = None;
                self.changed(ctx);
            }
            if widgets::button(ui, "Refresh picture") {
                self.refresh_picture(ctx);
            }
        });
    }

    fn look_settings(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        widgets::wrap(ui, |ui| {
            if widgets::checkbox(ui, &mut self.profile.mouse_look.enabled, "Mouse look: the mouse turns the view")
                .changed()
            {
                self.changed(ctx);
            }
            ui.label("Sensitivity");
            let mut value = Some(self.profile.mouse_look.sensitivity);
            if widgets::number_box(ui, "sensitivity", &mut value, 0.2..=5.0, 0.1, 1, "", 130.0) {
                if let Some(value) = value {
                    self.profile.mouse_look.sensitivity = value;
                    self.changed(ctx);
                }
            }
        });
    }

    /// The picture with the markers on it.
    fn canvas(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        let size = self.editor_size(ctx);
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(area, 8.0, Color32::from_rgb(0x05, 0x06, 0x0A));
        if let Some(picture) = &self.background {
            egui::Image::new(picture).corner_radius(8).paint_at(ui, area);
        }

        let mut released = false;
        let mut markers: Vec<(Marker, String, f64, f64, f32)> = self
            .profile
            .bindings
            .iter()
            .enumerate()
            .map(|(index, binding)| {
                let diameter = if binding.kind == BindingKind::Joystick {
                    (binding.radius as f32 * 2.0 * size.x.min(size.y)).max(44.0)
                } else {
                    40.0
                };
                (Marker::Binding(index), binding.describe(), binding.x, binding.y, diameter)
            })
            .collect();
        if self.profile.mouse_look.enabled {
            let look = &self.profile.mouse_look;
            markers.push((Marker::Look, "Look".into(), look.x, look.y, 48.0));
        }

        for (marker, label, x, y, diameter) in markers {
            let centre = pos2(area.left() + x as f32 * size.x, area.top() + y as f32 * size.y);
            let place = Rect::from_center_size(centre, vec2(diameter, diameter));
            let id = ui.make_persistent_id(match marker {
                Marker::Binding(index) => index,
                Marker::Look => usize::MAX,
            });
            let response = ui.interact(place, id, Sense::click_and_drag()).on_hover_cursor(CursorIcon::Move);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
            if response.is_pointer_button_down_on() {
                self.selected = Some(marker);
            }
            let mut centre = centre;
            if response.dragged() {
                if let Some(pointer) = response.interact_pointer_pos() {
                    let nx = f64::from(((pointer.x - area.left()) / size.x).clamp(0.0, 1.0));
                    let ny = f64::from(((pointer.y - area.top()) / size.y).clamp(0.0, 1.0));
                    match marker {
                        Marker::Binding(index) => assign(&mut self.profile.bindings, index, |b| {
                            b.x = nx;
                            b.y = ny;
                        }),
                        Marker::Look => (self.profile.mouse_look.x, self.profile.mouse_look.y) = (nx, ny),
                    }
                    centre = pos2(area.left() + nx as f32 * size.x, area.top() + ny as f32 * size.y);
                }
            }
            released |= response.drag_stopped() || response.clicked();

            let selected = self.selected == Some(marker);
            let fill = if selected {
                Color32::from_rgba_unmultiplied(0x7C, 0x5C, 0xFF, 0xD0)
            } else {
                Color32::from_rgba_unmultiplied(0x14, 0xA8, 0xD0, 0x90)
            };
            let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
            painter.circle(centre, diameter / 2.0, fill, Stroke::new(if selected { 2.0 } else { 1.0 }, Color32::WHITE));
            let font = FontId::new(12.0, theme::semibold());
            painter.text(centre, Align2::CENTER_CENTER, label, font, Color32::WHITE);
        }
        if released {
            self.changed(ctx);
        }
    }

    fn key_field(ui: &mut Ui, capture: &mut Option<Slot>, label: &str, slot: Slot, current: &str) {
        widgets::field(ui, label, None, |ui| {
            let text = if *capture == Some(slot) { "Press a key…" } else { current };
            if ui.add(egui::Button::new(text).min_size(vec2(120.0, 32.0))).clicked() {
                *capture = Some(slot);
            }
        });
    }

    fn editor(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        let mut changed = false;
        let mut remove = None;
        widgets::card(ui, 8.0, |ui| {
            if self.selected == Some(Marker::Look) && self.profile.mouse_look.enabled {
                widgets::heading(ui, "Mouse look");
                let current = self.profile.mouse_look.toggle_key.clone();
                Self::key_field(ui, &mut self.capture, "Capture / release key", Slot::Toggle, &current);
                widgets::muted(
                    ui,
                    "While captured, moving the mouse drags a finger from this spot. Press the key again or Esc to release.",
                );
                return;
            }
            let Some(Marker::Binding(index)) = self.selected else {
                widgets::muted(ui, "Select a marker to change its key.");
                return;
            };
            let Some(binding) = self.profile.bindings.get_mut(index) else {
                widgets::muted(ui, "Select a marker to change its key.");
                return;
            };

            widgets::heading(
                ui,
                match binding.kind {
                    BindingKind::Joystick => "Joystick",
                    BindingKind::Swipe => "Swipe",
                    BindingKind::Tap => "Tap",
                },
            );
            let fraction = |ui: &mut Ui, label: &str, hint: &str, value: &mut f64, minimum: f64, maximum: f64| {
                widgets::field(ui, label, Some(hint), |ui| {
                    let mut typed = Some(*value);
                    if widgets::number_box(ui, (label, index), &mut typed, minimum..=maximum, 0.01, 2, "", 150.0) {
                        if let Some(typed) = typed {
                            *value = typed;
                            return true;
                        }
                    }
                    false
                })
            };
            if binding.kind == BindingKind::Joystick {
                let capture = &mut self.capture;
                Self::key_field(ui, capture, "Up", Slot::Up(index), &binding.up);
                Self::key_field(ui, capture, "Down", Slot::Down(index), &binding.down);
                Self::key_field(ui, capture, "Left", Slot::Left(index), &binding.left);
                Self::key_field(ui, capture, "Right", Slot::Right(index), &binding.right);
                changed |= fraction(ui, "Reach", "Share of the screen's shorter side", &mut binding.radius, 0.03, 0.4);
            } else {
                Self::key_field(ui, &mut self.capture, "Key", Slot::Key(index), &binding.key);
                if binding.kind == BindingKind::Swipe {
                    changed |= fraction(
                        ui,
                        "Move across",
                        "Share of width, negative is left",
                        &mut binding.swipe_x,
                        -1.0,
                        1.0,
                    );
                    changed |=
                        fraction(ui, "Move down", "Share of height, negative is up", &mut binding.swipe_y, -1.0, 1.0);
                }
            }
            if widgets::button(ui, "Remove") {
                remove = Some(index);
            }
        });
        if let Some(index) = remove {
            if index < self.profile.bindings.len() {
                self.profile.bindings.remove(index);
                self.selected = None;
                changed = true;
            }
        }
        if changed {
            self.changed(ctx);
        }
    }
}

fn assign(bindings: &mut [KeyBinding], index: usize, change: impl FnOnce(&mut KeyBinding)) {
    if let Some(binding) = bindings.get_mut(index) {
        change(binding);
    }
}
