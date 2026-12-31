# Test results – NovaDroid 0.4.1

## 0.4.1 (2026-12-31): sound, full screen, Settings window

Same PC as 0.4.0, mains power.

| Check | Result |
|---|---|
| Unit tests | PASS: 136 of 136 |
| End-to-end suite, full run | PASS: 26 of 26 |
| Sound before: the emulator's own Windows output, recorded | A test tone broke 5–8 times a second, with both of the emulator's Windows outputs |
| Sound now: a 40 s tone played by NovaDroid, recorded (two runs) | 2 and 4 skips. In the second run all 4 were in the first 0.4 s, none in the rest |
| Android's media volume | Started at 5 of 15; at 15 the recording was 32 dB louder. Raised once on first start |
| Mute button | PASS: the recording was silent |
| Full screen from a normal and from a maximised window | PASS: picture 1920×1080, no border; F11 and the top-edge button both return to the window as it was |
| Settings → Instances stays still | PASS: 8 identical pictures at each of four window sizes (before, the last button jumped between two lines) |
| Listening to the sound by ear; the F11 key and mouse of a real person | NOT TESTED (recordings and posted window messages were used) |
| Instance with the microphone on | NOT TESTED; it keeps the emulator's own sound output |
| Changing the Windows output device while sound plays; more than one monitor | NOT TESTED |

## 0.4.0 (2026-12-31): the Rust rewrite

Windows 11 (build 26300), AMD Ryzen 5 7535HS, NVIDIA RTX 3050, mains power, 60 Hz monitor. Android 16 (AOSP), 1920×1080.

| Check | Result |
|---|---|
| Unit tests | PASS: 134 of 134 |
| End-to-end suite, full run | 25 of 26 PASS; `backup-restore` FAIL (see below) |
| `backup-restore` and the checks around it, rerun after the fix to the test | PASS: 6 of 6 (boot, APK install, persistence, backup and restore, uninstall, shutdown) |
| Screen stream while swiping | 55 frames/s, 217 different pictures in 10 s |
| Backup and restore of about 0.8 GB | 23 s and 28 s (the C# version on the same PC: 20 s and 30 s) |
| Chosen frame rate reaches Android | PASS: 30 and 45 frames a second reported by Android |

The failure in the full run: the test tool asked Android to open the test app just after Android reported that it had booted, and
Android answered that the app did not exist, although it uninstalled normally two seconds later. The likely cause is that Android
says "booted" a moment before apps can be started. The test tool now tries again for up to 30 seconds. NovaDroid itself decides
that Android is ready the same way as 0.3.0 did.

The C# version, run through its own suite on the same PC the same day, passed 24 of 26: `move-folder` failed (the folder could not
be renamed) and `shutdown` found adb still running. The Rust version passes both.

**The window**, driven with UI Automation and posted window messages on a real Android:

| Check | Result |
|---|---|
| Start Android, picture shown, touch drag opens the app list, FPS shown | PASS |
| Settings: 4 cores, 4 GB, 45 frames saved and applied by restarting Android (Android reported the same) | PASS |
| Settings: every tab opened; portrait resolution; discarding changes; light theme saved and applied | PASS |
| Menu, Installed apps with its Back button, F11 full screen, smallest size 900×600, maximise | PASS |
| Closing the window leaves no engine or adb process | PASS |
| Install APK, Keyboard mapping, Screenshots, File sharing, Diagnostics pages | Opened and looked at before the final layout change; their buttons were not tried |
| Dragging the window, resizing by its edges with a real mouse | NOT TESTED |
| Setup page on an empty folder: PC details, Google's list of Android versions, licence text (packaged program) | PASS |
| Downloading two Android 17.2 images from the Setup page, done after the release | PASS: the Google Play one started |
| Key-mapping editor; file pickers | NOT TESTED |
| Frame rates above 60; effect of turning VSync off | NOT TESTED |

## 0.3.0 (2026-12-11)

Same PC as 0.2.0. The full end-to-end suite was **not** rerun.

| Check | Result |
|---|---|
| Unit tests | PASS: 186 of 186 |
| Setup page reads Google's live list and offers Android 17 | PASS |
| Android 17 (AOSP) downloaded from that list, checksum verified | PASS |
| Android 17 (AOSP), 1920×1080: boot, frames, network, APK install / list / launch, touch, keyboard, rotation, screenshot, shutdown | PASS: 11 of 11 |
| Android 16.1, 17.1, 17.2, and Android 17 with Google APIs / Google Play | NOT TESTED |

## 0.2.0 (2026-12-11)

Windows 11, AMD Ryzen 5 7535HS, NVIDIA RTX 3050. The full end-to-end suite was **not** rerun.

| Check | Result |
|---|---|
| Unit tests | PASS: 178 of 178 |
| Android 16 with Google Play: boot to home screen, landscape, in the NovaDroid window | PASS |
| Android 11 (AOSP), 1920×1080: boot, frames, network, APK install / list / launch, touch, keyboard, rotation, screenshot, shutdown | PASS: 11 of 11 |
| Other Android versions | NOT TESTED (download links, sizes and zip layout checked for all 27 images; not booted) |

