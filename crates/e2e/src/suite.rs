//! Each step asserts an observable effect inside Android or on the host.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use nova_core::CancellationToken;
use nova_core::config::{ConfigStore, InstanceConfig};
use nova_core::control::{EmulatorControl, FrameInfo, FrameStream, TouchPoint};
use nova_core::diagnostics::{self, CheckState};
use nova_core::emulation::{AdbServer, EmulatorSession, EmulatorState, InstanceManager};
use nova_core::guest::{AdbClient, AppManager, DEFAULT_FOLDER, DeviceProfile, FileSharing, quote};
use nova_core::hardware::{HostInfo, VirtualHardware, plan, read_audio};
use nova_core::input::ScrollGesture;
use nova_core::log;
use nova_core::paths::PortableLayout;
use nova_core::runtime::SystemImage;
use tokio::time::sleep;

use crate::short;

pub type Failure = Box<dyn std::error::Error + Send + Sync>;
/// What a step found, or why it failed.
type Step = Result<String, Failure>;

const PACKAGE: &str = "com.novadroid.testapp";

/// A failure's full message, advice included.
pub fn describe(error: &(dyn std::error::Error + Send + Sync + 'static)) -> String {
    error.downcast_ref::<nova_core::Error>().map_or_else(|| error.to_string(), nova_core::Error::full_message)
}

fn require(condition: bool, message: impl Into<String>) -> Result<(), Failure> {
    if condition { Ok(()) } else { Err(message.into().into()) }
}

fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(count)..].join(" | ")
}

const fn finger(id: i32, x: i32, y: i32, down: bool) -> TouchPoint {
    TouchPoint { id, x, y, down }
}

async fn seconds(value: u64) {
    sleep(Duration::from_secs(value)).await;
}

async fn millis(value: u64) {
    sleep(Duration::from_millis(value)).await;
}

struct Suite {
    layout: PortableLayout,
    test_apk: PathBuf,
    only: Option<HashSet<String>>,
    results: Vec<(&'static str, bool, String)>,
    adb_server: Arc<AdbServer>,
    manager: InstanceManager,
    instance: InstanceConfig,
    image: SystemImage,
    host: HostInfo,
    hardware: VirtualHardware,
    session: Option<Arc<EmulatorSession>>,
}

fn manager_for(layout: &PortableLayout) -> InstanceManager {
    InstanceManager::new(layout.clone(), ConfigStore::new(layout))
}

impl Suite {
    fn new(layout: PortableLayout, image_id: &str, test_apk: PathBuf, create: bool) -> Result<Self, Failure> {
        let host = HostInfo::detect(layout.root());
        let image = SystemImage::scan(&layout)
            .into_iter()
            .find(|i| i.id == image_id)
            .ok_or_else(|| format!("{image_id} is not installed; run setup first"))?;
        let mut manager = manager_for(&layout);
        let instance = match manager.instances().iter().find(|i| i.image_id == image_id) {
            Some(found) => found.clone(),
            None if create => manager.create(&format!("E2E {}", image.flavor()), image_id, 8)?,
            None => return Err("there is no instance for this image".into()),
        };
        let hardware = plan(&instance, &host);
        let adb_server = Arc::new(AdbServer::new(layout.clone()));
        Ok(Self {
            layout,
            test_apk,
            only: None,
            results: Vec::new(),
            adb_server,
            manager,
            instance,
            image,
            host,
            hardware,
            session: None,
        })
    }

    // ---- session ----

    fn session(&self) -> Result<&Arc<EmulatorSession>, Failure> {
        self.session.as_ref().ok_or_else(|| "Android is not running".into())
    }

    fn adb(&self) -> Result<AdbClient, Failure> {
        self.session()?.adb().ok_or_else(|| "Android is not running".into())
    }

    fn control(&self) -> Result<Arc<EmulatorControl>, Failure> {
        self.session()?.control().ok_or_else(|| "Android is not running".into())
    }

    fn apps(&self) -> Result<AppManager, Failure> {
        let device = DeviceProfile { api_level: self.image.api_level, abis: self.image.abis.clone() };
        Ok(AppManager::new(self.layout.clone(), self.adb()?, device))
    }

    fn running(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.state() == EmulatorState::Running)
    }

    /// Changes the instance under test and writes it, as the Settings window does.
    fn change_instance(&mut self, change: impl Fn(&mut InstanceConfig)) -> Result<(), Failure> {
        change(&mut self.instance);
        if let Some(stored) = self.manager.find_mut(&self.instance.id) {
            change(stored);
        }
        self.manager.save()?;
        self.hardware = plan(&self.instance, &self.host);
        Ok(())
    }

