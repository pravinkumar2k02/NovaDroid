//! The Settings window that floats over Android: categories on the left, their choices on the right.
//!
//! The choices are a draft. Nothing changes until "Save changes"; the list of instances and the backups
//! are the exception, because each of their buttons is an action of its own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::emath::GuiRounding as _;
use eframe::egui::{self, Align, Align2, FontId, Layout, Margin, RichText, Sense, Stroke, Ui, pos2, vec2};
use nova_core::config::{AppSettings, AppTheme, CameraMode, GpuMode, InstanceConfig, NetworkMode, PerformanceProfile};
use nova_core::emulation::{EmulatorState, MAXIMUM_FRAME_RATE, MINIMUM_FRAME_RATE, is_dns_list};
use nova_core::hardware::{
    MINIMUM_RAM_MB, describe_virtualization, display_refresh_rate, max_cores, max_ram_mb, plan, recommend, warnings,
};
use nova_core::{CancellationToken, text};

use crate::app::{NovaApp, PageId};
use crate::context::Ctx;
use crate::theme::{self, palette};
use crate::widgets;

/// Screen sizes offered ready-made: name, width, height, density.
const SIZES: [(&str, Option<(i32, i32, i32)>); 11] = [
    ("Follow the performance preset (landscape)", None),
    ("Desktop 960 × 540", Some((960, 540, 120))),
    ("Desktop 1280 × 720", Some((1280, 720, 160))),
    ("Desktop 1600 × 900", Some((1600, 900, 200))),
    ("Desktop 1920 × 1080", Some((1920, 1080, 240))),
    ("Desktop 2560 × 1440", Some((2560, 1440, 320))),
    ("Phone 540 × 960", Some((540, 960, 240))),
    ("Phone 720 × 1280", Some((720, 1280, 320))),
    ("Phone 1080 × 1920", Some((1080, 1920, 420))),
    ("Phone 1080 × 2400", Some((1080, 2400, 420))),
    ("Tablet, upright 1600 × 2560", Some((1600, 2560, 320))),
];
const CAMERAS: [&str; 3] = ["No camera", "Simulated scene", "This PC's webcam"];
const NETWORKS: [&str; 3] = ["Automatic", "Virtual Wi-Fi", "Simulated mobile data"];
const PROFILES: [&str; 4] = [
    "Automatic (recommended)",
    "Low · 2 cores, 2 GB, 540p",
    "Balanced · up to 4 cores, 3 GB, 720p",
    "High · up to 8 cores, 6 GB, 1080p",
];
const GRAPHICS: [&str; 3] = ["Automatic", "Hardware (this PC's GPU)", "Software (slower, most compatible)"];
/// Memory sizes offered in the list, in GB. Anything else is typed under "Custom".
const MEMORY_GB: [i32; 7] = [2, 3, 4, 6, 8, 12, 16];
/// What the engine does when no frame rate is chosen.
const USUAL_FRAME_RATE: i32 = 60;
const CONTROL_WIDTH: f32 = 290.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Performance,
    Display,
    Graphics,
    Preferences,
    Device,
    Instances,
    About,
}

const TABS: [(Tab, &str); 7] = [
    (Tab::Performance, "Performance"),
    (Tab::Display, "Display"),
    (Tab::Graphics, "Graphics"),
    (Tab::Preferences, "Preferences"),
    (Tab::Device, "Device settings"),
    (Tab::Instances, "Instances"),
    (Tab::About, "About"),
];

#[derive(Clone, Default, PartialEq)]
struct Draft {
    /// The selected instance; none until setup is finished.
    instance: Option<InstanceConfig>,
    settings: AppSettings,
}

fn stored(ctx: &Ctx) -> Draft {
    Draft { instance: ctx.services.selected().cloned(), settings: ctx.services.settings.clone() }
}

