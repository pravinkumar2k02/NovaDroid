# NovaDroid architecture

This document describes how NovaDroid 0.4.1 is put together and why. It describes what the code
does today; anything not implemented is listed in [docs/KNOWN-LIMITATIONS.md](docs/KNOWN-LIMITATIONS.md).

## 1. The one decision everything follows from

Writing a hypervisor, a virtual GPU and an Android image from scratch is not a realistic way to get
a trustworthy emulator, and the open-source pieces already exist. NovaDroid therefore **uses Google's
open-source, QEMU-based Android Emulator as its virtual-machine engine** and builds the Windows
product around it:

| Layer | Who writes it | Notes |
|---|---|---|
| Virtual machine, virtual CPU/GPU/audio/network, WHPX acceleration | Google's Android Emulator (QEMU fork) | Downloaded on first run, never redistributed by NovaDroid |
| Android operating system | Official AOSP system images from Google | Downloaded on first run |
| Window, display, input, lifecycle, instances, app management, file sharing, performance planning, key mapping, diagnostics, packaging | **NovaDroid (this repository)** | Rust; the window is drawn with egui (wgpu) |

The emulator is started **headless** (`-no-window`). NovaDroid draws the Android screen itself, turns
mouse/keyboard/clipboard events into Android input, and controls the engine through its documented gRPC
interface. NovaDroid is not a re-skin of another emulator product and contains no code from BlueStacks,
LDPlayer, Nox or MEmu.

The consequence of the decision is a licensing one: the engine and images are Google's, under the Android
SDK licence, so they are fetched from Google on the user's PC after the licence is shown and accepted. See
[docs/LICENSING-AND-GOOGLE.md](docs/LICENSING-AND-GOOGLE.md).

## 2. Components

```
NovaDroid.exe  (desktop app, crates/app)
   app, pages, widgets         UI only: title bar, toolbar, pages, Settings window, toasts, prompts
   screen                      frame drawing
        │
nova-core (library, crates/core, no UI code)
   paths         PortableLayout      every path derives from the folder that holds NovaDroid.exe
   config        ConfigStore         settings.json, instances.json, key maps (JSON, atomic writes)
   hardware      HostInfo, PerformancePlanner   detect CPU/RAM/GPU/virtualization, choose a profile; Player (sound)
   runtime       RuntimeManifest, RuntimeInstaller, SystemImage   first-run acquisition of Google's files
   emulation     PortableEnvironment, AvdWriter, EngineArguments, EmulatorSession, InstanceManager,
                 AdbServer, ProcessJob   build the VM definition, start/stop/watch the engine
   control       EmulatorControl, FrameStream   gRPC client: input, screenshots, frames, sound, state
   guest         AdbClient, AppManager, ApkInspector, BinaryXml, FileSharing   work inside Android
   input         KeyMap, ScreenMapper, ScrollGesture   host input → Android touch
   diagnostics   NetworkDiagnostics, SystemReport   checks and the redacted support bundle
   log           file log + token scrubbing
        │
Google's Android Emulator (emulator.exe, QEMU, -no-window)   ← downloaded, not shipped
        │ gRPC (localhost, token protected)      │ adb (private adb server)
   Android guest (AOSP image)  +  assets/nova-helper.jar (tiny helper run via app_process)
```

### 2.1 Portable layout

`PortableLayout` is the only place paths are defined. The root is the folder containing `NovaDroid.exe`
(`NOVADROID_ROOT` overrides it for development and tests):

```
NovaDroidPortable/
  NovaDroid.exe                        the application (one native program, nothing else to install)
  assets/       runtime-manifest.json, nova-helper.jar
  runtime/      emulator/, platform-tools/       (downloaded on first run)
  android/      system-images/                   (downloaded on first run; acts as ANDROID_SDK_ROOT)
  config/       settings.json, instances.json, keymaps/
  data/         avd/ (instance disks), user/, tmp/, downloads/, shared/, screenshots/, backups/
  logs/         NovaDroid logs, per-instance engine logs, crashes/
```

Nothing absolute is stored in configuration; the emulator's disk definitions use relative backing files, so the
whole folder can be moved or copied to another drive. The engine is started with `HOME`, `USERPROFILE`,
`LOCALAPPDATA`, `TEMP`/`TMP`, `ANDROID_AVD_HOME`, `ANDROID_USER_HOME` and `ANDROID_EMULATOR_HOME` pointing into
`data/` and `ANDROID_SDK_ROOT`/`ANDROID_HOME` pointing at `android/`, so it does not write into the Windows
profile. NovaDroid itself writes no registry keys, installs no service, and does not change firewall or system
settings.

