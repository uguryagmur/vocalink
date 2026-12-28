; The installer, for this user only: no administrator is needed. Built by
; windows\package.ps1, which gives Version and fills dist\VocalInk.

[Setup]
AppId={{6F1B7D0A-52C4-4B8E-9B7C-2B9E3B1C4E77}
AppName=VocalInk
AppVersion={#Version}
AppPublisher=VocalInk
AppPublisherURL=https://github.com/uguryagmur/vocalink
PrivilegesRequired=lowest
DefaultDirName={autopf}\VocalInk
DisableProgramGroupPage=yes
DisableDirPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
LicenseFile=..\LICENSE
SetupIconFile=vocalink.ico
UninstallDisplayIcon={app}\vocalink.exe
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
CloseApplications=yes
; The open app holds this: setup and uninstall ask to close it first.
AppMutex=VocalInk.running
ChangesAssociations=yes
OutputDir=..\dist
OutputBaseFilename=VocalInk-windows-x64-setup

[Tasks]
Name: desktopicon; Description: "Put VocalInk on the desktop"; Flags: unchecked
Name: filetypes; Description: "Offer VocalInk under ""Open with"" for Word, Markdown and text files"

[Files]
Source: "..\dist\VocalInk\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\VocalInk"; Filename: "{app}\vocalink.exe"
Name: "{autodesktop}\VocalInk"; Filename: "{app}\vocalink.exe"; Tasks: desktopicon

; Only offered, never made the program that opens these files by itself.
[Registry]
Root: HKA; Subkey: "Software\Classes\VocalInk.Document"; ValueType: string; ValueData: "Document"; Flags: uninsdeletekey; Tasks: filetypes
Root: HKA; Subkey: "Software\Classes\VocalInk.Document\DefaultIcon"; ValueType: string; ValueData: "{app}\vocalink.exe,0"; Tasks: filetypes
Root: HKA; Subkey: "Software\Classes\VocalInk.Document\shell\open\command"; ValueType: string; ValueData: """{app}\vocalink.exe"" ""%1"""; Tasks: filetypes
#define Offer(str Ext) \
  'Root: HKA; Subkey: "Software\Classes\.' + Ext + '\OpenWithProgids"; ValueType: string; ValueName: "VocalInk.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: filetypes'
#emit Offer("docx")
#emit Offer("md")
#emit Offer("markdown")
#emit Offer("mdown")
#emit Offer("txt")
#emit Offer("text")
#emit Offer("tex")
#emit Offer("org")
#emit Offer("rst")
#emit Offer("adoc")
#emit Offer("fountain")
#emit Offer("srt")
#emit Offer("vtt")

[Run]
Filename: "{app}\vocalink.exe"; Description: "Open VocalInk"; Flags: nowait postinstall skipifsilent

; What the window and the log left behind. The documents in the user's folder
; and the downloaded models are never touched.
[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\VocalInk\window"
Type: files; Name: "{localappdata}\VocalInk\VocalInk.log"