#[derive(Default)]
pub struct SettingsPage {
    open: bool,
    tab: Tab,
    /// What the controls show.
    draft: Draft,
    /// What was stored when the draft was made: only fields that differ from it are written.
    base: Draft,
    high_rate: bool,
    custom_memory: bool,
    refresh_rate: i32,
    dns: String,
    /// What the instance list was built from.
    key: String,
    /// A backup or restore is running.
    busy: bool,
    new_name: String,
    new_image: String,
    disk: HashMap<String, i64>,
    status: String,
    progress: Option<Arc<Mutex<f64>>>,
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Changes one instance and writes the list, if anything actually differs.
fn update(ctx: &mut Ctx, id: &str, change: impl FnOnce(&mut InstanceConfig)) {
    let Some(stored) = ctx.services.instances.find_mut(id) else { return };
    let before = stored.clone();
    change(stored);
    if *stored != before {
        ctx.save_instances();
    }
}

/// Copies the listed fields the user changed, leaving alone what changed by itself in the meantime.
macro_rules! merge {
    ($target:expr, $draft:expr, $base:expr, $($field:ident),+ $(,)?) => {
        $(if $draft.$field != $base.$field {
            $target.$field = $draft.$field.clone();
        })+
    };
}

fn cores_label(cores: i32) -> String {
    match cores {
        1 => "Low (1 core)".into(),
        2 => "Medium (2 cores)".into(),
        4 => "High (4 cores)".into(),
        more => format!("{more} cores"),
    }
}

fn memory_label(megabytes: i32) -> String {
    let gigabytes = text::short(f64::from(megabytes) / 1024.0);
    match megabytes {
        2048 => format!("Low ({gigabytes} GB)"),
        3072 => format!("Medium ({gigabytes} GB)"),
        4096 => format!("High ({gigabytes} GB)"),
        _ => format!("{gigabytes} GB"),
    }
}

/// A heading inside a tab, with space above it.
fn section(ui: &mut Ui, title: &str) {
    ui.add_space(8.0);
    widgets::heading(ui, title);
}

fn number_field(ui: &mut Ui, label: &str, hint: Option<&str>, id: &str, value: &mut Option<i32>, range: (i32, i32)) {
    widgets::field(ui, label, hint, |ui| {
        let mut typed = value.map(f64::from);
        let range = f64::from(range.0)..=f64::from(range.1);
        if widgets::number_box(ui, (label, id), &mut typed, range, 1.0, 0, "preset", 160.0) {
            *value = typed.map(|v| v as i32);
        }
    });
}

impl SettingsPage {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn dirty(&self) -> bool {
        self.draft != self.base
    }

    /// Shows the window, on the given category when there is one.
    pub fn open(&mut self, ctx: &mut Ctx, tab: Option<Tab>) {
        if let Some(tab) = tab {
            self.tab = tab;
        }
        if self.open {
            return;
        }
        self.open = true;
        ctx.services.refresh_host();
        self.refresh_rate = display_refresh_rate();
        self.reload(ctx);
        self.key.clear();
    }

    /// Closes without asking; unsaved choices are dropped.
    pub fn discard(&mut self) {
        self.open = false;
        self.draft = self.base.clone();
    }

    pub fn close(&mut self, ctx: &mut Ctx) {
        if self.dirty() {
            ctx.offer(
                "Discard changes?",
                "The settings you changed have not been saved.",
                "Discard",
                "Keep editing",
                |app| app.pages.settings.discard(),
            );
        } else {
            self.open = false;
        }
    }

    fn reload(&mut self, ctx: &Ctx) {
        self.draft = stored(ctx);
        self.base = self.draft.clone();
        let instance = self.draft.instance.as_ref();
        self.high_rate = instance.and_then(|i| i.frame_rate).is_some_and(|rate| rate > USUAL_FRAME_RATE);
        self.custom_memory =
            instance.and_then(|i| i.ram_mb).is_some_and(|ram| !MEMORY_GB.iter().any(|gb| gb * 1024 == ram));
        self.dns = instance.and_then(|i| i.dns_servers.clone()).unwrap_or_default();
    }

    /// Keeps the draft in step with what is stored, without throwing away unsaved choices.
    fn sync(&mut self, ctx: &Ctx) {
        let now = stored(ctx);
        let id = |draft: &Draft| draft.instance.as_ref().map(|i| i.id.clone());
        if id(&now) != id(&self.base) || (!self.dirty() && now != self.base) {
            self.reload(ctx);
        }

        let services = &ctx.services;
        let selected = services.selected();
        let names: String = services.instances.instances().iter().map(|i| format!("{}{},", i.id, i.name)).collect();
        let key = format!(
            "{}|{names}|{}|{}",
            selected.map_or("", |i| &i.id),
            selected.is_some_and(|i| services.is_active(&i.id)),
            services.images.len()
        );
        // Rebuilding on every boot-stage change would throw away what is being typed.
        if self.busy || key == self.key {
            return;
        }
        self.key = key;
        self.new_name.clear();
        self.new_image = services.images.first().map(|i| i.id.clone()).unwrap_or_default();
        self.disk = services
            .instances
            .instances()
            .iter()
            .map(|i| (i.id.clone(), services.instances.disk_usage_bytes(i)))
            .collect();
        self.status = if selected.is_some_and(|i| services.is_active(&i.id)) {
            "Stop the instance to back up or restore it.".into()
        } else {
            String::new()
        };
    }

