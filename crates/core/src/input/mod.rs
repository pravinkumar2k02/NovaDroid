//! Turning mouse and keyboard into touches.

mod keymap;
mod screen;
mod scroll;

pub use keymap::{BindingKind, KeyBinding, KeyMapEngine, KeyMapProfile, MouseLookSettings};
pub use screen::{Rect, fit, point_to_panel, to_panel, to_picture};
pub use scroll::ScrollGesture;

/// Where the touches a gesture produces are sent.
pub type TouchSink = Box<dyn FnMut(crate::control::TouchPoint)>;
