#Requires -Version 5.1
<#
 Builds the Android-side pieces. Needs an Android SDK (build-tools and a platform) and a JDK 17-21
 on the BUILD machine only; end users need neither.
   assets\nova-helper.jar        small helper used by the app (committed to the repository)
   <out>\nova-testapp.apk        test target for the end-to-end checks (not committed)
#>
param(
    [string]$Sdk = $(if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { Join-Path $env:LOCALAPPDATA 'Android\Sdk' }),
    [string]$Jdk = $env:NOVADROID_JDK,
    [string]$Out
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
if (-not $Out) { $Out = Join-Path $repo 'artifacts\guest' }

if (-not $Jdk) {
    $Jdk = Get-ChildItem (Join-Path $env:USERPROFILE '.jdks') -Directory -ErrorAction SilentlyContinue |
        Where-Object Name -Match '(17|21)' | Select-Object -First 1 -ExpandProperty FullName
}
if (-not $Jdk) { $Jdk = $env:JAVA_HOME }
if (-not $Jdk) { throw 'Set NOVADROID_JDK or JAVA_HOME to a JDK 17-21.' }

$buildTools = Get-ChildItem (Join-Path $Sdk 'build-tools') -Directory | Sort-Object Name | Select-Object -Last 1 -ExpandProperty FullName
$platform = Join-Path $Sdk 'platforms\android-36\android.jar'
if (-not (Test-Path $platform)) { throw "Missing $platform" }
$env:JAVA_HOME = $Jdk
$javac = Join-Path $Jdk 'bin\javac.exe'
$keytool = Join-Path $Jdk 'bin\keytool.exe'

function Invoke-Checked([string]$tool, [string[]]$arguments) {
    & $tool @arguments
    if ($LASTEXITCODE -ne 0) { throw "$(Split-Path -Leaf $tool) failed with exit code $LASTEXITCODE" }
}

function New-CleanDirectory([string]$path) {
    if (Test-Path $path) { Remove-Item $path -Recurse -Force }
    New-Item -ItemType Directory -Force $path | Out-Null
}

# --- helper jar ---
$work = Join-Path $Out 'helper'
New-CleanDirectory (Join-Path $work 'classes')
Invoke-Checked $javac @('-nowarn', '--release', '8', '-classpath', $platform, '-d', (Join-Path $work 'classes'),
    (Join-Path $repo 'src\guest\helper\com\novadroid\helper\NovaHelper.java'))
$classes = Get-ChildItem (Join-Path $work 'classes') -Recurse -Filter *.class | ForEach-Object FullName
$jar = Join-Path $repo 'assets\nova-helper.jar'
Invoke-Checked (Join-Path $buildTools 'd8.bat') (@('--release', '--min-api', '26', '--lib', $platform, '--output', $jar) + $classes)
Write-Host "built $jar ($((Get-Item $jar).Length) bytes)"

# --- test app ---
$work = Join-Path $Out 'testapp'
New-CleanDirectory (Join-Path $work 'classes')
$app = Join-Path $repo 'tests\testapp'
Invoke-Checked $javac @('-nowarn', '--release', '8', '-classpath', $platform, '-d', (Join-Path $work 'classes'),
    (Join-Path $app 'java\com\novadroid\testapp\MainActivity.java'))
$classes = Get-ChildItem (Join-Path $work 'classes') -Recurse -Filter *.class | ForEach-Object FullName
Invoke-Checked (Join-Path $buildTools 'd8.bat') (@('--min-api', '26', '--lib', $platform, '--output', $work) + $classes)
$unsigned = Join-Path $work 'unsigned.apk'
Invoke-Checked (Join-Path $buildTools 'aapt2.exe') @('link', '-I', $platform, '--manifest', (Join-Path $app 'AndroidManifest.xml'), '-o', $unsigned)
Invoke-Checked (Join-Path $Jdk 'bin\jar.exe') @('--update', '--file', $unsigned, '-C', $work, 'classes.dex')
$aligned = Join-Path $work 'aligned.apk'
Invoke-Checked (Join-Path $buildTools 'zipalign.exe') @('-f', '4', $unsigned, $aligned)
$keystore = Join-Path $Out 'throwaway-test.keystore'
if (-not (Test-Path $keystore)) {
    # A key made only for this test app; it signs nothing that is distributed.
    Invoke-Checked $keytool @('-genkeypair', '-keystore', $keystore, '-storepass', 'testtest', '-keypass', 'testtest',
        '-alias', 'test', '-keyalg', 'RSA', '-keysize', '2048', '-validity', '30', '-dname', 'CN=NovaDroid Test')
}
$apk = Join-Path $Out 'nova-testapp.apk'
Invoke-Checked (Join-Path $buildTools 'apksigner.bat') @('sign', '--ks', $keystore, '--ks-pass', 'pass:testtest', '--out', $apk, $aligned)
Write-Host "built $apk ($((Get-Item $apk).Length) bytes)"
