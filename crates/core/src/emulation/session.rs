//! The life of one running Android instance: prepare, launch, follow the boot, watch for crashes,
//! and shut down cleanly.

use std::collections::{HashSet, VecDeque};
use std::fs::File;
use std::io::{BufRead as _, BufReader, Read, Write as _};
use std::os::windows::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use tokio_util::sync::CancellationToken;
use tonic::Code;

use super::adb_server::CREATE_NO_WINDOW;
use super::process::processes_named;
use super::{
    AdbServer, BootStage, EmulatorState, LaunchPorts, ProcessHandle, ProcessJob, apply_environment, attempts,
    disable_power_throttling, discovery_directories, engine_arguments, find_free_port, write_avd,
};
use crate::config::InstanceConfig;
use crate::control::{EmulatorControl, Sound};
use crate::guest::AdbClient;
use crate::hardware::{
    Architecture, SAMPLE_RATE, VirtualHardware, VirtualizationState, describe_virtualization, detect_virtualization,
    os_architecture, set_mute,
};
use crate::paths::PortableLayout;
use crate::runtime::{SystemImage, read_properties};
use crate::win::{computer_name, free_space};
use crate::{Error, Result, log, text};

const BOOT_TIMEOUT: Duration = Duration::from_secs(12 * 60);
const UNACCELERATED_BOOT_TIMEOUT: Duration = Duration::from_secs(60 * 60);
const TAIL_LINES: usize = 200;
/// Android starts with its media volume at a third, which is hard to hear. It is raised to the top once
/// for each set of data; after that the user's own choice stays.
const RAISE_VOLUME_ONCE: &str = "[ \"$(settings get global novadroid_volume_raised)\" = 1 ] || \
    { { cmd audio set-volume 3 15 || media volume --stream 3 --set 15; } >/dev/null 2>&1 && \
    settings put global novadroid_volume_raised 1; }";

/// What the window needs to know about a session at one moment.
#[derive(Clone, Debug, Default)]
pub struct SessionSnapshot {
    pub state: EmulatorState,
    pub stage: BootStage,
    pub failure_message: Option<String>,
    pub using_wifi: bool,
    pub using_hardware_graphics: bool,
    pub accelerated: bool,
    pub graphics_description: Option<String>,
    pub started_at: Option<DateTime<Local>>,
    pub boot_duration: Option<Duration>,
}

#[derive(Default)]
struct Processes {
    job: Option<ProcessJob>,
    launcher: Option<ProcessHandle>,
    engine: Option<ProcessHandle>,
    ports: Option<LaunchPorts>,
    control_token: String,
    // Tokens from discovery files left behind by an earlier engine; the engine refuses them.
    rejected_tokens: HashSet<String>,
}

#[derive(Default)]
struct EngineLog {
    file: Option<File>,
    tail: VecDeque<String>,
    graphics: Option<String>,
    /// Which launch the lines belong to; output of an earlier engine is ignored.
    launch: u64,
}

impl EngineLog {
    fn line(&mut self, launch: u64, line: &str) {
        // The adb public key is long and uninteresting.
        if launch != self.launch || line.contains("adb public key") || line.contains("adb.pubkey") {
            return;
        }
        if let Some(file) = &mut self.file {
            let _ = file.write_all(format!("{} {line}\r\n", Local::now().format("%H:%M:%S%.3f")).as_bytes());
        }
        self.tail.push_back(line.to_string());
        while self.tail.len() > TAIL_LINES {
            self.tail.pop_front();
        }
        if let Some((_, description)) = line.split_once("Graphics Adapter ") {
            let description = description.trim();
            if !description.starts_with("Vendor") {
                self.graphics = Some(description.to_string());
            }
        }
    }
}

type Changed = Arc<dyn Fn() + Send + Sync>;
type Notice = Arc<dyn Fn(&str) + Send + Sync>;

enum LaunchError {
    EngineExited(u32),
    Other(Error),
}

