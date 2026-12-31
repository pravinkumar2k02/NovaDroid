#Requires -Version 5.1
<#
 Builds the portable release:  <Out>\NovaDroid-<version>-win-x64-portable.zip  (+ .sha256)
 The zip holds a NovaDroidPortable folder: NovaDroid.exe (one file, nothing to install beside it),
 assets\, empty runtime\ android\ config\ data\ logs\ folders, the licence files and the docs.
 It contains NO Google files: the engine, adb and Android images are downloaded by the user on first run.

 Needs Rust (rustup, MSVC toolchain) and the Visual Studio C++ build tools.
#>
param(
    [string]$Out = (Join-Path (Split-Path -Parent $PSScriptRoot) 'dist')
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot

$manifest = Get-Content (Join-Path $repo 'Cargo.toml') -Raw
if ($manifest -notmatch '(?ms)^\[workspace\.package\][^\[]*?^version\s*=\s*"([^"]+)"') {
    throw 'No version under [workspace.package] in Cargo.toml.'
}
$version = $Matches[1]

$stage = Join-Path $Out 'NovaDroidPortable'
$zip = Join-Path $Out "NovaDroid-$version-win-x64-portable.zip"

# Someone may have run NovaDroid from the staging folder; what it downloaded and created is theirs.
foreach ($used in 'runtime\emulator', 'config\instances.json', 'data\avd') {
    if (Test-Path (Join-Path $stage $used)) {
        throw "$stage has been used to run NovaDroid ($used exists). Move it elsewhere or pass another -Out."
    }
}
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force $Out, $stage | Out-Null
if (Test-Path $zip) { Remove-Item $zip -Force }

Write-Host "Building NovaDroid $version (release, win-x64)..."
$target = Join-Path $repo 'target\package'
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE '.rustup' }
# A static C runtime, so a fresh Windows needs nothing installed; and no paths of this PC inside the program.
$flags = @(
    '-C', 'target-feature=+crt-static',
    "--remap-path-prefix=$repo=/novadroid",
    "--remap-path-prefix=$cargoHome=/cargo",
    "--remap-path-prefix=$rustupHome=/rustup"
)
$previous = $env:CARGO_ENCODED_RUSTFLAGS
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [string][char]0x1f
try {
    # cargo reports progress on stderr, which Windows PowerShell turns into errors when output is redirected.
    $ErrorActionPreference = 'Continue'
    & cargo build --release --locked -p nova-app --manifest-path (Join-Path $repo 'Cargo.toml') --target-dir $target
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
}
finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previous
    $ErrorActionPreference = 'Stop'
}

New-Item -ItemType Directory -Force (Join-Path $stage 'assets') | Out-Null
Copy-Item (Join-Path $target 'release\NovaDroid.exe') $stage
foreach ($asset in 'runtime-manifest.json', 'nova-helper.jar') {
    Copy-Item (Join-Path $repo "assets\$asset") (Join-Path $stage 'assets')
}

# The folders the portable layout expects, so the structure is visible before first run.
foreach ($folder in 'runtime', 'android', 'config', 'data', 'logs') { New-Item -ItemType Directory -Force (Join-Path $stage $folder) | Out-Null }
Copy-Item (Join-Path $repo 'runtime\README.md') (Join-Path $stage 'runtime\README.txt')
Copy-Item (Join-Path $repo 'android\README.md') (Join-Path $stage 'android\README.txt')

foreach ($file in 'README.md', 'BUILD.md', 'LICENSE', 'THIRD-PARTY-NOTICES.md', 'ARCHITECTURE.md') { Copy-Item (Join-Path $repo $file) $stage }
Copy-Item (Join-Path $repo 'docs') (Join-Path $stage 'docs') -Recurse

# --- checks on what is about to be shipped ---
$problems = @()
foreach ($required in 'NovaDroid.exe', 'assets\runtime-manifest.json', 'assets\nova-helper.jar', 'LICENSE', 'THIRD-PARTY-NOTICES.md') {
    if (-not (Test-Path (Join-Path $stage $required))) { $problems += "missing $required" }
}
# No Google binaries, keys, packages of APKs.
Get-ChildItem $stage -Recurse -File | Where-Object { $_.Extension -in '.apk', '.keystore', '.jks', '.img', '.qcow2' -or $_.Name -in 'emulator.exe', 'adb.exe' } |
    ForEach-Object { $problems += "must not ship: $($_.FullName.Substring($stage.Length))" }
# Nothing that identifies the build machine or its user.
$needles = @($env:USERNAME, $env:COMPUTERNAME, $env:USERPROFILE) | Where-Object { $_ -and $_.Length -ge 4 }
$latin1 = [Text.Encoding]::GetEncoding(28591)   # one char per byte, so a byte pattern is a plain string search
$patterns = foreach ($needle in $needles) {
    foreach ($encoding in [Text.Encoding]::UTF8, [Text.Encoding]::Unicode) {
        [pscustomobject]@{ Needle = $needle; Text = $latin1.GetString($encoding.GetBytes($needle)) }
    }
}
foreach ($file in Get-ChildItem $stage -Recurse -File) {
    if ($file.Extension -eq '.zip') { continue }
    $text = $latin1.GetString([IO.File]::ReadAllBytes($file.FullName))
    foreach ($pattern in $patterns) {
        if ($text.IndexOf($pattern.Text, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            $problems += "'$($pattern.Needle)' found in $($file.FullName.Substring($stage.Length))"
        }
    }
    # A fresh Windows does not have the Visual C++ runtime.
    if ($file.Extension -eq '.exe' -and $text.IndexOf('VCRUNTIME140', [StringComparison]::OrdinalIgnoreCase) -ge 0) {
        $problems += "$($file.Name) needs the Visual C++ runtime"
    }
}
if ($problems.Count) { $problems | ForEach-Object { Write-Warning $_ }; throw 'The package failed its checks; not zipped.' }

# Written by hand so entry names use '/', as the zip format requires (some tools mishandle '\').
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::Open($zip, [IO.Compression.ZipArchiveMode]::Create)
try {
    $top = Split-Path -Leaf $stage
    foreach ($item in Get-ChildItem $stage -Recurse) {
        $name = "$top/" + $item.FullName.Substring($stage.Length).TrimStart('\').Replace('\', '/')
        if ($item.PSIsContainer) { $archive.CreateEntry($name + '/') | Out-Null; continue }
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $item.FullName, $name, [IO.Compression.CompressionLevel]::Optimal) | Out-Null
    }
}
finally { $archive.Dispose() }
$hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash  $(Split-Path -Leaf $zip)" | Set-Content "$zip.sha256" -Encoding ascii
Write-Host ("Built {0} ({1:n1} MB)`nSHA-256 {2}" -f $zip, ((Get-Item $zip).Length / 1MB), $hash)
