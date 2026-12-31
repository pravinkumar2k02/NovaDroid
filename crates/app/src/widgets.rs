//! Small builders so pages stay short and consistent.

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Margin, Pos2, Rect, Response, RichText, Sense, Stroke, Ui, Vec2,
    Widget, pos2, vec2,
};

use crate::theme::{self, LOGO_FROM, LOGO_TO, palette};

pub fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(FontId::new(24.0, theme::semibold())));
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).font(FontId::new(15.0, theme::semibold()))).wrap());
}

pub fn strong(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).family(theme::semibold())).wrap());
}

pub fn muted(ui: &mut Ui, text: &str) {
    let color = palette(ui).muted;
    ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
}

pub fn body(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(text).wrap());
}

pub fn colored(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
}

pub fn icon_text(glyph: &str, size: f32) -> RichText {
    RichText::new(glyph).font(FontId::new(size, theme::icons()))
}

/// Children stacked with the given gap.
pub fn column<R>(ui: &mut Ui, spacing: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = spacing;
        ui.with_layout(Layout::top_down(Align::Min), add).inner
    })
    .inner
}

/// Children side by side, wrapping onto further lines.
pub fn wrap<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        add(ui)
    })
    .inner
}

/// A rounded panel as wide as its place.
pub fn card<R>(ui: &mut Ui, spacing: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_with(ui, 16, spacing, add)
}

pub fn card_with<R>(ui: &mut Ui, padding: i8, spacing: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let colors = palette(ui);
    egui::Frame::new()
        .fill(colors.card)
        .stroke(Stroke::new(1.0, colors.stroke))
        .corner_radius(12)
        .inner_margin(Margin::same(padding))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            column(ui, spacing, add)
        })
        .inner
}

/// A scrolling page with a title.
pub fn page(ui: &mut Ui, name: &str, subtitle: Option<&str>, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().id_salt(("page", name)).auto_shrink([false, false]).show(ui, |ui| {
        egui::Frame::new().inner_margin(Margin::symmetric(28, 22)).show(ui, |ui| {
            let width = ui.available_width().min(900.0);
            let side = (ui.available_width() - width) / 2.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(side);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = vec2(8.0, 14.0);
                    title(ui, name);
                    if let Some(subtitle) = subtitle {
                        muted(ui, subtitle);
                    }
                    add(ui);
                });
            });
        });
    });
}

/// A label on the left, a control on the right.
pub fn field<R>(ui: &mut Ui, label: &str, hint: Option<&str>, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.allocate_ui_with_layout(vec2(220.0, 32.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(220.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            if hint.is_none() {
                ui.add_space(6.0);
            }
            body(ui, label);
            if let Some(hint) = hint {
                muted(ui, hint);
            }
        });
        add(ui)
    })
    .inner
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let channel = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgb(channel(a.r(), b.r()), channel(a.g(), b.g()), channel(a.b(), b.b()))
}

/// Fills a rounded rectangle with the logo's gradient, from the top left to the bottom right.
pub fn gradient(painter: &egui::Painter, rect: Rect, radius: f32, opacity: f32) {
    const STEPS: usize = 8;
    let radius = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let corners = [
        (pos2(rect.right() - radius, rect.top() + radius), -90.0_f32),
        (pos2(rect.right() - radius, rect.bottom() - radius), 0.0),
        (pos2(rect.left() + radius, rect.bottom() - radius), 90.0),
        (pos2(rect.left() + radius, rect.top() + radius), 180.0),
    ];
    let outline: Vec<Pos2> = corners
        .iter()
        .flat_map(|&(centre, from)| {
            (0..=STEPS).map(move |step| {
                let angle = (from + 90.0 * step as f32 / STEPS as f32).to_radians();
                centre + vec2(angle.cos(), angle.sin()) * radius
            })
        })
        .collect();
    let color = |p: Pos2| {
        let t = ((p.x - rect.left()) / rect.width() + (p.y - rect.top()) / rect.height()) / 2.0;
        mix(LOGO_FROM, LOGO_TO, t).gamma_multiply(opacity)
    };

    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.center(), color(rect.center()));
    for &point in &outline {
        mesh.colored_vertex(point, color(point));
    }
    let count = outline.len() as u32;
    for i in 0..count {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % count);
    }
    painter.add(egui::Shape::mesh(mesh));
    // A thin outline softens the edge, which a plain mesh would leave jagged.
    for i in 0..outline.len() {
        let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
        if a.distance(b) > 0.01 {
            painter.line_segment([a, b], Stroke::new(0.6, color(a.lerp(b, 0.5))));
        }
    }
}

