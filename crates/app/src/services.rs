//! The long-lived objects shared by every page.

use std::collections::HashMap;
use std::sync::Arc;

use nova_core::Result;
use nova_core::config::{AppSettings, ConfigStore, InstanceConfig};
use nova_core::emulation::{AdbServer, EmulatorSession, EmulatorState, InstanceManager};
use nova_core::guest::{AppManager, DeviceProfile};
use nova_core::hardware::HostInfo;
use nova_core::paths::PortableLayout;
use nova_core::runtime::{self, RuntimeManifest, SystemImage};

pub struct Services {
    pub layout: PortableLayout,
    pub store: ConfigStore,
    pub settings: AppSettings,
    pub instances: InstanceManager,
    pub adb: Arc<AdbServer>,
    pub manifest: RuntimeManifest,
    pub host: HostInfo,
    pub images: Vec<SystemImage>,
    pub sessions: HashMap<String, Arc<EmulatorSession>>,
}

impl Services {
    pub fn new(layout: PortableLayout) -> Result<Self> {
        let store = ConfigStore::new(&layout);
        let settings = store.load_settings();
        let instances = InstanceManager::new(layout.clone(), ConfigStore::new(&layout));
        let adb = Arc::new(AdbServer::new(layout.clone()));
        let mut manifest = RuntimeManifest::load(&layout)?;
        manifest.add(&runtime::load_cached(&layout));
        let host = HostInfo::detect(layout.root());
        let images = SystemImage::scan(&layout);
        Ok(Self { layout, store, settings, instances, adb, manifest, host, images, sessions: HashMap::new() })
    }

    pub fn refresh_host(&mut self) {
        self.host = HostInfo::detect(self.layout.root());
    }

    pub fn refresh_images(&mut self) {
        self.images = SystemImage::scan(&self.layout);
    }

    pub fn engine_installed(&self) -> bool {
        self.layout.emulator_exe().is_file() && self.layout.adb_exe().is_file()
    }

    /// True until the engine and at least one instance with an installed image exist.
    pub fn needs_setup(&self) -> bool {
        !self.engine_installed() || !self.instances.instances().iter().any(|i| self.image_for(i).is_some())
    }

    pub fn selected(&self) -> Option<&InstanceConfig> {
        self.settings
            .selected_instance_id
            .as_deref()
            .and_then(|id| self.instances.find(id))
            .or_else(|| self.instances.instances().first())
    }

    pub fn save_settings(&self) -> Result<()> {
        self.store.save_settings(&self.settings)
    }

    pub fn image_for(&self, instance: &InstanceConfig) -> Option<&SystemImage> {
        self.images.iter().find(|i| i.id == instance.image_id)
    }

    pub fn session_for(&self, instance_id: &str) -> Option<Arc<EmulatorSession>> {
        self.sessions.get(instance_id).cloned()
    }

    /// The session of the selected instance.
    pub fn current(&self) -> Option<Arc<EmulatorSession>> {
        self.selected().and_then(|i| self.session_for(&i.id))
    }

    pub fn is_active(&self, instance_id: &str) -> bool {
        self.sessions.get(instance_id).is_some_and(|session| {
            matches!(
                session.state(),
                EmulatorState::Starting | EmulatorState::Booting | EmulatorState::Running | EmulatorState::Stopping
            )
        })
    }

    pub fn apps_for(&self, session: Option<&Arc<EmulatorSession>>) -> Option<AppManager> {
        let session = session.filter(|s| s.state() == EmulatorState::Running)?;
        let adb = session.adb()?;
        let image = session.image();
        let device = DeviceProfile { api_level: image.api_level, abis: image.abis.clone() };
        Some(AppManager::new(self.layout.clone(), adb, device))
    }

    pub fn any_running(&self) -> bool {
        self.sessions.values().any(|session| {
            matches!(session.state(), EmulatorState::Starting | EmulatorState::Booting | EmulatorState::Running)
        })
    }
}

/// Stops several sessions at once.
pub async fn stop_all(sessions: Vec<Arc<EmulatorSession>>) {
    let stopping: Vec<_> = sessions.into_iter().map(|s| tokio::spawn(async move { s.stop().await })).collect();
    for task in stopping {
        let _ = task.await;
    }
}