    fn save(&mut self, ctx: &mut Ctx) {
        let mut restart = false;
        if let (Some(draft), Some(base)) = (&self.draft.instance, &self.base.instance) {
            if draft != base {
                update(ctx, &draft.id, |target| {
                    merge!(
                        target,
                        draft,
                        base,
                        profile,
                        cpu_cores,
                        ram_mb,
                        width,
                        height,
                        density,
                        frame_rate,
                        storage_gb,
                        gpu,
                        hardware_acceleration,
                        audio,
                        microphone,
                        camera,
                        network,
                        dns_servers,
                        cold_boot,
                        wifi_failed_on_machine,
                    );
                });
                restart = ctx.services.is_active(&draft.id);
            }
        }

        let (draft, base) = (&self.draft.settings, &self.base.settings);
        if draft != base {
            merge!(
                ctx.services.settings,
                draft,
                base,
                theme,
                share_clipboard,
                start_android_on_launch,
                vsync,
                show_fps
            );
            ctx.save_settings();
            if draft.theme != base.theme {
                theme::apply(&ctx.egui, draft.theme);
            }
            if draft.vsync != base.vsync {
                ctx.toast("VSync changes the next time NovaDroid is opened.");
            }
        }
        self.reload(ctx);

        if restart {
            ctx.offer(
                "Restart Android now?",
                "The new settings take effect when Android starts again.",
                "Restart now",
                "Later",
                |app| {
                    app.pages.settings.discard();
                    app.restart();
                },
            );
        }
    }

    // ---- the window ----

