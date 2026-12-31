; JLU Connect (吉连) Inno Setup 6 Installer Script
; Build with: .\scripts\Build-Installer.ps1
#ifndef AppVersion
  #define AppVersion "0.10.2"
#endif
#ifndef SourceDir
  #define SourceDir "..\out"
#endif
#ifndef OutputDir
  #define OutputDir "..\out\installer"
#endif
#ifndef Arch
  #define Arch "x64"
#endif

[Setup]
AppId={{8E2B4F55-9A1D-4C2E-B673-18F4D9A2C001}
AppName=吉连 (JLU Connect)
AppVersion={#AppVersion}
AppVerName=吉连 JLU Connect {#AppVersion}
AppPublisher=JLU Connect Contributors
AppPublisherURL=https://github.com/LazyKang/JLUConnect
DefaultDirName={localappdata}\Programs\JLUConnect
DefaultGroupName=吉连 (JLU Connect)
UsePreviousAppDir=yes
UsePreviousTasks=yes
DirExistsWarning=no
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\jlu-connect.exe
OutputDir={#OutputDir}
OutputBaseFilename=JLUConnect-Setup-{#AppVersion}-{#Arch}
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式 (Create a desktop shortcut)"; GroupDescription: "快捷方式:"
Name: "autostart"; Description: "开机自动静默启动到系统托盘 (Start minimized to tray on sign-in)"; GroupDescription: "启动选项:"; Flags: unchecked

[Files]
Source: "{#SourceDir}\jlu-connect.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\jlu-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{group}\吉连 (JLU Connect)"; Filename: "{app}\jlu-connect.exe"
Name: "{group}\吉连 · 离线演示"; Filename: "{app}\jlu-connect.exe"; Parameters: "--demo"
Name: "{group}\卸载吉连"; Filename: "{uninstallexe}"
Name: "{autodesktop}\吉连 (JLU Connect)"; Filename: "{app}\jlu-connect.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "JLUConnect.Rust"; ValueData: """{app}\jlu-connect.exe"" --tray"; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\jlu-connect.exe"; Description: "立即启动吉连 (Launch JLU Connect)"; Flags: nowait postinstall skipifsilent

[Code]
procedure StopRunningClient();
var
  CliPath: String;
  ResultCode: Integer;
begin
  CliPath := ExpandConstant('{app}\jlu-cli.exe');
  if FileExists(CliPath) then
  begin
    Exec(CliPath, 'logout', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Sleep(250);
  end;
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM jlu-connect.exe /T /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(500);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopRunningClient();
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  StopRunningClient();
  Result := True;
end;
