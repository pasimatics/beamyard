; Inno Setup script for Beamyard (Windows installer).
; Built by .github/workflows/release.yml: iscc /DAppVersion=<ver> /DSourceDir=<dist dir> installer\beamyard.iss

#ifndef AppVersion
  #define AppVersion "0.0.0-dev"
#endif
#ifndef SourceDir
  #define SourceDir "..\dist\Beamyard"
#endif

[Setup]
AppId={{6C2B8E7A-3F1D-4B6E-9A51-7D0C3E2F8B14}
AppName=Beamyard
AppVersion={#AppVersion}
AppPublisher=pasimatics
AppPublisherURL=https://github.com/pasimatics/beamyard
DefaultDirName={autopf}\Beamyard
DefaultGroupName=Beamyard
UninstallDisplayIcon={app}\beamyard.exe
OutputBaseFilename=Beamyard-Setup-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
WizardStyle=modern

[Languages]
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "firewall"; Description: "Allow Art-Net / sACN through the Windows firewall"; GroupDescription: "Network:"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Beamyard"; Filename: "{app}\beamyard.exe"; WorkingDir: "{app}"
Name: "{group}\Beamyard Bridge (web)"; Filename: "{app}\by-bridge.exe"; Parameters: "--web-dir ""{app}\web"""; WorkingDir: "{app}"
Name: "{group}\{cm:UninstallProgram,Beamyard}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Beamyard"; Filename: "{app}\beamyard.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""Beamyard"" dir=in action=allow program=""{app}\beamyard.exe"" enable=yes profile=private,domain"; Flags: runhidden; Tasks: firewall
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""Beamyard Bridge"" dir=in action=allow program=""{app}\by-bridge.exe"" enable=yes profile=private,domain"; Flags: runhidden; Tasks: firewall
Filename: "{app}\beamyard.exe"; Description: "{cm:LaunchProgram,Beamyard}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Beamyard"""; Flags: runhidden; RunOnceId: "fwapp"
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Beamyard Bridge"""; Flags: runhidden; RunOnceId: "fwbridge"