    pub fn show(&mut self, ctx: &mut Ctx, egui: &egui::Context) {
        if !self.open {
            return;
        }
        self.sync(ctx);

        // Escape closes, unless it is meant for a question or a list on top.
        let free = ctx.dialogs.is_empty() && !egui::Popup::is_any_open(egui);
        let mut close = free && egui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let mut save = false;

        let colors = if egui.global_style().visuals.dark_mode { &theme::DARK } else { &theme::LIGHT };
        let screen = egui.content_rect();
        let size = vec2((screen.width() - 64.0).min(840.0), (screen.height() - 64.0).min(580.0));
        let frame = egui::Frame::new()
            .fill(colors.window)
            .stroke(Stroke::new(1.0, colors.stroke))
            .corner_radius(10)
            .inner_margin(Margin::same(1));
        // Placed from the screen alone. A centred modal is placed from its size in the last frame,
        // so a row that only just fits wraps, moves the window, fits again, and the window shakes.
        let corner = (screen.center() - size / 2.0).round_to_pixels(egui.pixels_per_point());
        let id = egui::Id::unique("settings");
        let area = egui::Area::new(id)
            .kind(egui::UiKind::Modal)
            .sense(Sense::hover())
            .order(egui::Order::Foreground)
            .interactable(true)
            .fixed_pos(corner);
        egui::Modal::new(id).area(area).frame(frame).show(egui, |ui| {
            ui.set_min_size(size);
            ui.set_max_size(size);

            let head = egui::Frame::new().fill(colors.sidebar).inner_margin(Margin::symmetric(18, 8));
            egui::Panel::top("settings-head").frame(head).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Settings").font(FontId::new(17.0, theme::semibold())));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close |= widgets::tool_button(ui, "\u{E8BB}", "Close settings", true, false);
                    });
                });
            });

            let foot = egui::Frame::new().fill(colors.sidebar).inner_margin(Margin::symmetric(18, 10));
            egui::Panel::bottom("settings-foot").frame(foot).show(ui, |ui| {
                ui.horizontal(|ui| {
                    widgets::muted(ui, "Some changes apply the next time Android starts.");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        save = widgets::accent_button_if(ui, self.dirty(), "Save changes");
                    });
                });
            });

            let side = egui::Frame::new().fill(colors.sidebar).inner_margin(Margin::symmetric(8, 8));
            egui::Panel::left("settings-tabs").resizable(false).exact_size(170.0).frame(side).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (tab, title) in TABS {
                    if self.tab_item(ui, tab, title) {
                        self.tab = tab;
                    }
                }
            });

            egui::CentralPanel::default().frame(egui::Frame::new().fill(colors.window)).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt(("settings", self.tab as u8)).auto_shrink([false, false]).show(
                    ui,
                    |ui| {
                        egui::Frame::new().inner_margin(Margin::symmetric(22, 16)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing = vec2(8.0, 12.0);
                            self.tab_content(ctx, ui);
                        });
                    },
                );
            });
        });

        if save {
            self.save(ctx);
        }
        if close && self.open {
            self.close(ctx);
        }
    }

    fn tab_item(&self, ui: &mut Ui, tab: Tab, title: &str) -> bool {
        let colors = palette(ui);
        let selected = self.tab == tab;
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, title));
        if selected {
            ui.painter().rect_filled(rect, 6.0, colors.card_hover);
            let bar = egui::Rect::from_min_size(rect.min + vec2(0.0, 7.0), vec2(3.0, rect.height() - 14.0));
            ui.painter().rect_filled(bar, 2.0, colors.accent);
        } else if response.hovered() {
            ui.painter().rect_filled(rect, 6.0, colors.card);
        }
        let family = if selected { theme::semibold() } else { egui::FontFamily::Proportional };
        ui.painter().text(
            pos2(rect.left() + 14.0, rect.center().y),
            Align2::LEFT_CENTER,
            title,
            FontId::new(14.0, family),
            colors.text,
        );
        response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    }

    fn tab_content(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        match self.tab {
            Tab::Preferences => return self.preferences(ui),
            Tab::About => return self.about(ctx, ui),
            Tab::Instances => {
                self.instances(ctx, ui);
                return;
            }
            _ => {}
        }
        // The other categories belong to the selected instance.
        let Some(mut instance) = self.draft.instance.clone() else {
            widgets::muted(ui, "Finish setup to configure an instance.");
            return;
        };
        match self.tab {
            Tab::Performance => self.performance(ctx, ui, &mut instance),
            Tab::Display => display(ctx, ui, &mut instance),
            Tab::Graphics => graphics(ctx, ui, &mut instance),
            _ => self.device(ctx, ui, &mut instance),
        }
        self.draft.instance = Some(instance);
    }

    // ---- performance ----

    fn performance(&mut self, ctx: &mut Ctx, ui: &mut Ui, instance: &mut InstanceConfig) {
        let host = &ctx.services.host;
        let mut automatic = instance.clone();
        (automatic.cpu_cores, automatic.ram_mb) = (None, None);
        let automatic = plan(&automatic, host);
        let (most_cores, most_memory) = (max_cores(host).max(1), max_ram_mb(host));

        widgets::field(ui, "Performance preset", None, |ui| {
            let current = PerformanceProfile::ALL.iter().position(|p| *p == instance.profile);
            if let Some(index) = widgets::combo(ui, "profile", current, &strings(&PROFILES), "", CONTROL_WIDTH) {
                instance.profile = PerformanceProfile::ALL[index];
            }
        });

        widgets::field(ui, "CPU allocation", None, |ui| {
            let mut options = vec![format!("Automatic ({} cores)", automatic.cpu_cores)];
            options.extend((1..=most_cores).map(cores_label));
            let current = instance.cpu_cores.map_or(0, |cores| cores.clamp(1, most_cores) as usize);
            if let Some(index) = widgets::combo(ui, "cores", Some(current), &options, "", CONTROL_WIDTH) {
                instance.cpu_cores = (index > 0).then_some(index as i32);
            }
        });

        widgets::field(ui, "Memory allocation", None, |ui| {
            let sizes: Vec<i32> = MEMORY_GB.iter().map(|gb| gb * 1024).filter(|mb| *mb <= most_memory).collect();
            let mut options = vec![format!("Automatic ({} GB)", text::short(f64::from(automatic.ram_mb) / 1024.0))];
            options.extend(sizes.iter().copied().map(memory_label));
            options.push("Custom…".into());
            let custom = options.len() - 1;
            let current = match instance.ram_mb {
                _ if self.custom_memory => custom,
                None => 0,
                Some(ram) => sizes.iter().position(|mb| *mb == ram).map_or(custom, |i| i + 1),
            };
            if let Some(index) = widgets::combo(ui, "memory", Some(current), &options, "", CONTROL_WIDTH) {
                self.custom_memory = index == custom;
                if index == custom {
                    instance.ram_mb = Some(instance.ram_mb.unwrap_or(automatic.ram_mb));
                } else {
                    instance.ram_mb = (index > 0).then(|| sizes[index - 1]);
                }
            }
        });
        if self.custom_memory {
            widgets::field(ui, "Memory (MB)", Some("Empty follows the preset"), |ui| {
                let mut value = instance.ram_mb.map(f64::from);
                let lowest = f64::from(MINIMUM_RAM_MB);
                let range = lowest..=f64::from(most_memory).max(lowest);
                if widgets::number_box(ui, ("memory", &instance.id), &mut value, range, 512.0, 0, "preset", 160.0) {
                    instance.ram_mb = value.map(|v| v as i32);
                }
            });
        }

        self.frame_rate(ui, instance);
        widgets::switch(ui, &mut self.draft.settings.vsync, "Enable VSync (to prevent screen tearing)");
        widgets::switch(ui, &mut self.draft.settings.show_fps, "Show FPS on the Android screen");

        let planned = plan(instance, &ctx.services.host);
        section(ui, "Next start");
        widgets::column(ui, 4.0, |ui| {
            widgets::body(
                ui,
                &format!(
                    "{} cores, {} MB memory, {}×{} at {} dpi, {} FPS",
                    planned.cpu_cores,
                    planned.ram_mb,
                    planned.width,
                    planned.height,
                    planned.density,
                    instance.frame_rate.unwrap_or(USUAL_FRAME_RATE)
                ),
            );
            for warning in warnings(&planned, &ctx.services.host) {
                widgets::muted(ui, &format!("• {warning}"));
            }
        });
        running_now(ctx, ui);
    }

    fn frame_rate(&mut self, ui: &mut Ui, instance: &mut InstanceConfig) {
        let monitor = self.refresh_rate.min(MAXIMUM_FRAME_RATE);
        let fastest = if self.high_rate { monitor.max(USUAL_FRAME_RATE) } else { USUAL_FRAME_RATE };
        let mut rate = instance.frame_rate.unwrap_or(USUAL_FRAME_RATE).clamp(MINIMUM_FRAME_RATE, fastest);
        let label = format!("Frame rate: {rate}");
        widgets::field(ui, &label, Some("60 suits most apps and games"), |ui| {
            ui.spacing_mut().slider_width = CONTROL_WIDTH - 20.0;
            let slider = egui::Slider::new(&mut rate, MINIMUM_FRAME_RATE..=fastest)
                .show_value(false)
                .trailing_fill(true)
                .handle_shape(egui::style::HandleShape::Circle);
            if ui.add(slider).changed() {
                instance.frame_rate = (rate != USUAL_FRAME_RATE).then_some(rate);
            }
        });

        let possible = monitor > USUAL_FRAME_RATE || self.high_rate;
        ui.add_enabled_ui(possible, |ui| {
            if widgets::switch(ui, &mut self.high_rate, "Enable high frame rate").changed()
                && !self.high_rate
                && instance.frame_rate.is_some_and(|rate| rate > USUAL_FRAME_RATE)
            {
                instance.frame_rate = None;
            }
        });
        if !possible {
            widgets::muted(ui, &format!("This monitor refreshes {} times a second.", self.refresh_rate));
        }
    }

    // ---- preferences ----

    fn preferences(&mut self, ui: &mut Ui) {
        let settings = &mut self.draft.settings;
        widgets::field(ui, "Theme", None, |ui| {
            let themes = [AppTheme::Dark, AppTheme::Light];
            let current = themes.iter().position(|t| *t == settings.theme);
            let names = strings(&["Dark", "Light"]);
            if let Some(index) = widgets::combo(ui, "theme", current, &names, "", CONTROL_WIDTH) {
                settings.theme = themes[index];
            }
        });
        widgets::switch(ui, &mut settings.share_clipboard, "Share the clipboard between Windows and Android");
        widgets::switch(ui, &mut settings.start_android_on_launch, "Start Android when NovaDroid opens");
    }

    // ---- the instance's devices ----

    fn device(&mut self, ctx: &mut Ctx, ui: &mut Ui, instance: &mut InstanceConfig) {
        let id = instance.id.clone();
        widgets::switch(ui, &mut instance.audio, "Sound output");

        let mut microphone = instance.microphone;
        if widgets::switch(ui, &mut microphone, "Let Android use the Windows microphone").changed() {
            if microphone {
                let target = id.clone();
                ctx.confirm(
                    "Allow the microphone?",
                    &format!(
                        "Apps in '{}' that have Android's microphone permission will be able to hear through your PC's microphone.",
                        instance.name
                    ),
                    "Allow",
                    move |app| app.pages.settings.choose(&target, |i| i.microphone = true),
                );
            } else {
                instance.microphone = false;
            }
        }
        widgets::field(ui, "Camera", None, |ui| {
            let current = CameraMode::ALL.iter().position(|m| *m == instance.camera);
            if let Some(index) = widgets::combo(ui, "camera", current, &strings(&CAMERAS), "", CONTROL_WIDTH) {
                let mode = CameraMode::ALL[index];
                if mode == CameraMode::Webcam {
                    let target = id.clone();
                    ctx.confirm(
                        "Allow the webcam?",
                        &format!(
                            "Apps in '{}' that have Android's camera permission will be able to see through your PC's webcam.",
                            instance.name
                        ),
                        "Allow",
                        move |app| app.pages.settings.choose(&target, |i| i.camera = mode),
                    );
                } else {
                    instance.camera = mode;
                }
            }
        });
        widgets::field(ui, "Network", None, |ui| {
            let current = NetworkMode::ALL.iter().position(|m| *m == instance.network);
            if let Some(index) = widgets::combo(ui, "network", current, &strings(&NETWORKS), "", CONTROL_WIDTH) {
                instance.network = NetworkMode::ALL[index];
                instance.wifi_failed_on_machine = None;
            }
        });
        widgets::field(ui, "DNS servers", Some("Leave empty to use Windows' DNS"), |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let changed = widgets::text_box(ui, &mut self.dns, "automatic", CONTROL_WIDTH - 20.0, 200).changed();
                let value = self.dns.trim();
                let valid = value.is_empty() || is_dns_list(value);
                if !valid {
                    widgets::muted(ui, "Enter IP addresses separated by commas.");
                } else if changed {
                    instance.dns_servers = (!value.is_empty()).then(|| value.to_string());
                }
            });
        });
        widgets::field(ui, "Storage (GB)", Some("Applies when data is first created or reset"), |ui| {
            let mut typed = Some(f64::from(instance.storage_gb));
            if widgets::number_box(ui, ("storage", &id), &mut typed, 4.0..=256.0, 1.0, 0, "preset", 160.0) {
                instance.storage_gb = typed.map_or(8, |v| v as i32);
            }
        });
        widgets::switch(ui, &mut instance.cold_boot, "Always start from power-off (recommended)");
    }

    /// Applies an answer given in a question to the draft.
    fn choose(&mut self, id: &str, change: impl FnOnce(&mut InstanceConfig)) {
        if let Some(instance) = self.draft.instance.as_mut().filter(|i| i.id == id) {
            change(instance);
        }
    }

    // ---- instances and backups ----

    fn instances(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        // Switching to another instance would lose unsaved choices.
        let settled = !self.dirty();
        widgets::muted(ui, "Each instance is a separate Android with its own apps and data.");
        if !settled {
            let warn = palette(ui).warn;
            widgets::colored(ui, "Save your changes first to switch, start or remove instances.", warn);
        }
        let selected = ctx.services.selected().map(|i| i.id.clone());
        for instance in ctx.services.instances.instances().to_vec() {
            let is_selected = selected.as_deref() == Some(instance.id.as_str());
            ui.push_id(&instance.id, |ui| {
                widgets::card_with(ui, 12, 8.0, |ui| self.instance_row(ctx, ui, &instance, is_selected, settled));
            });
        }

        if !ctx.services.images.is_empty() {
            section(ui, "New instance");
            let names: Vec<String> = ctx.services.images.iter().map(|i| i.display_name()).collect();
            widgets::wrap(ui, |ui| {
                widgets::text_box(ui, &mut self.new_name, "Name of the new instance", 200.0, 60);
                let current = ctx.services.images.iter().position(|i| i.id == self.new_image);
                if let Some(index) = widgets::combo(ui, "new-image", current, &names, "", 240.0) {
                    self.new_image = ctx.services.images[index].id.clone();
                }
                if widgets::button_if(ui, settled, "Create instance") {
                    match ctx.services.instances.create(&self.new_name, &self.new_image, 8) {
                        Ok(created) => ctx.select(&created.id),
                        Err(error) => ctx.report(error),
                    }
                }
            });
        }
        if widgets::button_if(ui, settled, "Get Android images…") {
            self.open = false;
            ctx.navigate(PageId::Setup);
        }

        if let Some(instance) = ctx.services.selected().cloned() {
            self.backups(ctx, ui, &instance, settled);
        }
    }

    fn instance_row(&mut self, ctx: &mut Ctx, ui: &mut Ui, instance: &InstanceConfig, selected: bool, settled: bool) {
        let running = ctx.services.is_active(&instance.id);
        let image = ctx.services.image_for(instance).map_or_else(|| "image missing".into(), |i| i.display_name());
        let mut details = format!("{image} · {}", if running { "running" } else { "stopped" });
        if let Some(bytes) = self.disk.get(&instance.id) {
            details.push_str(&format!(" · {} on disk", text::size(*bytes)));
        }
        let id = instance.id.as_str();

        let mut name = RichText::new(&instance.name);
        if selected {
            name = name.family(theme::semibold());
        }
        ui.add(egui::Label::new(name).wrap());
        widgets::muted(ui, &details);
        widgets::wrap(ui, |ui| {
            if widgets::button_if(ui, settled && !selected, if selected { "Selected" } else { "Select" }) {
                ctx.select(id);
            }
            if widgets::button_if(ui, settled, if running { "Stop" } else { "Start" }) {
                if running {
                    ctx.stop(id);
                } else {
                    self.open = false;
                    ctx.select(id);
                    ctx.navigate(PageId::Home);
                    ctx.start(id, false);
                }
            }
            if widgets::button(ui, "Rename") {
                let target = id.to_string();
                ctx.prompt("Rename instance", &instance.name, "Rename", move |app, name| {
                    rename(app, &target, name.trim());
                });
            }
            if widgets::button_if(ui, settled && !running, "Delete") {
                let target = id.to_string();
                ctx.confirm(
                    &format!("Delete {}?", instance.name),
                    "Its apps, files and settings are permanently removed. Backups are kept.",
                    "Delete",
                    move |app| delete(app, &target),
                );
            }
        });
    }

    fn backups(&mut self, ctx: &mut Ctx, ui: &mut Ui, instance: &InstanceConfig, settled: bool) {
        let running = ctx.services.is_active(&instance.id);
        section(ui, &format!("{}: backup, restore and reset", instance.name));
        widgets::muted(
            ui,
            "A backup is one file holding this instance's data. It contains everything in it, including signed-in accounts, so keep it private.",
        );
        widgets::wrap(ui, |ui| {
            let ready = !running && !self.busy;
            if widgets::button_if(ui, ready, "Back up now") {
                self.back_up(ctx, instance);
            }
            if widgets::button_if(ui, ready, "Restore from a backup…") {
                choose_backup(ctx, instance.clone());
            }
            if widgets::button(ui, "Open backups folder") {
                ctx.open_folder(&ctx.services.layout.backups_dir());
            }
            if widgets::button_if(ui, settled, "Reset Android data…") {
                let target = instance.id.clone();
                ctx.confirm(
                    &format!("Reset {}?", instance.name),
                    "Every app and file inside it is erased, then Android starts fresh. This cannot be undone.",
                    "Erase and start",
                    move |app| reset(app, target),
                );
            }
        });
        if let Some(progress) = &self.progress {
            let fraction = *progress.lock().unwrap_or_else(PoisonError::into_inner);
            widgets::progress_bar(ui, fraction, ui.available_width());
        }
        if !self.status.is_empty() {
            widgets::muted(ui, &self.status);
        }
    }

    fn back_up(&mut self, ctx: &mut Ctx, instance: &InstanceConfig) {
        let run = match ctx.services.instances.backup(instance) {
            Ok(run) => run,
            Err(error) => return ctx.report(error),
        };
        self.busy = true;
        let progress = Arc::new(Mutex::new(0.0));
        self.progress = Some(progress.clone());
        let egui = ctx.egui.clone();
        ctx.tasks.blocking(
            move || {
                let report = move |fraction: f64| {
                    *progress.lock().unwrap_or_else(PoisonError::into_inner) = fraction;
                    egui.request_repaint();
                };
                run(&report, &CancellationToken::new())
            },
            |app: &mut NovaApp, result| {
                let page = &mut app.pages.settings;
                page.busy = false;
                page.progress = None;
                match result {
                    Ok(file) => {
                        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        page.status = format!("Saved data\\backups\\{name}");
                    }
                    Err(error) => app.ctx.report(error),
                }
            },
        );
    }

    // ---- about ----

    fn about(&mut self, ctx: &mut Ctx, ui: &mut Ui) {
        widgets::heading(ui, &format!("NovaDroid Portable {}", env!("CARGO_PKG_VERSION")));
        widgets::muted(ui, "An Android emulator that runs from its own folder.");

        let host = &ctx.services.host;
        section(ui, "This PC");
        widgets::column(ui, 4.0, |ui| {
            widgets::body(ui, &format!("{} · {} threads", host.cpu_name, host.logical_processors));
            widgets::body(
                ui,
                &format!(
                    "{} GB RAM ({} GB free now)",
                    text::short(host.total_ram_mb as f64 / 1024.0),
                    text::short(host.available_ram_mb as f64 / 1024.0)
                ),
            );
            widgets::body(ui, &host.gpus.join(", "));
            widgets::body(ui, describe_virtualization(host.virtualization));
            widgets::muted(ui, &format!("Recommended preset: {}", recommend(host).name()));
        });

        widgets::wrap(ui, |ui| {
            if widgets::button(ui, "Open NovaDroid folder") {
                ctx.open_folder(ctx.services.layout.root());
            }
            if widgets::button(ui, "Open logs folder") {
                ctx.open_folder(&ctx.services.layout.logs_dir());
            }
            if widgets::button_if(ui, !self.dirty(), "Diagnostics") {
                self.open = false;
                ctx.navigate(PageId::Diagnostics);
            }
        });
    }
}

