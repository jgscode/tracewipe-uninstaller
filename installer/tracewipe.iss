; Instalador do TraceWipe (Inno Setup 6). Gere com installer/build.ps1, que passa a versão.
#ifndef Versao
  #error Gere o instalador com installer\build.ps1
#endif

[Setup]
; O mesmo de `inventory::APP_ID`: o app usa para não desinstalar a si mesmo.
AppId={{8F1C6B2E-4A57-4E0B-9C3D-7A2B5E91D4C6}
; Com o app na bandeja, pede para fechá-lo antes de atualizar ou desinstalar.
AppMutex=TraceWipeInstance
AppName=TraceWipe
AppVersion={#Versao}
AppVerName=TraceWipe {#Versao}
AppPublisher=Jeferson G Silva
AppPublisherURL=https://github.com/jgscode/tracewipe-uninstaller
AppSupportURL=https://github.com/jgscode/tracewipe-uninstaller/issues
AppCopyright=Copyright (c) 2026 Jeferson G Silva
VersionInfoVersion={#Versao}
DefaultDirName={autopf}\TraceWipe
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
SetupIconFile=..\assets\tracewipe.ico
UninstallDisplayIcon={app}\tracewipe.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir=..\target\installer
OutputBaseFilename=TraceWipe-{#Versao}-setup

[Languages]
Name: "ptbr"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\tracewipe.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\tracewipe-mcp.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\TraceWipe"; Filename: "{app}\tracewipe.exe"
Name: "{autodesktop}\TraceWipe"; Filename: "{app}\tracewipe.exe"; Tasks: desktopicon

[Run]
; `shellexec`: o app pede elevação, e sem isso abrir por aqui falha com o erro 740.
Filename: "{app}\tracewipe.exe"; Description: "{cm:LaunchProgram,TraceWipe}"; Flags: postinstall nowait skipifsilent shellexec

[UninstallRun]
Filename: "{sys}\schtasks.exe"; Parameters: "/Delete /F /TN TraceWipeIniciar"; Flags: runhidden; RunOnceId: "Iniciar"
Filename: "{sys}\schtasks.exe"; Parameters: "/Delete /F /TN TraceWipeRetomar"; Flags: runhidden; RunOnceId: "Retomar"

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Extensao: Integer;
  Chave: String;
begin
  if CurUninstallStep <> usPostUninstall then
    exit;
  { O item do menu do Explorer é gravado pelo app, não pelo instalador. }
  for Extensao := 0 to 1 do
  begin
    if Extensao = 0 then Chave := '.exe' else Chave := '.msi';
    RegDeleteKeyIncludingSubkeys(HKCU,
      'SOFTWARE\Classes\SystemFileAssociations\' + Chave + '\shell\TraceWipe.Monitorar');
  end;
  { Os backups são a única cópia do que foi removido: o padrão é manter, também no modo silencioso. }
  if DirExists(ExpandConstant('{app}\dados')) then
    if SuppressibleMsgBox('Excluir também os backups do TraceWipe? Não será possível restaurar o que foi removido.',
      mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then
    begin
      DelTree(ExpandConstant('{app}\dados'), True, True, True);
      RemoveDir(ExpandConstant('{app}'));
    end;
end;
