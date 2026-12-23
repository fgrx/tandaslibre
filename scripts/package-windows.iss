#define AppVersion GetEnv("APP_VERSION")
#define Root SourcePath + "\..\"
[Setup]
AppId=org.tangodb.catalogue
AppName=Tanda Libre
AppVersion={#AppVersion}
AppPublisher=Fabien Grignoux
AppPublisherURL=https://github.com/fgrx/tandaslibre
DefaultDirName={localappdata}\Programs\Tanda Libre
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#Root}dist
OutputBaseFilename=Tandas-Libre-{#AppVersion}-windows-x64
SetupIconFile={#Root}target\app.ico
UninstallDisplayIcon={app}\app.ico
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[InstallDelete]
Type: files; Name: "{autoprograms}\Tandas Libre.lnk"

[Files]
; Older updaters restart the existing executable by path.
Source: "{#Root}target\release\tangodb.exe"; DestDir: "{app}"; DestName: "Tandas Libre.exe"; Flags: ignoreversion
Source: "{#Root}target\app.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "{#Root}src\restoration\beats\LICENSE"; DestDir: "{app}"; DestName: "BEATs-LICENSE.txt"; Flags: ignoreversion
Source: "{#Root}discography\classics\LICENSE-Tango-Discographies.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Tanda Libre"; Filename: "{app}\Tandas Libre.exe"; IconFilename: "{app}\app.ico"
