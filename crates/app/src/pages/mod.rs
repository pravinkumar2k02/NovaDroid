//! The pages of the window.

mod apps;
mod device;
mod diagnostics;
mod files;
mod install;
mod key_mapping;
mod screenshots;
mod settings;
mod setup;

use eframe::egui::Ui;

pub use device::DevicePage;
pub use settings::Tab as SettingsTab;

use crate::app::PageId;
use crate::context::Ctx;

#[derive(Default)]
pub struct Pages {
    pub setup: setup::SetupPage,
    pub apps: apps::AppsPage,
    pub install: install::InstallPage,
    pub settings: settings::SettingsPage,
    pub key_mapping: key_mapping::KeyMappingPage,
    pub screenshots: screenshots::ScreenshotsPage,
    pub files: files::FilesPage,
    pub diagnostics: diagnostics::DiagnosticsPage,
}

impl Pages {
    /// A page is told when it becomes visible, or something changed, so it can refresh what it shows.
    pub fn activated(&mut self, id: PageId, ctx: &mut Ctx) {
        match id {
            // Settings is a window over the others, not a page.
            PageId::Home | PageId::Settings => {}
            PageId::Setup => self.setup.activated(ctx),
            PageId::Apps => self.apps.activated(ctx),
            PageId::Install => self.install.activated(ctx),
            PageId::KeyMapping => self.key_mapping.activated(ctx),
            PageId::Screenshots => self.screenshots.activated(ctx),
            PageId::Files => self.files.activated(ctx),
            PageId::Diagnostics => self.diagnostics.activated(ctx),
        }
    }

    pub fn ui(&mut self, id: PageId, ctx: &mut Ctx, ui: &mut Ui) {
        match id {
            PageId::Home | PageId::Settings => {}
            PageId::Setup => self.setup.ui(ctx, ui),
            PageId::Apps => self.apps.ui(ctx, ui),
            PageId::Install => self.install.ui(ctx, ui),
            PageId::KeyMapping => self.key_mapping.ui(ctx, ui),
            PageId::Screenshots => self.screenshots.ui(ctx, ui),
            PageId::Files => self.files.ui(ctx, ui),
            PageId::Diagnostics => self.diagnostics.ui(ctx, ui),
        }
    }
}
