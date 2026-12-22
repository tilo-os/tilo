#define MyAppName "Tilo Installer"
#define MyAppPublisher "Tilo Project"
#define MyAppExeName "tilo-imager.exe"
#define ReviewKey "Software\Classes\SystemFileAssociations\.zst\shell\Tilo.ReviewImage"
#ifndef MyVersion
  #error MyVersion must be supplied by the package builder
#endif
#ifndef MyOut
  #define MyOut "dist/tilo-imager"
#endif

#ifndef MyArch
  #define MyArch "x86_64"
#endif
#ifndef MyInstallerArch
  #define MyInstallerArch "x64compatible"
#endif
#ifndef MyBundle
  #error MyBundle must be the absolute path to the verified package directory
#endif

[Setup]
AppId={{A47B49F8-4B63-4CE8-886D-3C124393028C}
AppName={#MyAppName}
AppVersion={#MyVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={localappdata}\Programs\Tilo Imager
DefaultGroupName=Tilo
OutputDir={#MyOut}
OutputBaseFilename=tilo-imager-setup-windows-{#MyArch}
Compression=lzma2/max
SolidCompression=yes
ArchitecturesAllowed={#MyInstallerArch}
ArchitecturesInstallIn64BitMode={#MyInstallerArch}
PrivilegesRequired=lowest
ChangesAssociations=yes
WizardStyle=modern
UninstallDisplayIcon={app}\{#MyAppExeName}

[Files]
Source: "{#MyBundle}\tilo-imager.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#MyBundle}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#MyBundle}\Start-Tilo-Imager.ps1"; DestDir: "{app}"; Flags: ignoreversion

[Registry]
; Offer review for a single disk archive. Leave the user's default extractor alone.
Root: HKCU; Subkey: "{#ReviewKey}"; ValueType: string; ValueData: "Review with {#MyAppName}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "{#ReviewKey}"; ValueType: string; ValueName: "AppliesTo"; ValueData: "System.FileName:~>"".img.zst"""
Root: HKCU; Subkey: "{#ReviewKey}"; ValueType: string; ValueName: "MultiSelectModel"; ValueData: "Single"
Root: HKCU; Subkey: "{#ReviewKey}"; ValueType: string; ValueName: "NeverDefault"; ValueData: ""
Root: HKCU; Subkey: "{#ReviewKey}"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\{#MyAppExeName}"",0"
Root: HKCU; Subkey: "{#ReviewKey}\command"; ValueType: string; ValueData: """{app}\{#MyAppExeName}"" ""%1"""

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Launch {#MyAppName}"; Flags: nowait postinstall skipifsilent