/// The main action of a page or dialog.
pub struct Accent<'a>(pub &'a str);

impl Widget for Accent<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let font = FontId::new(14.0, theme::semibold());
        let galley = ui.painter().layout_no_wrap(self.0.to_string(), font, Color32::WHITE);
        let size = vec2(galley.size().x + 28.0, (galley.size().y + 12.0).max(32.0));
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let enabled = ui.is_enabled();
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, self.0));
        if ui.is_rect_visible(rect) {
            let accent = palette(ui).accent;
            let fill = if response.hovered() && enabled { mix(accent, Color32::WHITE, 0.12) } else { accent };
            ui.painter().rect_filled(rect, 6.0, fill);
            ui.painter().galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
            if response.has_focus() {
                ui.painter().rect_stroke(rect.expand(2.0), 8.0, Stroke::new(1.0, accent), egui::StrokeKind::Outside);
            }
        }
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    }
}

pub fn accent_button(ui: &mut Ui, text: &str) -> bool {
    ui.add(Accent(text)).clicked()
}

pub fn accent_button_if(ui: &mut Ui, enabled: bool, text: &str) -> bool {
    ui.add_enabled(enabled, Accent(text)).clicked()
}

pub fn button(ui: &mut Ui, text: &str) -> bool {
    button_if(ui, true, text)
}

pub fn button_if(ui: &mut Ui, enabled: bool, text: &str) -> bool {
    ui.add_enabled(enabled, egui::Button::new(text).min_size(vec2(0.0, 32.0)))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// An icon button of the title bar or the right-hand toolbar. It never takes keyboard focus away from Android.
pub fn tool_button(ui: &mut Ui, glyph: &str, tip: &str, enabled: bool, on: bool) -> bool {
    tool_button_sized(ui, 34.0, glyph, tip, enabled, on)
}

/// A tool button of the given height, for a toolbar that has to fit a short window.
pub fn tool_button_sized(ui: &mut Ui, height: f32, glyph: &str, tip: &str, enabled: bool, on: bool) -> bool {
    let colors = palette(ui);
    let sense = if enabled { Sense::CLICK } else { Sense::HOVER };
    let (rect, response) = ui.allocate_exact_size(vec2(38.0, height), sense);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, tip));
    let mut color = colors.text;
    if on {
        ui.painter().rect_filled(rect, 8.0, colors.accent.gamma_multiply(if enabled { 0.9 } else { 0.35 }));
        color = Color32::WHITE;
    } else if enabled && response.hovered() {
        ui.painter().rect_filled(rect, 8.0, colors.card_hover);
    }
    if !enabled {
        color = color.gamma_multiply(0.35);
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, FontId::new(16.0, theme::icons()), color);
    let response = response.on_hover_text(tip);
    enabled && response.clicked()
}

/// A bar for work of unknown length.
pub fn busy_bar(ui: &mut Ui, width: f32) {
    let colors = palette(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 4.0), Sense::hover());
    ui.painter().rect_filled(rect, 2.0, colors.stroke);
    let phase = (ui.input(|i| i.time) / 1.4).fract() as f32;
    let length = rect.width() * 0.35;
    let left = rect.left() - length + phase * (rect.width() + length);
    let segment = Rect::from_min_size(pos2(left, rect.top()), vec2(length, rect.height())).intersect(rect);
    ui.painter().rect_filled(segment, 2.0, colors.accent);
    ui.ctx().request_repaint();
}

