#ifndef AppVersion
  #define AppVersion "1.1.0"
#endif
#ifndef AppArch
  #define AppArch "x64"
#endif
#ifndef SourceExe
  #define SourceExe "..\dist\QuillDock-" + AppArch + ".exe"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

[Setup]
AppId={{8F5E3F24-6E6A-4B8F-9B61-5E8C3B9D1E42}
AppName=QuillDock
AppVerName=QuillDock {#AppVersion}
AppVersion={#AppVersion}
AppPublisher=QuillDock
AppMutex=Local\QuillDock.Editor.1
DefaultDirName={autopf}\QuillDock
DefaultGroupName=QuillDock
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir={#OutputDir}
OutputBaseFilename=QuillDock-{#AppVersion}-windows-{#AppArch}-setup
SetupIconFile=QuillDock.ico
UninstallDisplayIcon={app}\QuillDock.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
#if AppArch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#elif VER >= 0x06030000
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#else
ArchitecturesAllowed=x64
ArchitecturesInstallIn64BitMode=x64
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "QuillDock.exe"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\QuillDock"; Filename: "{app}\QuillDock.exe"
Name: "{autodesktop}\QuillDock"; Filename: "{app}\QuillDock.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\QuillDock.exe"; Description: "{cm:LaunchProgram,QuillDock}"; Flags: nowait postinstall skipifsilent