// ---- display ----

/// Turns the screen on its side, starting from the size the next start would use.
fn turn(ctx: &Ctx, instance: &mut InstanceConfig, portrait: bool) {
    let planned = plan(instance, &ctx.services.host);
    if (planned.height > planned.width) == portrait {
        return;
    }
    instance.width = Some(planned.height);
    instance.height = Some(planned.width);
    instance.density = Some(planned.density);
}

fn display(ctx: &mut Ctx, ui: &mut Ui, instance: &mut InstanceConfig) {
    let planned = plan(instance, &ctx.services.host);
    widgets::field(ui, "Orientation", None, |ui| {
        let current = usize::from(planned.height > planned.width);
        let names = strings(&["Landscape", "Portrait"]);
        if let Some(index) = widgets::combo(ui, "orientation", Some(current), &names, "", CONTROL_WIDTH) {
            turn(ctx, instance, index == 1);
        }
    });
    widgets::field(ui, "Resolution", None, |ui| {
        let names: Vec<String> = SIZES.iter().map(|(name, _)| name.to_string()).collect();
        let now = (instance.width, instance.height, instance.density);
        let current =
            SIZES.iter().position(|(_, size)| (size.map(|s| s.0), size.map(|s| s.1), size.map(|s| s.2)) == now);
        if let Some(index) = widgets::combo(ui, "preset", current, &names, "Custom", CONTROL_WIDTH) {
            let size = SIZES[index].1;
            instance.width = size.map(|s| s.0);
            instance.height = size.map(|s| s.1);
            instance.density = size.map(|s| s.2);
        }
    });
    let id = instance.id.clone();
    number_field(ui, "Width (pixels)", None, &id, &mut instance.width, (320, 2560));
    number_field(ui, "Height (pixels)", None, &id, &mut instance.height, (480, 3840));
    number_field(ui, "Density (dpi)", None, &id, &mut instance.density, (120, 640));
}