# Results for 0.1.0

Statuses are exactly: **PASS** (run, behaved as described), **FAIL** (run, did not), **NOT TESTED** (not run, no evidence either way) and
**UNSUPPORTED** (known not to work by design). Nothing here is inferred from "it should work".

All runs happened on **one PC** between 2026-12-08 and 2026-12-09: Windows 11 Enterprise (build 26200), Intel Core 5 220U (12 threads),
31.7 GB RAM, Intel integrated graphics, hardware virtualization on (Windows Hypervisor Platform available), a managed corporate laptop
with VPN and security software. Android image: Android 16 (API 36) AOSP x86_64, engine 37.3.10, platform-tools 37.0.3.

## 1. Platform matrix

| Platform | Status | Notes |
|---|---|---|
| Windows 11 x64, Intel CPU, integrated GPU, virtualization on | **PASS** | Everything in sections 2–4 |
| Windows 10 x64 | **NOT TESTED** | |
| AMD CPU (Ryzen etc.) | **NOT TESTED** | |
| Windows 11/10 on ARM64 | **UNSUPPORTED** | Google's Android Emulator for Windows is x64-only |
| Intel integrated GPU, hardware graphics (`-gpu host`) | **PASS** | 42–54 frames/s at 720×1280 while swiping |
| NVIDIA / AMD discrete GPU | **NOT TESTED** | |
| Virtualization off (`-accel off`) | **NOT TESTED** | Expected to be very slow |
| Software graphics (SwiftShader) | **NOT TESTED** | Fallback ordering is unit-tested; never booted |
| Running on battery power | **PASS** (slow) | Observed during development, not part of the suite: first boot about 7 minutes versus 34–48 s on mains |
| Low and High performance profiles | **NOT TESTED** | Planner arithmetic is unit-tested; only Balanced was booted |

## 2. Automated unit tests

`tests/NovaDroid.Core.Tests`: **175 tests, 175 passed, 0 failed, 0 skipped** (about 2 s, run 2026-12-09 on the final source).
Areas: performance planner and host info, screen-coordinate mapping (including all rotations) and scroll gesture, key maps, binary-XML parser
(with fuzzed input), APK inspection and install-failure interpretation, adb argument quoting and output parsing, engine arguments (microphone
opt-in, `-no-metrics`, `-grpc-use-token`), AVD privacy defaults, instance backup/restore and path-safety, portable environment, process job
(kill-on-close), manifest validity, licence acceptance, runtime installer with a fake HTTP server (success, bad checksum, no licence → no
download, resume, zip-slip, extraction), system-image scan, portable layout, config store, logging and token scrubbing, support-bundle
redaction. Status: **PASS**.

## 3. End-to-end tests against the real Android engine

`tests/NovaDroid.E2E`, full run 2026-12-09, **26 checks, 26 PASS, 0 FAIL** (about 10 minutes). The detail text is what the tool printed.

| Check | Status | What was observed |
|---|---|---|
| boot | PASS | 46 s; virtual Wi-Fi; hardware graphics (Android Emulator OpenGL ES Translator on Intel Graphics); 4 cores, 3072 MB, 720×1280 |
| frames | PASS | 720×1280 frames, 410 frames in 10 s while swiping (42 frames/s) |
| network | PASS | Windows adapter, DNS (78 ms) and HTTPS (HTTP 204); Android eth0/wlan0, "default network is validated", DNS, HTTPS 204 |
| apk-invalid | PASS | A text file named `.apk` was rejected with a plain explanation |
| apk-install | PASS | Test app `com.novadroid.testapp` installed |
| apk-list | PASS | 13 launchable apps; label and icon read for the test app |
| apk-launch | PASS | Activity created, process running |
| touch | PASS | Tap and drag arrived at the exact coordinates (360,768) |
| multitouch | PASS | Two simultaneous touch points reached the app |
| wheel | PASS | Two wheel notches arrived as one finger drag, with down, move, up |
| keyboard | PASS | Capitals, digits, punctuation typed; Backspace deletes |
| navigation | PASS | Home, Recents and Back |
| clipboard | PASS | Windows text set on the Android clipboard and pasted with Ctrl+V |
| app-internet | PASS | The installed app completed an HTTPS request (204) |
| audio | PASS | A tone reached the Windows audio session (peak 0.005, quiet but above silence); per-app mute works |
| rotation | PASS | App saw landscape then portrait; frames 720×1280, 1280×720, 720×1280; a click at (200,600) in landscape reached the app at the mapped panel coordinates |
| screenshot | PASS | 86 KB PNG |
| files | PASS | File sent to Android, listed, copied back unchanged |
| storage | PASS | 0.48 of 8.30 GB used; sizes for 13 apps |
| persistence | PASS | App data survived a full stop and start (second boot 45 s) |
| crash-recovery | PASS | Engine killed: failure reported, crash report saved, restart succeeded with data intact |
| resolution | PASS | Changed to 1080×1920 at density 420; Android reported both |
| move-folder | PASS | Folder renamed while stopped; Android booted from the new path with data intact |
| backup-restore | PASS | 0.97 GB backup restored the earlier app data |
| apk-uninstall | PASS | Removed and no longer listed |
| shutdown | PASS | Clean power-off in 8 s; no engine, helper or adb process left |

