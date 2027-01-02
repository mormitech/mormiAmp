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
ChangesAssociations=yes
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

[Registry]
; "Open with" support: mormiAmp is offered for every audio type it can play (per user, no default is taken over)
Root: HKCU; Subkey: "Software\Classes\mormiAmp.Audio"; ValueType: string; ValueData: "Audio file"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\mormiAmp.Audio\DefaultIcon"; ValueType: string; ValueData: "{app}\mormiamp.exe,0"
Root: HKCU; Subkey: "Software\Classes\mormiAmp.Audio\shell\open\command"; ValueType: string; ValueData: """{app}\mormiamp.exe"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "mormiAmp"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe\shell\open\command"; ValueType: string; ValueData: """{app}\mormiamp.exe"" ""%1"""
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "mormiAmp"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "A Winamp-style audio player"
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "mormiAmp"; ValueData: "Software\mormiAmp\Capabilities"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.mp3\OpenWithProgids"; ValueType: string; ValueName: "mormiAmp.Audio"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe\SupportedTypes"; ValueType: string; ValueName: ".mp3"; ValueData: ""
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mp3"; ValueData: "mormiAmp.Audio"
Root: HKCU; Subkey: "Software\Classes\.flac\OpenWithProgids"; ValueType: string; ValueName: "mormiAmp.Audio"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe\SupportedTypes"; ValueType: string; ValueName: ".flac"; ValueData: ""
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".flac"; ValueData: "mormiAmp.Audio"
Root: HKCU; Subkey: "Software\Classes\.ogg\OpenWithProgids"; ValueType: string; ValueName: "mormiAmp.Audio"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe\SupportedTypes"; ValueType: string; ValueName: ".ogg"; ValueData: ""
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".ogg"; ValueData: "mormiAmp.Audio"
Root: HKCU; Subkey: "Software\Classes\.oga\OpenWithProgids"; ValueType: string; ValueName: "mormiAmp.Audio"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe\SupportedTypes"; ValueType: string; ValueName: ".oga"; ValueData: ""
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".oga"; ValueData: "mormiAmp.Audio"
Root: HKCU; Subkey: "Software\Classes\.wav\OpenWithProgids"; ValueType: string; ValueName: "mormiAmp.Audio"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe\SupportedTypes"; ValueType: string; ValueName: ".wav"; ValueData: ""
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".wav"; ValueData: "mormiAmp.Audio"
Root: HKCU; Subkey: "Software\Classes\.m4a\OpenWithProgids"; ValueType: string; ValueName: "mormiAmp.Audio"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe\SupportedTypes"; ValueType: string; ValueName: ".m4a"; ValueData: ""
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".m4a"; ValueData: "mormiAmp.Audio"
Root: HKCU; Subkey: "Software\Classes\.aac\OpenWithProgids"; ValueType: string; ValueName: "mormiAmp.Audio"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe\SupportedTypes"; ValueType: string; ValueName: ".aac"; ValueData: ""
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".aac"; ValueData: "mormiAmp.Audio"
Root: HKCU; Subkey: "Software\Classes\.opus\OpenWithProgids"; ValueType: string; ValueName: "mormiAmp.Audio"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe\SupportedTypes"; ValueType: string; ValueName: ".opus"; ValueData: ""
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".opus"; ValueData: "mormiAmp.Audio"
Root: HKCU; Subkey: "Software\Classes\.aif\OpenWithProgids"; ValueType: string; ValueName: "mormiAmp.Audio"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe\SupportedTypes"; ValueType: string; ValueName: ".aif"; ValueData: ""
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".aif"; ValueData: "mormiAmp.Audio"
Root: HKCU; Subkey: "Software\Classes\.aiff\OpenWithProgids"; ValueType: string; ValueName: "mormiAmp.Audio"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe\SupportedTypes"; ValueType: string; ValueName: ".aiff"; ValueData: ""
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".aiff"; ValueData: "mormiAmp.Audio"
Root: HKCU; Subkey: "Software\Classes\.mka\OpenWithProgids"; ValueType: string; ValueName: "mormiAmp.Audio"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe\SupportedTypes"; ValueType: string; ValueName: ".mka"; ValueData: ""
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mka"; ValueData: "mormiAmp.Audio"
Root: HKCU; Subkey: "Software\Classes\.caf\OpenWithProgids"; ValueType: string; ValueName: "mormiAmp.Audio"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\mormiamp.exe\SupportedTypes"; ValueType: string; ValueName: ".caf"; ValueData: ""
Root: HKCU; Subkey: "Software\mormiAmp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".caf"; ValueData: "mormiAmp.Audio"

[Icons]
Name: "{autoprograms}\mormiAmp"; Filename: "{app}\mormiamp.exe"

[Run]
; "Open in mormiAmp" and "Add to mormiAmp playlist" in Explorer's menu, unless turned off in Preferences (src/shell_menu.rs)
Filename: "{app}\mormiamp.exe"; Parameters: "--file-menu on"; Flags: runhidden waituntilterminated
Filename: "{app}\mormiamp.exe"; Description: "Start mormiAmp"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\mormiamp.exe"; Parameters: "--file-menu off"; Flags: runhidden waituntilterminated; RunOnceId: "FileMenu"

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