// ---- graphics ----

fn graphics(ctx: &mut Ctx, ui: &mut Ui, instance: &mut InstanceConfig) {
    widgets::field(ui, "Graphics", None, |ui| {
        let current = GpuMode::ALL.iter().position(|m| *m == instance.gpu);
        if let Some(index) = widgets::combo(ui, "graphics", current, &strings(&GRAPHICS), "", CONTROL_WIDTH) {
            instance.gpu = GpuMode::ALL[index];
        }
    });
    let host = &ctx.services.host;
    widgets::field(ui, "This PC's graphics", None, |ui| {
        ui.vertical(|ui| widgets::body(ui, &host.gpus.join("\n")));
    });
    widgets::switch(ui, &mut instance.hardware_acceleration, "Use hardware virtualization");
    widgets::muted(ui, "Turn this off only if this PC has none; Android is then very slow.");
    widgets::muted(ui, describe_virtualization(host.virtualization));

    let session = ctx.services.current().filter(|s| s.state() == EmulatorState::Running);
    if let Some(session) = session {
        let snapshot = session.snapshot();
        section(ui, "Running now");
        widgets::body(
            ui,
            if snapshot.using_hardware_graphics { "Graphics: this PC's GPU" } else { "Graphics: software rendering" },
        );
        if let Some(description) = &snapshot.graphics_description {
            widgets::muted(ui, description);
        }
    }
}

