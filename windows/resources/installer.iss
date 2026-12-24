#ifndef AppVersion
  #define AppVersion "2.1.2"
#endif
#ifndef AppArch
  #define AppArch "x64"
#endif
#ifndef SourceExe
  #define SourceExe "..\..\dist\QuillDock-" + AppArch + ".exe"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
AppId={{8F5E3F24-6E6A-4B8F-9B61-5E8C3B9D1E42}
AppName=轻写
AppVerName=轻写 {#AppVersion}
AppVersion={#AppVersion}
AppPublisher=轻写
AppMutex=Local\QuillDock.Editor.1
DefaultDirName={autopf}\QuillDock
DefaultGroupName=轻写
DisableProgramGroupPage=yes
LicenseFile=..\..\LICENSE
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
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\轻写"; Filename: "{app}\QuillDock.exe"
Name: "{autodesktop}\轻写"; Filename: "{app}\QuillDock.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\QuillDock.exe"; Description: "{cm:LaunchProgram,轻写}"; Flags: nowait postinstall skipifsilent
