# Building NovaDroid from source

You only need this to build or change NovaDroid. People who just want to use it download the portable zip from the Releases page.

## What you need

| For | Needs |
|---|---|
| Building the app and running unit tests | Windows 10/11 x64, **Rust 1.90 or newer** with the MSVC toolchain (the standard [rustup](https://rustup.rs) install, which needs the Visual Studio C++ build tools), internet for crates.io |
| Rebuilding the Android-side helper jar and the test APK (rarely) | JDK 17–21, an Android SDK with build-tools and the `android-36` platform. **Build machine only**; end users need neither. |
| Running the end-to-end tests | The above plus a PC with hardware virtualization (WHPX), ~10 GB free, and the Android SDK licence accepted by the person who runs it (the `setup` step downloads Google's files) |
| Packaging | Windows PowerShell 5.1 (included with Windows) |

Android Studio is **not** required by anything except, optionally, as one way to get the Android SDK for the guest scripts.
No `protoc` is needed: the gRPC definitions are compiled by a Rust library during the build.

## Build

PowerShell, from the repository root:

```powershell
cargo build                               # → target\debug\NovaDroid.exe
cargo run -p nova-app                     # build and start it
```

The build copies `assets\runtime-manifest.json` and `assets\nova-helper.jar` next to the executable. When run from a build output folder,
NovaDroid uses that folder as its portable root, so `runtime\`, `android\`, `data\` etc. are created there (a first run shows the Setup page).
Set `NOVADROID_ROOT` to point it at any other folder; that folder needs the two files in its `assets\` folder.

`cargo clean` deletes the build output, **including** anything downloaded or created by running NovaDroid from it.

## Unit tests

```powershell
cargo test
```

134 tests, a few seconds after the first build. They need no Android, no network and no administrator rights.

## End-to-end tests (real Android)

These boot the real engine several times and take several minutes. They download Google's engine and an image into a throw-away portable folder, so
only run them if you have read and accept Google's SDK licence.

```powershell
.\scripts\build-guest.ps1                         # builds artifacts\guest\nova-testapp.apk (needs JDK + Android SDK); also rebuilds assets\nova-helper.jar
$root = "$PWD\artifacts\e2e\NovaDroidPortable"
New-Item -ItemType Directory -Force "$root\assets" | Out-Null
Copy-Item assets\runtime-manifest.json, assets\nova-helper.jar "$root\assets"
cargo run -p nova-e2e -- $root setup              # once: downloads engine, adb and the default image (accepts the licence on your behalf; use only if you have read it)
cargo run -p nova-e2e -- $root run --apk "$PWD\artifacts\guest\nova-testapp.apk"
cargo run -p nova-e2e -- $root run --apk <apk> --only boot,network,touch   # a subset
```

Results are printed and written to `<root>\data\e2e-results.md`. Every result is PASS or FAIL; nothing is skipped silently.
One check renames the test folder, so close anything that has it open (including a NovaDroid started from it).

## Package the portable release

```powershell
.\scripts\package.ps1                             # → dist\NovaDroid-<version>-win-x64-portable.zip (+ .sha256)
.\scripts\package.ps1 -Out <folder>               # somewhere else
```

The script builds a release `NovaDroid.exe` with the C runtime linked in (so no redistributable is needed) and build-machine paths removed,
assembles the portable folder (`assets\`, empty `runtime\ android\ config\ data\ logs\`, licence and documentation files), checks that no `.apk`,
keystore, disk image, `emulator.exe`/`adb.exe`, or text identifying the build machine (user name, PC name, profile path) is inside, and then zips
it. If a check fails it stops and does not create the zip. It also refuses to replace a staged folder that holds downloaded or user data.

The version comes from `[workspace.package]` in `Cargo.toml`.

## Dependencies

Rust crates (downloaded automatically by cargo, pinned in `Cargo.lock`) and their licences are listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). Google's emulator, platform tools and system images
are **not** build dependencies; they are runtime downloads described in [docs/LICENSING-AND-GOOGLE.md](docs/LICENSING-AND-GOOGLE.md).

To update the pinned Google packages, edit `assets/runtime-manifest.json` (revision, URL, size and SHA-1 come from Google's `repository2-3.xml` / `sys-img2-3.xml` indexes), then run the unit tests (a test validates the manifest's shape)
and the end-to-end suite.

## Project layout

See [README.md](README.md#repository-layout) and [ARCHITECTURE.md](ARCHITECTURE.md).
