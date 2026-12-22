; Windows installer for HWGlance. Built by Inno Setup in the GitHub workflow:
;   iscc /DVersion=0.7.0 packaging\windows\hwglance.iss
; A fixed AppId lets each new version replace the old one in place.
#ifndef Version
  #define Version "0.0.0"
#endif

[Setup]
AppId={{3EB4D2A8-00EE-4566-B628-674FFEDB5BCB}
AppName=HWGlance
AppVersion={#Version}
AppVerName=HWGlance {#Version}
AppPublisher=BrewChef
AppPublisherURL=https://github.com/BrewChef/HWGlance
AppSupportURL=https://github.com/BrewChef/HWGlance/issues
DefaultDirName={autopf}\HWGlance
DefaultGroupName=HWGlance
DisableProgramGroupPage=yes
LicenseFile=..\..\LICENSE
OutputDir=..\..\target
OutputBaseFilename=hwglance-{#Version}-setup
SetupIconFile=hwglance.ico
UninstallDisplayIcon={app}\hwglance.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Installs for the current user without asking for administrator rights.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
CloseApplications=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "nb"; MessagesFile: "compiler:Languages\Norwegian.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\release\hwglance.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"

[Icons]
Name: "{autoprograms}\HWGlance"; Filename: "{app}\hwglance.exe"
Name: "{autodesktop}\HWGlance"; Filename: "{app}\hwglance.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\hwglance.exe"; Description: "{cm:LaunchProgram,HWGlance}"; Flags: nowait postinstall skipifsilent