impl<E: Into<Error>> From<E> for LaunchError {
    fn from(error: E) -> Self {
        Self::Other(error.into())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct EmulatorSession {
    layout: PortableLayout,
    adb_server: Arc<AdbServer>,
    instance: Mutex<InstanceConfig>,
    image: SystemImage,
    hardware: VirtualHardware,
    lifecycle: tokio::sync::Mutex<()>,
    status: Mutex<SessionSnapshot>,
    adb: Mutex<Option<AdbClient>>,
    control: Mutex<Option<Arc<EmulatorControl>>>,
    /// Present while NovaDroid plays Android's sound itself.
    sound: Mutex<Option<Sound>>,
    processes: Mutex<Processes>,
    engine_log: Arc<Mutex<EngineLog>>,
    boot_cancellation: Mutex<CancellationToken>,
    stop_requested: AtomicBool,
    launches: AtomicU64,
    changed: Mutex<Vec<Changed>>,
    notices: Mutex<Vec<Notice>>,
}

impl EmulatorSession {
    pub fn new(
        layout: PortableLayout,
        adb_server: Arc<AdbServer>,
        instance: InstanceConfig,
        image: SystemImage,
        hardware: VirtualHardware,
    ) -> Arc<Self> {
        Arc::new(Self {
            layout,
            adb_server,
            instance: Mutex::new(instance),
            image,
            hardware,
            lifecycle: Default::default(),
            status: Default::default(),
            adb: Default::default(),
            control: Default::default(),
            sound: Default::default(),
            processes: Default::default(),
            engine_log: Default::default(),
            boot_cancellation: Default::default(),
            stop_requested: AtomicBool::new(false),
            launches: AtomicU64::new(0),
            changed: Default::default(),
            notices: Default::default(),
        })
    }

    pub fn instance(&self) -> InstanceConfig {
        lock(&self.instance).clone()
    }

    pub fn image(&self) -> &SystemImage {
        &self.image
    }

    pub fn hardware(&self) -> VirtualHardware {
        self.hardware
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        let mut snapshot = lock(&self.status).clone();
        snapshot.graphics_description = lock(&self.engine_log).graphics.clone();
        snapshot
    }

    pub fn state(&self) -> EmulatorState {
        lock(&self.status).state
    }

    pub fn stage(&self) -> BootStage {
        lock(&self.status).stage
    }

    pub fn adb(&self) -> Option<AdbClient> {
        lock(&self.adb).clone()
    }

    pub fn control(&self) -> Option<Arc<EmulatorControl>> {
        lock(&self.control).clone()
    }

    /// The running virtual machine process.
    pub fn engine_process(&self) -> Option<ProcessHandle> {
        lock(&self.processes).engine.clone().filter(|p| !p.has_exited())
    }

    /// Mutes Android's sound without touching the system volume. False while there is nothing to mute.
    pub fn set_muted(&self, muted: bool) -> bool {
        if let Some(sound) = lock(&self.sound).as_ref() {
            sound.set_muted(muted);
            return true;
        }
        self.engine_process().is_some_and(|engine| set_mute(engine.id(), muted))
    }

    pub fn engine_log_file(&self) -> PathBuf {
        self.layout.logs_dir().join(format!("engine-{}.log", lock(&self.instance).id))
    }

    /// Called, on a background thread, whenever state, stage or the remembered Wi-Fi choice changes.
    pub fn on_changed(&self, listener: impl Fn() + Send + Sync + 'static) {
        lock(&self.changed).push(Arc::new(listener));
    }

    pub fn on_notice(&self, listener: impl Fn(&str) + Send + Sync + 'static) {
        lock(&self.notices).push(Arc::new(listener));
    }

    fn notify_changed(&self) {
        let listeners = lock(&self.changed).clone();
        listeners.iter().for_each(|listener| listener());
    }

    fn set_state(&self, state: EmulatorState, stage: BootStage) {
        {
            let mut status = lock(&self.status);
            status.state = state;
            status.stage = stage;
        }
        self.notify_changed();
    }

    fn advance(&self, stage: BootStage) {
        let (state, current) = {
            let status = lock(&self.status);
            (status.state, status.stage)
        };
        if stage > current {
            self.set_state(state, stage);
        }
    }

    pub async fn start(self: &Arc<Self>, wipe_data: bool, ct: &CancellationToken) -> Result<()> {
        let _guard = tokio::select! {
            _ = ct.cancelled() => return Err(Error::Cancelled),
            guard = self.lifecycle.lock() => guard,
        };
        if matches!(self.state(), EmulatorState::Starting | EmulatorState::Booting | EmulatorState::Running) {
            return Ok(());
        }
        self.stop_requested.store(false, Ordering::SeqCst);
        {
            let mut status = lock(&self.status);
            status.failure_message = None;
            status.boot_duration = None;
        }
        let boot = ct.child_token();
        *lock(&self.boot_cancellation) = boot.clone();
        self.set_state(EmulatorState::Starting, BootStage::Preparing);

        let failure = match self.boot(wipe_data, &boot).await {
            Ok(()) => return Ok(()),
            Err(LaunchError::Other(Error::Cancelled)) => {
                self.clean_up().await;
                self.set_state(EmulatorState::Stopped, BootStage::Preparing);
                return Err(Error::Cancelled);
            }
            Err(LaunchError::EngineExited(code)) => Error::Expected {
                message: format!("Android could not start: the engine stopped (exit code 0x{code:08X})."),
                suggestion: self.suggestion_from_log(),
                cause: Some(format!("The engine exited with code 0x{code:08X}")),
            },
            Err(LaunchError::Other(error)) if error.is_expected() => error,
            Err(LaunchError::Other(error)) => Error::Expected {
                message: format!("Android could not start: {}", error.message()),
                suggestion: self.suggestion_from_log(),
                cause: Some(error.detail()),
            },
        };

        let stopping = self.stop_requested.load(Ordering::SeqCst);
        if !stopping {
            self.write_crash_report(&failure.message());
        }
        self.clean_up().await;
        if stopping {
            self.set_state(EmulatorState::Stopped, BootStage::Preparing);
            return Ok(());
        }

        lock(&self.status).failure_message = Some(failure.full_message());
        let stage = self.stage();
        self.set_state(EmulatorState::Failed, stage);
        log::error_with("engine", failure.message(), failure.detail());
        Err(failure)
    }

    /// Tries each configuration in turn until Android is up.
    async fn boot(self: &Arc<Self>, wipe_data: bool, ct: &CancellationToken) -> std::result::Result<(), LaunchError> {
        self.check_prerequisites()?;
        let attempts = attempts(&self.instance());
        for (index, &(wifi, hardware_graphics)) in attempts.iter().enumerate() {
            match self.launch_and_wait(wifi, hardware_graphics, wipe_data, ct).await {
                Ok(()) => break,
                Err(LaunchError::EngineExited(code))
                    if index + 1 < attempts.len() && !self.stop_requested.load(Ordering::SeqCst) =>
                {
                    let change = if attempts[index + 1].1 != hardware_graphics {
                        "Hardware graphics could not start on this PC. Retrying with software graphics (slower)."
                    } else {
                        "Virtual Wi-Fi could not start on this PC. Retrying with Android's simulated mobile data connection."
                    };
                    log::warn(
                        "engine",
                        format!(
                            "Engine stopped during boot (exit code 0x{code:08X}, wifi={wifi}, hardwareGraphics={hardware_graphics}). {change}"
                        ),
                    );
                    let notices = lock(&self.notices).clone();
                    notices.iter().for_each(|listener| listener(change));
                    self.clean_up().await;
                }
                Err(error) => return Err(error),
            }
        }

        // Only blame Wi-Fi once a start without it has actually booted.
        let using_wifi = lock(&self.status).using_wifi;
        if !using_wifi && attempts[0].0 {
            lock(&self.instance).wifi_failed_on_machine = Some(computer_name());
            self.notify_changed();
        }
        Ok(())
    }

    fn check_prerequisites(&self) -> Result<()> {
        let instance = self.instance();
        if os_architecture() != Architecture::X64 {
            return Err(Error::advise(
                "This processor architecture is not supported.",
                "Google's engine for Windows only exists for 64-bit Intel and AMD processors; Windows on ARM is not supported.",
            ));
        }
        if !self.layout.emulator_exe().is_file() || !self.layout.adb_exe().is_file() {
            return Err(Error::advise(
                "The Android engine is not installed in this folder.",
                "Run setup to download it.",
            ));
        }
        if !self.layout.android_dir().join(self.image.sys_dir()).join("system.img").is_file() {
            return Err(Error::advise(
                format!("The system image for '{}' is missing.", instance.name),
                "Run setup to download it again.",
            ));
        }

        if instance.hardware_acceleration {
            let virtualization = detect_virtualization();
            if matches!(
                virtualization,
                VirtualizationState::FeatureDisabled | VirtualizationState::HypervisorNotRunning
            ) {
                return Err(Error::advise(
                    "Hardware virtualization is not available.",
                    format!(
                        "{}\n\nAlternatively turn off 'Hardware acceleration' in this instance's settings to use software emulation. It is many times slower and Android may take a very long time to start.",
                        describe_virtualization(virtualization)
                    ),
                ));
            }
        }

        let free = free_space(self.layout.root())?;
        if free < 2 * 1024 * 1024 * 1024 {
            return Err(Error::advise(
                format!("Only {:.1} GB is free on the drive.", free as f64 / 1e9),
                "Android needs at least 2 GB of free space to start safely.",
            ));
        }
        Ok(())
    }

    async fn launch_and_wait(
        self: &Arc<Self>,
        wifi: bool,
        hardware_graphics: bool,
        wipe_data: bool,
        ct: &CancellationToken,
    ) -> std::result::Result<(), LaunchError> {
        lock(&self.status).stage = BootStage::Preparing;
        let instance = self.instance();
        self.remove_stale_locks(&instance)?;
        write_avd(&self.layout, &instance, &self.image, &self.hardware)?;
        self.adb_server.ensure_started(ct).await?;

        // Ports above 5585 keep other tools' adb servers from picking this emulator up.
        let ports = LaunchPorts { console: find_free_port(5700, 2, 2)?, grpc: find_free_port(8700, 1, 1)? };
        {
            let mut processes = lock(&self.processes);
            processes.ports = Some(ports);
            processes.rejected_tokens.clear();
        }
        // The ports were free, so any discovery file naming them belongs to an engine that is gone.
        self.remove_discovery_files(ports);
        let accelerated = instance.hardware_acceleration;
        {
            let mut status = lock(&self.status);
            status.using_wifi = wifi;
            status.using_hardware_graphics = hardware_graphics;
            status.accelerated = accelerated;
        }
        lock(&self.engine_log).graphics = None;
        let arguments = engine_arguments(&instance, ports, wifi, hardware_graphics, accelerated, wipe_data);

        let adb_port = self.adb_server.port();
        let mut command = Command::new(self.layout.emulator_exe());
        command
            .args(&arguments)
            .current_dir(self.layout.emulator_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        apply_environment(&mut command, &self.layout, adb_port)?;
        // NovaDroid plays the sound itself, so the engine gets no output device. That also takes away
        // the engine's microphone, so an instance that uses it keeps the engine's own output.
        let own_sound = instance.audio && !instance.microphone;
        if own_sound {
            command.env("QEMU_AUDIO_DRV", "none").env("QEMU_AUDIO_DAC_FIXED_FREQ", SAMPLE_RATE.to_string());
        }

        self.set_state(EmulatorState::Starting, BootStage::LaunchingEngine);
        log::info("engine", format!("Starting '{}': {}", instance.name, arguments.join(" ")));
        let launch = self.open_engine_log(&arguments)?;

        let started = Instant::now();
        let job = ProcessJob::new()?;
        let mut child = command.spawn().map_err(|e| Error::caused("The engine could not be started.", None, e))?;
        let launcher = ProcessHandle::of_child(&child)?;
        job.add(launcher.raw(), launcher.id());
        disable_power_throttling(launcher.raw(), launcher.id());
        if let Some(output) = child.stdout.take() {
            self.collect(output, launch);
        }
        if let Some(errors) = child.stderr.take() {
            self.collect(errors, launch);
        }
        {
            let mut processes = lock(&self.processes);
            processes.job = Some(job);
            processes.launcher = Some(launcher.clone());
        }

        let adb = AdbClient::new(self.layout.clone(), adb_port, format!("emulator-{}", ports.console));
        *lock(&self.adb) = Some(adb.clone());
        self.set_state(EmulatorState::Booting, BootStage::LaunchingEngine);

        let mut connected = false;
        loop {
            if ct.is_cancelled() {
                return Err(Error::Cancelled.into());
            }
            if let Some(code) = launcher.exit_code() {
                return Err(LaunchError::EngineExited(code));
            }
            if started.elapsed() > if accelerated { BOOT_TIMEOUT } else { UNACCELERATED_BOOT_TIMEOUT } {
                return Err(Error::advise(
                    format!(
                        "Android did not finish starting within {:.0} minutes.",
                        started.elapsed().as_secs_f64() / 60.0
                    ),
                    self.suggestion_from_log().unwrap_or_else(|| {
                        "Try the Low performance profile or software graphics. If it still fails, reset the instance's data."
                            .into()
                    }),
                )
                .into());
            }

            self.find_engine();
            if self.control().is_none() {
                self.try_connect_control(ports);
            }

            let state = adb
                .shell_with("getprop sys.boot_completed; getprop init.svc.zygote", Duration::from_secs(8), ct)
                .await?;
            if state.succeeded() {
                if !connected {
                    connected = true;
                    self.advance(BootStage::GuestKernel);
                }

                let output = state.output.replace('\r', "");
                let mut lines = output.split('\n');
                let booted = lines.next();
                let zygote = lines.next();
                if zygote == Some("running") {
                    self.advance(BootStage::AndroidServices);
                }
                if booted == Some("1") && self.control_responds(ct).await {
                    break;
                }
            }

            tokio::select! {
                _ = ct.cancelled() => return Err(Error::Cancelled.into()),
                _ = tokio::time::sleep(Duration::from_millis(1500)) => {}
            }
        }

        {
            let mut status = lock(&self.status);
            status.boot_duration = Some(started.elapsed());
            status.started_at = Some(Local::now());
        }
        if own_sound {
            *lock(&self.sound) = self.control().map(Sound::start);
        }
        self.set_state(EmulatorState::Running, BootStage::Ready);
        log::info(
            "engine",
            format!(
                "'{}' booted in {:.1}s (wifi={wifi}, accelerated={accelerated})",
                instance.name,
                started.elapsed().as_secs_f64()
            ),
        );
        if instance.audio {
            let adb = adb.clone();
            tokio::spawn(async move {
                if let Err(error) = adb.shell(RAISE_VOLUME_ONCE).await {
                    log::warn_with("audio", "Android's media volume could not be raised", error.detail());
                }
            });
        }
        let watched = lock(&self.processes).engine.clone().unwrap_or_else(|| launcher.clone());
        tokio::spawn(Arc::clone(self).watch(watched, launch));
        Ok(())
    }

    /// Android is only called ready once the engine has accepted an authenticated request, so a stale
    /// token can never leave the user with a screen that shows nothing and ignores input.
    async fn control_responds(&self, ct: &CancellationToken) -> bool {
        let Some(control) = self.control() else { return false };
        let answer = tokio::select! {
            _ = ct.cancelled() => return false,
            answer = control.is_booted() => answer,
        };
        match answer {
            Ok(_) => true,
            Err(status) if status.code() == Code::Unauthenticated => {
                log::warn("engine", "The engine rejected a stale access token; looking for the current one");
                {
                    let mut processes = lock(&self.processes);
                    let token = processes.control_token.clone();
                    processes.rejected_tokens.insert(token);
                }
                *lock(&self.control) = None;
                control.close();
                false
            }
            // The engine's control server is still starting.
            Err(_) => false,
        }
    }

    /// Notices the engine disappearing while Android is supposed to be running.
    async fn watch(self: Arc<Self>, engine: ProcessHandle, launch: u64) {
        engine.wait().await;
        // A clean power-off from inside Android also ends the process; give `stop` a chance to claim it.
        tokio::time::sleep(Duration::from_millis(500)).await;
        if self.stop_requested.load(Ordering::SeqCst) {
            return;
        }
        let _guard = self.lifecycle.lock().await;
        if self.stop_requested.load(Ordering::SeqCst)
            || launch != self.launches.load(Ordering::SeqCst)
            || self.state() != EmulatorState::Running
        {
            return;
        }

        let exit_code = lock(&self.processes).engine.as_ref().unwrap_or(&engine).exit_code().unwrap_or(0);
        if exit_code == 0 {
            self.clean_up().await;
            self.set_state(EmulatorState::Stopped, BootStage::Preparing);
            return;
        }

        lock(&self.status).failure_message = Some(format!(
            "Android stopped unexpectedly (exit code 0x{exit_code:08X}). A report was saved in the logs folder.\n\nStart it again; Android repairs its file system on boot. If it keeps happening, restore a backup or try software graphics."
        ));
        self.write_crash_report("The engine exited while Android was running.");
        self.clean_up().await;
        self.set_state(EmulatorState::Failed, BootStage::Preparing);
    }

    pub async fn stop(&self) {
        self.stop_requested.store(true, Ordering::SeqCst);
        lock(&self.boot_cancellation).cancel();
        let _guard = self.lifecycle.lock().await;

        let (launcher, engine) = {
            let processes = lock(&self.processes);
            (processes.launcher.clone(), processes.engine.clone())
        };
        let Some(launcher) = launcher else {
            self.set_state(EmulatorState::Stopped, BootStage::Preparing);
            return;
        };

        let stage = self.stage();
        self.set_state(EmulatorState::Stopping, stage);
        lock(&self.sound).take();
        // The engine drops its open calls as it powers off; closing our side first keeps that out of the log.
        if let Some(control) = lock(&self.control).as_ref() {
            control.close();
        }
        let process = engine.unwrap_or(launcher);
        if let Some(adb) = self.adb() {
            if !process.has_exited() {
                let never = CancellationToken::new();
                // Ask Android to power off so its file systems are closed properly.
                let _ = adb.shell_with("reboot -p", Duration::from_secs(8), &never).await;
                if !process.exits_within(Duration::from_secs(45)).await {
                    log::warn("engine", "Android did not power off in time; asking the engine to close");
                    let _ = adb.run_with(&["emu", "kill"], Duration::from_secs(8), &never).await;
                    process.exits_within(Duration::from_secs(15)).await;
                }
            }
        }

        self.clean_up().await;
        self.set_state(EmulatorState::Stopped, BootStage::Preparing);
        log::info("engine", format!("'{}' stopped", self.instance().name));
    }

    /// Stops Android if it is still up.
    pub async fn dispose(&self) {
        let running = lock(&self.processes).launcher.is_some();
        if running {
            self.stop().await;
        }
    }

    async fn clean_up(&self) {
        lock(&self.sound).take();
        if let Some(control) = lock(&self.control).take() {
            control.close();
        }
        let (job, launcher, ports) = {
            let mut processes = lock(&self.processes);
            processes.engine = None;
            (processes.job.take(), processes.launcher.take(), processes.ports)
        };
        // Closing the job ends anything the engine left behind.
        drop(job);
        // A killed engine cannot remove its own discovery file.
        if let Some(ports) = ports {
            self.remove_discovery_files(ports);
        }
        if let Some(launcher) = launcher {
            launcher.exits_within(Duration::from_secs(3)).await;
        }
        *lock(&self.adb) = None;
        lock(&self.engine_log).file = None;
    }

    fn find_engine(&self) {
        let mut processes = lock(&self.processes);
        if processes.engine.is_some() {
            return;
        }
        let Some(job) = &processes.job else { return };
        let found = processes_named("qemu-system")
            .into_iter()
            .filter_map(ProcessHandle::open)
            .find(|candidate| job.contains(candidate.raw()));
        if let Some(engine) = &found {
            disable_power_throttling(engine.raw(), engine.id());
        }
        processes.engine = found;
    }

    /// The engine writes its gRPC token to a discovery file once the server is up.
    fn try_connect_control(&self, ports: LaunchPorts) {
        for folder in discovery_directories(&self.layout) {
            for file in discovery_files(&folder) {
                let values = read_properties(&file);
                if values.get("grpc.port") != Some(&ports.grpc.to_string())
                    || values.get("port.serial") != Some(&ports.console.to_string())
                {
                    continue;
                }
                let token = values.get("grpc.token").cloned().unwrap_or_default();
                if lock(&self.processes).rejected_tokens.contains(&token) {
                    continue;
                }
                let Ok(control) = EmulatorControl::new(ports.grpc, &token) else { continue };
                lock(&self.processes).control_token = token;
                *lock(&self.control) = Some(Arc::new(control));
                self.advance(BootStage::VirtualMachine);
                return;
            }
        }
    }

    /// Removes discovery files for this session's ports from the portable folder.
    fn remove_discovery_files(&self, ports: LaunchPorts) {
        let root = self.layout.root().to_string_lossy().to_lowercase();
        // The per-user Windows temp folder also appears in the search list, but belongs to other tools.
        let ours = discovery_directories(&self.layout)
            .into_iter()
            .filter(|folder| folder.to_string_lossy().to_lowercase().starts_with(&root));
        for file in ours.flat_map(|folder| discovery_files(&folder)) {
            let values = read_properties(&file);
            if values.get("grpc.port") == Some(&ports.grpc.to_string())
                || values.get("port.serial") == Some(&ports.console.to_string())
            {
                if let Err(error) = std::fs::remove_file(&file) {
                    log::debug("engine", format!("Stale discovery file could not be removed: {error}"));
                }
            }
        }
    }

    fn remove_stale_locks(&self, instance: &InstanceConfig) -> Result<()> {
        let Ok(entries) = std::fs::read_dir(self.layout.avd_dir(&instance.id)) else { return Ok(()) };
        for entry in entries.flatten() {
            if !entry.file_name().to_string_lossy().to_ascii_lowercase().ends_with(".lock") {
                continue;
            }
            let path = entry.path();
            let removed = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
            removed.map_err(|e| {
                Error::caused(
                    format!("'{}' appears to be running already.", instance.name),
                    Some("Close the other NovaDroid window using it, or restart the PC if a previous session did not exit.".into()),
                    e,
                )
            })?;
        }
        Ok(())
    }

    fn open_engine_log(&self, arguments: &[String]) -> Result<u64> {
        let launch = self.launches.fetch_add(1, Ordering::SeqCst) + 1;
        let file = self.engine_log_file();
        let mut log = lock(&self.engine_log);
        log.file = None;
        log.tail.clear();
        log.launch = launch;
        std::fs::create_dir_all(self.layout.logs_dir())?;
        if file.is_file() {
            let mut previous = file.clone().into_os_string();
            previous.push(".previous");
            std::fs::rename(&file, previous)?;
        }
        let mut writer = File::create(&file)?;
        let header = format!("\u{feff}{} emulator {}\r\n", text::iso(Local::now().fixed_offset()), arguments.join(" "));
        writer.write_all(header.as_bytes())?;
        log.file = Some(writer);
        Ok(launch)
    }

    fn collect(&self, output: impl Read + Send + 'static, launch: u64) {
        let log = Arc::clone(&self.engine_log);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(output);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let text = String::from_utf8_lossy(&line);
                        lock(&log).line(launch, text.trim_end_matches(['\r', '\n']));
                    }
                }
            }
        });
    }

    fn tail(&self, separator: &str) -> String {
        lock(&self.engine_log).tail.iter().map(String::as_str).collect::<Vec<_>>().join(separator)
    }

    fn suggestion_from_log(&self) -> Option<String> {
        suggest(&self.tail("\n")).map(str::to_string)
    }

    fn write_crash_report(&self, reason: &str) {
        let instance = self.instance();
        let status = lock(&self.status).clone();
        let yes = |value: bool| if value { "True" } else { "False" };
        let report = format!(
            "NovaDroid crash report (stored locally only)\r\n\
             Time:        {}\r\n\
             Reason:      {reason}\r\n\
             Instance:    {} ({})\r\n\
             Image:       {}\r\n\
             Hardware:    {} cores, {} MB, {}x{}\r\n\
             Wi-Fi:       {}   Accelerated: {}   Hardware graphics: {}\r\n\
             Boot stage:  {:?}\r\n\
             \r\n\
             Last engine output:\r\n\
             {}",
            text::iso(Local::now().fixed_offset()),
            instance.name,
            instance.id,
            self.image.id,
            self.hardware.cpu_cores,
            self.hardware.ram_mb,
            self.hardware.width,
            self.hardware.height,
            yes(status.using_wifi),
            yes(status.accelerated),
            yes(status.using_hardware_graphics),
            status.stage,
            self.tail("\r\n")
        );
        let name = format!("{}-{}.txt", Local::now().format("%Y%m%d-%H%M%S"), instance.id);
        let written = std::fs::create_dir_all(self.layout.crash_dir())
            .and_then(|()| std::fs::write(self.layout.crash_dir().join(name), report));
        if let Err(error) = written {
            log::warn_with("engine", "Crash report could not be written", error.to_string());
        }
    }
}

