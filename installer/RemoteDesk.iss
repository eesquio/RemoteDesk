; Instalador do RemoteDesk (Inno Setup 6).
; Gerado por scripts\build-release.ps1, que define AppVersion e SourceDir.
;
; - Instala só para o usuário atual (não pede administrador).
; - Não cria regra de firewall nem inicia com o Windows.
; - A desinstalação PRESERVA identidade e autorizações em
;   %LOCALAPPDATA%\RemoteDesk.

#ifndef AppVersion
  #error Defina /DAppVersion=x.y.z
#endif
#ifndef SourceDir
  #error Defina /DSourceDir=<pasta com o aplicativo>
#endif

[Setup]
AppId={{B7E3A1C4-5D2F-4E8A-9C61-2F4B8D0A7E35}
AppName=RemoteDesk
AppVersion={#AppVersion}
AppVerName=RemoteDesk {#AppVersion}
AppPublisher=RemoteDesk
AppPublisherURL=https://github.com/eesquio/RemoteDesk
DefaultDirName={autopf}\RemoteDesk
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
LicenseFile=..\LICENSE
OutputBaseFilename=RemoteDesk-Setup
SetupIconFile=..\apps\remotedesk\windows\runner\resources\app_icon.ico
UninstallDisplayIcon={app}\remotedesk.exe
UninstallDisplayName=RemoteDesk
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
VersionInfoVersion={#AppVersion}

[Languages]
Name: "ptbr"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\RemoteDesk"; Filename: "{app}\remotedesk.exe"
Name: "{autodesktop}\RemoteDesk"; Filename: "{app}\remotedesk.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\remotedesk.exe"; Description: "{cm:LaunchProgram,RemoteDesk}"; Flags: nowait postinstall skipifsilent
