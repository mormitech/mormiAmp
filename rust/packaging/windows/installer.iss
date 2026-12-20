; Inno Setup script for mormiAmp. Per-user install (no admin rights), adds a Start menu entry, no startup entry.
; Silent install:  mormiAmp-setup-<version>-windows-x64.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
; CI replaces __VERSION__ and compiles it (see .github/workflows/rust.yml).
[Setup]
AppId={{7E2D4B90-1C65-4A3F-9B8E-2F6A0D5C1E73}
AppName=mormiAmp
AppVersion=__VERSION__
AppPublisher=mormitech
AppPublisherURL=https://github.com/mormitech/mormiAmp
AppSupportURL=https://github.com/mormitech/mormiAmp/issues
DefaultDirName={autopf}\mormiAmp
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=mormiAmp-setup-__VERSION__-windows-x64
UninstallDisplayName=mormiAmp
UninstallDisplayIcon={app}\mormiamp.exe
Compression=lzma2
SolidCompression=yes

[Files]
Source: "..\..\target\release\mormiamp.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\mormiAmp"; Filename: "{app}\mormiamp.exe"

[Run]
Filename: "{app}\mormiamp.exe"; Description: "Start mormiAmp"; Flags: nowait postinstall skipifsilent

[Code]
// taskkill returns before Windows has released the file of the killed process, so wait a moment before the installer
// replaces or deletes it.
procedure StopMormiamp;
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM mormiamp.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(1500);
end;

// An upgrade replaces a file that may be in use, so close the running app first.
procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then StopMormiamp;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then StopMormiamp;
end;
