# Upgrade path on the ephemeral CI account, never the owner's PC: install the earlier installer silently, give it
# user settings, install the new one over it the way Arcade Tools does, and check the version, location and settings.
param([Parameter(Mandatory)][string]$Previous, [Parameter(Mandatory)][string]$New)
$ErrorActionPreference = 'Stop'
$root = Join-Path $env:RUNNER_TEMP ('control-upgrade-' + [guid]::NewGuid())
$env:ARCADE_HOME = Join-Path $root 'arcade'
New-Item -ItemType Directory -Force $root | Out-Null
function Install($setup) {
    $p = Start-Process $setup -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "$setup exited $($p.ExitCode)" }
    Get-Content (Join-Path $env:ARCADE_HOME 'installs\arcade.control.json') -Raw | ConvertFrom-Json
}
try {
    $first = Install $Previous
    $settings = Join-Path $env:APPDATA 'Arcade\Control\settings.json'
    New-Item -ItemType Directory -Force (Split-Path $settings) | Out-Null
    '{"schema":1,"theme":"light","keepReady":true,"protectedAdd":["my-tool"]}' | Set-Content -Encoding utf8 $settings
    $second = Install $New
    $versionOut = (& $second.path --version | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) { throw "--version exited $LASTEXITCODE" }
    $expected = ($versionOut -split '\s+')[-1]
    if ($second.version -ne $expected) { throw "receipt says $($second.version), the program $expected" }
    if ($second.path -ne $first.path) { throw "moved from $($first.path) to $($second.path)" }
    $kept = Get-Content $settings -Raw | ConvertFrom-Json
    if ($kept.theme -ne 'light' -or -not $kept.keepReady -or -not ($kept.protectedAdd -contains 'my-tool')) { throw "settings lost: $(Get-Content $settings -Raw)" }
    $folder = Join-Path ([Environment]::GetFolderPath('Programs')) 'Arcade Control'
    if (@(Get-ChildItem $folder -Filter *.lnk).Count -lt 2) { throw 'Start menu shortcuts missing after the upgrade' }
    $p = Start-Process $second.integration.uninstaller -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "uninstall exited $($p.ExitCode)" }
    $global:LASTEXITCODE = 0
    Write-Output "Windows upgrade $($first.version) -> $($second.version): same location, settings and shortcuts kept"
} finally {
    Remove-Item -Recurse -Force $root, (Join-Path $env:APPDATA 'Arcade\Control') -ErrorAction SilentlyContinue
}
