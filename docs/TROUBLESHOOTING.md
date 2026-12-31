# Troubleshooting

First stop for any problem: **≡ → Diagnostics** (the menu button at the top right). It runs checks on your PC and the NovaDroid folder, runs
network checks, shows the log, and **Export diagnostics…** writes a zip you can attach to a bug report. The export holds
a system summary, NovaDroid's logs, crash reports and settings; your Windows user name, PC name and profile path are removed, and
there are no screenshots, Android data or credentials in it. Look inside before sharing.

Logs live in `logs/` (NovaDroid log per day, `engine-<instance>.log` for the Android engine, `crashes/` for crash reports).

## NovaDroid.exe will not start

* **"Windows protected your PC" (SmartScreen)**: the release is not code-signed. Compare the zip's SHA-256 with the one in the release
  notes, then *More info → Run anyway*. Security software that blocks unsigned programs may need an exception; NovaDroid does not
  try to avoid antivirus.
* **"NovaDroid is already open from this folder."**: one window per folder. Look in the taskbar or Task Manager.
* **It starts and closes at once**: look in `logs/crashes/` for the newest file.
* **Run from a ZIP viewer**: unzip first; NovaDroid writes into its own folder.

## Setup / download problems

* **"Hardware virtualization is not available"** (Diagnostics): turn on Intel VT-x / AMD-V in the BIOS/UEFI and enable the Windows
  feature *Windows Hypervisor Platform* (Windows Features → tick it → restart). That needs administrator rights, so NovaDroid does
  not do it for you. If another virtualization product holds the hypervisor, close it.
* **Not enough disk space**: the installer states how much it needs. Free space or move the folder to a bigger drive (the folder is
  portable; copy it, then delete the old one).
* **Download fails or stops** ("connection was closed", checksum mismatch): press **Try again**; downloads resume from where they stopped
  and are verified by SHA-1 before unpacking. Corporate proxies and some security software abort long HTTPS downloads from unsigned
  programs. If it keeps failing, download from a different network.
* **"The folder path contains non-English characters / is inside OneDrive"**: move NovaDroid to something like `D:\NovaDroid`.
  Cloud sync of multi-gigabyte disk files can corrupt Android.

## Android will not boot or stays black

* Wait: a first boot can take several minutes on battery power or a busy PC. The overlay shows the real stage and elapsed time.
  Connect the charger; Windows runs processors slower on battery.
* **Failed overlay**: **Try again** first. **Open logs folder** → `engine-<instance>.log` has the engine's own message. If the instance's
  data is damaged, **Reset Android data…** (Settings → Instances) wipes the instance's apps and data and boots fresh.
* **Close memory-hungry programs** or pick the Low preset under Settings → Performance when Windows has little free RAM.
* **Black picture but Android responds**: switch Graphics to Software under Settings → Graphics and restart Android. (Software
  rendering is slower, and has not been exercised by NovaDroid's tests.)
* **Another emulator or Android Studio is running**: NovaDroid uses its own adb server and ports, but two hypervisors competing for
  the same CPU features, or a VPN/security product injecting into processes, can crash the engine. A log line mentioning `netsimd`
  or a crash during network start points to this; NovaDroid then falls back to simulated mobile data and the apps still get internet.

## No internet in Android

* Open **Diagnostics → Run network checks**. It tests Windows and Android separately: if **Windows** fails, the PC itself has no route
  (VPN, proxy, captive portal). If only **Android** fails, try **Settings → Device settings → Network → Simulated mobile data** or set DNS servers (for example
  `1.1.1.1, 8.8.8.8`) and restart Android.
* The Windows HTTPS check can fail where security software aborts connections from unsigned programs. Android's own check is
  independent of it; if Android passes, Android has internet.
* VPN clients that capture all traffic can break the virtual network. Disconnect the VPN to test.

## Input and display

* **Clicks land in the wrong place**: that should not happen; if rotating the screen, wait for the rotation to finish. Report it with
  an exported diagnostics zip.
* **Keys type into Android only while the Android area has focus**; click the screen once.
* **Typed text shows odd characters**: non-ASCII text is pasted through the clipboard; if another program is changing the clipboard at the same moment,
  turn off *Share the clipboard* in Settings → Preferences.
* **WASD moves nothing**: keyboard mapping must be on (the Android screen shows "Keyboard mapping on · F12 to turn off") and Android must be running; the
  markers on the Keyboard mapping page show where taps will land.
* **No sound**: check the per-app volume of NovaDroid in the Windows volume mixer and that Sound output is on for the instance (Settings → Device settings).
  The microphone is off unless you turn it on and confirm.
* **Sound is quiet**: turn Android's own volume up with the volume button on the right. NovaDroid sets it to the highest step
  once, the first time it starts an instance.
* **Sound crackles**: turn the instance's microphone off if you do not need it (Settings → Device settings). With the microphone
  on, the emulator plays the sound itself, and its output breaks up.

## APK install problems

The message after a failed install says why in plain words. The common ones:

* *Unsupported processor architecture*: the app is ARM-only or 32-bit-only. The AOSP image runs x86_64 apps; a Google APIs or Google Play image can also translate
  64-bit ARM apps (**not tested** in this release). 32-bit-only apps are not supported by Android 16 images.
* *Needs a newer Android version*: the APK's minimum API level is higher than the image's.
* *Signature differs from the installed copy*: uninstall the existing app (its data is removed), then install.
* *Not enough storage*: raise the instance's storage under Settings → Device settings, or remove apps.
* *Missing dependencies*: the app needs split APKs (install the whole `.apks`/`.xapk`/`.apkm` bundle instead of one file) or a library the image lacks;
  apps that depend on Google services need a Google APIs or Google Play instance (**not tested**), and some apps refuse emulators altogether.
* *Blocked by verification*, *App is too old*, *A newer version is installed*, *Test-only build*, *Invalid APK*: Android's own reasons, shown with its code in brackets.

## Starting over

* **Reset Android data**: wipes one instance's apps and data, keeps its settings.
* **Backup / restore**: Settings → Instances → *Back up now* / *Restore from a backup…*; backups are in `data/backups/`.
* **Re-download Google's files**: stop Android, delete `runtime/emulator`, `runtime/platform-tools` and/or the image under `android/system-images`,
  and start NovaDroid; the Setup page returns. You will be asked to accept the licence again only if its text changed.
* **Remove NovaDroid completely**: delete the folder. It stored nothing anywhere else (no registry, no services, nothing in your user profile).
