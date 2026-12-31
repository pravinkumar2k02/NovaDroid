//! Geometry between the window, the picture Android is showing and the panel coordinates the
//! engine's touch input expects. The picture turns with the device; the panel never does.

use crate::control::TouchPoint;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Where a picture sits inside a view when scaled to fit without distortion.
pub fn fit(view_width: f64, view_height: f64, picture_width: i32, picture_height: i32) -> Rect {
    if view_width <= 0.0 || view_height <= 0.0 || picture_width <= 0 || picture_height <= 0 {
        return Rect::default();
    }
    let scale = (view_width / f64::from(picture_width)).min(view_height / f64::from(picture_height));
    let width = f64::from(picture_width) * scale;
    let height = f64::from(picture_height) * scale;
    Rect { x: (view_width - width) / 2.0, y: (view_height - height) / 2.0, width, height }
}

/// A point in the view as a picture pixel. The flag is false in the black bars; the returned pixel
/// is then the nearest one, so a drag can leave the picture and come back.
pub fn to_picture(
    x: f64,
    y: f64,
    view_width: f64,
    view_height: f64,
    picture_width: i32,
    picture_height: i32,
) -> ((i32, i32), bool) {
    let area = fit(view_width, view_height, picture_width, picture_height);
    if area.width <= 0.0 {
        return ((0, 0), false);
    }
    let fx = (x - area.x) / area.width;
    let fy = (y - area.y) / area.height;
    let inside = (0.0..=1.0).contains(&fx) && (0.0..=1.0).contains(&fy);
    let point = (
        ((fx * f64::from(picture_width)) as i32).clamp(0, picture_width - 1),
        ((fy * f64::from(picture_height)) as i32).clamp(0, picture_height - 1),
    );
    (point, inside)
}

/// A picture pixel as a panel pixel, for a device turned by `rotation` quarter turns.
pub fn to_panel(x: i32, y: i32, rotation: i32, panel_width: i32, panel_height: i32) -> (i32, i32) {
    let (px, py) = match rotation & 3 {
        1 => (panel_width - 1 - y, x),
        2 => (panel_width - 1 - x, panel_height - 1 - y),
        3 => (y, panel_height - 1 - x),
        _ => (x, y),
    };
    (px.clamp(0, (panel_width - 1).max(0)), py.clamp(0, (panel_height - 1).max(0)))
}

pub fn point_to_panel(point: TouchPoint, rotation: i32, panel_width: i32, panel_height: i32) -> TouchPoint {
    let (x, y) = to_panel(point.x, point.y, rotation, panel_width, panel_height);
    TouchPoint { x, y, ..point }
}
