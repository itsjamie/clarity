; Built by package.ps1. The stable, development and unsigned installers
; each upgrade their own installation. Nothing requires elevation.
#ifdef Development
  #define AppId "ClarityShare.Desktop.Development"
  #define Product "Clarity Share (Development)"
#elif defined(Unsigned)
  #define AppId "ClarityShare.Desktop.Unsigned"
  #define Product "Clarity Share (Unsigned)"
#else
  #define AppId "ClarityShare.Desktop"
  #define Product "Clarity Share"
#endif

[Setup]
AppId={#AppId}
AppName={#Product}
AppVersion={#Version}
AppPublisher=Clarity Share
VersionInfoVersion={#Version}
VersionInfoProductName={#Product}
VersionInfoDescription={#Product} x64 Setup
DefaultDirName={localappdata}\Programs\{#Product}
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.18362
WizardStyle=modern
DisableDirPage=yes
DisableProgramGroupPage=yes
SetupIconFile={#Icon}
UninstallDisplayIcon={app}\bin\clarity-gui.exe
ChangesAssociations=yes
CloseApplications=yes
RestartApplications=no
Compression=lzma2
SolidCompression=yes
#ifndef Unsigned
SignTool=clarity
SignedUninstaller=yes
#endif

[Files]
Source: "{#Payload}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{userprograms}\{#Product}"; Filename: "{app}\bin\clarity-launcher.exe"; WorkingDir: "{app}\bin"; IconFilename: "{app}\bin\clarity-gui.exe"; AppUserModelID: "{#AppId}"

[Registry]
Root: HKCU; Subkey: "Software\ClarityShare\Installations\{#AppId}"; ValueType: string; ValueName: "Bin"; ValueData: "{app}\bin"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\{#AppId}"; ValueType: string; ValueName: "DisplayName"; ValueData: "{#Product}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\{#AppId}"; ValueType: string; ValueName: "IconUri"; ValueData: "{app}\bin\clarity-gui.exe"
Root: HKCU; Subkey: "Software\Classes\clarity-share"; ValueType: string; ValueData: "URL:Clarity Share"; Check: CanRegisterLinks
Root: HKCU; Subkey: "Software\Classes\clarity-share"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Check: CanRegisterLinks
Root: HKCU; Subkey: "Software\Classes\clarity-share\shell\open\command"; ValueType: string; ValueData: """{app}\bin\clarity-launcher.exe"" ""%1"""; Check: CanRegisterLinks

[Run]
Filename: "{app}\bin\clarity-launcher.exe"; WorkingDir: "{app}\bin"; Description: "Open {#Product}"; Flags: nowait postinstall skipifsilent

[Code]
const
  Links = 'Software\Classes\clarity-share';
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

#include "profile.iss"

function CanRegisterLinks: Boolean;
var
  Cmd: String;
begin
  Result := not RegQueryStringValue(HKCU, Links + '\shell\open\command', '', Cmd)
    or (Cmd = ExpandConstant('"{app}\bin\clarity-launcher.exe" "%1"'));
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Cmd: String;
begin
  if Step <> usUninstall then exit;
  if RegQueryStringValue(HKCU, RunKey, '{#AppId}', Cmd)
    and (Cmd = ExpandConstant('"{app}\bin\clarity-launcher.exe" --background')) then
    RegDeleteValue(HKCU, RunKey, '{#AppId}');
  if RegQueryStringValue(HKCU, Links + '\shell\open\command', '', Cmd)
    and (Cmd = ExpandConstant('"{app}\bin\clarity-launcher.exe" "%1"')) then
  begin
    RegDeleteValue(HKCU, Links + '\shell\open\command', '');
    RegDeleteKeyIfEmpty(HKCU, Links + '\shell\open\command');
    RegDeleteKeyIfEmpty(HKCU, Links + '\shell\open');
    RegDeleteKeyIfEmpty(HKCU, Links + '\shell');
    RegDeleteValue(HKCU, Links, 'URL Protocol');
    RegDeleteValue(HKCU, Links, '');
    RegDeleteKeyIfEmpty(HKCU, Links);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Previous: String;
  Installed, Incoming: Int64;
begin
  Result := '';
  if RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#AppId}_is1',
       'DisplayVersion', Previous) then
  begin
    if not StrToVersion(Previous, Installed) or not StrToVersion('{#Version}', Incoming)
      or (ComparePackedVersion(Installed, Incoming) > 0) then
      Result := 'A newer version of {#Product} is already installed.';
    exit;
  end;
  if (GetEnv('CLARITY_CONFIG_DIR') = '') and (GetEnv('XDG_CONFIG_HOME') = '') then
    Result := MigrateProfile(ExpandConstant('{localappdata}'));
end;
