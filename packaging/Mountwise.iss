#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef WinFspMsi
  #define WinFspMsi "winfsp.msi"
#endif
#ifndef Arch
  #define Arch "x64"
#endif
#if Arch == "arm64"
  #define Src "..\dist\Mountwise-arm64"
  #define Allowed "arm64"
  #define OutName "Mountwise-Setup-arm64"
#else
  #define Src "..\dist\Mountwise"
  #define Allowed "x64compatible"
  #define OutName "Mountwise-Setup"
#endif

[Setup]
AppId=Mountwise
AppName=Mountwise
AppVersion={#AppVersion}
AppVerName=Mountwise {#AppVersion}
AppPublisher=Mountwise
AppPublisherURL=https://github.com/fatih-gh/mountwise
AppSupportURL=https://github.com/fatih-gh/mountwise/issues
AppUpdatesURL=https://github.com/fatih-gh/mountwise/releases
DefaultDirName={localappdata}\Programs\Mountwise
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed={#Allowed}
ArchitecturesInstallIn64BitMode={#Allowed}
OutputDir=..\dist
OutputBaseFilename={#OutName}
SetupIconFile=..\assets\app.ico
UninstallDisplayIcon={app}\Mountwise.exe
UninstallDisplayName=Mountwise
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
AppMutex=Mountwise-SingleInstance
CloseApplications=yes
CloseApplicationsFilter=Mountwise.exe
RestartApplications=no

[Tasks]
Name: "startup"; Description: "Start Mountwise when I sign in to Windows"
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "{#Src}\Mountwise.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Src}\rclone.exe"; DestDir: "{app}"; Flags: onlyifdoesntexist
Source: "{#Src}\setup\{#WinFspMsi}"; DestDir: "{app}\setup"; Flags: ignoreversion
Source: "{#Src}\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs

[InstallDelete]
Type: files; Name: "{app}\setup\winfsp-*.msi"

[Icons]
Name: "{userprograms}\Mountwise"; Filename: "{app}\Mountwise.exe"; Comment: "Mount a cloud drive with rclone, safely"
Name: "{userdesktop}\Mountwise"; Filename: "{app}\Mountwise.exe"; Tasks: desktopicon
Name: "{userstartup}\Mountwise"; Filename: "{app}\Mountwise.exe"; Parameters: "--background"; Tasks: startup

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Uninstall\Mountwise"; ValueType: none; Flags: deletekey dontcreatekey
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\Mountwise.Mountwise"; ValueType: none; Flags: uninsdeletekey dontcreatekey

[Run]
Filename: "msiexec.exe"; Parameters: "/i ""{app}\setup\{#WinFspMsi}"""; Description: "Install the WinFsp driver (needed for the drive letter)"; Flags: postinstall shellexec waituntilterminated; Check: not WinFspInstalled
Filename: "{app}\Mountwise.exe"; Description: "Start Mountwise"; Flags: postinstall nowait skipifsilent
Filename: "{app}\Mountwise.exe"; Flags: nowait; Check: RestartRequested

[Code]
function RestartRequested: Boolean;
begin
  Result := ExpandConstant('{param:restart|0}') = '1';
end;

function WinFspInstalled: Boolean;
var
  Dir: String;
begin
  Result := RegQueryStringValue(HKLM32, 'SOFTWARE\WinFsp', 'InstallDir', Dir) or
            RegQueryStringValue(HKLM64, 'SOFTWARE\WinFsp', 'InstallDir', Dir);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Config, Backup: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    Config := ExpandConstant('{app}\config.json');
    if FileExists(Config) then
    begin
      Backup := ExpandConstant('{localappdata}\Mountwise\config-backup.json');
      ForceDirectories(ExtractFileDir(Backup));
      FileCopy(Config, Backup, False);
      DeleteFile(Config);
    end;
    RemoveDir(ExpandConstant('{app}\setup'));
    RemoveDir(ExpandConstant('{app}'));
  end;
end;