    async fn start_session(&mut self) -> Result<(), Failure> {
        if let Some(previous) = self.session.take() {
            previous.dispose().await;
        }
        let session = EmulatorSession::new(
            self.layout.clone(),
            self.adb_server.clone(),
            self.instance.clone(),
            self.image.clone(),
            self.hardware.clone(),
        );
        session.on_notice(|notice| println!("    notice: {notice}"));
        self.session = Some(session.clone());
        session.start(false, &CancellationToken::new()).await?;
        let wifi = session.instance().wifi_failed_on_machine;
        self.change_instance(|i| i.wifi_failed_on_machine = wifi.clone())
    }

    async fn stop_session(&self) {
        if let Some(session) = &self.session {
            session.stop().await;
        }
    }

    async fn end_session(&mut self) {
        if let Some(session) = self.session.take() {
            session.stop().await;
            session.dispose().await;
        }
    }

    async fn restart(&mut self) -> Result<(), Failure> {
        self.stop_session().await;
        self.start_session().await
    }

    fn boot_seconds(&self) -> f64 {
        let boot = self.session.as_ref().and_then(|s| s.snapshot().boot_duration);
        boot.map_or(0.0, |d| d.as_secs_f64())
    }

    async fn shell(&self, command: &str) -> Result<String, Failure> {
        Ok(self.adb()?.shell(command).await?.output.replace('\r', ""))
    }

    // ---- logcat helpers for the test app ----

    async fn clear_log(&self) -> Result<(), Failure> {
        self.adb()?.run(&["logcat", "-c"]).await?;
        Ok(())
    }

    async fn test_log(&self) -> Result<String, Failure> {
        let result = self.adb()?.run(&["logcat", "-d", "-s", "NOVATEST:I", "-v", "raw"]).await?;
        Ok(result.output.replace('\r', ""))
    }

    async fn wait_for_log(&self, text: &str, limit: u64) -> Result<String, Failure> {
        let started = Instant::now();
        loop {
            let log = self.test_log().await?;
            if log.contains(text) {
                return Ok(log);
            }
            if started.elapsed() >= Duration::from_secs(limit) {
                return Err(format!("'{text}' never appeared. Last lines: {}", last_lines(&log, 6)).into());
            }
            millis(500).await;
        }
    }

    async fn command(&self, command: &str) -> Result<(), Failure> {
        let line = format!("am start -n {PACKAGE}/.MainActivity --es cmd {}", quote(command));
        let started = Instant::now();
        let mut reported = false;
        loop {
            let combined = self.adb()?.shell(&line).await?.combined();
            if !combined.contains("Error:") {
                return Ok(());
            }
            // Android can report that it has booted a moment before it lets apps be started.
            if !combined.contains("does not exist") || started.elapsed().as_secs() >= 30 {
                return Err(combined.into());
            }
            if !reported {
                let user = self.shell("am get-started-user-state 0").await?;
                println!("    the app cannot be started yet (user state {}); trying again", user.trim());
                reported = true;
            }
            seconds(1).await;
        }
    }

    async fn ensure_foreground(&self) -> Result<(), Failure> {
        self.shell(&format!("am start -n {PACKAGE}/.MainActivity")).await?;
        millis(1500).await;
        Ok(())
    }

    // ---- running the steps ----

    fn wanted(&self, name: &str) -> bool {
        matches!(name, "boot" | "shutdown") || self.only.as_ref().is_none_or(|only| only.contains(name))
    }

    fn record(&mut self, name: &'static str, started: Instant, outcome: Step) {
        let time = started.elapsed().as_secs_f64();
        let (passed, detail) = match outcome {
            Ok(detail) => (true, detail),
            Err(error) => (false, describe(error.as_ref())),
        };
        println!("{} {name} ({time:.1}s): {detail}", if passed { "PASS" } else { "FAIL" });
        self.results.push((name, passed, detail));
    }

    // ---- steps ----

    async fn boot(&mut self) -> Step {
        self.start_session().await?;
        let snapshot = self.session()?.snapshot();
        let hardware = &self.hardware;
        Ok(format!(
            "{:.0}s, virtual Wi-Fi={}, hardware graphics={} ({}), {} cores {} MB {}x{}",
            self.boot_seconds(),
            snapshot.using_wifi,
            snapshot.using_hardware_graphics,
            snapshot.graphics_description.unwrap_or_default(),
            hardware.cpu_cores,
            hardware.ram_mb,
            hardware.width,
            hardware.height
        ))
    }

