//! Turns key presses and mouse movement into touches. It only runs while the user has switched
//! mapping on, so ordinary typing and Windows shortcuts are never affected.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::TouchSink;
use crate::Result;
use crate::config::{self, ConfigFile, config_enum};
use crate::control::TouchPoint;

const MAX_FINGERS: usize = 9;
const LOOK_FINGER: i32 = 9;

config_enum!(BindingKind {
    // A finger rests on the spot for as long as the key is held.
    Tap,
    // Four keys drag a virtual stick around a centre point.
    Joystick,
    // One press flicks from the spot by an offset.
    Swipe,
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeyBinding {
    pub kind: BindingKind,
    pub key: String,
    pub up: String,
    pub down: String,
    pub left: String,
    pub right: String,

    // Positions are fractions of the screen (0..1) so a map works at any resolution.
    pub x: f64,
    pub y: f64,
    pub radius: f64,
    pub swipe_x: f64,
    pub swipe_y: f64,
}

impl Default for KeyBinding {
    fn default() -> Self {
        Self {
            kind: BindingKind::Tap,
            key: String::new(),
            up: "W".into(),
            down: "S".into(),
            left: "A".into(),
            right: "D".into(),
            x: 0.0,
            y: 0.0,
            radius: 0.12,
            swipe_x: 0.0,
            swipe_y: -0.2,
        }
    }
}

impl KeyBinding {
    pub fn describe(&self) -> String {
        match self.kind {
            BindingKind::Joystick => format!("{}{}{}{}", self.up, self.left, self.down, self.right),
            BindingKind::Swipe => format!("{} ⇢", self.key),
            BindingKind::Tap => self.key.clone(),
        }
    }

    pub fn uses(&self, key: &str) -> bool {
        match self.kind {
            BindingKind::Joystick => [&self.up, &self.down, &self.left, &self.right].iter().any(|k| *k == key),
            _ => self.key == key,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MouseLookSettings {
    pub enabled: bool,
    /// Key that captures and releases the mouse.
    pub toggle_key: String,
    pub x: f64,
    pub y: f64,
    pub sensitivity: f64,
}

impl Default for MouseLookSettings {
    fn default() -> Self {
        Self { enabled: false, toggle_key: "Tab".into(), x: 0.7, y: 0.5, sensitivity: 1.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeyMapProfile {
    pub name: String,
    pub bindings: Vec<KeyBinding>,
    pub mouse_look: MouseLookSettings,
}

impl Default for KeyMapProfile {
    fn default() -> Self {
        Self { name: "Default".into(), bindings: Vec::new(), mouse_look: MouseLookSettings::default() }
    }
}

impl ConfigFile for KeyMapProfile {
    const NAMES: &'static [&'static str] = &[
        "name",
        "bindings",
        "mouseLook",
        "kind",
        "key",
        "up",
        "down",
        "left",
        "right",
        "x",
        "y",
        "radius",
        "swipeX",
        "swipeY",
        "enabled",
        "toggleKey",
        "sensitivity",
    ];
}

impl KeyMapProfile {
    pub fn game_preset() -> Self {
        Self {
            bindings: vec![
                KeyBinding { kind: BindingKind::Joystick, x: 0.18, y: 0.72, radius: 0.12, ..Default::default() },
                KeyBinding { kind: BindingKind::Tap, key: "Space".into(), x: 0.85, y: 0.75, ..Default::default() },
            ],
            ..Default::default()
        }
    }

    pub fn load(file: &Path) -> Self {
        config::load(file).unwrap_or_else(Self::game_preset)
    }

    pub fn save(&self, file: &Path) -> Result<()> {
        config::save(file, self)
    }
}

pub struct KeyMapEngine {
    profile: KeyMapProfile,
    send: TouchSink,
    screen: Box<dyn Fn() -> (i32, i32)>,
    held: HashSet<String>,
    down: BTreeMap<i32, (i32, i32)>,
    look: (f64, f64),
    mouse_look_active: bool,
}

impl KeyMapEngine {
    /// `screen` gives the current size of the picture in pixels.
    pub fn new(
        profile: KeyMapProfile,
        send: impl FnMut(TouchPoint) + 'static,
        screen: impl Fn() -> (i32, i32) + 'static,
    ) -> Self {
        Self {
            profile,
            send: Box::new(send),
            screen: Box::new(screen),
            held: HashSet::new(),
            down: BTreeMap::new(),
            look: (0.0, 0.0),
            mouse_look_active: false,
        }
    }

    pub fn profile(&self) -> &KeyMapProfile {
        &self.profile
    }

    pub fn mouse_look_active(&self) -> bool {
        self.mouse_look_active
    }

    pub fn is_mapped(&self, key: &str) -> bool {
        self.profile.bindings.iter().take(MAX_FINGERS).any(|b| b.uses(key))
    }

    fn pixel(&self, x: f64, y: f64) -> (i32, i32) {
        let (width, height) = (self.screen)();
        (
            ((x * f64::from(width)).round_ties_even() as i32).clamp(0, (width - 1).max(0)),
            ((y * f64::from(height)).round_ties_even() as i32).clamp(0, (height - 1).max(0)),
        )
    }

    fn finger(&mut self, id: i32, point: (i32, i32), down: bool) {
        if down {
            self.down.insert(id, point);
        } else {
            self.down.remove(&id);
        }
        (self.send)(TouchPoint { id, x: point.0, y: point.1, down });
    }

    fn bindings_using(&self, key: &str) -> Vec<(i32, KeyBinding)> {
        (0..)
            .zip(self.profile.bindings.iter().take(MAX_FINGERS))
            .filter(|(_, binding)| binding.uses(key))
            .map(|(index, binding)| (index, binding.clone()))
            .collect()
    }

    pub fn key_down(&mut self, key: &str) -> bool {
        let repeat = !self.held.insert(key.to_string());
        let used = self.bindings_using(key);
        let handled = !used.is_empty();
        if repeat {
            return handled;
        }
        for (index, binding) in used {
            match binding.kind {
                BindingKind::Tap => {
                    let point = self.pixel(binding.x, binding.y);
                    self.finger(index, point, true);
                }
                BindingKind::Joystick => self.move_stick(index, &binding),
                BindingKind::Swipe => {
                    let from = self.pixel(binding.x, binding.y);
                    self.finger(index, from, true);
                    for step in 1..=6 {
                        let share = f64::from(step) / 6.0;
                        let point =
                            self.pixel(binding.x + binding.swipe_x * share, binding.y + binding.swipe_y * share);
                        self.finger(index, point, true);
                    }
                    let end = self.pixel(binding.x + binding.swipe_x, binding.y + binding.swipe_y);
                    self.finger(index, end, false);
                }
            }
        }
        handled
    }

    pub fn key_up(&mut self, key: &str) -> bool {
        self.held.remove(key);
        let used = self.bindings_using(key);
        let handled = !used.is_empty();
        for (index, binding) in used {
            match binding.kind {
                BindingKind::Joystick => self.move_stick(index, &binding),
                BindingKind::Tap => {
                    if let Some(&point) = self.down.get(&index) {
                        self.finger(index, point, false);
                    }
                }
                BindingKind::Swipe => {}
            }
        }
        handled
    }

    fn move_stick(&mut self, finger: i32, binding: &KeyBinding) {
        let axis = |plus: &str, minus: &str| {
            f64::from(i32::from(self.held.contains(plus)) - i32::from(self.held.contains(minus)))
        };
        let dx = axis(&binding.right, &binding.left);
        let dy = axis(&binding.down, &binding.up);
        if dx == 0.0 && dy == 0.0 {
            if let Some(&last) = self.down.get(&finger) {
                self.finger(finger, last, false);
            }
            return;
        }

        let (width, height) = (self.screen)();
        let radius = binding.radius * f64::from(width.min(height));
        let length = (dx * dx + dy * dy).sqrt();
        let centre = self.pixel(binding.x, binding.y);
        if !self.down.contains_key(&finger) {
            self.finger(finger, centre, true);
        }
        let target = (
            (centre.0 + (dx / length * radius).round_ties_even() as i32).clamp(0, (width - 1).max(0)),
            (centre.1 + (dy / length * radius).round_ties_even() as i32).clamp(0, (height - 1).max(0)),
        );
        self.finger(finger, target, true);
    }

    pub fn start_mouse_look(&mut self) {
        if !self.profile.mouse_look.enabled || self.mouse_look_active {
            return;
        }
        self.mouse_look_active = true;
        self.look = (self.profile.mouse_look.x, self.profile.mouse_look.y);
        let point = self.pixel(self.look.0, self.look.1);
        self.finger(LOOK_FINGER, point, true);
    }

    /// Moves the look finger by a mouse delta given as fractions of the screen.
    pub fn mouse_move(&mut self, dx: f64, dy: f64) {
        if !self.mouse_look_active {
            return;
        }
        let (centre_x, centre_y, sensitivity) =
            (self.profile.mouse_look.x, self.profile.mouse_look.y, self.profile.mouse_look.sensitivity);
        self.look.0 += dx * sensitivity;
        self.look.1 += dy * sensitivity;
        if (self.look.0 - centre_x).abs() > 0.2 || (self.look.1 - centre_y).abs() > 0.2 {
            // Lift and put the finger back in the middle so the view can keep turning.
            let point = self.pixel(self.look.0, self.look.1);
            self.finger(LOOK_FINGER, point, false);
            self.look = (centre_x, centre_y);
        }
        let point = self.pixel(self.look.0, self.look.1);
        self.finger(LOOK_FINGER, point, true);
    }

    pub fn stop_mouse_look(&mut self) {
        if !self.mouse_look_active {
            return;
        }
        self.mouse_look_active = false;
        if let Some(&point) = self.down.get(&LOOK_FINGER) {
            self.finger(LOOK_FINGER, point, false);
        }
    }

    /// Lifts every finger, for example when the window loses focus.
    pub fn release_all(&mut self) {
        self.stop_mouse_look();
        self.held.clear();
        let down: Vec<(i32, (i32, i32))> = self.down.iter().map(|(&id, &point)| (id, point)).collect();
        for (id, point) in down {
            self.finger(id, point, false);
        }
    }
}
