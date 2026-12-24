; Sortwyn installer (Inno Setup 6). Build: ISCC.exe installer\sortwyn.iss  (after release builds)
; Installs per machine (the index service needs it), sets up the service, and starts the app as
; the signed-in user. Uninstall removes the service, the right-click entries and the service's
; index, and keeps the user's own data (%LOCALAPPDATA%\Sortwyn: history for Undo, notes).

#define AppVer "0.1.0"
#define Bin "..\target\release"

[Setup]
AppId={{6B0E2C1D-5A7F-4C33-9E2B-53D1A7F0C8E4}
AppName=Sortwyn
AppVersion={#AppVer}
AppVerName=Sortwyn {#AppVer}
AppPublisher=XniperBuilds
AppPublisherURL=https://xniperbuilds.com
DefaultDirName={autopf}\Sortwyn
DefaultGroupName=Sortwyn
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir=..\target\installer
OutputBaseFilename=Sortwyn-Setup-{#AppVer}
SetupIconFile=..\brand\sortwyn.ico
UninstallDisplayIcon={app}\sortwyn-app.exe
UninstallDisplayName=Sortwyn
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: "service"; Description: "Instant search of whole drives (installs the read-only Sortwyn Index service)"
Name: "desktopicon"; Description: "Desktop shortcut"; Flags: unchecked

[Files]
Source: "{#Bin}\sortwyn-app.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Bin}\sortwyn-service.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Bin}\sortwyn.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "Sortwyn Guide.html"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Sortwyn"; Filename: "{app}\sortwyn-app.exe"
Name: "{autoprograms}\Sortwyn Guide"; Filename: "{app}\Sortwyn Guide.html"
Name: "{autodesktop}\Sortwyn"; Filename: "{app}\sortwyn-app.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\sortwyn-service.exe"; Parameters: "--install"; Flags: runhidden waituntilterminated; Tasks: service; StatusMsg: "Starting the Sortwyn Index service..."
; as the signed-in user (not the admin token): the app writes its right-click and start-up entries for them
Filename: "{app}\sortwyn-app.exe"; Description: "Open Sortwyn"; Flags: nowait postinstall skipifsilent runasoriginaluser

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/im sortwyn-app.exe /f"; Flags: runhidden; RunOnceId: "StopApp"
Filename: "{app}\sortwyn-service.exe"; Parameters: "--uninstall"; Flags: runhidden waituntilterminated; RunOnceId: "RemoveService"

[Registry]
; written by the app for the user; listed here only so uninstall removes them
Root: HKCU; Subkey: "Software\Classes\Directory\shell\SortwynOrganize"; Flags: uninsdeletekey dontcreatekey
Root: HKCU; Subkey: "Software\Classes\Directory\shell\SortwynSearch"; Flags: uninsdeletekey dontcreatekey
Root: HKCU; Subkey: "Software\Classes\Directory\shell\SortwynDupes"; Flags: uninsdeletekey dontcreatekey
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\SortwynOrganize"; Flags: uninsdeletekey dontcreatekey
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\SortwynSearch"; Flags: uninsdeletekey dontcreatekey
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\SortwynDupes"; Flags: uninsdeletekey dontcreatekey
Root: HKCU; Subkey: "Software\Classes\Drive\shell\SortwynOrganize"; Flags: uninsdeletekey dontcreatekey
Root: HKCU; Subkey: "Software\Classes\Drive\shell\SortwynSearch"; Flags: uninsdeletekey dontcreatekey
Root: HKCU; Subkey: "Software\Classes\Drive\shell\SortwynDupes"; Flags: uninsdeletekey dontcreatekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Sortwyn"; Flags: uninsdeletevalue dontcreatekey

[UninstallDelete]
; the service's own index (rebuilt on a new install); the user's data is left alone
Type: filesandordirs; Name: "{commonappdata}\Sortwyn"