Earlier in the project the same suite found real problems that were fixed (see section 6); the 26/26 result is from the final code.

## 4. The packaged release, and the GUI

| Check | Status | What was observed |
|---|---|---|
| Release zip builds with its own checks | PASS | `scripts/package.ps1`: no APK, key, disk image, `emulator.exe`/`adb.exe`, user name, PC name or profile path inside |
| `NovaDroid.exe` from the unzipped release starts without a .NET install | PASS | Unzipped to a plain path outside OneDrive, started with no `DOTNET_ROOT` and no `NOVADROID_ROOT` |
| Setup page recognises already-downloaded Google files | PASS | The AOSP image showed as "(installed)"; "Create an Android instance" enabled. For this check `runtime` and `android` were linked (junctions) to files downloaded earlier, so **no download was exercised** |
| Create an instance, press Start Android, see Android in the window | PASS | Fresh instance booted in 101 s (a first boot also formats the data disk); home screen drawn in the NovaDroid window |
| Status bar reports "Internet connected" after boot | PASS | Within 4 s of the first check |
| Close the window while Android is running | PASS | Window and all processes gone after 7.5 s (6.4 s on an earlier run). The "Shutting down Android safely…" overlay was not observed |
| All nine pages in the dark theme | PASS | Looked at: Home, Installed apps, Install APK, Settings, Performance, Keyboard mapping, Screenshots, File sharing, Diagnostics |
| All nine pages in the light theme | PASS | Looked at once on a contact sheet; text and controls readable. Visual only, no automated check |
| Mouse, right/middle click, wheel, keyboard typed into Android through the real window | PASS | Posted window messages into the running app; results confirmed from inside Android (logcat of the test app) |
| Key-mapping badge and F12 toggle | PASS | Badge "Keyboard mapping on · F12 to turn off" shown |
| File sharing page: send, list, "Android storage" figures | PASS | Figures appeared after the first measurement |
| Install page: choosing an APK in the Windows file picker | NOT TESTED | The picker opened from a real click, but its native dialog could not be driven by the automation used here. The install itself is covered by the `apk-install` end-to-end check, which uses the same code |
| Install page: drag and drop of `.apk` files | NOT TESTED | |
| Downloading Google's files through the Setup page on a PC that has nothing yet | NOT TESTED | The downloader was exercised by the E2E `setup` command (engine, platform-tools and AOSP image, about 1.3 GB, 137 s, checksums verified) and by the unit tests with a fake server, not by clicking through the page. The licence screen was displayed and its text loaded; the licence had been accepted earlier on this PC |

## 5. Not tested at all

| Area | Status |
|---|---|
| Google APIs image, Google Play image, Google sign-in, Play Store | **NOT TESTED** |
| 64-bit ARM app translation | **NOT TESTED** |
| Microphone and camera passthrough | **NOT TESTED** |
| Two instances running at the same time | **NOT TESTED** |
| Keyboard mapping while playing a real game (WASD, mouse-look) | **NOT TESTED** |
| Upside-down orientations (180°, 270°) | **NOT TESTED** (formulas inferred from the measured 90° case; unit-tested only) |
| Third-party apps (anything other than the project's own test app) | **NOT TESTED** |
| Code-signed binary / SmartScreen reputation | **UNSUPPORTED** (the release is not signed) |

## 6. Problems the testing found

Kept here so nobody has to rediscover them.

* **Engine's mouse-wheel event never reaches apps.** Replaced by a synthetic finger drag (`ScrollGesture`). Verified by the `wheel` check.
* **Stale engine token.** A killed engine leaves a discovery file whose ports a later run reuses, so the next start read an old token and failed with
  "Unauthenticated". Fixed by deleting stale files before launch, accepting only a token that passes an authenticated call, and remembering rejected tokens.
  Verified with a planted stale file; tokens are also scrubbed from logs.
* **Network crash in the engine's network simulator** with an older engine (37.2.12) on a PC with injected third-party DLLs: no networking at all.
  The newer engine (37.3.10) works, and NovaDroid falls back to simulated mobile data when the virtual Wi-Fi cannot start. Cause not proven.
* **Windows 11 power throttling** made boots several times slower; NovaDroid opts its processes out. Battery power still slows boots.
* **Engine screenshot transport** only accepts shared-memory files from inside the engine's TEMP; NovaDroid places them there.
* **"Internet not connected" shown for up to 15 s after boot** because of the status-bar check interval; now rechecks every 4 s until online (verified on the packaged build).
* **Windows-side HTTPS check aborted intermittently** by security software on this PC (it passed in the final run). Not worked around.

## 7. How to reproduce

See [BUILD.md](../BUILD.md): unit tests need nothing but the .NET SDK; the end-to-end suite needs the Android SDK licence to have been accepted by whoever runs it.