### 2.2 Hardware detection and performance profiles

`HostInfo` reads CPU model and thread count, RAM, GPU adapter, virtualization state (WHPX) and battery state.
`PerformancePlanner` turns that into one of three profiles (Low / Balanced / High) that choose cores, memory and
the graphics mode; cores, memory, resolution, density, frame rate and graphics can be set by hand in the Settings window
(the frame rate becomes the engine's `-vsync-rate`, 20–120). Hardware graphics is requested
explicitly (`-gpu host`) because the engine silently picks software rendering when it has no window. If hardware
virtualization is not present the Diagnostics page says so; running without it (`-accel off`) is offered but is
slow and **not tested** (see the test matrix).

### 2.3 First-run acquisition (`RuntimeInstaller`)

`assets/runtime-manifest.json` pins the engine, adb and the images known when the release was made (revision, URL,
size, SHA-1, licence id). `ImageCatalog` adds images Google has published since: the setup page reads Google's three
system-image indexes, keeps finished releases (no betas or canaries, judged by name) that the pinned engine can run,
and caches the list in `config/android-versions.json`. On first run the setup page:

1. shows the hardware summary and lets the user pick an image (AOSP is the default; Google APIs and Google Play
   images are opt-in);
2. fetches Google's licence text, shows it, and requires explicit acceptance (acceptance is stored with the
   SHA-256 of the exact text, so a changed licence is asked again);
3. only then downloads, with byte-accurate progress, resume, cancel, SHA-1 verification and zip-slip-safe
   extraction. No licence accepted → no download.

### 2.4 Running an instance

`InstanceManager` owns the instances (`config/instances.json`, one AVD per instance under `data/avd`). Starting one:

1. `AvdWriter` writes the AVD files (screen size, density, RAM, storage, audio/mic/camera flags; privacy defaults
   such as no microphone or camera passthrough unless the user opted in).
2. `EngineArguments` builds the command line (`-no-window`, `-grpc <port> -grpc-use-token`, `-no-metrics`, GPU,
   network mode, DNS, `-no-snapshot` when cold boot is requested, and so on). The process is placed in a Windows
   **job object** with kill-on-close, so the engine cannot outlive NovaDroid even if NovaDroid crashes.
3. `EmulatorSession` starts a **private adb server** on its own port (it never touches an adb the user may already
   run), waits for the engine's discovery file to learn the gRPC token, and then waits for real readiness:
   the boot-complete property **and** an authenticated gRPC call. Stale discovery files left by a killed engine are
   deleted before launch and rejected tokens are remembered, so a stale token is never reused.
4. Boot progress shown to the user is real: the stages (preparing, starting the engine, virtual machine running,
   Android kernel up, starting Android services, ready) are set only when the corresponding state has been observed,
   and the overlay shows elapsed time. **There are no invented percentages.** If the engine dies during boot,
   `EngineArguments.Attempts` retries with the next fallback (virtual Wi-Fi → mobile data, hardware → software graphics)
   when those settings are on Auto.
5. Stopping uses `adb shell reboot -p` for a clean Android power-off (typically 5–9 s) and falls back to killing
   the engine only if that fails.

Windows 11 power throttling (EcoQoS) made first boots several times slower; NovaDroid opts its engine processes out
of it.

### 2.5 Display, sound and input

`FrameStream` subscribes to the engine's screen stream (only while the Android screen is visible and Android is
running). The engine writes the pixels into a memory-mapped file (`data/tmp/screen-<id>.raw`) and sends only a short
notification over gRPC. `AndroidScreen` copies each frame into an image for the graphics card and keeps only the newest
one, so a slow UI never queues frames. Frames arrive already rotated; `ScreenMapper` maps window coordinates to the
Android panel (including the three rotations) and tells the caller when a click lands in the letterbox.

The engine's own Windows sound output breaks the sound up several times a second, so it is given no output device
(`QEMU_AUDIO_DRV=none`). `Sound` reads the engine's `streamAudio` gRPC stream and `Player` plays it on the default
Windows device, following it when it changes. An instance with the microphone on keeps the engine's own output,
because the microphone needs it.

