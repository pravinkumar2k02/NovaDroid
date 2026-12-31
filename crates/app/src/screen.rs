//! Draws the Android picture, scaled to fit with black bars.

use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, pos2, vec2};
use nova_core::control::FrameInfo;
use nova_core::input;

#[derive(Default)]
struct Staging {
    latest: Option<(Arc<ColorImage>, i32)>,
    /// Earlier pictures, reused once the window has let go of them.
    spare: Vec<Arc<ColorImage>>,
}

#[derive(Default)]
pub struct AndroidScreen {
    staging: Arc<Mutex<Staging>>,
    texture: Option<TextureHandle>,
    /// Size of the picture on screen, which swaps when the device is turned.
    pub picture: (i32, i32),
    pub rotation: i32,
}

impl AndroidScreen {
    /// Receives frames on the stream's thread. Frames arriving faster than the window draws replace each other.
    pub fn sink(&mut self, ctx: egui::Context) -> impl FnMut(FrameInfo) + Send + 'static {
        // A new mailbox, so nothing from an earlier stream can turn up late.
        self.staging = Arc::default();
        let staging = self.staging.clone();
        move |frame: FrameInfo| {
            let (width, height) = (frame.width.max(0) as usize, frame.height.max(0) as usize);
            let Some(pixels) = frame.pixels.get(..width * height * 4) else { return };

            let spare = {
                let mut staging = staging.lock().unwrap_or_else(PoisonError::into_inner);
                let free = staging.spare.iter().position(|image| Arc::strong_count(image) == 1);
                free.map(|index| staging.spare.swap_remove(index))
            };
            let mut image = spare
                .filter(|image| image.resolution() == [width, height])
                .unwrap_or_else(|| Arc::new(ColorImage::filled([width, height], Color32::BLACK)));
            // The picture is opaque whatever its alpha bytes say.
            for (target, p) in Arc::make_mut(&mut image).pixels_mut().iter_mut().zip(pixels.chunks_exact(4)) {
                *target = Color32::from_rgb(p[0], p[1], p[2]);
            }

            let mut staging = staging.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((unshown, _)) = staging.latest.replace((image, frame.rotation)) {
                staging.spare.push(unshown);
            }
            drop(staging);
            ctx.request_repaint();
        }
    }

    /// Hands the newest frame to the graphics card.
    pub fn present(&mut self, ctx: &egui::Context) {
        let latest = self.staging.lock().unwrap_or_else(PoisonError::into_inner).latest.take();
        let Some((image, rotation)) = latest else { return };
        self.picture = (image.resolution()[0] as i32, image.resolution()[1] as i32);
        self.rotation = rotation;
        match &mut self.texture {
            Some(texture) => texture.set(image.clone(), TextureOptions::LINEAR),
            None => self.texture = Some(ctx.load_texture("android", image.clone(), TextureOptions::LINEAR)),
        }
        let mut staging = self.staging.lock().unwrap_or_else(PoisonError::into_inner);
        if staging.spare.len() < 3 {
            staging.spare.push(image);
        }
    }

    pub fn clear(&mut self) {
        self.staging = Arc::default();
        self.texture = None;
        self.picture = (0, 0);
        self.rotation = 0;
    }

    /// Maps a pointer position to a picture pixel; the flag is false when there is no picture or it hit a black bar.
    pub fn map(&self, bounds: Rect, point: Pos2) -> ((i32, i32), bool) {
        input::to_picture(
            f64::from(point.x - bounds.left()),
            f64::from(point.y - bounds.top()),
            f64::from(bounds.width()),
            f64::from(bounds.height()),
            self.picture.0,
            self.picture.1,
        )
    }

    /// Where the picture is drawn inside `bounds`.
    pub fn picture_area(&self, bounds: Rect) -> Rect {
        let area = input::fit(f64::from(bounds.width()), f64::from(bounds.height()), self.picture.0, self.picture.1);
        Rect::from_min_size(
            bounds.min + vec2(area.x as f32, area.y as f32),
            vec2(area.width as f32, area.height as f32),
        )
    }

    pub fn paint(&self, painter: &egui::Painter, bounds: Rect) {
        painter.rect_filled(bounds, 0.0, Color32::BLACK);
        if let Some(texture) = &self.texture {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(texture.id(), self.picture_area(bounds), uv, Color32::WHITE);
        }
    }
}
