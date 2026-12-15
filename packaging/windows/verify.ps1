# Real silent Inno path on the ephemeral CI account, never the owner's PC.
$ErrorActionPreference = 'Stop'
$root = Join-Path $env:RUNNER_TEMP ('control-install-' + [guid]::NewGuid())
$env:ARCADE_HOME = Join-Path $root 'arcade'
New-Item -ItemType Directory -Force $root | Out-Null
$setup = (Get-ChildItem dist\*setup.exe | Select-Object -First 1).FullName
try {
    $process = Start-Process $setup -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "Inno install exited $($process.ExitCode)" }
    $receiptFile = Join-Path $env:ARCADE_HOME 'installs\arcade.control.json'
    $receipt = Get-Content $receiptFile -Raw | ConvertFrom-Json
    if ($receipt.method -ne 'windows-installer' -or $receipt.managedBy -ne 'self') { throw 'Wrong receipt metadata' }
    if (!(Test-Path $receipt.path) -or !(Test-Path $receipt.integration.cli) -or !(Test-Path $receipt.integration.desktopEntry)) { throw 'Missing integration' }
    if ($receipt.integration.autostart) { throw 'Control is on demand: nothing starts at login by default' }
    if ($receipt.path -ne (Join-Path $env:LOCALAPPDATA 'Programs\Arcade Control\arcade-control.exe')) { throw 'Wrong per-user install location' }
    if (Get-Process arcade-control -ErrorAction SilentlyContinue) { throw 'Silent install launched Control' }
    $folder = Join-Path ([Environment]::GetFolderPath('Programs')) 'Arcade Control'
    $shell = New-Object -ComObject WScript.Shell
    foreach ($name in 'Arcade Control Apps', 'Arcade Control Processes') {
        $lnk = Join-Path $folder "$name.lnk"
        if (!(Test-Path $lnk)) { throw "Install did not create $name" }
        # 1.1.0: the tray-resident Control holds the hotkeys (RegisterHotKey); `--repair` clears any
        # Start-menu hotkey an earlier version set, since Explorer would hold the same chord.
        if ($shell.CreateShortcut($lnk).Hotkey) {
            & $receipt.path --repair 2>&1 | Write-Output
            throw "$name still carries a Start-menu hotkey"
        }
    }
    schtasks /Query /TN 'Arcade Control updates' | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Install did not create the daily update task' }
    $versionOut = (& $receipt.path --version | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or -not $versionOut) { throw "--version failed (exit $LASTEXITCODE, output '$versionOut')" }
    Write-Output $versionOut
    $process = Start-Process $receipt.integration.uninstaller -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "Inno uninstall exited $($process.ExitCode)" }
    if (Test-Path $receipt.path) { throw 'Uninstall kept the installed executable' }
    if (Test-Path $receiptFile) { throw 'Uninstall kept the receipt' }
    if (Test-Path $receipt.integration.cli) { throw 'Uninstall kept the CLI shim' }
    if (Test-Path $folder) { throw 'Uninstall kept the Start menu folder' }
    schtasks /Query /TN 'Arcade Control updates' 2>$null | Out-Null
    if ($LASTEXITCODE -eq 0) { throw 'Uninstall kept the update task' }
    $global:LASTEXITCODE = 0
    Write-Output 'Windows silent installer: receipt, per-user files, shortcuts without Explorer hotkeys, update task, no launch and uninstall passed'
} finally {
    Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue
}