Input paths:

* **Mouse and touch screen → touch**, with multi-touch (several pointers → several finger ids). Right button = Back,
  middle = Home.
* **Wheel → scroll.** The engine's wheel event does not reach apps, so `ScrollGesture` performs a short synthetic
  finger drag instead (measured; the unit tests and the E2E "wheel" check cover it).
* **Keyboard.** Special keys use the engine's key events; printable ASCII is typed as text; anything else is
  delivered through the clipboard. Ctrl+A/C/X/V/Z/Y work; Ctrl+V pushes the Windows clipboard first. Android→Windows
  clipboard sync is on by default and can be switched off.
* **Key mapping** (`KeyMap`): tap keys, a WASD joystick, swipes and mouse-look on top of the screen, edited visually
  and toggled with F12. Ordinary typing is never affected unless mapping is on.

### 2.6 Inside Android

`AdbClient` speaks to the private adb server. `AppManager` installs APKs (single, split bundles), lists apps with
icons (via `nova-helper.jar`, a tiny helper dexed from `src/guest/helper`), launches, uninstalls, and reports storage.
`ApkInspector` + `BinaryXml` read package name, version, minimum API level and native-code architectures from the APK
on the Windows side *before* installing, so obvious problems (not an APK, needs a newer Android, ARM-only on an x86
image, 32-bit only, not enough storage) are explained in plain words instead of showing a raw adb error; adb's own
install failures are translated the same way. `FileSharing` only reads and writes under `/sdcard` on the Android side;
the Windows side of a transfer is a path the user picks.

### 2.7 Diagnostics

`NetworkDiagnostics` tests DNS and HTTPS from Windows and from Android and reports each separately.
`SystemReport` produces the support bundle (system summary, logs, crash reports, settings); it removes the Windows
user name, machine name and profile path, and bearer tokens never reach the logs (`log::scrub`).

## 3. Security model

* Least privilege: the app runs as a normal user (`asInvoker` manifest); no administrator rights, no service, no
  registry writes, no firewall changes.
* The engine's gRPC endpoint listens on localhost and requires the per-run token; the token is read from the
  engine's discovery file, never logged, never sent anywhere.
* Android is isolated from Windows: no shared drives. Files cross only through the explicit File sharing page, and
  the clipboard only while the share setting is on.
* Microphone and camera passthrough are off by default and need an explicit confirmation to enable.
* No telemetry. The only network traffic NovaDroid itself makes is: the Google downloads the user approves, the licence
  text fetch, and the diagnostics connectivity checks the user runs (the engine is started with `-no-metrics`).
* Google sign-in is **only** possible through Google's own components in the Play image. NovaDroid has no login screen,
  never sees credentials and does not touch Play Integrity or device certification.

## 4. Process and thread rules worth knowing

* The window thread only draws and reads input. All engine/adb work runs on a tokio runtime and is cancellable; results
  come back to the window as messages.
* One NovaDroid per folder (named mutex keyed on the folder path); a second launch of the same folder shows "NovaDroid is
  already open from this folder." and exits. Two copies of the folder in different places can run side by side.
* An error in one action of the window is logged and shown, and NovaDroid keeps running. An error that stops NovaDroid
  writes `logs/crashes/*.txt` and shows a message that names the folder.
* Closing the window while Android runs shows "Shutting down Android safely…" and exits when the power-off finished.

## 5. Where the tests are

| Crate | What it covers |
|---|---|
| `crates/core` (`src/tests`) | 134 fast unit tests (with one in `crates/app`): planner, input mapping, scroll gesture, key maps, binary-XML parsing (including fuzzing), APK inspection, adb quoting and output parsing, engine arguments, AVD privacy defaults, instance backup/restore, installer (fake HTTP: checksum, resume, zip-slip, licence gate), logging/redaction |
| `crates/e2e` | End-to-end against the real engine: boot, frames, network, APK install/list/launch/uninstall, touch, multitouch, wheel, keyboard, navigation, clipboard, app internet, audio, rotation, screenshot, files, storage, persistence, crash recovery, resolution change, moving the folder, backup/restore, shutdown |
| GUI checks | Done by driving the real window with UI Automation and posted window messages; see [docs/TEST-RESULTS.md](docs/TEST-RESULTS.md) |
