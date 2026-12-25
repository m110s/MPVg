; Inno Setup 6 — MPVg for Windows.
; Built by CI (.github/workflows/windows.yml); by hand:
;   iscc /DAppVersion=1.1.1 /DStageDir=<folder with mpvg.exe and bin\> /DOutputDir=<out> mpvg.iss
; StageDir: mpvg.exe, bin\libmpv-2.dll (the app looks there first) and licenses\.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef BuildTag
  #define BuildTag AppVersion
#endif
#ifndef StageDir
  #define StageDir "..\stage"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

[Setup]
AppId={{DCA37F84-B587-47E8-B568-1CFC841B4247}
AppName=MPVg
AppVersion={#AppVersion}
AppVerName=MPVg {#AppVersion}
VersionInfoVersion={#AppVersion}
AppPublisherURL=https://github.com/m110s/MPVg
AppSupportURL=https://github.com/m110s/MPVg/issues
DefaultDirName={autopf}\MPVg
DisableProgramGroupPage=yes
; No administrator needed (LocalAppData\Programs); the dialog also offers installing for all users
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
WizardStyle=modern
SetupIconFile=..\assets\mpvg.ico
UninstallDisplayIcon={app}\mpvg.exe
UninstallDisplayName=MPVg
OutputDir={#OutputDir}
OutputBaseFilename=MPVg-{#BuildTag}-setup
Compression=lzma2/ultra64
SolidCompression=yes
; ISCC is 32-bit: ultra64 in its own process runs out of memory
LZMAUseSeparateProcess=yes
CloseApplications=yes
ChangesAssociations=yes

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "openwith"; Description: "Add MPVg to ""Open with"" for video files"; GroupDescription: "File associations:"

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\MPVg"; Filename: "{app}\mpvg.exe"
Name: "{autodesktop}\MPVg"; Filename: "{app}\mpvg.exe"; Tasks: desktopicon

; Like the Linux install script: listed under "Open with", never made the default app
; (Windows lets the user choose the default player in Settings › Default apps)
[Registry]
Root: HKA; Subkey: "Software\Classes\MPVg.video"; ValueType: string; ValueName: ""; ValueData: "Video"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\MPVg.video\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\mpvg.exe,0"; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\MPVg.video\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\mpvg.exe"" ""%1"""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\mpvg.exe\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\mpvg.exe"" ""%1"""; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\mpvg.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "MPVg"; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.mp4\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.mkv\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.avi\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.webm\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.mov\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.flv\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.wmv\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.m4v\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.ts\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.mpg\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.mpeg\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.3gp\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.ogv\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.m2ts\OpenWithProgids"; ValueType: string; ValueName: "MPVg.video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith

[Run]
Filename: "{app}\mpvg.exe"; Description: "{cm:LaunchProgram,MPVg}"; Flags: nowait postinstall skipifsilent
