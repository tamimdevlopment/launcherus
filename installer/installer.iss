[Setup]
AppName=Launcherus
AppVersion={#Version}
DefaultDirName={autopf}\Launcherus
PrivilegesRequired=admin
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Launcherus-{#Tag}-Windows-x64-Setup
[Files]
Source: "..\target\release\launcherus.exe"; DestDir: "{app}"
Source: "..\win-unpacked\*"; DestDir: "{app}\win-unpacked"; Flags: recursesubdirs createallsubdirs
Source: "..\cloudflared.exe"; DestDir: "{app}"
[Dirs]
Name: "{commonappdata}\Launcherus\Games"; Permissions: users-modify
[Icons]
Name: "{autoprograms}\Launcherus"; Filename: "{app}\launcherus.exe"
[Tasks]
Name: startup; Description: "Start Launcherus with Windows"
[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Launcherus"; ValueData: """{app}\launcherus.exe"""; Tasks: startup; Flags: uninsdeletevalue
[Run]
Filename: "{app}\launcherus.exe"; Flags: nowait postinstall
