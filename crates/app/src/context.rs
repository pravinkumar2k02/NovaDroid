//! What every page can reach and do: the shared objects, dialogs, notices and the actions on instances.

use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui;
use nova_core::control::EmulatorControl;
use nova_core::emulation::{EmulatorSession, EmulatorState};
use nova_core::hardware::{max_ram_mb, plan};
use nova_core::{CancellationToken, Error, Result, log};

use crate::app::{NovaApp, PageId};
use crate::native::MainWindowHandle;
use crate::services::Services;
use crate::tasks::Tasks;

/// Something a page asks the window to do once the page has finished drawing.
pub enum Request {
    Navigate(PageId),
    ShowInstall(Vec<PathBuf>),
    StateChanged,
    ReloadMapping,
}

type Answer = Box<dyn FnOnce(&mut NovaApp, Option<String>)>;

pub struct Dialog {
    pub title: String,
    pub message: String,
    /// The text being typed, for a question that wants one line.
    pub input: Option<String>,
    pub confirm: String,
    pub cancel: Option<String>,
    pub focus_input: bool,
    pub then: Option<Answer>,
}

pub struct Ctx {
    pub services: Services,
    pub tasks: Tasks,
    pub egui: egui::Context,
    pub window: MainWindowHandle,
    pub dialogs: VecDeque<Dialog>,
    pub requests: VecDeque<Request>,
    pub toast: Option<(String, Instant)>,
    clipboard: Option<arboard::Clipboard>,
    /// Instances whose start has been asked for but not yet begun.
    starting: HashSet<String>,
}

impl Ctx {
    pub fn new(services: Services, tasks: Tasks, egui: egui::Context, window: MainWindowHandle) -> Self {
        let clipboard = arboard::Clipboard::new()
            .map_err(|error| log::warn_with("clipboard", "The Windows clipboard is not available", error.to_string()))
            .ok();
        Self {
            services,
            tasks,
            egui,
            window,
            dialogs: VecDeque::new(),
            requests: VecDeque::new(),
            toast: None,
            clipboard,
            starting: HashSet::new(),
        }
    }