    async fn frames(&mut self) -> Step {
        #[derive(Default)]
        struct Seen {
            size: String,
            lit: usize,
            pictures: HashSet<u64>,
        }
        let control = self.control()?;
        let (width, height) = (self.hardware.width, self.hardware.height);
        let seen = Arc::new(Mutex::new(Seen::default()));
        let collected = seen.clone();
        let mut frames = FrameStream::new(control.clone(), self.layout.engine_temp_dir().join("e2e-frame.raw"));
        frames.start(width, height, move |f: FrameInfo| {
            let sample = f.pixels.chunks_exact(4).step_by(1024);
            let lit = sample.clone().filter(|p| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]) > 30).count();
            let mut hasher = DefaultHasher::new();
            sample.for_each(|p| p.hash(&mut hasher));
            let mut seen = collected.lock().unwrap_or_else(PoisonError::into_inner);
            seen.size = format!("{}x{}", f.width, f.height);
            seen.lit = seen.lit.max(lit);
            seen.pictures.insert(hasher.finish());
        });
        millis(1500).await;
        let before = frames.frames_received();
        let started = Instant::now();
        // Keep the screen moving with continuous swipes to measure the delivered frame rate.
        let middle = width / 2;
        while started.elapsed() < Duration::from_secs(8) {
            for step in 0..=20 {
                control.touch(&[finger(0, middle, height * 3 / 4 - step * height / 40, true)]);
                millis(16).await;
            }
            control.touch(&[finger(0, middle, height / 4, false)]);
            millis(120).await;
            control.key_press("GoHome");
            millis(300).await;
        }
        let received = frames.frames_received();
        let rate = (received - before) as f64 / started.elapsed().as_secs_f64();
        let error = frames.last_error();
        frames.close().await;

        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
        require(received > 5 && seen.lit > 0, format!("frames={received} lit={} error={error:?}", seen.lit))?;
        // A stream that repeats one old picture counts frames just as well.
        require(
            seen.pictures.len() > 3,
            format!("only {} different pictures in {received} frames", seen.pictures.len()),
        )?;
        Ok(format!(
            "{}, {received} frames ({} different pictures), {rate:.0} frames/s while swiping",
            seen.size,
            seen.pictures.len()
        ))
    }

    async fn network(&mut self) -> Step {
        let ct = CancellationToken::new();
        let adb = self.adb()?;
        let mut checks = diagnostics::check_host(&ct).await?;
        let host_checks = checks.len();
        // Mobile data connects a little after boot.
        let started = Instant::now();
        while !diagnostics::is_validated(&adb, &ct).await? && started.elapsed() < Duration::from_secs(90) {
            seconds(3).await;
        }
        checks.extend(diagnostics::check_guest(&adb, &self.apps()?, &ct).await?);
        let text: Vec<String> = checks.iter().map(|c| format!("{}={:?} [{}]", c.name, c.state, c.detail)).collect();
        let text = text.join("; ");
        require(checks[host_checks..].iter().all(|c| c.state == CheckState::Pass), text.clone())?;
        Ok(text)
    }

    async fn invalid_apk(&mut self) -> Step {
        let bad = self.layout.temp_dir().join("not-an-app.apk");
        std::fs::write(&bad, "this is not a zip file")?;
        let result = self.apps()?.install(&[bad], &|_| {}, &CancellationToken::new()).await?;
        require(!result.success && result.title.contains("not a valid APK"), format!("unexpected: {result:?}"))?;
        Ok(result.title)
    }

    async fn install_apk(&mut self) -> Step {
        let apps = self.apps()?;
        let result = apps.install(std::slice::from_ref(&self.test_apk), &|_| {}, &CancellationToken::new()).await?;
        require(result.success, format!("{}: {}", result.title, result.detail))?;
        Ok(format!("{} installed", result.package_name.unwrap_or_default()))
    }

    async fn list_apps(&mut self) -> Step {
        let apps = self.apps()?.list().await?;
        let test = apps.iter().find(|a| a.package == PACKAGE).ok_or("test app not in the list")?;
        require(
            test.label == "Nova Test" && test.icon.len() > 100,
            format!("label='{}' icon={} chars", test.label, test.icon.len()),
        )?;
        Ok(format!("{} launchable apps; label and icon read for {} {}", apps.len(), test.label, test.version))
    }

    async fn launch_apk(&mut self) -> Step {
        self.clear_log().await?;
        let apps = self.apps()?;
        let list = apps.list().await?;
        let app = list.iter().find(|a| a.package == PACKAGE).ok_or("test app not in the list")?;
        apps.launch(app).await?;
        self.wait_for_log("created launches=", 20).await?;
        require(apps.is_running(PACKAGE).await?, "process not running")?;
        seconds(2).await;
        Ok("activity created and process running".into())
    }

    async fn touch(&mut self) -> Step {
        self.ensure_foreground().await?;
        self.clear_log().await?;
        let control = self.control()?;
        let (x, y) = (self.hardware.width / 2, self.hardware.height * 3 / 5);
        control.touch(&[finger(0, x, y, true)]);
        millis(120).await;
        control.touch(&[finger(0, x, y, false)]);
        self.wait_for_log("action=ACTION_UP", 20).await?;

        control.touch(&[finger(0, x, y, true)]);
        for i in 1..=8 {
            millis(30).await;
            control.touch(&[finger(0, x + i * 10, y, true)]);
        }
        control.touch(&[finger(0, x + 80, y, false)]);
        let log = self.wait_for_log(&format!("={},{y}", x + 80), 20).await?;
        require(
            log.contains(&format!("ACTION_DOWN pointers=1 p0={x},{y}")),
            format!("tap did not land where it was aimed: {log}"),
        )?;
        require(log.contains("ACTION_MOVE"), "drag produced no move events")?;
        Ok(format!("tap and drag arrived at the exact coordinates ({x},{y})"))
    }

    async fn multi_touch(&mut self) -> Step {
        self.ensure_foreground().await?;
        self.clear_log().await?;
        let control = self.control()?;
        let y = self.hardware.height * 3 / 5;
        let (a, b) = (self.hardware.width / 4, self.hardware.width * 3 / 4);
        control.touch(&[finger(0, a, y, true)]);
        millis(80).await;
        control.touch(&[finger(1, b, y, true)]);
        millis(120).await;
        control.touch(&[finger(1, b, y, false)]);
        control.touch(&[finger(0, a, y, false)]);
        self.wait_for_log("pointers=2", 20).await?;
        millis(300).await;
        Ok("two simultaneous touch points reached the app".into())
    }

    async fn keyboard(&mut self) -> Step {
        self.ensure_foreground().await?;
        self.command("focus").await?;
        seconds(1).await;
        self.clear_log().await?;
        let control = self.control()?;
        for c in "Hello Nova 123!".chars() {
            control.text(&c.to_string());
            millis(40).await;
        }
        self.wait_for_log("text=Hello Nova 123!", 20).await?;
        control.key_press("Backspace");
        self.wait_for_log("key=KEYCODE_DEL", 20).await?;
        millis(500).await;
        let log = self.test_log().await?;
        require(log.contains("text=Hello Nova 123\n"), format!("Backspace did not delete: {}", last_lines(&log, 4)))?;
        Ok("typed text including capitals, digits and punctuation; Backspace deletes".into())
    }

    async fn focus(&self) -> Result<String, Failure> {
        Ok(self.shell("dumpsys window | grep -m1 mCurrentFocus").await?.trim().to_string())
    }

    async fn navigation(&mut self) -> Step {
        self.ensure_foreground().await?;
        let control = self.control()?;
        control.key_press("GoHome");
        millis(2500).await;
        let home = self.focus().await?;
        require(!home.contains(PACKAGE), format!("Home did not leave the app: {home}"))?;
        // Recents is drawn inside the launcher's window, so it is checked from within the app.
        self.ensure_foreground().await?;
        control.key_press("AppSwitch");
        seconds(3).await;
        let recents = self.focus().await?;
        require(!recents.contains(PACKAGE), format!("Recents did not leave the app: {recents}"))?;
        self.ensure_foreground().await?;
        // The first Back may only dismiss the keyboard.
        control.key_press("GoBack");
        seconds(1).await;
        control.key_press("GoBack");
        millis(2500).await;
        let back = self.focus().await?;
        require(!back.contains(PACKAGE), format!("Back did not leave the app: {back}"))?;
        Ok("Home, Recents and Back work".into())
    }

    async fn wheel(&mut self) -> Step {
        self.ensure_foreground().await?;
        self.clear_log().await?;
        // The engine's wheel event never reaches apps, so the wheel is a drag; check Android sees one.
        let (width, height) = (self.hardware.width, self.hardware.height);
        let (x, y) = (width / 2, height * 3 / 5);
        let control = self.control()?;
        let mut gesture = ScrollGesture::new(0, move |point| control.touch(&[point]));
        gesture.scroll(x, y, 0.0, -1.0, width, height);
        gesture.scroll(x, y, 0.0, -1.0, width, height);
        millis(200).await;
        gesture.end();
        drop(gesture);
        millis(1500).await;
        let log = self.test_log().await?;
        let touches: Vec<&str> = log.lines().map(str::trim).filter(|l| l.starts_with("touch")).collect();
        let moves = touches.iter().filter(|l| l.contains("ACTION_MOVE")).count();
        require(touches.first().is_some_and(|l| l.contains("ACTION_DOWN")), "the drag did not start")?;
        require(moves > 0, "the app saw no movement")?;
        let last = touches.last().copied().unwrap_or_default();
        require(last.contains("ACTION_UP"), format!("the drag was not released: {last}"))?;
        Ok(format!("two notches arrived as one drag with {moves} moves, ending: {last}"))
    }

    async fn clipboard(&mut self) -> Step {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let text = format!("nova-clipboard-{}", stamp.as_millis());
        let control = self.control()?;
        control.set_clipboard(&text).await?;
        millis(800).await;
        let read = control.get_clipboard().await?;
        require(read == text, format!("read back '{read}'"))?;
        self.ensure_foreground().await?;
        self.command("focus").await?;
        millis(800).await;
        self.shell("input keyevent KEYCODE_MOVE_END").await?;
        self.shell("input keycombination KEYCODE_CTRL_LEFT KEYCODE_A").await?;
        self.clear_log().await?;
        control.key("Control", true);
        control.key_press("v");
        control.key("Control", false);
        self.wait_for_log(&format!("text={text}"), 20).await?;
        Ok("host text set on Android clipboard and pasted with Ctrl+V".into())
    }

    async fn app_internet(&mut self) -> Step {
        self.clear_log().await?;
        self.command("net").await?;
        self.wait_for_log("net code=204", 45).await?;
        Ok("the installed app completed an HTTPS request (204)".into())
    }

    async fn audio(&mut self) -> Step {
        // This program plays Android's sound, so its own entry in the Windows mixer is the one to watch.
        let own = std::process::id();
        let session = self.session()?.clone();
        let peak = self.tone_peak(own).await?;
        require(peak > 0.001, format!("Windows heard nothing from NovaDroid (peak {peak})"))?;
        require(session.set_muted(true), "there was nothing to mute")?;
        millis(500).await; // What was already handed to Windows is still played.
        let muted = self.tone_peak(own).await;
        session.set_muted(false);
        let muted = muted?;
        require(muted < 0.001, format!("still audible while muted (peak {muted:.3})"))?;
        Ok(format!("tone reached Windows from NovaDroid (peak {peak:.3}); mute works"))
    }

    /// Plays the test app's tone and returns the loudest the given program got meanwhile.
    async fn tone_peak(&mut self, process: u32) -> Result<f32, Failure> {
        self.clear_log().await?;
        self.command("tone").await?;
        let mut peak = 0.0_f32;
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            peak = peak.max(read_audio(process).map_or(0.0, |state| state.peak));
            millis(100).await;
        }
        self.wait_for_log("tone head=", 20).await?;
        Ok(peak)
    }

    async fn rotation(&mut self) -> Step {
        self.ensure_foreground().await?;
        self.shell("settings put system accelerometer_rotation 1").await?;
        self.clear_log().await?;
        let control = self.control()?;
        let (width, height) = (self.hardware.width, self.hardware.height);
        let sizes = Arc::new(Mutex::new(Vec::<String>::new()));
        let collected = sizes.clone();
        let mut frames = FrameStream::new(control.clone(), self.layout.engine_temp_dir().join("e2e-rotate.raw"));
        frames.start(width, height, move |f: FrameInfo| {
            let size = format!("{}x{}@{}", f.width, f.height, f.rotation);
            let mut sizes = collected.lock().unwrap_or_else(PoisonError::into_inner);
            if sizes.last() != Some(&size) {
                sizes.push(size);
            }
        });
        let outcome = self.turn_and_back(&control).await;
        frames.close().await;
        let (turned, start, touch) = outcome?;
        let seen = sizes.lock().unwrap_or_else(PoisonError::into_inner).join(" ");
        Ok(format!("app saw {turned} then {start}; frames {seen}; sent (200,600) while turned, app got: {touch}"))
    }

    async fn turn_and_back(&self, control: &EmulatorControl) -> Result<(&str, &str, String), Failure> {
        // The screen is landscape by default, so a quarter turn may go either way.
        let (start, turned) = if self.hardware.width > self.hardware.height {
            ("landscape", "portrait")
        } else {
            ("portrait", "landscape")
        };
        control.set_rotation(1).await?;
        self.wait_for_log(&format!("config orientation={turned}"), 25).await?;
        seconds(3).await;

        // Record how touch coordinates map while rotated.
        self.clear_log().await?;
        control.touch(&[finger(0, 200, 600, true)]);
        millis(150).await;
        control.touch(&[finger(0, 200, 600, false)]);
        millis(800).await;
        let log = self.test_log().await?;
        let touch = log.lines().find(|l| l.contains("ACTION_DOWN")).unwrap_or("(no touch seen)").to_string();

        self.clear_log().await?;
        control.set_rotation(0).await?;
        self.wait_for_log(&format!("config orientation={start}"), 25).await?;
        Ok((turned, start, touch))
    }

    async fn screenshot(&mut self) -> Step {
        let png = self.control()?.screenshot_png().await?;
        require(png.len() > 1000 && png.get(1..4) == Some(b"PNG"), "not a PNG")?;
        std::fs::write(self.layout.screenshots_dir().join("e2e.png"), &png)?;
        Ok(format!("{} KB PNG", png.len() / 1024))
    }

    async fn files(&mut self) -> Step {
        let sharing = FileSharing::new(self.adb()?);
        let name = "nova share test (1).txt";
        let source = self.layout.shared_dir().join(name);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let content = format!("hello from windows {}", stamp.as_nanos());
        std::fs::write(&source, &content)?;
        sharing.send(&[source], DEFAULT_FOLDER).await?;
        let listing = sharing.list(DEFAULT_FOLDER).await?;
        let entry = listing.iter().find(|e| e.name == name && e.size == content.len() as i64);
        let names: Vec<&str> = listing.iter().map(|e| e.name.as_str()).collect();
        let entry = entry.ok_or_else(|| format!("file missing in Android listing: {}", names.join(",")))?;
        let target = self.layout.temp_dir().join("pulled");
        sharing.receive(&entry.path, &target).await?;
        require(std::fs::read_to_string(target.join(name))? == content, "content differs after round trip")?;
        Ok("file sent to Android, listed, and copied back unchanged".into())
    }

    async fn storage(&mut self) -> Step {
        let apps = self.apps()?;
        let report = apps.storage(&CancellationToken::new()).await?.ok_or("no storage figures")?;
        require(report.total_bytes > 1_000_000_000, "no storage figures")?;
        let sized = apps.list().await?.iter().filter(|a| a.total_bytes > 0).count();
        require(sized > 0, "no per-app sizes")?;
        Ok(format!(
            "{:.2} of {:.2} GB used, sizes for {sized} apps",
            report.used_bytes as f64 / 1e9,
            report.total_bytes as f64 / 1e9
        ))
    }

    async fn persistence(&mut self) -> Step {
        self.ensure_foreground().await?;
        self.clear_log().await?;
        self.command("write:kept-across-restart").await?;
        self.wait_for_log("written=kept-across-restart", 20).await?;
        seconds(3).await;
        self.restart().await?;
        self.clear_log().await?;
        self.command("read").await?;
        self.wait_for_log("value=kept-across-restart", 60).await?;
        Ok(format!("app data survived a full stop and start (second boot {:.0}s)", self.boot_seconds()))
    }

    async fn crash_recovery(&mut self) -> Step {
        seconds(3).await;
        self.shell("sync").await?;
        let crash_dir = self.layout.crash_dir();
        let reports = || std::fs::read_dir(&crash_dir).map_or(0, |entries| entries.count());
        let before = reports();
        let session = self.session()?.clone();
        require(session.engine_process().ok_or("engine process unknown")?.kill(), "the engine could not be killed")?;
        let started = Instant::now();
        while session.state() == EmulatorState::Running && started.elapsed() < Duration::from_secs(20) {
            millis(200).await;
        }
        require(
            session.state() == EmulatorState::Failed,
            format!("state after killing the engine: {:?}", session.state()),
        )?;
        require(reports() > before, "no crash report written")?;
        self.start_session().await?;
        self.clear_log().await?;
        self.command("read").await?;
        self.wait_for_log("value=kept-across-restart", 60).await?;
        Ok("engine killed: failure reported, crash report saved, restart succeeded with data intact".into())
    }

    async fn resolution(&mut self) -> Step {
        self.stop_session().await;
        self.change_instance(|i| {
            (i.width, i.height, i.density, i.frame_rate) = (Some(1080), Some(1920), Some(420), Some(30));
        })?;
        self.start_session().await?;
        let size = self.shell("wm size; wm density").await?.trim().replace('\n', ", ");
        require(size.contains("1080x1920") && size.contains("420"), size.clone())?;
        let display = self.shell("dumpsys display | grep -m1 -o 'renderFrameRate [0-9.]*'").await?;
        let rate: f64 = display.split_whitespace().nth(1).and_then(|r| r.parse().ok()).unwrap_or(0.0);
        require(
            (rate - 30.0).abs() < 1.0,
            format!("asked for 30 frames a second, Android reports '{}'", display.trim()),
        )?;
        Ok(format!("{size}, {rate:.0} frames a second"))
    }

    /// Points everything at the folder under another name.
    fn open(&mut self, root: PathBuf) -> Result<(), Failure> {
        self.layout = PortableLayout::new(&root);
        log::initialize(&self.layout.logs_dir());
        self.manager = manager_for(&self.layout);
        self.instance = self.manager.find(&self.instance.id).ok_or("the instance is gone")?.clone();
        self.hardware = plan(&self.instance, &self.host);
        self.adb_server = Arc::new(AdbServer::new(self.layout.clone()));
        Ok(())
    }

    /// Ends Android and the adb server, so nothing of ours holds a file in the folder.
    async fn release_folder(&mut self) {
        self.end_session().await;
        self.adb_server.shutdown().await;
        seconds(3).await;
    }

    async fn move_folder(&mut self) -> Step {
        self.release_folder().await;
        let old = self.layout.root().to_path_buf();
        let mut new = old.clone().into_os_string();
        new.push(" moved");
        let new = PathBuf::from(new);
        require(!new.exists(), format!("{} already exists", new.display()))?;
        rename_folder(&old, &new).await?;

        let outcome = self.boot_from(new.clone()).await;

        self.release_folder().await;
        rename_folder(&new, &old).await?;
        self.open(old)?;
        outcome
    }

    async fn boot_from(&mut self, root: PathBuf) -> Step {
        self.open(root)?;
        self.change_instance(|i| (i.width, i.height, i.density, i.frame_rate) = (None, None, None, None))?;
        self.start_session().await?;
        self.clear_log().await?;
        self.command("read").await?;
        self.wait_for_log("value=kept-across-restart", 60).await?;
        Ok("folder renamed while stopped; Android booted from the new path with data intact".into())
    }

    async fn backup_restore(&mut self) -> Step {
        self.stop_session().await;
        let run = self.manager.backup(&self.instance)?;
        let backup = tokio::task::spawn_blocking(move || run(&|_| {}, &CancellationToken::new())).await??;
        self.start_session().await?;
        self.clear_log().await?;
        self.command("write:changed-after-backup").await?;
        self.wait_for_log("written=changed-after-backup", 60).await?;
        seconds(3).await;
        self.stop_session().await;
        let run = self.manager.restore(&self.instance, &backup)?;
        tokio::task::spawn_blocking(move || run(&CancellationToken::new())).await??;
        self.start_session().await?;
        self.clear_log().await?;
        self.command("read").await?;
        self.wait_for_log("value=kept-across-restart", 60).await?;
        let size = std::fs::metadata(&backup)?.len();
        std::fs::remove_file(&backup)?;
        Ok(format!("backup ({:.2} GB) restored the earlier app data", size as f64 / 1e9))
    }

    async fn uninstall(&mut self) -> Step {
        if !self.running() {
            self.start_session().await?;
        }
        let apps = self.apps()?;
        apps.uninstall(PACKAGE).await?;
        require(apps.list().await?.iter().all(|a| a.package != PACKAGE), "still listed")?;
        Ok("removed and no longer listed".into())
    }

    async fn shutdown(&mut self) -> Step {
        if !self.running() {
            self.start_session().await?;
        }
        let started = Instant::now();
        self.stop_session().await;
        let took = started.elapsed().as_secs_f64();
        self.adb_server.shutdown().await;
        seconds(2).await;
        let left = processes_from(&self.layout)?;
        require(left.is_empty(), format!("processes left running: {left}"))?;
        Ok(format!("clean power-off in {took:.0}s; no engine, helper or adb process left"))
    }

    fn write_report(&self) -> Result<(), Failure> {
        let host = &self.host;
        let mut text = format!(
            "# End-to-end run {}\nHost: {}, {} MB, {}, {}, battery={}\nImage: {}\n\n| Check | Result | Detail |\n|---|---|---|\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M"),
            host.cpu_name,
            host.total_ram_mb,
            host.gpus.join("/"),
            host.windows_version,
            host.on_battery,
            self.image.id
        );
        for (name, passed, detail) in &self.results {
            let detail = detail.replace('|', "\\|").replace('\r', "").replace('\n', " ");
            text.push_str(&format!("| {name} | {} | {detail} |\n", if *passed { "PASS" } else { "FAIL" }));
        }
        std::fs::write(self.layout.data_dir().join("e2e-results.md"), text)?;
        let passed = self.results.iter().filter(|r| r.1).count();
        println!("\n{passed} passed, {} failed", self.results.len() - passed);
        Ok(())
    }
}

