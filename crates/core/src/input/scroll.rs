//! Turns mouse wheel movement into a finger drag. The engine's own wheel event does not reach apps,
//! so the finger goes down on the first notch, moves with each further one and is lifted by `end`
//! once the wheel rests.

use super::TouchSink;
use crate::control::TouchPoint;

/// Share of the screen's height or width that one wheel notch drags.
const NOTCH_SHARE: f64 = 0.08;
const STEPS: i32 = 4;

pub struct ScrollGesture {
    finger: i32,
    send: TouchSink,
    down: bool,
    x: f64,
    y: f64,
}

impl ScrollGesture {
    pub fn new(finger: i32, send: impl FnMut(TouchPoint) + 'static) -> Self {
        Self { finger, send: Box::new(send), down: false, x: 0.0, y: 0.0 }
    }

    pub fn active(&self) -> bool {
        self.down
    }

    /// `x` and `y` are where the pointer is, in picture pixels. Positive `notches_x` moves the content
    /// right; positive `notches_y` is away from the user, which moves the content down.
    pub fn scroll(&mut self, x: i32, y: i32, notches_x: f64, notches_y: f64, width: i32, height: i32) {
        if width <= 0 || height <= 0 {
            return;
        }
        let dx = notches_x * f64::from(width) * NOTCH_SHARE;
        let dy = notches_y * f64::from(height) * NOTCH_SHARE;
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        let right = f64::from(width - 1);
        let bottom = f64::from(height - 1);

        // Start again from the pointer when the drag would leave the screen.
        if self.down && !((0.0..=right).contains(&(self.x + dx)) && (0.0..=bottom).contains(&(self.y + dy))) {
            self.end();
        }
        if !self.down {
            self.down = true;
            self.x = f64::from(x.clamp(0, width - 1));
            self.y = f64::from(y.clamp(0, height - 1));
            self.emit(true);
        }

        let (from_x, from_y) = (self.x, self.y);
        for step in 1..=STEPS {
            self.x = (from_x + dx * f64::from(step) / f64::from(STEPS)).clamp(0.0, right);
            self.y = (from_y + dy * f64::from(step) / f64::from(STEPS)).clamp(0.0, bottom);
            self.emit(true);
        }
    }

    pub fn end(&mut self) {
        if self.down {
            self.down = false;
            self.emit(false);
        }
    }

    fn emit(&mut self, down: bool) {
        let point = TouchPoint {
            id: self.finger,
            x: self.x.round_ties_even() as i32,
            y: self.y.round_ties_even() as i32,
            down,
        };
        (self.send)(point);
    }
}
