# Building NovaDroid from source

You only need this to build or change NovaDroid. People who just want to use it download the portable zip from the Releases page.

## What you need

| For | Needs |
|---|---|
| Building the app and running unit tests | Windows 10/11 x64, **.NET SDK 10.0.100 or newer** (see `global.json`; `rollForward: latestFeature`), internet for NuGet |
| Rebuilding the Android-side helper jar and the test APK (rarely) | JDK 17–21, an Android SDK with build-tools and the `android-36` platform. **Build machine only**; end users need neither. |
| Running the end-to-end tests | The above plus a PC with hardware virtualization (WHPX), ~10 GB free, and the Android SDK licence accepted by the person who runs it (the `setup` step downloads Google's files) |
| Packaging | Windows PowerShell 5.1 (included with Windows) |

Android Studio is **not** required by anything except, optionally, as one way to get the Android SDK for the guest scripts.

## Build

PowerShell, from the repository root:

```powershell
. .\scripts\dev-env.ps1                 # optional: use a user-local .NET SDK and keep build output out of the source folder
dotnet build NovaDroid.slnx --artifacts-path $env:NOVADROID_ARTIFACTS
& "$env:NOVADROID_ARTIFACTS\bin\NovaDroid.App\debug\NovaDroid.exe"
```

`dev-env.ps1` does three things: if `%USERPROFILE%\NovaDroidBuild\dotnet\dotnet.exe` exists it puts it first on `PATH` (and sets `DOTNET_ROOT`, which the test
executables need); it turns off .NET CLI telemetry; and it sets `NOVADROID_ARTIFACTS` (default `%USERPROFILE%\NovaDroidBuild\artifacts`). Building with
`--artifacts-path` keeps `bin/` and `obj/` out of a cloud-synced source folder. You can build without it; output then goes next to each project (ignored by git).

When run from a build output folder, NovaDroid uses that folder as its portable root, so `runtime/`, `android/`, `data/` etc. are created next to the
executable (a first run there shows the Setup page). Set `NOVADROID_ROOT` to point it at any other folder (the end-to-end tests do this); that folder needs
`assets\runtime-manifest.json` and `assets\nova-helper.jar` copied in first (build output folders already have them).

## Unit tests

```powershell
dotnet build tests\NovaDroid.Core.Tests --artifacts-path $env:NOVADROID_ARTIFACTS -nologo
& "$env:NOVADROID_ARTIFACTS\bin\NovaDroid.Core.Tests\debug\NovaDroid.Core.Tests.exe" -noColor
```

175 tests, about 2 seconds. They need no Android, no network and no administrator rights. (xunit v3 test projects are executables.)

## End-to-end tests (real Android)

These boot the real engine several times and took about 10 minutes for the full suite on the test PC. They download Google's engine and an image into a throw-away portable folder, so
only run them if you have read and accept Google's SDK licence.

```powershell
.\scripts\build-guest.ps1                         # builds %USERPROFILE%\NovaDroidBuild\guest\nova-testapp.apk (needs JDK + Android SDK); also rebuilds assets\nova-helper.jar
$root = "$env:USERPROFILE\NovaDroidBuild\e2e\NovaDroidPortable"
New-Item -ItemType Directory -Force "$root\assets" | Out-Null
Copy-Item assets\runtime-manifest.json, assets\nova-helper.jar "$root\assets"
$e2e = "$env:NOVADROID_ARTIFACTS\bin\NovaDroid.E2E\debug\NovaDroid.E2E.exe"
& $e2e $root setup                                # once: downloads engine, adb and the default image (accepts the licence on your behalf; use only if you have read it)
& $e2e $root run --apk "$env:USERPROFILE\NovaDroidBuild\guest\nova-testapp.apk"
& $e2e $root run --apk ... --only boot,network,touch   # a subset
```

Results are printed and written to `<root>\data\e2e-results.md`. Every result is PASS or FAIL; nothing is skipped silently.

## Package the portable release

```powershell
. .\scripts\dev-env.ps1
.\scripts\package.ps1                             # → <NovaDroidBuild>\dist\NovaDroid-<version>-win-x64-portable.zip (+ .sha256)
```

The script publishes a self-contained single-file `NovaDroid.exe` (win-x64), assembles the portable folder (`assets\`, empty `runtime\ android\ config\ data\ logs\`,
licence and documentation files), checks that no `.apk`, keystore, disk image, `emulator.exe`/`adb.exe`, or text identifying the build machine (user name, PC name, profile
path) is inside, and then zips it. If a check fails it stops and does not create the zip.

The version comes from `Directory.Build.props`.

## Dependencies

NuGet packages (restored automatically) and their licences are listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). Google's emulator, platform tools and system images
are **not** build dependencies; they are runtime downloads described in [docs/LICENSING-AND-GOOGLE.md](docs/LICENSING-AND-GOOGLE.md).

To update the pinned Google packages, edit `assets/runtime-manifest.json` (revision, URL, size and SHA-1 come from Google's `repository2-3.xml` / `sys-img2-3.xml` indexes), then run the unit tests (a test validates the manifest's shape)
and the end-to-end suite.

## Project layout

See [README.md](README.md#repository-layout) and [ARCHITECTURE.md](ARCHITECTURE.md).