/// Windows can hold a folder for a moment after the last program in it has ended.
async fn rename_folder(from: &std::path::Path, to: &std::path::Path) -> Result<(), Failure> {
    let started = Instant::now();
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(error) if started.elapsed() > Duration::from_secs(30) => {
                return Err(format!("{} could not be renamed: {error}", from.display()).into());
            }
            Err(_) => seconds(2).await,
        }
    }
}

/// Names of the engine's processes that run from the portable folder.
fn processes_from(layout: &PortableLayout) -> Result<String, Failure> {
    let script = "Get-Process | Where-Object { $_.ProcessName -match '^(qemu-system.*|emulator|netsimd|adb)$' -and \
                  $_.Path -and $_.Path.StartsWith($env:NOVA_E2E_ROOT, 'OrdinalIgnoreCase') } | \
                  ForEach-Object { $_.ProcessName }";
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("NOVA_E2E_ROOT", layout.root())
        .output()?;
    require(output.status.success(), String::from_utf8_lossy(&output.stderr))?;
    Ok(String::from_utf8_lossy(&output.stdout).split_whitespace().collect::<Vec<_>>().join(", "))
}

macro_rules! step {
    ($suite:ident, $name:literal, $action:ident) => {
        if $suite.wanted($name) {
            let started = Instant::now();
            let outcome = $suite.$action().await;
            $suite.record($name, started, outcome);
        }
    };
}

