; Windows installer for Lumen (Inno Setup 6). Per-user: no admin rights, and it
; installs into %LOCALAPPDATA%\Programs\Lumen (S5), so the folder is the user's
; own and the update button can swap the exe there.
; scripts/build-windows-installer.ps1 builds it, for the releases too, with:
;   ISCC /DAppVersion=<version> /DSourceExe=<full path to lumen.exe>
;        /DOutputDir=<dir> /DIconFile=<full path to assets\lumen.ico> installer.iss
; SourceExe and IconFile are full paths: a relative one is read from this folder.
; Output: lumen-v<version>-windows-x86_64-setup.exe
;
; What it writes is what Lumen's own Setup script wrote (src/setup/windows.rs):
; the same folders, the same keys, and the same quoting, so that Lumen Setup
; recognises the install through its `install` record and shows the switches.

#ifndef AppVersion
  #error AppVersion is required (/DAppVersion=...)
#endif

#ifndef SourceExe
  #error SourceExe is required (/DSourceExe=...)
#endif

#ifndef OutputDir
  #error OutputDir is required (/DOutputDir=...)
#endif

#ifndef IconFile
  #define IconFile "..\..\assets\lumen.ico"
#endif

; Windows wants a purely numeric file version: drop a prerelease suffix.
#define NumericVersion Pos("-", AppVersion) > 0 ? Copy(AppVersion, 1, Pos("-", AppVersion) - 1) : AppVersion

