//! NovaDroid Portable: the desktop application.
#![windows_subsystem = "windows"]

mod app;
mod context;
mod keys;
mod native;
mod pages;
mod screen;
mod services;
mod tasks;
mod theme;
mod widgets;

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitCode;
use std::sync::Arc;

use eframe::egui;
use nova_core::paths::PortableLayout;
use nova_core::win::wide;
use nova_core::{log, text};
use sha2::{Digest as _, Sha256};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MessageBoxW};
use windows::core::{PCWSTR, w};
use winit::platform::windows::EventLoopBuilderExtWindows as _;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What a panic said.
pub fn panic_message(panic: &(dyn Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "an unexpected error".into())
}

fn message_box(message: &str) {
    let message = wide(message);
    // SAFETY: both strings are zero-terminated and outlive the call.
    unsafe { MessageBoxW(None, PCWSTR(message.as_ptr()), w!("NovaDroid"), MB_ICONWARNING) };
}

/// Crash reports stay on this PC.
fn record_crash(layout: &PortableLayout, details: &str) {
    log::error_with("app", "Unhandled error", details);
    let now = chrono::Local::now();
    let report =
        format!("NovaDroid crash report (stored locally only)\n{}\n\n{details}", text::iso(now.fixed_offset()));
    let file = layout.crash_dir().join(format!("{}-app.txt", now.format("%Y%m%d-%H%M%S")));
    let _ = std::fs::write(file, report);
}

/// One window per portable folder; two copies of the folder can run side by side.
fn first_for_this_folder(layout: &PortableLayout) -> bool {
    let upper: String = layout
        .root()
        .to_string_lossy()
        .chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(single), None) => single,
                _ => c,
            }
        })
        .collect();
    let key: String = Sha256::digest(upper.as_bytes()).iter().take(8).map(|b| format!("{b:02X}")).collect();
    let name = wide(format!("Local\\NovaDroid-{key}"));
    // SAFETY: the name is zero-terminated. The handle is kept open until the process ends.
    let created: windows::core::Result<HANDLE> = unsafe { CreateMutexW(None, true, PCWSTR(name.as_ptr())) };
    // SAFETY: read straight after the call that sets it.
    created.is_err() || unsafe { GetLastError() } != ERROR_ALREADY_EXISTS
}

fn window_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../../../assets/novadroid.ico");
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Ico).ok()?.into_rgba8();
    let (width, height) = image.dimensions();
    Some(egui::IconData { rgba: image.into_raw(), width, height })
}

fn run(layout: PortableLayout) -> Result<(), String> {
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let services = services::Services::new(layout).map_err(|e| e.full_message())?;
    let keyboard = native::Keyboard::default();
    let observer = keyboard.clone();
    let handle = runtime.handle().clone();

    // The window draws its own title bar.
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("NovaDroid Portable")
        .with_decorations(false)
        .with_inner_size([1292.0, 736.0])
        .with_min_inner_size([900.0, 600.0]);
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let vsync = services.settings.vsync;
    let mut options = eframe::NativeOptions {
        viewport,
        centered: true,
        event_loop_builder: Some(Box::new(move |builder| {
            // Sees the key messages as Windows delivers them; the window still handles every one.
            builder.with_msg_hook(move |message| {
                observer.observe(message);
                false
            });
        })),
        ..Default::default()
    };
    if !vsync {
        options.wgpu_options.surface.present_mode = eframe::wgpu::PresentMode::AutoNoVsync;
    }

    eframe::run_native(
        "NovaDroid Portable",
        options,
        Box::new(move |creation| {
            let egui = creation.egui_ctx.clone();
            keyboard.attach(egui.clone());
            theme::install(&egui);
            theme::apply(&egui, services.settings.theme);
            // Ctrl+plus and Ctrl+minus belong to Android, not to the size of the window's text.
            egui.options_mut(|o| o.zoom_with_keyboard = false);
            let (tasks, actions) = tasks::Tasks::new(handle, egui.clone());
            let window = native::MainWindowHandle::of(creation);
            let context = context::Ctx::new(services, tasks, egui, window);
            Ok(Box::new(app::NovaApp::new(context, actions, keyboard)))
        }),
    )
    .map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    let layout = PortableLayout::locate();
    if let Err(error) = layout.ensure_directories() {
        message_box(&format!(
            "NovaDroid cannot write to its own folder:\n{}\n\n{error}\n\nMove it to a folder you can write to, such as D:\\NovaDroid.",
            layout.root().display()
        ));
        return ExitCode::FAILURE;
    }

    log::initialize(&layout.logs_dir());
    std::panic::set_hook(Box::new(|panic| log::error_with("app", "Unhandled error", panic.to_string())));

    if !first_for_this_folder(&layout) {
        message_box("NovaDroid is already open from this folder.");
        return ExitCode::SUCCESS;
    }

    log::info("app", format!("NovaDroid {VERSION} starting"));
    let crash_dir = layout.crash_dir();
    let outcome = catch_unwind(AssertUnwindSafe(|| run(layout.clone())))
        .unwrap_or_else(|panic| Err(panic_message(panic.as_ref())));
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            record_crash(&layout, &error);
            message_box(&format!(
                "NovaDroid stopped because of an error:\n\n{error}\n\nA report was saved in {}.",
                crash_dir.display()
            ));
            ExitCode::FAILURE
        }
    }
}
