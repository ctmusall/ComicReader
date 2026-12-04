; Windows installer (Inno Setup 6). Build with build-windows.ps1, or:
;   iscc /DAppVersion=0.4.1 /DSourceDir=..\dist\windows\app installer\PanelPeeper.iss
; Installs per user by default (no admin prompt); the setup dialog offers an all-users install.
; The library database and covers live in %APPDATA%\PanelPeeper and are kept on uninstall.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\dist\windows\app"
#endif

[Setup]
AppId={{6E0B1F3C-2B7A-4C8E-9C51-0D6B3A9F4E21}
AppName=Panel Peeper
AppVersion={#AppVersion}
AppVerName=Panel Peeper {#AppVersion}
AppPublisher=Panel Peeper
DefaultDirName={autopf}\Panel Peeper
DefaultGroupName=Panel Peeper
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist\windows
OutputBaseFilename=PanelPeeper-setup-x64
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\PanelPeeper.exe
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
ChangesAssociations=yes
CloseApplications=yes

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Shortcuts:"
Name: "openwith"; Description: "Offer Panel Peeper in ""Open with"" for comic files (CBZ, CBR, PDF, EPUB)"; GroupDescription: "File types:"

; Leftovers of an upgrade from ComicReader (same AppId, so it installs into the old folder).
[InstallDelete]
Type: files; Name: "{app}\ComicReader.exe"
Type: files; Name: "{autoprograms}\ComicReader.lnk"
Type: files; Name: "{autodesktop}\ComicReader.lnk"

[Files]
Source: "{#SourceDir}\PanelPeeper.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\pdfium.dll"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Panel Peeper"; Filename: "{app}\PanelPeeper.exe"
Name: "{autodesktop}\Panel Peeper"; Filename: "{app}\PanelPeeper.exe"; Tasks: desktopicon

[Registry]
; A ProgID plus OpenWithProgids entries: listed under "Open with" without taking over the default app.
Root: HKA; Subkey: "Software\Classes\PanelPeeper.Comic"; ValueType: string; ValueData: "Comic book"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\PanelPeeper.Comic\DefaultIcon"; ValueType: string; ValueData: "{app}\PanelPeeper.exe,0"; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\PanelPeeper.Comic\shell\open\command"; ValueType: string; ValueData: """{app}\PanelPeeper.exe"" ""%1"""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.cbz\OpenWithProgids"; ValueType: string; ValueName: "PanelPeeper.Comic"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.cbr\OpenWithProgids"; ValueType: string; ValueName: "PanelPeeper.Comic"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "PanelPeeper.Comic"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.epub\OpenWithProgids"; ValueType: string; ValueName: "PanelPeeper.Comic"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
; Drop the "Open with" entries an earlier ComicReader install registered.
Root: HKA; Subkey: "Software\Classes\ComicReader.Comic"; ValueType: none; Flags: deletekey
Root: HKA; Subkey: "Software\Classes\.cbz\OpenWithProgids"; ValueType: none; ValueName: "ComicReader.Comic"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.cbr\OpenWithProgids"; ValueType: none; ValueName: "ComicReader.Comic"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: none; ValueName: "ComicReader.Comic"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.epub\OpenWithProgids"; ValueType: none; ValueName: "ComicReader.Comic"; Flags: deletevalue

[Run]
Filename: "{app}\PanelPeeper.exe"; Description: "Launch Panel Peeper"; Flags: nowait postinstall skipifsilent
; The app's own updater runs this setup with /SILENT /RELAUNCH=1: start the new version when done.
Filename: "{app}\PanelPeeper.exe"; Flags: nowait runasoriginaluser; Check: Relaunch

[Code]
function Relaunch: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;
