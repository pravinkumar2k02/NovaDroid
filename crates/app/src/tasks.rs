//! Runs slow work on background threads and brings the result back to the window.

use std::future::Future;
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui;
use nova_core::log;

use crate::app::NovaApp;

/// Something to do with the application's state, on the window's thread.
pub type UiAction = Box<dyn FnOnce(&mut NovaApp) + Send>;

#[derive(Clone)]
pub struct Tasks {
    runtime: tokio::runtime::Handle,
    sender: Sender<UiAction>,
    egui: egui::Context,
}

impl Tasks {
    pub fn new(runtime: tokio::runtime::Handle, egui: egui::Context) -> (Self, Receiver<UiAction>) {
        let (sender, receiver) = channel();
        (Self { runtime, sender, egui }, receiver)
    }

    pub fn runtime(&self) -> &tokio::runtime::Handle {
        &self.runtime
    }

    /// Asks the window to run `action` soon. Safe to call from any thread.
    pub fn post(&self, action: impl FnOnce(&mut NovaApp) + Send + 'static) {
        if self.sender.send(Box::new(action)).is_ok() {
            self.egui.request_repaint();
        }
    }

    /// Runs `work` in the background, then `then` on the window's thread with what it produced.
    pub fn spawn<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&mut NovaApp, T) + Send + 'static,
    ) {
        let tasks = self.clone();
        self.runtime.spawn(async move {
            match tokio::spawn(work).await {
                Ok(result) => tasks.post(move |app| then(app, result)),
                Err(error) => log::error_with("app", "A background task failed", error.to_string()),
            }
        });
    }

    /// Like `spawn`, for work that blocks its thread.
    pub fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&mut NovaApp, T) + Send + 'static,
    ) {
        let tasks = self.clone();
        let task = self.runtime.spawn_blocking(work);
        self.runtime.spawn(async move {
            match task.await {
                Ok(result) => tasks.post(move |app| then(app, result)),
                Err(error) => log::error_with("app", "A background task failed", error.to_string()),
            }
        });
    }
}