[Setup]
; Never change: Windows matches upgrades and the uninstaller by this id.
AppId={{3C1D9E52-8A47-4E2B-9F16-5B7C2D4A8E31}
AppName=Lumen
AppVersion={#AppVersion}
AppPublisher=Lumen
AppPublisherURL=https://github.com/Angelbyte96/lumen-explorer
AppSupportURL=https://github.com/Angelbyte96/lumen-explorer/issues
AppUpdatesURL=https://github.com/Angelbyte96/lumen-explorer/releases
; The same product name and version as the program, as code signing requires.
VersionInfoVersion={#NumericVersion}
VersionInfoProductName=Lumen
VersionInfoProductTextVersion={#AppVersion}
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\Lumen
; The folder a previous install or the old script used, not the page.
UsePreviousAppDir=yes
DisableProgramGroupPage=yes
DisableDirPage=auto
OutputDir={#OutputDir}
OutputBaseFilename=lumen-v{#AppVersion}-windows-x86_64-setup
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\lumen.exe
UninstallDisplayName=Lumen
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern
; The first window asks for the language. The one chosen there follows Windows:
; any Spanish picks Spanish, and what is not in [Languages] picks its first line.
ShowLanguageDialog=yes
LanguageDetectionMethod=uilanguage
Compression=lzma2/max
SolidCompression=yes
AllowNoIcons=yes
; Close a running Lumen before replacing it, and start it again after.
CloseApplications=yes
RestartApplications=yes
; The install folder goes on the user's PATH and folders open in Lumen: tell
; the running programs, or Explorer keeps the old environment and menu.
ChangesEnvironment=yes
ChangesAssociations=yes

[Languages]
; English first: it is what Windows in any other language gets.
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"

[CustomMessages]
en.OpenFolders=Open folders in Lumen (double-click and Win+E), keeping what another program had
es.OpenFolders=Abrir las carpetas en Lumen (doble clic y Win+E), guardando lo que tuviera otro programa
en.RightClick=Add "Open in Lumen" to the right-click menu of folders and drives
es.RightClick=Añadir «Open in Lumen» al menú del clic derecho de carpetas y unidades
en.AddToPath=Add Lumen to the PATH (open it from a terminal)
es.AddToPath=Añadir Lumen al PATH (para abrirlo desde una terminal)
en.SemicolonFolder=Lumen cannot be installed in a folder with a ; in its path, as it breaks the PATH:%n%n%1%n%nChoose another folder.
es.SemicolonFolder=Lumen no se puede instalar en una carpeta con un ; en su ruta, porque rompe el PATH:%n%n%1%n%nElige otra carpeta.
en.ForeignExe=This file is not from a Lumen installation, and installing here would replace it:%n%n%1%n%nChoose another folder.
es.ForeignExe=Este archivo no es de una instalación de Lumen, y al instalar aquí se reemplazaría:%n%n%1%n%nElige otra carpeta.
en.StillOpen=Lumen is still open. Close all its windows and press Retry.%n%nNothing has been removed yet.
es.StillOpen=Lumen sigue abierto. Cierra todas sus ventanas y pulsa Reintentar.%n%nTodavía no se ha quitado nada.
en.OldShortcuts=These shortcuts could not be changed and still start the previous Lumen, which is gone. Delete them and create them again:%n%1
es.OldShortcuts=Estos accesos directos no se pudieron cambiar y siguen abriendo el Lumen anterior, que ya no está. Elimínalos y créalos de nuevo:%n%1

[Tasks]
; What Lumen Setup's switch list wrote: Install starts with everything but the
; desktop shortcut (Switches::INSTALL in src/setup/mod.rs).
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "defaultfolders"; Description: "{cm:OpenFolders}"; GroupDescription: "Explorer:"
Name: "rightclick"; Description: "{cm:RightClick}"; GroupDescription: "Explorer:"
Name: "addtopath"; Description: "{cm:AddToPath}"; GroupDescription: "Explorer:"

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; What the update button left: the exes it replaced (the names ReplacedExe
; gives below), and the folder of a download a crash cut short.
Type: files; Name: "{app}\lumen.exe.old"
Type: files; Name: "{app}\lumen.exe.1.old"
Type: files; Name: "{app}\lumen.exe.2.old"
Type: files; Name: "{app}\lumen.exe.3.old"
Type: files; Name: "{app}\lumen.exe.4.old"
Type: files; Name: "{app}\lumen.exe.5.old"
Type: files; Name: "{app}\lumen.exe.6.old"
Type: files; Name: "{app}\lumen.exe.7.old"
Type: files; Name: "{app}\lumen.exe.8.old"
Type: files; Name: "{app}\lumen.exe.9.old"
Type: filesandordirs; Name: "{app}\.lumen-update-*-*"

[Icons]
Name: "{autoprograms}\Lumen"; Filename: "{app}\lumen.exe"; WorkingDir: "{app}"; IconFilename: "{app}\lumen.exe"; Comment: "Lumen"
; The old script's desktop shortcut, if there was one, must end up starting the
; new exe: the same link name is written again, not a second one.
Name: "{autodesktop}\Lumen"; Filename: "{app}\lumen.exe"; WorkingDir: "{app}"; IconFilename: "{app}\lumen.exe"; Comment: "Lumen"; Check: WantDesktopIcon

[Run]
Filename: "{app}\lumen.exe"; Description: "{cm:LaunchProgram,Lumen}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; The exe, the ones the update button replaced and its unfinished downloads. The
; settings (config, tabs, bookmarks) are never touched.
Type: files; Name: "{app}\lumen.exe"
Type: files; Name: "{app}\lumen.exe.old"
Type: files; Name: "{app}\lumen.exe.1.old"
Type: files; Name: "{app}\lumen.exe.2.old"
Type: files; Name: "{app}\lumen.exe.3.old"
Type: files; Name: "{app}\lumen.exe.4.old"
Type: files; Name: "{app}\lumen.exe.5.old"
Type: files; Name: "{app}\lumen.exe.6.old"
Type: files; Name: "{app}\lumen.exe.7.old"
Type: files; Name: "{app}\lumen.exe.8.old"
Type: files; Name: "{app}\lumen.exe.9.old"
Type: filesandordirs; Name: "{app}\.lumen-update-*-*"
Type: files; Name: "{app}\LICENSE"
; Only when empty: the user's own files in there stay, and so does the folder.
Type: dirifempty; Name: "{app}"

[Code]
const
  BINARY = 'lumen.exe';
  VERSION = '{#AppVersion}';
  ENVIRONMENT = 'Environment';
  CLASSES = 'Software\Classes';
  SAVED_ROOT = 'Software\LumenSetup';
  EXPLORER_CLSID = '{52205fd8-5dfb-447d-801a-d0b52f2e83e1}';
  EXPLORER = 'Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command';
  // What a folder's command ends with when Lumen opens it (src/setup/windows.rs).
  EXE_TAIL = '\lumen.exe" "%1"';
  SCRIPT_ENTRY = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumen';
  VERB = 'OpenInLumen';
  VERB_LABEL = 'Open in Lumen';
  // The default verb up to 0.23.2, hidden with ProgrammaticAccessOnly.
  OLD_VERB = 'lumen';
  // Where Windows keeps this installer's own entry: AppId and _is1.
  OWN_ENTRY = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{3C1D9E52-8A47-4E2B-9F16-5B7C2D4A8E31}_is1';
  // For writing, shared with nobody: Windows refuses it on a running exe.
  WRITE_ALONE = $0011;
  // A OneDrive file that is not on this PC: reading it would download it.
  NOT_HERE = $00401000;
  // How many folders deep a copied shortcut is looked for.
  LINK_DEPTH = 5;
  // CompareStringOrdinal's answer for two equal texts.
  SAME_TEXT = 2;
  READ_ONLY = $00000001;
  // How long Lumen gets to close after it starts the uninstaller, in tenths.
  CLOSING_TIME = 30;

var
  // What the machine had before this run, read once: the tasks start from it.
  WasDir: String;
  WasInstalled, WasDesktop, WasDefault, WasRightClick, WasPath: Boolean;
  // The task list was started once: coming Back to it keeps the user's choices.
  TasksStarted: Boolean;
  // The shortcuts that still start the old exe, one per line.
  LeftLinks: String;

// How Windows itself compares file names: any letter, no code page.
function CompareStringOrdinal(A: String; LengthA: Integer; B: String; LengthB: Integer; IgnoreCase: Integer): Integer;
  external 'CompareStringOrdinal@kernel32.dll stdcall';
function SetFileAttributes(FileName: String; Attributes: LongWord): Integer;
  external 'SetFileAttributesW@kernel32.dll stdcall';

function AppExe: String;
begin
  Result := ExpandConstant('{app}\' + BINARY);
end;

// The N-th exe the update button replaced, 0 to 9, and no other file: the names
// of old_names() in src/setup/update.rs. A window opened before the update still
// runs from one.
function ReplacedExe(const N: Integer): String;
begin
  if N = 0 then
    Result := AppExe + '.old'
  else
    Result := AppExe + '.' + IntToStr(N) + '.old';
end;

function DesktopLink: String;
begin
  Result := ExpandConstant('{userdesktop}\Lumen.lnk');
end;

function RecordFile: String;
begin
  Result := ExpandConstant('{userappdata}\lumen\install');
end;

function LegacyDir: String;
begin
  Result := ExpandConstant('{localappdata}\Lumen');
end;

// Where the installer goes unless told otherwise. {app} is not known until the
// folder is chosen, and what the machine had is read before that.
function NewDir: String;
begin
  Result := ExpandConstant('{localappdata}\Programs\Lumen');
end;

function QuotedExe: String;
begin
  Result := '"' + AppExe + '"';
end;

function FolderCommand: String;
begin
  Result := QuotedExe + ' "%1"';
end;

// The entry with no spaces around and no trailing slash.
function Plain(const Entry: String): String;
var Text: String;
begin
  Text := Trim(Entry);
  while (Length(Text) > 0) and ((Copy(Text, Length(Text), 1) = '\') or (Copy(Text, Length(Text), 1) = '/')) do
    Text := Copy(Text, 1, Length(Text) - 1);
  Result := Text;
end;

function SamePlain(const A, B: String): Boolean;
begin
  Result := CompareStringOrdinal(Plain(A), -1, Plain(B), -1, 1) = SAME_TEXT;
end;

function PathHas(const Value, Dir: String): Boolean;
var Rest, Entry: String; Last: Boolean;
begin
  Result := False;
  Rest := Value;
  repeat
    Last := Pos(';', Rest) = 0;
    if Last then
    begin
      Entry := Rest;
      Rest := '';
    end
    else
    begin
      Entry := Copy(Rest, 1, Pos(';', Rest) - 1);
      Rest := Copy(Rest, Pos(';', Rest) + 1, Length(Rest));
    end;
    if (Entry <> '') and SamePlain(Entry, Dir) then
      Result := True;
  until Last;
end;

// The PATH with Dir added at the end or with every copy of it taken out. Every
// other entry stays exactly as it was, and so does the value's own type.
function PathChanged(const Value, Dir: String; const Add: Boolean): String;
var Rest, Entry, Joined: String; Last: Boolean;
begin
  Result := Value;
  if Add = PathHas(Value, Dir) then
    Exit;
  Joined := '';
  Rest := Value;
  repeat
    Last := Pos(';', Rest) = 0;
    if Last then
    begin
      Entry := Rest;
      Rest := '';
    end
    else
    begin
      Entry := Copy(Rest, 1, Pos(';', Rest) - 1);
      Rest := Copy(Rest, Pos(';', Rest) + 1, Length(Rest));
    end;
    if Add then
    begin
      // A value that ends with a ; has no entry after it: ours goes there.
      if not (Last and (Entry = '')) then
        Joined := Joined + Entry + ';';
      if Last then
        Joined := Joined + Dir + ';';
    end
    else if not SamePlain(Entry, Dir) then
      Joined := Joined + Entry + ';';
  until Last;
  // Only the ; that separated ours from the entry after it goes.
  if Length(Joined) > 0 then
    Joined := Copy(Joined, 1, Length(Joined) - 1);
  Result := Joined;
end;

// Reads the user's PATH. False when there is one that cannot be read as text:
// then it must not be written either, or its entries would be lost.
function ReadUserPath(var Value: String): Boolean;
begin
  Value := '';
  Result := RegQueryStringValue(HKEY_CURRENT_USER, ENVIRONMENT, 'Path', Value);
  if not Result then
    Result := not RegValueExists(HKEY_CURRENT_USER, ENVIRONMENT, 'Path');
end;

// Writes the PATH back, keeping its type: RegWriteStringValue keeps a
// REG_EXPAND_SZ one as it is, so %USERPROFILE% is written unexpanded. A value
// that did not exist before is created the way Lumen's script created it. An
// entry that was the only one leaves no empty value behind.
procedure SaveUserPath(const Value: String);
begin
  if Value = '' then
    RegDeleteValue(HKEY_CURRENT_USER, ENVIRONMENT, 'Path')
  else if RegValueExists(HKEY_CURRENT_USER, ENVIRONMENT, 'Path') then
    RegWriteStringValue(HKEY_CURRENT_USER, ENVIRONMENT, 'Path', Value)
  else
    RegWriteExpandStringValue(HKEY_CURRENT_USER, ENVIRONMENT, 'Path', Value);
end;

function ShellKey(const Kind: String): String;
begin
  Result := CLASSES + '\' + Kind + '\shell';
end;

function SavedKey(const Kind: String): String;
begin
  Result := SAVED_ROOT + '\' + Kind;
end;

// Whether the command starts a Lumen from any folder, as Lumen's own check does.
function IsLumenCommand(const Command: String): Boolean;
var Lower: String;
begin
  Lower := Lowercase(Command);
  Result := False;
  if (Copy(Command, 1, 1) = '"') and (Length(Lower) >= Length(EXE_TAIL)) then
    Result := Copy(Lower, Length(Lower) - Length(EXE_TAIL) + 1, Length(EXE_TAIL)) = EXE_TAIL;
end;

// Whether the command starts a lumen.exe, whatever folder it is in: after an
// upgrade the old folder's entries are Lumen's too.
function StartsLumen(const Command: String): Boolean;
begin
  Result := (Copy(Command, 1, 1) = '"') and (Pos('\lumen.exe"', Lowercase(Command)) > 0);
end;

function OpensLumen(const Kind: String): Boolean;
var Command: String;
begin
  Result := False;
  if RegQueryStringValue(HKEY_CURRENT_USER, ShellKey(Kind) + '\open\command', '', Command) then
    Result := IsLumenCommand(Command);
end;

// Whether folders of Kind open in a Lumen: through `open`, through the verb of
// the right-click entry, or through the hidden verb of an older Lumen.
function LumenDefault(const Kind: String): Boolean;
var Current: String;
begin
  Result := False;
  if not RegQueryStringValue(HKEY_CURRENT_USER, ShellKey(Kind), '', Current) then
    Exit;
  Current := Uppercase(Current);
  if (Current = 'LUMEN') or (Current = 'OPENINLUMEN') then
    Result := True
  else if Current = 'OPEN' then
    Result := OpensLumen(Kind);
end;

procedure SetRightClick(const Kind, Argument: String);
var Key: String;
begin
  Key := CLASSES + '\' + Kind + '\shell\' + VERB;
  RegWriteStringValue(HKEY_CURRENT_USER, Key, 'MUIVerb', VERB_LABEL);
  RegWriteStringValue(HKEY_CURRENT_USER, Key, 'Icon', AppExe);
  RegWriteStringValue(HKEY_CURRENT_USER, Key + '\command', '', QuotedExe + ' "' + Argument + '"');
end;

procedure RemoveRightClick(const Kind: String);
var Key, Command: String;
begin
  Key := CLASSES + '\' + Kind + '\shell\' + VERB;
  // Only the entry that is ours: another program's with the same name stays.
  if RegQueryStringValue(HKEY_CURRENT_USER, Key + '\command', '', Command) then
    if StartsLumen(Command) then
      RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, Key);
end;

// Keeps what another program had there, so uninstalling can give it back: the
// default verb and a copy of `open`, where src/setup/windows.rs keeps them, so
// each can give back what the other kept.
procedure SaveDefault(const Kind: String);
var Shell, Saved, Value: String;
begin
  Shell := ShellKey(Kind);
  Saved := SavedKey(Kind);
  // Only the first time: what is saved is another program's, never ours.
  if RegKeyExists(HKEY_CURRENT_USER, Saved) then
    Exit;
  if RegQueryStringValue(HKEY_CURRENT_USER, Shell, '', Value) then
    RegWriteStringValue(HKEY_CURRENT_USER, Saved, '', Value);
  if RegQueryStringValue(HKEY_CURRENT_USER, Shell + '\open\command', '', Value) then
  begin
    RegWriteStringValue(HKEY_CURRENT_USER, Saved + '\open\command', '', Value);
    if RegQueryStringValue(HKEY_CURRENT_USER, Shell + '\open\command', 'DelegateExecute', Value) then
      RegWriteStringValue(HKEY_CURRENT_USER, Saved + '\open\command', 'DelegateExecute', Value);
  end;
end;

procedure SetFolderDefault(const Kind: String);
var Shell: String;
begin
  Shell := ShellKey(Kind);
  // What is Lumen's already is not another program's to give back.
  if not LumenDefault(Kind) then
    SaveDefault(Kind);
  RegWriteStringValue(HKEY_CURRENT_USER, Shell + '\open\command', '', FolderCommand);
  // Windows would run this one of another program's instead of the command.
  RegDeleteValue(HKEY_CURRENT_USER, Shell + '\open\command', 'DelegateExecute');
  RegWriteStringValue(HKEY_CURRENT_USER, Shell, '', 'open');
  if RegKeyExists(HKEY_CURRENT_USER, Shell + '\' + OLD_VERB) then
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, Shell + '\' + OLD_VERB);
  // The saved key stays even when empty: it tells the default is Lumen's.
  RegWriteStringValue(HKEY_CURRENT_USER, SavedKey(Kind), 'Ours', '1');
end;

procedure RemoveFolderDefault(const Kind: String);
var Shell, Saved, Value: String;
begin
  Shell := ShellKey(Kind);
  Saved := SavedKey(Kind);
  // Only what is still Lumen's: another program may have taken the default since.
  if LumenDefault(Kind) then
  begin
    if RegQueryStringValue(HKEY_CURRENT_USER, Saved, '', Value) and (Value <> '') then
      RegWriteStringValue(HKEY_CURRENT_USER, Shell, '', Value)
    else
      RegDeleteValue(HKEY_CURRENT_USER, Shell, '');
    if RegQueryStringValue(HKEY_CURRENT_USER, Saved + '\open\command', '', Value) then
    begin
      RegWriteStringValue(HKEY_CURRENT_USER, Shell + '\open\command', '', Value);
      if RegQueryStringValue(HKEY_CURRENT_USER, Saved + '\open\command', 'DelegateExecute', Value) then
        RegWriteStringValue(HKEY_CURRENT_USER, Shell + '\open\command', 'DelegateExecute', Value)
      else
        RegDeleteValue(HKEY_CURRENT_USER, Shell + '\open\command', 'DelegateExecute');
    end
    else if OpensLumen(Kind) then
      // Nothing of another program's to give back: Windows' own open verb shows again.
      RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, Shell + '\open');
  end;
  if RegKeyExists(HKEY_CURRENT_USER, Shell + '\' + OLD_VERB) then
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, Shell + '\' + OLD_VERB);
  if RegKeyExists(HKEY_CURRENT_USER, Saved) then
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, Saved);
end;

// Win+E opens a new window through this class's verb.
procedure SetWinE;
begin
  RegWriteStringValue(HKEY_CURRENT_USER, EXPLORER, '', QuotedExe);
  RegWriteStringValue(HKEY_CURRENT_USER, EXPLORER, 'DelegateExecute', '');
end;

procedure RemoveWinE;
var Command: String;
begin
  // Only Lumen's: another program may have taken Win+E since.
  if RegQueryStringValue(HKEY_CURRENT_USER, EXPLORER, '', Command) then
    if StartsLumen(Command) then
      RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\CLSID\' + EXPLORER_CLSID);
end;

// The folder the old install used, from the record Lumen Setup reads. Its
// `dir=` line is the only one that matters here.
function RecordedDir: String;
var Text: AnsiString; All: String; P: Integer;
begin
  Result := '';
  if not LoadStringFromFile(RecordFile, Text) then
    Exit;
  // Lumen writes it in UTF-8: a user's name may have accents.
  All := UTF8Decode(Text);
  P := Pos('dir=', All);
  if P = 0 then
    Exit;
  Result := Copy(All, P + 4, Length(All));
  P := Pos('version=', Result);
  if P > 0 then
    Result := Copy(Result, 1, P - 1);
  Result := Trim(Result);
end;

procedure WriteRecord;
begin
  ForceDirectories(ExpandConstant('{userappdata}\lumen'));
  SaveStringToFile(RecordFile, UTF8Encode('dir=' + ExpandConstant('{app}') + #13#10 + 'version=' + VERSION + #13#10), False);
end;

// The desktop shortcut Lumen's script left behind, if any, is written again by
// [Icons]: it must start the new exe, never the old one.
function WantDesktopIcon: Boolean;
begin
  Result := WizardIsTaskSelected('desktopicon');
  // A silent install keeps the tasks as declared, not as the page showed: an
  // old install with the shortcut removes it, one without keeps it off.
  if WizardSilent and WasInstalled and WasDesktop then
    Result := True;
end;

// The switch as this run leaves it. A silent install cannot ask, so what an
// old install had off stays off instead of being turned on behind the user.
function SwitchOn(const Task: String; const WasOn: Boolean): Boolean;
begin
  Result := WizardIsTaskSelected(Task);
  if WizardSilent and WasInstalled and (not WasOn) then
    Result := False;
end;

// Whether Dir is one Lumen was installed in: the record's, this installer's
// last one, or one of the two it goes to by default.
function KnownDir(const Dir: String): Boolean;
var Last: String;
begin
  Result := SamePlain(Dir, NewDir) or SamePlain(Dir, LegacyDir);
  if (not Result) and (WasDir <> '') then
    Result := SamePlain(Dir, WasDir);
  if (not Result) and RegQueryStringValue(HKEY_CURRENT_USER, OWN_ENTRY, 'Inno Setup: App Path', Last) then
    Result := SamePlain(Dir, Last);
end;

// Whether the shortcut File starts a Lumen that an install put there.
function StartsInstalled(const File: String): Boolean;
var Shell, Link: Variant; Target: String;
begin
  Result := False;
  if not FileExists(File) then
    Exit;
  try
    Shell := CreateOleObject('Shell.Application');
    Link := Shell.NameSpace(ExtractFileDir(File)).ParseName(ExtractFileName(File)).GetLink;
    Target := Link.Path;
    Result := (CompareText(ExtractFileName(Target), BINARY) = 0) and KnownDir(ExtractFileDir(Target));
  except
    // One that cannot be read is not known to be Lumen's: it stays.
    Log('Shortcut not read: ' + File + ': ' + GetExceptionMessage);
  end;
end;

function InitializeSetup: Boolean;
var Path: String;
begin
  Result := True;
  WasDir := RecordedDir;
  WasInstalled := FileExists(NewDir + '\' + BINARY) or FileExists(LegacyDir + '\' + BINARY);
  if WasDir <> '' then
    WasInstalled := WasInstalled or FileExists(WasDir + '\' + BINARY);
  // A Lumen.lnk of the user's own, for a portable copy, is not the switch.
  WasDesktop := StartsInstalled(DesktopLink);
  WasDefault := LumenDefault('Directory') or LumenDefault('Drive');
  WasRightClick := RegKeyExists(HKEY_CURRENT_USER, CLASSES + '\Directory\shell\' + VERB);
  ReadUserPath(Path);
  WasPath := PathHas(Path, LegacyDir) or PathHas(Path, NewDir);
  if WasDir <> '' then
    WasPath := WasPath or PathHas(Path, WasDir);
end;

// Why Lumen cannot go to Dir, or nothing when it can.
function FolderProblem(const Dir: String): String;
begin
  Result := '';
  if Pos(';', Dir) > 0 then
    Result := FmtMessage(CustomMessage('SemicolonFolder'), [Dir])
  else if FileExists(AddBackslash(Dir) + BINARY) and not KnownDir(Dir) then
    Result := FmtMessage(CustomMessage('ForeignExe'), [AddBackslash(Dir) + BINARY]);
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var Problem: String;
begin
  Result := True;
  if CurPageID <> wpSelectDir then
    Exit;
  Problem := FolderProblem(WizardDirValue);
  if Problem <> '' then
  begin
    SuppressibleMsgBox(Problem, mbError, MB_OK, IDOK);
    Result := False;
  end;
end;

// Asked again right before anything is written: the folder page is skipped
// when Lumen is already installed.
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := FolderProblem(ExpandConstant('{app}'));
end;

// Whether Target is the exe of the old install, the one that goes away.
function IsOldExe(const Target: String): Boolean;
begin
  Result := SamePlain(Target, LegacyDir + '\' + BINARY);
  if (not Result) and (WasDir <> '') then
    Result := SamePlain(Target, WasDir + '\' + BINARY);
  // Installed over itself: there is no old one.
  if SamePlain(Target, AppExe) then
    Result := False;
end;

function NamesLumen(const Name: String): Boolean;
begin
  Result := Pos('lumen', Lowercase(Name)) > 0;
end;

// Makes the shortcut Name of Dir start the new exe if it started the old one.
// Its arguments stay, and so does an icon that is not the old exe's.
procedure RepointLink(const Shell, Script: Variant; const Dir, Name: String; const Attributes: LongWord);
var Folder, Item, Link, Shown: Variant; Target, Icon: String; Ours: Boolean;
begin
  // WScript.Shell also reads a shortcut that cannot be written, but it loses the
  // letters outside the PC's own code page (a ? takes their place): then its
  // name is all there is.
  Ours := NamesLumen(Name);
  try
    Shown := Script.CreateShortcut(Dir + '\' + Name);
    Icon := Shown.IconLocation;
    Target := Shown.TargetPath;
    Ours := IsOldExe(Target) or (Ours and ((Target = '') or (Pos('?', Target) > 0)));
  except
    Icon := '';
  end;
  // A read-only one cannot even be opened below: it is again once changed.
  if Ours and (Attributes and READ_ONLY <> 0) then
    SetFileAttributes(Dir + '\' + Name, Attributes - READ_ONLY);
  try
    Folder := Shell.NameSpace(Dir);
    Item := Folder.ParseName(Name);
    Link := Item.GetLink;
    Target := Link.Path;
    Ours := IsOldExe(Target);
    if Ours then
    begin
      Link.Path := AppExe;
      Link.WorkingDirectory := ExpandConstant('{app}');
      if Pos('\' + BINARY + ',', Lowercase(Icon)) > 0 then
        Link.SetIconLocation(AppExe, 0);
      Link.Save();
      Log('Shortcut moved to the new Lumen: ' + Dir + '\' + Name);
    end;
  except
    // One that cannot be read or written stays as it is: the user is told.
    if Ours then
      LeftLinks := LeftLinks + #13#10 + Dir + '\' + Name;
    Log('Shortcut left as it was: ' + Dir + '\' + Name + ': ' + GetExceptionMessage);
  end;
  if Attributes and READ_ONLY <> 0 then
    SetFileAttributes(Dir + '\' + Name, Attributes);
end;

procedure RepointLinksIn(const Shell, Script: Variant; const Dir: String; const Depth: Integer);
var Found: TFindRec;
begin
  if not FindFirst(Dir + '\*', Found) then
    Exit;
  try
    repeat
      if Found.Attributes and FILE_ATTRIBUTE_DIRECTORY <> 0 then
      begin
        // Junctions are followed too, as OneDrive's own folders look like one:
        // Depth ends a loop.
        if (Depth > 0) and (Found.Name <> '.') and (Found.Name <> '..') then
          RepointLinksIn(Shell, Script, Dir + '\' + Found.Name, Depth - 1);
      end
      // One that OneDrive keeps in the cloud is only downloaded for its name.
      else if (CompareText(ExtractFileExt(Found.Name), '.lnk') = 0)
        and ((Found.Attributes and NOT_HERE = 0) or NamesLumen(Found.Name)) then
        RepointLink(Shell, Script, Dir, Found.Name, Found.Attributes);
    until not FindNext(Found);
  finally
    FindClose(Found);
  end;
end;

// The taskbar pins and the shortcuts the user copied elsewhere on the desktop
// or in the Start menu still start the old exe: they would break without it.
procedure RepointLinks;
var Shell, Script: Variant; Pinned: String;
begin
  try
    Shell := CreateOleObject('Shell.Application');
    Script := CreateOleObject('WScript.Shell');
  except
    Log('No shortcuts moved: ' + GetExceptionMessage);
    Exit;
  end;
  Pinned := ExpandConstant('{userappdata}\Microsoft\Internet Explorer\Quick Launch');
  RepointLinksIn(Shell, Script, Pinned, LINK_DEPTH);
  RepointLinksIn(Shell, Script, ExpandConstant('{userdesktop}'), LINK_DEPTH);
  RepointLinksIn(Shell, Script, ExpandConstant('{userprograms}'), LINK_DEPTH);
end;

// One install is left: the old script's exe, folder (only when empty), PATH
// line and Apps & features entry go, its shortcuts and verbs point at the new exe.
procedure RemoveOldInstall;
var Dir, Text: String;
begin
  Dir := WasDir;
  if (Dir <> '') and not SamePlain(Dir, ExpandConstant('{app}')) then
  begin
    // Only its exe: a folder the user chose may hold their own files.
    DeleteFile(Dir + '\' + BINARY);
    RemoveDir(Dir);
  end;
  Dir := LegacyDir;
  if not SamePlain(Dir, ExpandConstant('{app}')) then
  begin
    DeleteFile(Dir + '\' + BINARY);
    RemoveDir(Dir);
  end;
  // The script's Apps & features entry, only when it is Lumen's.
  if RegQueryStringValue(HKEY_CURRENT_USER, SCRIPT_ENTRY, 'UninstallString', Text) then
    if Pos('LUMEN.EXE', Uppercase(Text)) > 0 then
      RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, SCRIPT_ENTRY);
end;

procedure FinishInstall;
var Path, Before: String;
begin
  if WasInstalled then
    RepointLinks;
  RemoveOldInstall;
  WriteRecord;

  // PATH: the old folders go, ours comes back only when the switch is on.
  if ReadUserPath(Before) then
  begin
    Path := PathChanged(Before, LegacyDir, False);
    if WasDir <> '' then
      Path := PathChanged(Path, WasDir, False);
    Path := PathChanged(Path, ExpandConstant('{app}'), SwitchOn('addtopath', WasPath));
    if Path <> Before then
      SaveUserPath(Path);
  end;

  if SwitchOn('defaultfolders', WasDefault) then
  begin
    SetFolderDefault('Directory');
    SetFolderDefault('Drive');
    SetWinE;
  end
  else if WasDefault then
  begin
    // The old install had them on and this run does not: undo them here.
    RemoveFolderDefault('Directory');
    RemoveFolderDefault('Drive');
    RemoveWinE;
  end;

  if SwitchOn('rightclick', WasRightClick) then
  begin
    SetRightClick('Directory', '%1');
    SetRightClick('Directory\Background', '%V');
    SetRightClick('Drive', '%1');
  end
  else if WasRightClick then
  begin
    RemoveRightClick('Directory');
    RemoveRightClick('Directory\Background');
    RemoveRightClick('Drive');
  end;

  // The shortcut the old install made and this run does not want.
  if (not WantDesktopIcon) and WasDesktop then
    DeleteFile(DesktopLink);

  if LeftLinks <> '' then
    SuppressibleMsgBox(FmtMessage(CustomMessage('OldShortcuts'), [LeftLinks]), mbInformation, MB_OK, IDOK);
end;

// CloseApplications only looks at the files this installer writes: an old Lumen
// that runs from its own folder has to be closed too, or its exe stays.
procedure RegisterExtraCloseApplicationsResources;
var N: Integer;
begin
  for N := 0 to 9 do
    if FileExists(ReplacedExe(N)) then
      RegisterExtraCloseApplicationsResource(False, ReplacedExe(N));
  if (WasDir <> '') and FileExists(WasDir + '\' + BINARY) then
    RegisterExtraCloseApplicationsResource(False, WasDir + '\' + BINARY);
  if FileExists(LegacyDir + '\' + BINARY) then
    RegisterExtraCloseApplicationsResource(False, LegacyDir + '\' + BINARY);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    FinishInstall;
end;

// Starts the task list from what the machine has, so a switch an old install
// had off is not turned on by a plain "Next, Next".
procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpSelectTasks then
  begin
    if WasInstalled and not TasksStarted then
    begin
      TasksStarted := True;
      if WasDesktop then
        WizardSelectTasks('desktopicon')
      else
        WizardSelectTasks('!desktopicon');
      if not WasDefault then
        WizardSelectTasks('!defaultfolders');
      if not WasRightClick then
        WizardSelectTasks('!rightclick');
      if not WasPath then
        WizardSelectTasks('!addtopath');
    end;
  end;
end;

procedure RemoveEverything;
var Path, Before, Text: String;
begin
  // Our PATH line, and only it: every other entry stays as it was.
  if ReadUserPath(Before) then
  begin
    Path := PathChanged(Before, ExpandConstant('{app}'), False);
    if Path <> Before then
      SaveUserPath(Path);
  end;

  RemoveRightClick('Directory');
  RemoveRightClick('Directory\Background');
  RemoveRightClick('Drive');
  RemoveFolderDefault('Directory');
  RemoveFolderDefault('Drive');
  RemoveWinE;
  if RegKeyExists(HKEY_CURRENT_USER, SAVED_ROOT) then
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, SAVED_ROOT);
  // Without its record Lumen Setup no longer shows it as installed. The
  // settings next to it (config, tabs, bookmarks) stay.
  DeleteFile(RecordFile);
  if RegQueryStringValue(HKEY_CURRENT_USER, SCRIPT_ENTRY, 'UninstallString', Text) then
    if Pos('LUMEN.EXE', Uppercase(Text)) > 0 then
      RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, SCRIPT_ENTRY);
end;

// Whether a Lumen runs from this file.
function Runs(Exe: String): Boolean;
var Stream: TFileStream;
begin
  Result := False;
  if not FileExists(Exe) then
    Exit;
  try
    Stream := TFileStream.Create(Exe, WRITE_ALONE);
    Stream.Free;
  except
    Result := True;
  end;
end;

// Whether a Lumen runs from the install folder, one from before an update too.
function LumenRuns: Boolean;
var N: Integer;
begin
  Result := Runs(AppExe);
  for N := 0 to 9 do
    if not Result then
      Result := Runs(ReplacedExe(N));
end;

// Waits for Lumen to close, and asks for it when it does not. Windows does not
// delete a running exe: going on would leave it with nothing to remove it.
procedure WaitForLumen;
var Tenths: Integer;
begin
  while True do
  begin
    Tenths := 0;
    while LumenRuns and (Tenths < CLOSING_TIME) do
    begin
      Sleep(100);
      Tenths := Tenths + 1;
    end;
    if not LumenRuns then
      Exit;
    if SuppressibleMsgBox(CustomMessage('StillOpen'), mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then
      Abort;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  // After the user said yes and before anything goes: Abort here leaves it all.
  if CurUninstallStep = usAppMutexCheck then
    WaitForLumen;
  if CurUninstallStep = usUninstall then
    RemoveEverything;
end;
