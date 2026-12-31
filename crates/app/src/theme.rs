//! Colours, fonts and the look of the standard controls.

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};
use nova_core::config::AppTheme;

pub struct Palette {
    pub window: Color32,
    pub sidebar: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub stroke: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub good: Color32,
    pub bad: Color32,
    pub warn: Color32,
    pub accent: Color32,
    /// Plain buttons: a translucent grey with no outline.
    pub button: Color32,
    pub button_hover: Color32,
    pub button_press: Color32,
    /// Text boxes, drop-down lists and check boxes: a shaded field with a visible outline.
    pub input_fill: Color32,
    pub input_border: Color32,
}

const fn hex(value: u32) -> Color32 {
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

pub static DARK: Palette = Palette {
    window: hex(0x171929),
    sidebar: hex(0x20233A),
    card: hex(0x262945),
    card_hover: hex(0x30345A),
    stroke: hex(0x383C63),
    text: hex(0xEEF0FA),
    muted: hex(0x9DA2C4),
    good: hex(0x3DD68C),
    bad: hex(0xFF6B7A),
    warn: hex(0xFFC15E),
    accent: hex(0x2196F3),
    button: Color32::from_rgba_premultiplied(40, 40, 40, 40),
    button_hover: Color32::from_rgba_premultiplied(60, 60, 60, 60),
    button_press: Color32::from_rgba_premultiplied(84, 84, 84, 84),
    input_fill: Color32::from_black_alpha(90),
    input_border: Color32::from_rgba_premultiplied(72, 72, 72, 72),
};

pub static LIGHT: Palette = Palette {
    window: hex(0xF2F4FA),
    sidebar: hex(0xE3E7F5),
    card: hex(0xFFFFFF),
    card_hover: hex(0xD5DBF0),
    stroke: hex(0xD6DCEE),
    text: hex(0x171B28),
    muted: hex(0x57607A),
    good: hex(0x12804E),
    bad: hex(0xC4283C),
    warn: hex(0x9A6200),
    accent: hex(0x1673CF),
    button: Color32::from_black_alpha(28),
    button_hover: Color32::from_black_alpha(44),
    button_press: Color32::from_black_alpha(64),
    input_fill: Color32::from_rgba_premultiplied(160, 160, 160, 160),
    input_border: Color32::from_black_alpha(72),
};

/// The two ends of the logo's gradient.
pub const LOGO_FROM: Color32 = hex(0x7C5CFF);
pub const LOGO_TO: Color32 = hex(0x14A8D0);

/// The palette of the theme in use.
pub fn palette(ui: &egui::Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn icons() -> FontFamily {
    FontFamily::Name("icons".into())
}

/// Uses the fonts Windows already has; egui's own fonts stay as a fallback for rare symbols.
pub fn install_fonts(ctx: &egui::Context) {
    let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    let folder = std::path::PathBuf::from(windows).join("Fonts");
    let mut fonts = FontDefinitions::default();

    let mut load = |name: &str, files: &[&str]| -> bool {
        let Some(bytes) = files.iter().find_map(|file| std::fs::read(folder.join(file)).ok()) else {
            return false;
        };
        fonts.font_data.insert(name.to_string(), Arc::new(FontData::from_owned(bytes)));
        true
    };
    let regular = load("segoe", &["segoeui.ttf"]);
    let bold = load("segoe-semibold", &["seguisb.ttf", "segoeuib.ttf"]);
    let symbols = load("segoe-symbol", &["seguisym.ttf"]);
    let glyphs = load("segoe-icons", &["SegoeIcons.ttf", "segmdl2.ttf"]);
    let mono = load("mono", &["CascadiaMono.ttf", "consola.ttf"]);

    let fallbacks = fonts.families[&FontFamily::Proportional].clone();
    let chain = |first: &[(&str, bool)]| -> Vec<String> {
        first
            .iter()
            .filter(|(_, present)| *present)
            .map(|(name, _)| name.to_string())
            .chain(fallbacks.iter().cloned())
            .collect()
    };
    let proportional = chain(&[("segoe", regular), ("segoe-symbol", symbols)]);
    let strong = chain(&[("segoe-semibold", bold), ("segoe", regular), ("segoe-symbol", symbols)]);
    let icon = chain(&[("segoe-icons", glyphs), ("segoe-symbol", symbols)]);
    fonts.families.insert(FontFamily::Proportional, proportional);
    fonts.families.insert(semibold(), strong);
    fonts.families.insert(icons(), icon);
    if mono {
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "mono".to_string());
    }
    ctx.set_fonts(fonts);
}

fn style(theme: &egui::Theme, style: &mut egui::Style) {
    let colors = if *theme == egui::Theme::Dark { &DARK } else { &LIGHT };
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(12.0)),
        (TextStyle::Body, FontId::proportional(14.0)),
        (TextStyle::Button, FontId::proportional(14.0)),
        (TextStyle::Heading, FontId::new(15.0, semibold())),
        (TextStyle::Monospace, FontId::monospace(12.0)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size = egui::vec2(40.0, 32.0);
    style.spacing.icon_width = 20.0;
    style.spacing.icon_width_inner = 11.0;
    style.spacing.icon_spacing = 8.0;
    style.spacing.combo_height = 320.0;
    style.interaction.selectable_labels = false;

    let visuals = &mut style.visuals;
    visuals.override_text_color = Some(colors.text);
    visuals.panel_fill = colors.window;
    visuals.window_fill = colors.card;
    visuals.window_stroke = Stroke::new(1.0, colors.stroke);
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.extreme_bg_color = colors.window;
    visuals.text_edit_bg_color = Some(colors.input_fill);
    visuals.faint_bg_color = colors.card_hover;
    visuals.disabled_alpha = 0.4;
    visuals.selection.bg_fill = colors.accent.gamma_multiply(0.55);
    visuals.selection.stroke = Stroke::new(1.0, colors.text);
    visuals.hyperlink_color = colors.accent;

    let widgets = &mut visuals.widgets;
    for widget in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        widget.corner_radius = CornerRadius::same(8);
        widget.fg_stroke.color = colors.text;
        widget.expansion = 0.0;
    }
    widgets.noninteractive.bg_fill = colors.card;
    widgets.noninteractive.weak_bg_fill = colors.card;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, colors.stroke);
    widgets.inactive.bg_fill = colors.card_hover;
    widgets.hovered.bg_fill = colors.stroke;
    widgets.active.bg_fill = colors.stroke;
    widgets.open.bg_fill = colors.card_hover;
    widgets.inactive.weak_bg_fill = colors.button;
    widgets.hovered.weak_bg_fill = colors.button_hover;
    widgets.active.weak_bg_fill = colors.button_press;
    widgets.open.weak_bg_fill = colors.button_hover;
    for widget in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
        widget.bg_stroke = Stroke::NONE;
    }
}

/// Sets up both themes once.
pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        ctx.style_mut_of(theme, |s| style(&theme, s));
    }
}

pub fn apply(ctx: &egui::Context, theme: AppTheme) {
    let (preference, system) = match theme {
        AppTheme::Light => (egui::ThemePreference::Light, egui::SystemTheme::Light),
        AppTheme::Dark => (egui::ThemePreference::Dark, egui::SystemTheme::Dark),
    };
    ctx.set_theme(preference);
    // The title bar follows too.
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(system));
}
