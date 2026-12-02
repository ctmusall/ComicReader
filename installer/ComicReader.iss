; Windows installer (Inno Setup 6). Build with build-windows.ps1, or:
;   iscc /DAppVersion=0.4.1 /DSourceDir=..\dist\windows\app installer\ComicReader.iss
; Installs per user by default (no admin prompt); the setup dialog offers an all-users install.
; The library database and covers live in %APPDATA%\ComicReader and are kept on uninstall.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\dist\windows\app"
#endif

[Setup]
AppId={{6E0B1F3C-2B7A-4C8E-9C51-0D6B3A9F4E21}
AppName=ComicReader
AppVersion={#AppVersion}
AppVerName=ComicReader {#AppVersion}
AppPublisher=ComicReader
DefaultDirName={autopf}\ComicReader
DefaultGroupName=ComicReader
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist\windows
OutputBaseFilename=ComicReader-setup-x64
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\ComicReader.exe
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
ChangesAssociations=yes
CloseApplications=yes

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Shortcuts:"
Name: "openwith"; Description: "Offer ComicReader in ""Open with"" for comic files (CBZ, CBR, PDF, EPUB)"; GroupDescription: "File types:"

[Files]
Source: "{#SourceDir}\ComicReader.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\pdfium.dll"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\ComicReader"; Filename: "{app}\ComicReader.exe"
Name: "{autodesktop}\ComicReader"; Filename: "{app}\ComicReader.exe"; Tasks: desktopicon

[Registry]
; A ProgID plus OpenWithProgids entries: listed under "Open with" without taking over the default app.
Root: HKA; Subkey: "Software\Classes\ComicReader.Comic"; ValueType: string; ValueData: "Comic book"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\ComicReader.Comic\DefaultIcon"; ValueType: string; ValueData: "{app}\ComicReader.exe,0"; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\ComicReader.Comic\shell\open\command"; ValueType: string; ValueData: """{app}\ComicReader.exe"" ""%1"""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.cbz\OpenWithProgids"; ValueType: string; ValueName: "ComicReader.Comic"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.cbr\OpenWithProgids"; ValueType: string; ValueName: "ComicReader.Comic"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "ComicReader.Comic"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.epub\OpenWithProgids"; ValueType: string; ValueName: "ComicReader.Comic"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith

[Run]
Filename: "{app}\ComicReader.exe"; Description: "Launch ComicReader"; Flags: nowait postinstall skipifsilent
