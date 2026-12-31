# NovaDroid Portable

A portable Android emulator for Windows. Unzip the folder anywhere (a USB drive works), run `NovaDroid.exe`,
and get a real Android (version 9 up to the newest release) you can install APKs into, with internet, sound, keyboard, mouse and touch input.
There is no installer, no Windows service and no registry change; every file lives inside the folder.

**Status: 0.4.1, pre-release, lightly tested.** 0.4.0 was a rewrite in Rust with a new look, and 0.4.1 fixes sound, full screen and the Settings window. It reads the settings, instances and data of 0.3.0 and later.
See [what is and is not verified](#what-has-been-verified).

## How it works, in one honest paragraph

NovaDroid does not contain its own hypervisor. It uses **Google's open-source Android Emulator engine (QEMU based)** and
**Google's official Android system images** for the virtual machine, and adds everything around them: its own window and
rendering, mouse/keyboard/touch/clipboard translation, instance management, hardware detection and performance
profiles, APK install and app management, file sharing, key mapping, storage and network diagnostics, and the
portable packaging. It is not a rebrand of BlueStacks, LDPlayer, Nox or MEmu. Because the engine and images are
Google's, they are **downloaded on first run, after you accept Google's licence**; they are not in this download.
Read [docs/LICENSING-AND-GOOGLE.md](docs/LICENSING-AND-GOOGLE.md) before relying on that for anything beyond app testing.

## Requirements

* Windows 10 or 11, 64-bit Intel or AMD processor (Windows on ARM is **not supported**: Google's engine is x64-only)
* Hardware virtualization on, and the Windows feature **Windows Hypervisor Platform** enabled (NovaDroid checks and tells you)
* Free disk space: the installer wants about 5.5 GB free for the default setup (it checks), then Android's own data
  grows from there; the Google images are larger (about 4 GB more each way)
* RAM: 8 GB or more recommended. NovaDroid gives Android 2 GB (Low profile), 3 GB (Balanced) or 6 GB (High) and always
  leaves Windows at least 4 GB; it warns on PCs with under 6 GB. Only the Balanced profile has been run in tests.
* Internet for the first-run download (about 1.3 GB for the default AOSP setup)
* A normal user account is enough. No administrator rights are used.

## Quick start

1. Download `NovaDroid-0.4.1-win-x64-portable.zip` from the Releases page and unzip it somewhere with a short plain path
   (for example `D:\NovaDroid`). Avoid cloud-synced folders such as OneDrive and paths with non-English characters.
2. Run `NovaDroid.exe`. The release is **not code-signed**, so Windows SmartScreen may say "Windows protected your PC";
   choose *More info → Run anyway* if you trust where you got it. Check the SHA-256 in the release notes first.
3. The first-run page shows your hardware, recommends a profile, and offers the Android images. Pick one, read and accept
   Google's licence, and let it download. The progress bar shows real bytes; you can cancel and resume.
4. Press **Start Android**. A boot took about 30–50 seconds on the test PCs on mains power; on battery the first boot took about
   7 minutes because Windows throttles the processor. The window shows the real boot stage and elapsed time.
5. Drag an `.apk` onto the window, or use **Install APK** on the right-hand toolbar. No APK to hand? The release page also has `NovaTest.apk`, a tiny
   test app made for this project (source in `tests/testapp`): install it, open it from **Installed apps** (also on the toolbar), and you will see
   "Nova Test" with a text field you can type into. For real apps, use APKs you trust; an open-source catalogue such as
   F-Droid is a good place to start. ARM-only apps will not install on the default AOSP image.

## Features (0.4.1)

* One window laid out like a phone emulator: Android in the middle, a toolbar down the right (volume, full screen, keyboard
  mapping, APK install, screenshot, files, instances, rotate, power; back, home, recents) and the other pages behind the
  **≡** menu
* A **Settings** window with CPU cores, memory, frame rate, VSync, FPS display, resolution, graphics and device options
* Real Android 9 up to the newest release, as open source (AOSP), with Google APIs, or with Google Play. The setup page
  reads Google's list, so a new version appears when Google releases it (betas are left out)
* Desktop-style landscape screen by default (Android's tablet layout); phone sizes are under Settings → Display
* Internet through the host connection (virtual Wi-Fi, mobile-data fallback, custom DNS), with a network-check page
* Mouse as touch with multi-touch, right-click = Back, middle-click = Home, wheel scrolling, full keyboard text entry,
  shared clipboard
* Audio out; microphone and camera are off unless you explicitly allow them
* Window / fullscreen, orientation rotation, resolution and density presets, screenshots
* Hardware graphics; in Auto mode NovaDroid retries with software rendering if the engine dies during boot (that
  retry logic is unit-tested but software rendering has never been booted for real). Performance profiles Low / Balanced /
  High with manual overrides
* Several instances (separate Android installs), backup and restore, reset data
* APK install (including split bundles), app list with icons, launch, uninstall, clear plain-language errors
* Keyboard mapping editor: tap keys, WASD joystick, swipes, mouse-look (F12 toggles)
* File sharing to and from `/sdcard`, Android storage breakdown, NovaDroid folder usage
* Diagnostics: system checks, network checks, log viewer, redacted support bundle
* Dark and light themes
* Truthful boot progress: the stages are real observed events, never a fake percentage

## What has been verified

Details, with the result of every check and the platforms that were not covered, are in
[docs/TEST-RESULTS.md](docs/TEST-RESULTS.md). The short version:

* **Tested for real on one PC** (Windows 11, Intel Core 5 220U, Intel integrated graphics, WHPX on): Android boots, shows
  in the NovaDroid window, reaches the internet, installs and runs an APK, accepts touch/keyboard/clipboard input,
  plays audio, rotates, shuts down cleanly. This full run was on 0.1.0.
* **0.2.0:** 178 unit tests pass. On a Windows 11 PC with an AMD Ryzen 5 and NVIDIA RTX 3050, Android 16 with Google Play
  booted to its home screen, and Android 11 (AOSP) passed boot, app install, input and rotation checks.
* **0.3.0:** 186 unit tests pass, and Android 17 (AOSP) passed the same boot, app install, input and rotation checks.
* **0.4.0:** 134 unit tests pass, and the end-to-end suite was run with Android 16 (AOSP) on the NVIDIA PC; see the test results.
  Downloading Google's files was tried once, after the release: two Android 17.2 images came down and the Google Play one started.
* **0.4.1:** 136 unit tests pass, and all 26 end-to-end checks passed with Android 16 (AOSP) on the NVIDIA PC.
* **Not tested at all:** Windows 10, running without hardware virtualization, software-only
  graphics, the Google APIs images, Google sign-in and the Play Store, ARM-app translation, the
  microphone and camera, running two instances at once, and a fresh-PC first-run through the Setup page.
* **Unsupported:** Windows on ARM64.

NovaDroid makes no claim that every Android app runs. Apps that need Google services, ARM-only code on the AOSP
image, or that block emulators will not work or will refuse to start.

## Documentation

| | |
|---|---|
| [BUILD.md](BUILD.md) | Build, test and package from source |
| [ARCHITECTURE.md](ARCHITECTURE.md) | How it works and why |
| [docs/TEST-RESULTS.md](docs/TEST-RESULTS.md) | Test matrix and results (PASS / FAIL / NOT TESTED / UNSUPPORTED) |
| [docs/KNOWN-LIMITATIONS.md](docs/KNOWN-LIMITATIONS.md) | What does not work or is unproven |
| [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md) | Fixes for common problems |
| [docs/LICENSING-AND-GOOGLE.md](docs/LICENSING-AND-GOOGLE.md) | Google licence, redistribution, accounts |
| [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) | Dependencies and their licences |

## Repository layout

```
crates/core          engine control, runtime installer, instances, ADB, input mapping, diagnostics (no UI) and unit tests
crates/app           desktop app, egui (NovaDroid.exe)
crates/e2e           end-to-end checks against a real Android
src/guest            small Android-side helper (Java, built to assets/nova-helper.jar)
assets/              runtime manifest, helper jar, icon
runtime/ android/    placeholders; filled by the first-run download
scripts/             guest build, icon, packaging
tests/testapp        test APK source
docs/                test results, limitations, troubleshooting, licensing
```

## Licence

NovaDroid's own code is under the [MIT licence](LICENSE). Third-party components keep their own licences
([THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)). Google's emulator, tools and images are under Google's licences and
are downloaded by each user, not distributed here.
