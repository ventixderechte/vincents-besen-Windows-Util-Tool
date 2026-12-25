; Setup for Vincents Besen. Build it with tools\Build-Setup.ps1, it needs Inno Setup 7.
#define Exe "..\target\publish\release\vincents-besen.exe"
#define Version GetVersionNumbersString(Exe)

[Setup]
; Identifies the program in Windows. Never change it, otherwise updates install a second copy.
AppId={{FE3D7095-17FB-48BC-A5B8-F569865837FD}
AppName=Vincents Besen
AppVersion={#Version}
AppPublisher=ventixderechte
AppPublisherURL=https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool
VersionInfoVersion={#Version}
; The areas with administrator rights only work if no normal program can change the file.
PrivilegesRequired=admin
DefaultDirName={autopf}\Vincents Besen
DisableDirPage=yes
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
ShowLanguageDialog=auto
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\vincents-besen.exe
OutputDir=..\target\setup
OutputBaseFilename=Vincents-Besen-Setup

[Languages]
; The first one is used if Windows speaks another language.
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Vincents Besen"; Filename: "{app}\vincents-besen.exe"
Name: "{autodesktop}\Vincents Besen"; Filename: "{app}\vincents-besen.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\vincents-besen.exe"; Description: "{cm:LaunchProgram,Vincents Besen}"; Flags: postinstall nowait skipifsilent