/// A bar showing how much of something is done, from 0 to 1.
pub fn progress_bar(ui: &mut Ui, fraction: f64, width: f32) {
    let colors = palette(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0), Sense::hover());
    ui.painter().rect_filled(rect, 3.0, colors.stroke);
    let done = rect.width() * fraction.clamp(0.0, 1.0) as f32;
    ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(done, rect.height())), 3.0, colors.accent);
}

/// Draws what `add` puts in `ui` as input fields: shaded and outlined, unlike plain buttons.
fn as_input<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let colors = palette(ui);
    let before = ui.visuals().widgets.clone();
    let widgets = &mut ui.visuals_mut().widgets;
    for (widget, border) in [
        (&mut widgets.inactive, colors.input_border),
        (&mut widgets.hovered, colors.muted),
        (&mut widgets.active, colors.accent),
        (&mut widgets.open, colors.accent),
    ] {
        widget.weak_bg_fill = colors.input_fill;
        widget.bg_stroke = Stroke::new(1.0, border);
    }
    let result = add(ui);
    ui.visuals_mut().widgets = before;
    result
}

/// A check box: outlined while off, filled with the accent colour while on.
pub fn checkbox(ui: &mut Ui, checked: &mut bool, text: &str) -> Response {
    let colors = palette(ui);
    let before = ui.visuals().widgets.clone();
    let on = *checked;
    let widgets = &mut ui.visuals_mut().widgets;
    for widget in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active] {
        let border = if on { colors.accent } else { colors.muted };
        widget.bg_fill = if on { colors.accent } else { colors.input_fill };
        widget.bg_stroke = Stroke::new(1.0, border);
        widget.fg_stroke = Stroke::new(1.6, Color32::WHITE);
    }
    let response = ui.checkbox(checked, text);
    ui.visuals_mut().widgets = before;
    response
}

