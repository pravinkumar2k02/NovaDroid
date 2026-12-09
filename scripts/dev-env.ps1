# Dot-source before building:  . .\scripts\dev-env.ps1
# Uses a user-local .NET SDK if there is one, and keeps build output outside the source folder
# (useful when the sources live in a cloud-synced folder).
$local = Join-Path $env:USERPROFILE 'NovaDroidBuild\dotnet'
if (Test-Path (Join-Path $local 'dotnet.exe')) {
    $env:DOTNET_ROOT = $local
    $env:PATH = "$local;$env:PATH"
}
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:DOTNET_NOLOGO = '1'
if (-not $env:NOVADROID_ARTIFACTS) { $env:NOVADROID_ARTIFACTS = Join-Path $env:USERPROFILE 'NovaDroidBuild\artifacts' }