fn running_now(ctx: &Ctx, ui: &mut Ui) {
    let Some(session) = ctx.services.current().filter(|s| s.state() == EmulatorState::Running) else { return };
    let (hardware, snapshot) = (session.hardware(), session.snapshot());
    section(ui, "Running now");
    widgets::column(ui, 4.0, |ui| {
        widgets::body(
            ui,
            &format!("{} cores, {} MB, {}×{}", hardware.cpu_cores, hardware.ram_mb, hardware.width, hardware.height),
        );
        widgets::body(
            ui,
            if snapshot.accelerated {
                "Hardware virtualization: on"
            } else {
                "Hardware virtualization: off (very slow)"
            },
        );
        widgets::body(
            ui,
            if snapshot.using_wifi { "Network: virtual Wi-Fi" } else { "Network: simulated mobile data" },
        );
        if let Some(boot) = snapshot.boot_duration {
            widgets::muted(ui, &format!("Last boot took {:.0} seconds", boot.as_secs_f64()));
        }
    });
}

// ---- actions ----

fn choose_backup(ctx: &mut Ctx, instance: InstanceConfig) {
    ctx.pick_files("Choose a backup", Some(("NovaDroid backups", &["novabackup"])), move |app, files| {
        let file = files[0].clone();
        app.ctx.confirm(
            "Restore this backup?",
            &format!("The current apps and files in '{}' are replaced by the backup.", instance.name),
            "Restore",
            move |app| {
                app.pages.settings.status = "Restoring…".into();
                let run = match app.ctx.services.instances.restore(&instance, &file) {
                    Ok(run) => run,
                    Err(error) => {
                        app.pages.settings.status = "Not restored.".into();
                        return app.ctx.report(error);
                    }
                };
                app.pages.settings.busy = true;
                app.ctx.tasks.blocking(
                    move || run(&CancellationToken::new()),
                    |app: &mut NovaApp, result| {
                        let page = &mut app.pages.settings;
                        page.busy = false;
                        page.status = if result.is_ok() { "Restored.".into() } else { "Not restored.".into() };
                        if let Err(error) = result {
                            app.ctx.report(error);
                        }
                    },
                );
            },
        );
    });
}

fn rename(app: &mut NovaApp, id: &str, name: &str) {
    if name.is_empty() {
        return;
    }
    let name = name.to_string();
    update(&mut app.ctx, id, |i| i.name = name);
    if let Some(selected) = app.ctx.services.selected().map(|i| i.id.clone()) {
        app.ctx.select(&selected);
    }
}

fn delete(app: &mut NovaApp, id: &str) {
    if let Err(error) = app.ctx.services.instances.delete(id) {
        return app.ctx.report(error);
    }
    // A later instance may get the same name; it must not inherit this one's session.
    app.ctx.services.sessions.remove(id);
    match app.ctx.services.selected().map(|i| i.id.clone()) {
        Some(next) => app.ctx.select(&next),
        None => app.ctx.state_changed(),
    }
}

fn reset(app: &mut NovaApp, id: String) {
    app.pages.settings.discard();
    let target = id.clone();
    app.ctx.stop_then(&id, move |app| {
        app.ctx.select(&target);
        app.ctx.navigate(PageId::Home);
        app.ctx.start(&target, true);
    });
}