/// An on/off switch with its label after it.
pub fn switch(ui: &mut Ui, on: &mut bool, text: &str) -> Response {
    let colors = palette(ui);
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(14.0), colors.text);
    let track = vec2(36.0, 20.0);
    let size = vec2(track.x + 10.0 + galley.size().x, galley.size().y.max(28.0));
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, *on, text));
    if ui.is_rect_visible(rect) {
        let pill = Rect::from_min_size(pos2(rect.left(), rect.center().y - track.y / 2.0), track);
        let fill = if *on { colors.accent } else { colors.stroke };
        ui.painter().rect_filled(pill, track.y / 2.0, fill);
        if response.has_focus() {
            ui.painter().rect_stroke(
                pill.expand(2.0),
                12.0,
                Stroke::new(1.0, colors.accent),
                egui::StrokeKind::Outside,
            );
        }
        let travel = ui.ctx().animate_bool_responsive(response.id, *on);
        let knob = pos2(egui::lerp(pill.left() + 10.0..=pill.right() - 10.0, travel), pill.center().y);
        ui.painter().circle_filled(knob, 7.5, Color32::WHITE);
        let text_at = pos2(pill.right() + 10.0, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(text_at, galley, colors.text);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The arrow of a drop-down list.
fn chevron(ui: &Ui, rect: Rect, visuals: &egui::style::WidgetVisuals, _open: bool) {
    let centre = rect.center();
    let half = vec2(rect.width() * 0.28, rect.height() * 0.14);
    let points = vec![centre - half, centre + vec2(0.0, half.y), centre + vec2(half.x, -half.y)];
    ui.painter().add(egui::Shape::line(points, Stroke::new(1.2, visuals.fg_stroke.color)));
}

/// A drop-down list. Returns the index the user has just picked.
pub fn combo(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    selected: Option<usize>,
    options: &[String],
    placeholder: &str,
    width: f32,
) -> Option<usize> {
    let mut picked = None;
    let text = selected.and_then(|i| options.get(i)).map_or(placeholder, String::as_str);
    as_input(ui, |ui| {
        let list = egui::ComboBox::from_id_salt(id).width(width).selected_text(text).truncate().icon(chevron);
        list.show_ui(ui, |ui| {
            for (index, option) in options.iter().enumerate() {
                if ui.selectable_label(selected == Some(index), option).clicked() && selected != Some(index) {
                    picked = Some(index);
                }
            }
        });
    });
    picked
}

/// A number box that may be left empty, with buttons to step up and down.
pub fn number_box(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    value: &mut Option<f64>,
    range: std::ops::RangeInclusive<f64>,
    step: f64,
    decimals: usize,
    placeholder: &str,
    width: f32,
) -> bool {
    let id = ui.make_persistent_id(id);
    let before = *value;
    let shown = |v: Option<f64>| v.map(|v| format!("{v:.decimals$}")).unwrap_or_default();
    let clamp = |v: f64| {
        let factor = 10f64.powi(decimals as i32);
        ((v * factor).round() / factor).clamp(*range.start(), *range.end())
    };

    as_input(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            // While the box is being typed in, the text is the user's; otherwise it shows the value.
            let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| shown(*value));
            let response = ui.add(
                egui::TextEdit::singleline(&mut text)
                    .id(id.with("text"))
                    .hint_text(placeholder)
                    .desired_width(width - 60.0)
                    .margin(Margin::symmetric(8, 6)),
            );
            if response.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, text.clone()));
            } else {
                ui.data_mut(|d| d.remove_temp::<String>(id));
            }
            if response.lost_focus() {
                let typed = text.trim();
                if typed.is_empty() {
                    *value = None;
                } else if let Ok(number) = typed.replace(',', ".").parse::<f64>() {
                    if number.is_finite() {
                        *value = Some(clamp(number));
                    }
                }
            }
            for (glyph, direction) in [("\u{E70E}", 1.0), ("\u{E70D}", -1.0)] {
                let pressed = ui
                    .add(egui::Button::new(icon_text(glyph, 10.0)).min_size(vec2(24.0, 32.0)))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked();
                if pressed {
                    *value = Some(value.map_or(*range.start(), |v| clamp(v + direction * step)));
                    ui.data_mut(|d| d.remove_temp::<String>(id));
                }
            }
        })
    });
    *value != before
}

/// A line of text the user can type into.
pub fn text_box(ui: &mut Ui, text: &mut String, hint: &str, width: f32, limit: usize) -> Response {
    as_input(ui, |ui| {
        ui.add(
            egui::TextEdit::singleline(text)
                .hint_text(hint)
                .desired_width(width)
                .char_limit(limit)
                .margin(Margin::symmetric(8, 6)),
        )
    })
}

/// A row with something on the left and buttons pushed to the right edge.
pub fn split_row(ui: &mut Ui, right: impl FnOnce(&mut Ui), left: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            right(ui);
            ui.with_layout(Layout::left_to_right(Align::Center), left);
        });
    });
}

/// Centres `add` in the remaining space, `width` wide.
pub fn centred_width<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let width = width.min(ui.available_width());
    let side = (ui.available_width() - width) / 2.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(side);
        ui.vertical(|ui| {
            ui.set_width(width);
            add(ui)
        })
        .inner
    })
    .inner
}

/// The size a picture takes when shrunk to fit a box without distortion.
pub fn fit_inside(picture: Vec2, space: Vec2) -> Vec2 {
    if picture.x <= 0.0 || picture.y <= 0.0 {
        return Vec2::ZERO;
    }
    picture * (space.x / picture.x).min(space.y / picture.y)
}
