#Requires -Version 5.1
<#
 Builds the portable release:  <Out>\NovaDroid-<version>-win-x64-portable.zip  (+ .sha256)
 The zip holds a NovaDroidPortable folder: NovaDroid.exe (self-contained, single file), its native libraries,
 assets\, empty runtime\ android\ config\ data\ logs\ folders, the licence files and the docs.
 It contains NO Google files: the engine, adb and Android images are downloaded by the user on first run.

 Run from the repository root after  . .\scripts\dev-env.ps1   (or with dotnet on the PATH).
#>
param(
    [string]$Out = $(if ($env:NOVADROID_ARTIFACTS) { Join-Path (Split-Path -Parent $env:NOVADROID_ARTIFACTS) 'dist' } else { Join-Path (Split-Path -Parent $PSScriptRoot) 'dist' }),
    [string]$Configuration = 'Release'
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$artifacts = if ($env:NOVADROID_ARTIFACTS) { $env:NOVADROID_ARTIFACTS } else { Join-Path $repo 'artifacts' }

$props = [xml](Get-Content (Join-Path $repo 'Directory.Build.props') -Raw)
$version = $props.Project.PropertyGroup.Version
if (-not $version) { throw 'No <Version> in Directory.Build.props.' }

$publish = Join-Path $artifacts 'publish-win-x64'
$stage = Join-Path $Out 'NovaDroidPortable'
$zip = Join-Path $Out "NovaDroid-$version-win-x64-portable.zip"

foreach ($path in @($publish, $stage)) { if (Test-Path $path) { Remove-Item $path -Recurse -Force } }
New-Item -ItemType Directory -Force $Out, $stage | Out-Null
if (Test-Path $zip) { Remove-Item $zip -Force }

Write-Host "Publishing NovaDroid $version (win-x64, self-contained, single file)..."
$log = Join-Path $artifacts 'publish.log'
& dotnet publish (Join-Path $repo 'src\NovaDroid.App\NovaDroid.App.csproj') -c $Configuration -r win-x64 --self-contained `
    -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=false -p:DebugType=embedded `
    --artifacts-path $artifacts -o $publish -nologo "-flp:logfile=$log;verbosity=minimal" -v q
if ($LASTEXITCODE -ne 0) { throw "dotnet publish failed (see $log)" }

# Application files (leave out loose symbol files).
Get-ChildItem $publish -Recurse -File | Where-Object Extension -ne '.pdb' | ForEach-Object {
    $relative = $_.FullName.Substring($publish.Length).TrimStart('\')
    $target = Join-Path $stage $relative
    New-Item -ItemType Directory -Force (Split-Path -Parent $target) | Out-Null
    Copy-Item $_.FullName $target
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
