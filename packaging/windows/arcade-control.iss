; Per-user Inno Setup 6 on Link's shared include (tasks, PATH shim, receipt, silent parity).
; iscc /DVersion=<workspace-version> /DSource=..\..\target\release packaging\windows\arcade-control.iss
#ifndef Version
  #error Version must be supplied from Cargo.toml
#endif
#ifndef Source
  #define Source "..\..\target\release"
#endif
#define ARCADE_ID "arcade.control"
#define ARCADE_NAME "Arcade Control"
#define ARCADE_VERSION Version
#define ARCADE_EXE "arcade-control.exe"
#define ARCADE_CLI "arcade-control"
#define ARCADE_INSTALLER_ID "{{F06A8EC6-306A-41E9-9857-BA1AC9C223D5}"
#define ARCADE_HOMEPAGE "https://github.com/qa-p1/Arcade-control/tree/main/docs/user"
; The installer adds no login item; Control registers its own (Settings > Start at login) when it first runs.
#define ARCADE_START_AT_LOGIN_DEFAULT 0
#define ARCADE_CUSTOM_EVENTS
#include "arcade.iss"

[Setup]
DisableDirPage=yes
OutputDir=..\..\dist
OutputBaseFilename=Arcade-Control-{#Version}-x64-setup
SetupIconFile=..\..\assets\app-icon\control.ico
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
LicenseFile=..\..\LICENSE-MIT
CloseApplications=yes

[Files]
Source: "{#Source}\arcade-control.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\app-icon\control.ico"; DestDir: "{app}"; DestName: "arcade-control.ico"; Flags: ignoreversion
Source: "..\..\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\docs\user\*"; DestDir: "{app}\docs\user"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
; They carry no hotkeys: Control stays in the tray and holds them itself (RegisterHotKey). `--repair`
; below clears any hotkey an earlier version set here, since Explorer would hold the same chord.
Name: "{userprograms}\Arcade Control\Arcade Control Apps"; Filename: "{app}\arcade-control.exe"; Parameters: "--toggle apps"; AppUserModelID: "dev.arcade.Control"; IconFilename: "{app}\arcade-control.ico"; Flags: uninsneveruninstall
Name: "{userprograms}\Arcade Control\Arcade Control Processes"; Filename: "{app}\arcade-control.exe"; Parameters: "--toggle processes"; AppUserModelID: "dev.arcade.Control"; IconFilename: "{app}\arcade-control.ico"; Flags: uninsneveruninstall

[Run]
Filename: "{app}\arcade-control.exe"; Flags: nowait postinstall skipifsilent; Description: "Open Arcade Control"

[UninstallRun]
Filename: "{app}\arcade-control.exe"; Parameters: "--quit"; Flags: runhidden; RunOnceId: "QuitArcadeControl"

[Code]
function ControlArcadeRoot(Param: String): String;
begin
  Result := GetEnv('ARCADE_HOME');
  if Result = '' then Result := ExpandConstant('{localappdata}\Arcade');
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  ResultCode: Integer;
begin
  if CurStep = ssPostInstall then begin
    ArcadeIntegration(True);
    // After the receipt exists: `--repair` clears old shortcut hotkeys, sets the daily update task and the Link
    // manifest, then exits; it never opens a window.
    Exec(ExpandConstant('{app}\arcade-control.exe'), '--repair', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  end;
end;

// The helper deletes the receipt only when this copy owns it (exit 0); exit 10 leaves a successor's
// receipt in place, so its files are kept too. User data stays (SPEC: uninstall keeps data).
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Receipt: String;
  HadReceipt: Boolean;
  ResultCode: Integer;
begin
  if CurUninstallStep = usUninstall then begin
    Receipt := ControlArcadeRoot('') + '\installs\arcade.control.json';
    HadReceipt := FileExists(Receipt);
    // The daily update check and its task go with the app.
    Exec(ExpandConstant('{sys}\schtasks.exe'), '/Delete /F /TN "Arcade Control updates"', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    ArcadeIntegration(False);
    if HadReceipt and not FileExists(Receipt) then begin
      DeleteFile(ControlArcadeRoot('') + '\apps\arcade.control.json');
      DeleteFile(ExpandConstant('{userprograms}\Arcade Control\Arcade Control Apps.lnk'));
      DeleteFile(ExpandConstant('{userprograms}\Arcade Control\Arcade Control Processes.lnk'));
      RemoveDir(ExpandConstant('{userprograms}\Arcade Control'));
    end;
  end;
end;

function GetCustomSetupExitCode: Integer;
begin
  if ArcadeIntegrationFailed then Result := 1 else Result := 0;
end;