pub async fn run(
    layout: PortableLayout,
    image_id: &str,
    test_apk: PathBuf,
    only: Option<HashSet<String>>,
) -> Result<bool, Failure> {
    let mut suite = Suite::new(layout, image_id, test_apk, true)?;
    suite.only = only;
    let host = &suite.host;
    println!(
        "host: {}, {} threads, {} MB, GPU {}, {}, {:?}, battery={}",
        host.cpu_name,
        host.logical_processors,
        host.total_ram_mb,
        host.gpus.join("/"),
        host.windows_version,
        host.virtualization,
        host.on_battery
    );
    let image = &suite.image;
    println!("image: {}, api {}, abis {}", image.display_name(), image.api_level, image.abis.join(","));

    step!(suite, "boot", boot);
    if suite.running() {
        step!(suite, "frames", frames);
        step!(suite, "network", network);
        step!(suite, "apk-invalid", invalid_apk);
        step!(suite, "apk-install", install_apk);
        step!(suite, "apk-list", list_apps);
        step!(suite, "apk-launch", launch_apk);
        step!(suite, "touch", touch);
        step!(suite, "multitouch", multi_touch);
        step!(suite, "wheel", wheel);
        step!(suite, "keyboard", keyboard);
        step!(suite, "navigation", navigation);
        step!(suite, "clipboard", clipboard);
        step!(suite, "app-internet", app_internet);
        step!(suite, "audio", audio);
        step!(suite, "rotation", rotation);
        step!(suite, "screenshot", screenshot);
        step!(suite, "files", files);
        step!(suite, "storage", storage);
        step!(suite, "persistence", persistence);
        step!(suite, "crash-recovery", crash_recovery);
        step!(suite, "resolution", resolution);
        step!(suite, "move-folder", move_folder);
        step!(suite, "backup-restore", backup_restore);
        step!(suite, "apk-uninstall", uninstall);
        step!(suite, "shutdown", shutdown);
    }
    suite.end_session().await;
    suite.adb_server.shutdown().await;
    suite.write_report()?;
    Ok(suite.results.iter().all(|r| r.1))
}

/// Boots once, runs each command as an Android shell command, then shuts down.
pub async fn debug(layout: PortableLayout, image_id: &str, commands: &[String]) -> Result<bool, Failure> {
    let mut suite = Suite::new(layout, image_id, PathBuf::new(), false)?;
    let outcome = async {
        suite.start_session().await?;
        let adb = suite.adb()?;
        let jar = suite.layout.helper_jar();
        adb.run(&["push".as_ref(), jar.as_os_str(), "/data/local/tmp/nova-helper.jar".as_ref()]).await?;
        for command in commands {
            let result = adb.shell_with(command, Duration::from_secs(90), &CancellationToken::new()).await?;
            let lines: Vec<String> = result.combined().lines().take(60).map(|l| short(l, 220)).collect();
            println!("$ {command}\n{}", lines.join("\n"));
        }
        Ok::<(), Failure>(())
    }
    .await;
    suite.end_session().await;
    suite.adb_server.shutdown().await;
    outcome?;
    Ok(true)
}
