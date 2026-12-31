# Known limitations (0.4.1)

Things that do not work, are unproven, or behave differently from what you might expect. "Not tested" means exactly that:
the code exists but nobody has run it on real hardware yet. See [TEST-RESULTS.md](TEST-RESULTS.md) for the evidence.

## Platform and hardware

* **Windows on ARM64 is unsupported.** Google's Android Emulator for Windows is x64-only, and NovaDroid sits on top of it.
* **Windows 10: not tested.** NovaDroid has been run on two Windows 11 PCs: Intel with integrated graphics (full test suite, 0.1.0)
  and AMD with an NVIDIA GPU (a smaller set of checks, 0.2.0).
  Nothing in the code is Windows-11-only, but that is a statement about the code, not a test result.
* **Hardware virtualization is required for useful speed.** Running with it off (`-accel off`) is selectable but untested and
  expected to be very slow. WHPX (the Windows Hypervisor Platform feature) must be enabled; NovaDroid cannot enable it for you
  without administrator rights and does not try.
* **Software-only graphics (SwiftShader) has never been booted by NovaDroid.** The automatic fallback to it is unit-tested only.
* The graphics rendering path copies each frame out of a memory-mapped file into the window. It drew 55 frames per second at
  1920×1080 while swiping on the NVIDIA test PC (42–54 at 720×1280 on the Intel one, measured with 0.1.0); that is enough for apps and light games, not a substitute for a native-window emulator for
  demanding 3D games. Higher resolutions will be slower.

## Android images and Google services

* Android 9 and newer are offered, but few have been run. **Android 16 AOSP** passed the full test suite in 0.1.0, **Android 11
  and Android 17 AOSP** passed boot, app install, input and rotation checks, and **Android 16 with Google Play** has been booted to its home
  screen. The other images have not been booted, and **Google sign-in, the Play Store and Google Play services are NOT TESTED**.
* ARM-to-x86 app translation (offered by the Google images) is **not tested**. On the AOSP image, apps that contain only
  ARM code are refused with an explanation.
* Apps that need Google services, use Play Integrity or detect emulators will not work. NovaDroid does not and will not work around
  that (see [LICENSING-AND-GOOGLE.md](LICENSING-AND-GOOGLE.md)).
* The engine and images come from Google under the Android SDK licence, whose scope is app development. See the licensing note
  before using NovaDroid for anything else.

## Features that exist but are only lightly verified

* **Microphone and camera passthrough**: implemented as opt-in; the opt-in prompts and engine flags are unit-tested, but real
  capture has not been tried.
* **Keyboard mapping**: the editor, the key map engine and its coordinate maths are tested (unit tests; touch delivery through the
  engine). Playing a real game with WASD and mouse-look has **not** been tried.
* **Several instances**: creating, renaming, deleting, switching, backup and restore are tested. **Running two instances at the same
  time is not tested.**
* **Rotation**: portrait/landscape coordinates were measured on the test PC; the two upside-down orientations are inferred, not measured.
* **Light theme**: looked at on all pages; no automated check.
* **Closing the window while Android runs** was checked once (the window closed and every process was gone after 6.4 s); the
  "Shutting down Android safely…" overlay was not seen during that check.
* **Downloading Google's files is not part of the automated runs of the Rust code**; they use files copied from an Android
  SDK. It is covered by unit tests with a fake server (checksum failure, resume, no licence → no download, zip-slip). One
  real download from the Setup page, with 0.4.0, worked (Android 17.2).

## New in 0.4.0 and only partly checked

* **The window has its own title bar and resize edges.** Maximising, full screen and the smallest size were checked; dragging the
  window and resizing it from the edges with a real mouse were **not** tried.
* **Frame rates above 60** need a monitor that refreshes faster than 60 Hz. The test PC's monitor is 60 Hz, so they are **not tested**.
* **Turning VSync off** takes effect the next time NovaDroid opens; its effect has not been measured.
* **The earlier 0.x checks of screens and dialogs** were made on the C# window. The Rust window was checked less thoroughly; the
  key-mapping editor and the backup file pickers were not clicked through.

## Behaviour you may notice

* **With the microphone on, sound can crackle.** The emulator's own Windows output broke a test tone 5–8 times a second on the
  test PC, so NovaDroid normally switches it off and plays the sound itself. The emulator's microphone needs that output, so an
  instance with the microphone on keeps the old sound.
* **Full screen is left** with F11, or with the button that appears when the mouse reaches the top edge. Esc is Android's Back.

* **Boots are slow on battery.** The first boot took about 7 minutes on battery and 34–48 seconds on mains power on the test PC.
  NovaDroid opts the engine out of Windows power throttling and warns when it detects battery, but cannot remove the effect.
* **Every start is a full Android boot.** Stopping Android is a clean power-off (5–9 s), not a saved snapshot, so there is no
  instant-resume; your apps and data persist, open apps do not.
* **Wheel scrolling is emulated with a drag.** The engine's mouse-wheel event never reaches apps, so one wheel notch becomes a short
  swipe. It scrolls lists and pages, but it is not pixel-precise and zooming with Ctrl+wheel is not supported.
* **Text typed with non-ASCII characters** goes through the clipboard (and overwrites it) because the engine only types ASCII.
* The Windows-side network check can fail on PCs where security software intercepts or aborts connections from unsigned programs. On the test
  PC (a managed corporate laptop) it failed intermittently in earlier runs and passed in the last full run. NovaDroid reports the failure and tells
  you whether Android's own connectivity is fine; it does not try to evade the software.
* **The release is not code-signed**, so Windows SmartScreen and some security products will warn about it. Verify the SHA-256 from the
  release page.
* Folders in cloud-synced locations (OneDrive, Dropbox) or with non-English characters in the path can break the engine. NovaDroid warns at start.
* Only one NovaDroid window can run per folder.

## Not built

* No built-in Android launcher/home replacement, no app store of its own, no Windows shortcuts into individual Android apps.
* No gamepad mapping, macros, screen recording or sharing the screen to other devices.
* No automatic update of NovaDroid or its engine. New Android versions are picked up from Google's list, but one that
  needs a newer engine than this release installs stays hidden until NovaDroid is updated.
* No localisation (English only).