    // ---- notices and questions ----

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
        self.egui.request_repaint();
    }

    fn dialog(&mut self, title: &str, message: &str, input: Option<String>, confirm: &str, cancel: bool, then: Answer) {
        self.dialogs.push_back(Dialog {
            title: title.into(),
            message: message.into(),
            focus_input: input.is_some(),
            input,
            confirm: confirm.into(),
            cancel: cancel.then(|| "Cancel".into()),
            then: Some(then),
        });
        self.egui.request_repaint();
    }

    /// Asks yes or no; `then` runs only for yes.
    pub fn confirm(&mut self, title: &str, message: &str, confirm: &str, then: impl FnOnce(&mut NovaApp) + 'static) {
        self.dialog(
            title,
            message,
            None,
            confirm,
            true,
            Box::new(move |app, answer| {
                if answer.is_some() {
                    then(app);
                }
            }),
        );
    }

    /// A confirm whose other button says something better than "Cancel".
    pub fn offer(
        &mut self,
        title: &str,
        message: &str,
        confirm: &str,
        later: &str,
        then: impl FnOnce(&mut NovaApp) + 'static,
    ) {
        self.confirm(title, message, confirm, then);
        if let Some(dialog) = self.dialogs.back_mut() {
            dialog.cancel = Some(later.into());
        }
    }

    pub fn message(&mut self, title: &str, message: &str) {
        self.dialog(title, message, None, "OK", false, Box::new(|_, _| {}));
    }

    /// Asks for one line of text.
    pub fn prompt(
        &mut self,
        title: &str,
        initial: &str,
        confirm: &str,
        then: impl FnOnce(&mut NovaApp, String) + 'static,
    ) {
        self.dialog(
            title,
            "",
            Some(initial.into()),
            confirm,
            true,
            Box::new(move |app, answer| {
                if let Some(text) = answer {
                    then(app, text);
                }
            }),
        );
    }

    /// Turns a failure into a readable message.
    pub fn report(&mut self, error: Error) {
        match error {
            Error::Cancelled => {}
            expected if expected.is_expected() => {
                log::warn_with("ui", expected.message(), expected.detail());
                self.message("That did not work", &expected.full_message());
            }
            other => {
                log::error_with("ui", "An action failed", other.detail());
                self.message("That did not work", &format!("{}\n\nDetails are in the logs folder.", other.message()));
            }
        }
    }

    /// Runs an action in the background and reports its failure, if it has one.
    pub fn guard<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T>> + Send + 'static,
        then: impl FnOnce(&mut NovaApp, T) + Send + 'static,
    ) {
        self.tasks.spawn(work, move |app, result| match result {
            Ok(value) => then(app, value),
            Err(error) => app.ctx.report(error),
        });
    }

    // ---- settings and instances ----

    pub fn save_settings(&mut self) {
        if let Err(error) = self.services.save_settings() {
            self.report(error);
        }
    }

    pub fn save_instances(&mut self) {
        if let Err(error) = self.services.instances.save() {
            self.report(error);
        }
    }

    pub fn navigate(&mut self, page: PageId) {
        self.requests.push_back(Request::Navigate(page));
    }

    pub fn state_changed(&mut self) {
        self.requests.push_back(Request::StateChanged);
        self.egui.request_repaint();
    }

    pub fn select(&mut self, instance_id: &str) {
        self.services.settings.selected_instance_id = Some(instance_id.to_string());
        self.save_settings();
        self.state_changed();
    }

    pub fn start(&mut self, instance_id: &str, wipe_data: bool) {
        if self.services.is_active(instance_id) || self.starting.contains(instance_id) {
            return;
        }
        let Some(instance) = self.services.instances.find(instance_id).cloned() else { return };
        let Some(image) = self.services.image_for(&instance).cloned() else {
            self.report(Error::advise(
                format!("The Android image for '{}' is not installed.", instance.name),
                "Open Settings and download it again.",
            ));
            return;
        };
        self.services.refresh_host();

        // Several instances at once must still leave room for Windows.
        let hardware = plan(&instance, &self.services.host);
        let running: Vec<i64> = self
            .services
            .sessions
            .values()
            .filter(|s| !matches!(s.state(), EmulatorState::Stopped | EmulatorState::Failed))
            .map(|s| i64::from(s.hardware().ram_mb))
            .collect();
        let needed = running.iter().sum::<i64>() + i64::from(hardware.ram_mb);
        if !running.is_empty() && needed > i64::from(max_ram_mb(&self.services.host)) {
            self.report(Error::advise(
                "Not enough memory to run another instance.",
                "Stop a running instance, or lower the RAM assigned to each.",
            ));
            return;
        }

        let previous = self.services.session_for(instance_id);
        let remembered = instance.wifi_failed_on_machine.clone();
        let session =
            EmulatorSession::new(self.services.layout.clone(), self.services.adb.clone(), instance, image, hardware);
        let tasks = self.tasks.clone();
        session.on_changed(move || tasks.post(|app| app.ctx.state_changed()));
        let tasks = self.tasks.clone();
        session.on_notice(move |text| {
            let text = text.to_string();
            tasks.post(move |app| app.ctx.toast(text));
        });
        self.services.sessions.insert(instance_id.to_string(), session.clone());
        self.starting.insert(instance_id.to_string());
        self.state_changed();

        let id = instance_id.to_string();
        self.tasks.spawn(
            async move {
                if let Some(previous) = previous {
                    previous.dispose().await;
                }
                let result = session.start(wipe_data, &CancellationToken::new()).await;
                (result, session.instance().wifi_failed_on_machine)
            },
            move |app, (result, wifi_failed)| {
                let ctx = &mut app.ctx;
                ctx.starting.remove(&id);
                // Persists a remembered Wi-Fi fallback.
                if wifi_failed != remembered {
                    if let Some(stored) = ctx.services.instances.find_mut(&id) {
                        stored.wifi_failed_on_machine = wifi_failed;
                    }
                }
                ctx.save_instances();
                ctx.state_changed();
                if let Err(error) = result {
                    ctx.report(error);
                }
            },
        );
    }

    pub fn stop(&mut self, instance_id: &str) {
        self.stop_then(instance_id, |_| {});
    }

    /// Stops an instance, if it has a session, then carries on.
    pub fn stop_then(&mut self, instance_id: &str, then: impl FnOnce(&mut NovaApp) + Send + 'static) {
        let session = self.services.session_for(instance_id);
        self.tasks.spawn(
            async move {
                if let Some(session) = session {
                    session.stop().await;
                }
            },
            move |app, ()| {
                app.ctx.state_changed();
                then(app);
            },
        );
    }

    /// The control channel of the selected instance while Android runs.
    pub fn control(&self) -> Option<std::sync::Arc<EmulatorControl>> {
        self.services.current().filter(|s| s.state() == EmulatorState::Running)?.control()
    }

    pub fn take_screenshot(&mut self, then: impl FnOnce(&mut NovaApp) + Send + 'static) {
        let Some(control) = self.control() else {
            self.tasks.post(then);
            return;
        };
        let file = self
            .services
            .layout
            .screenshots_dir()
            .join(format!("nova-{}.png", chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")));
        self.guard(
            async move {
                let png = control.screenshot_png().await?;
                tokio::fs::write(&file, png).await?;
                Ok(file)
            },
            move |app, file| {
                let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                app.ctx.toast(format!("Screenshot saved: data\\screenshots\\{name}"));
                then(app);
            },
        );
    }

    // ---- Windows ----

    pub fn clipboard_text(&mut self) -> Option<String> {
        self.clipboard.as_mut()?.get_text().ok().filter(|text| !text.is_empty())
    }

    pub fn set_clipboard_text(&mut self, text: &str) {
        if let Some(clipboard) = &mut self.clipboard {
            if let Err(error) = clipboard.set_text(text) {
                log::debug("clipboard", error.to_string());
            }
        }
    }

    pub fn open_folder(&self, path: &Path) {
        if let Err(error) =
            std::fs::create_dir_all(path).and_then(|()| std::process::Command::new("explorer.exe").arg(path).spawn())
        {
            log::warn_with("ui", "Explorer could not be opened", error.to_string());
        }
    }

    /// A file dialog belonging to the window.
    pub fn file_dialog(&self, title: &str) -> rfd::AsyncFileDialog {
        rfd::AsyncFileDialog::new().set_title(title).set_parent(&self.window)
    }

    /// Asks for files; `then` runs only when some were chosen.
    pub fn pick_files(
        &self,
        title: &str,
        filter: Option<(&str, &[&str])>,
        then: impl FnOnce(&mut NovaApp, Vec<PathBuf>) + Send + 'static,
    ) {
        let mut dialog = self.file_dialog(title);
        if let Some((name, extensions)) = filter {
            dialog = dialog.add_filter(name, extensions);
        }
        let picking = dialog.pick_files();
        self.tasks.spawn(picking, move |app, files| {
            let files: Vec<PathBuf> =
                files.unwrap_or_default().into_iter().map(|file| file.path().to_path_buf()).collect();
            if !files.is_empty() {
                then(app, files);
            }
        });
    }
}