fn discovery_files(folder: &std::path::Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with("pid_") && name.ends_with(".ini")
        })
        .map(|entry| entry.path())
        .collect()
}

/// Advice matching what the engine printed, if it is a known problem.
pub fn suggest(engine_log: &str) -> Option<&'static str> {
    let log = engine_log.to_lowercase();
    let has = |text: &str| log.contains(&text.to_lowercase());
    if has("WHPX") && (has("failed") || has("not usable")) {
        Some("Windows Hypervisor Platform did not respond. Check that it is enabled and restart the PC.")
    } else if has("requires hardware acceleration") || has("x86_64 emulation currently requires") {
        Some("Hardware virtualization is required for this image. Enable Windows Hypervisor Platform.")
    } else if has("not enough space") || has("No space left") {
        Some("The drive is full. Free space and try again.")
    } else if has("Not enough memory") || has("failed to allocate") || has("cannot allocate memory") {
        Some("The PC is short of memory. Close other programs or lower the RAM for this instance.")
    } else if has("could not initialize OpenGL")
        || has("Failed to initialize EGL")
        || has("vulkan device lost")
        || has("GPU driver")
    {
        Some(
            "The graphics driver could not be used. Set Graphics to 'Software' in this instance's settings, or update the driver.",
        )
    } else if has("qcow2") && (has("corrupt") || has("Could not open")) {
        Some("A virtual disk appears damaged. Restore a backup or reset the instance's data.")
    } else {
        None
    }
}
