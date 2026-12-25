//! Setup on Windows, all under HKCU and the user's folders (no admin rights):
//!   `%LOCALAPPDATA%\Lumen\lumen.exe`                       the installed binary (by default)
//!   `%APPDATA%\...\Start Menu\Programs\Lumen.lnk`          its Start menu entry
//!   `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumen`   its "Apps & features" entry
//!   desktop shortcut   `Lumen.lnk` in the Desktop folder
//!   set as default     `HKCU\Software\Classes\Directory\shell` and `Drive\shell` (default) = open,
//!                      whose command is Lumen's; what another app had there is kept in
//!                      `HKCU\Software\LumenSetup` until the switch goes off.
//!                      And Win+E through the CLSID File Explorer's shortcut key opens
//!   right-click        the verb "OpenInLumen" on folders, folder backgrounds and drives
//!   add to PATH        the install folder in `HKCU\Environment` `Path`

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, KEY_WRITE, REG_DWORD, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows_sys::Win32::UI::Shell::SHCopyKeyW;

use crate::i18n::tr;

use super::{Origin, Record, Switches, System};

/// The binary's name in the install folder.
const BINARY: &str = "lumen.exe";
/// The shortcuts' name, in the Start menu and on the Desktop.
const LINK: &str = "Lumen.lnk";
/// The classes a folder opens through: folders and drives.
const FOLDERS: [&str; 2] = ["Directory", "Drive"];
/// The folder verb that opens Lumen when a folder is double-clicked: the
/// shell's own, so the right-click menu gets no entry of Lumen's from it.
const DEFAULT_VERB: &str = "open";
/// The default verb up to 0.23.2, hidden with `ProgrammaticAccessOnly`. The
/// shell skips a hidden verb as the default, so another app's verb opened the
/// folders of the Run dialog: Setup replaces it.
const OLD_DEFAULT_VERB: &str = "lumen";
/// The value that marks a folder class's saved verbs while its `open` is being
/// swapped: a run stopped halfway left the saved ones as the good copy.
const MOVING: &str = "Moving";
/// The verb of the right-click entry.
const RIGHT_CLICK_VERB: &str = "OpenInLumen";
/// The text of the right-click entry.
const RIGHT_CLICK_LABEL: &str = "Open in Lumen";
/// The class File Explorer's shortcut key (Win+E) opens a new window through.
const EXPLORER_CLSID: &str = "{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";
/// What the Apps & features entry shows as publisher.
const PUBLISHER: &str = "Lumen";
/// The `--setup` flag opens the Setup screen: what the Apps & features
/// "Uninstall" button runs.
const SETUP_FLAG: &str = "--setup";
/// How long each window may take to answer the PATH change broadcast.
const BROADCAST_TIMEOUT_MS: u32 = 1000;
/// What a Setup script prints when it ran to the end.
const SCRIPT_DONE: &str = "Lumen: done. Reopen Lumen Setup to see the switches.";
/// The functions a Setup script's steps call. Through .NET's registry, as
/// `write_value` and the rest: PowerShell's `New-Item -Force` would empty a
/// key that exists. PATH keeps its value's type and its %VARIABLES%, which
/// `[Environment]::SetEnvironmentVariable` expands and turns into REG_SZ.
const SCRIPT_HELPERS: &str = r#"    $ErrorActionPreference = 'Stop'
    $hkcu = [Microsoft.Win32.Registry]::CurrentUser
    function Set-Text([string]$key, [string]$name, [string]$value) { $k = $hkcu.CreateSubKey($key); $k.SetValue($name, $value, 'String'); $k.Close() }
    function Set-Dword([string]$key, [string]$name, [int]$value) { $k = $hkcu.CreateSubKey($key); $k.SetValue($name, $value, 'DWord'); $k.Close() }
    function Remove-Key([string]$key) { $hkcu.DeleteSubKeyTree($key, $false) }
    function Remove-KeyIfOurs([string]$key, [string]$command, [string]$value) {
        $k = $hkcu.OpenSubKey($command)
        if ($k) { $v = $k.GetValue(''); $k.Close(); if ($v -ceq $value) { Remove-Key $key } }
    }
    function Get-Text([string]$key) {
        $k = $hkcu.OpenSubKey($key)
        if ($k) {
            $v = $k.GetValue('', $null, 'DoNotExpandEnvironmentNames'); $k.Close()
            if ($v -is [string]) { $v }
        }
    }
    function Test-Moving([string]$key) {
        $k = $hkcu.OpenSubKey($key)
        if ($k) { $has = $k.GetValueNames() -contains 'Moving'; $k.Close(); $has } else { $false }
    }
    function Test-Key([string]$key) { $k = $hkcu.OpenSubKey($key); if ($k) { $k.Close(); $true } else { $false } }
    function Copy-Key([string]$from, [string]$to) {
        $a = $hkcu.OpenSubKey($from); $b = $hkcu.CreateSubKey($to)
        foreach ($n in $a.GetValueNames()) { $b.SetValue($n, $a.GetValue($n, $null, 'DoNotExpandEnvironmentNames'), $a.GetValueKind($n)) }
        foreach ($n in $a.GetSubKeyNames()) { Copy-Key "$from\$n" "$to\$n" }
        $a.Close(); $b.Close()
    }
    function Copy-Default([string]$from, [string]$to) {
        $a = $hkcu.OpenSubKey($from)
        if ($a -and $a.GetValueNames() -contains '') {
            $b = $hkcu.CreateSubKey($to)
            $b.SetValue('', $a.GetValue('', $null, 'DoNotExpandEnvironmentNames'), $a.GetValueKind(''))
        } else {
            $b = $hkcu.OpenSubKey($to, $true)
            if ($b) { $b.DeleteValue('', $false) }
        }
        if ($a) { $a.Close() }
        if ($b) { $b.Close() }
    }
    function Test-LumenOpen([string]$shell) { (Get-Text "$shell\open\command") -like '"*\lumen.exe" "%1"' }
    function Test-LumenDefault([string]$shell, [string]$saved) {
        $verb = Get-Text $shell
        ($verb -eq 'lumen') -or ($verb -eq 'OpenInLumen') -or (($verb -eq 'open') -and ((Test-LumenOpen $shell) -or ((Test-Key $saved) -and -not (Test-Key "$shell\open"))))
    }
    function Set-FolderDefault([string]$shell, [string]$saved, [string]$command) {
        $opens = Test-LumenOpen $shell
        $moving = Test-Moving $saved
        if (-not (Test-LumenDefault $shell $saved)) { Copy-Default $shell $saved }
        if (-not $opens) {
            if (-not $moving) {
                Remove-Key "$saved\open"
                if (Test-Key "$shell\open") { Copy-Key "$shell\open" "$saved\open" }
            }
            Set-Text $saved 'Moving' ''
            Remove-Key "$shell\open"
        }
        Set-Text "$shell\open\command" '' $command
        Set-Text $shell '' 'open'
        Remove-Key "$shell\lumen"
        $k = $hkcu.CreateSubKey($saved); $k.DeleteValue('Moving', $false); $k.Close()
    }
    function Remove-FolderDefault([string]$shell, [string]$saved) {
        $swap = (Test-LumenOpen $shell) -or (Test-Moving $saved)
        if (Test-LumenDefault $shell $saved) { Copy-Default $saved $shell }
        if ($swap) {
            Set-Text $saved 'Moving' ''
            Remove-Key "$shell\open"
            if (Test-Key "$saved\open") { Copy-Key "$saved\open" "$shell\open" }
        }
        Remove-Key "$shell\lumen"
        Remove-Key $saved
    }
    function Remove-File([string]$file) { if ([IO.File]::Exists($file)) { [IO.File]::Delete($file) } }
    function Set-Shortcut([string]$link, [string]$target) {
        [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($link)) | Out-Null
        $s = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
        $s.TargetPath = $target; $s.WorkingDirectory = [IO.Path]::GetDirectoryName($target)
        $s.IconLocation = "$target,0"; $s.Description = 'Lumen'; $s.Save()
    }
    function Write-Record([string]$file, [string]$text) {
        [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($file)) | Out-Null
        [IO.File]::WriteAllText($file, $text)
    }
    function Set-PathEntry([string]$key, [string]$dir, [bool]$on) {
        $k = $hkcu.CreateSubKey($key)
        $kind = 'ExpandString'; $old = ''
        if ($k.GetValueNames() -contains 'Path') {
            $kind = $k.GetValueKind('Path')
            if ($kind -ne 'String' -and $kind -ne 'ExpandString') { throw "HKCU\$key Path is not text" }
            $old = [string]$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        }
        $plain = { param($e) $e.Trim().TrimEnd('\', '/').ToLowerInvariant() }
        $entries = New-Object 'Collections.Generic.List[string]'
        if ($old -ne '') { $entries.AddRange([string[]]($old -split ';')) }
        $has = @($entries | Where-Object { (& $plain $_) -eq (& $plain $dir) }).Count -gt 0
        if ($on -and -not $has) {
            if ($entries.Count -gt 0 -and $entries[$entries.Count - 1] -eq '') { $entries.RemoveAt($entries.Count - 1) }
            $entries.Add($dir)
        } elseif (-not $on -and $has) {
            $kept = New-Object 'Collections.Generic.List[string]'
            foreach ($e in $entries) { if ((& $plain $e) -ne (& $plain $dir)) { $kept.Add($e) } }
            $entries = $kept
        } else { $k.Close(); return }
        $joined = $entries -join ';'
        # Lumen's was the last entry: no empty value stays behind.
        if ($joined -eq '' -and -not $on) { $k.DeleteValue('Path') } else { $k.SetValue('Path', $joined, $kind) }
        $k.Close()
    }
"#;

pub struct Windows {
    /// The running binary.
    pub exe: PathBuf,
    /// Where Install remembers the folder; `None` when there are no settings.
    pub record_file: Option<PathBuf>,
    /// The HKCU subkey that holds `Classes` and `Microsoft\Windows\...`:
    /// `Software`. Tests use their own so they never touch the user's.
    pub software: String,
    /// The HKCU subkey with the user's `Path`: `Environment`.
    pub environment: String,
    /// The Start menu's Programs folder.
    pub start_menu: PathBuf,
    /// The Desktop folder; `None` when Windows has none.
    pub desktop: Option<PathBuf>,
    /// Where Install goes by default: `%LOCALAPPDATA%\Lumen`.
    pub default_dir: PathBuf,
    /// Where uninstalling the running copy moves its exe: `%TEMP%`.
    pub temp: PathBuf,
    /// Tells Explorer and the other windows about the changes. Off under
    /// test: it would reach the real desktop.
    pub run_tools: bool,
}

impl Windows {
    pub fn from_env(record_file: Option<PathBuf>) -> Option<Self> {
        let env_dir = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute());
        Some(Self {
            exe: std::env::current_exe().ok()?,
            record_file,
            software: "Software".into(),
            environment: "Environment".into(),
            start_menu: env_dir("APPDATA")?.join(r"Microsoft\Windows\Start Menu\Programs"),
            desktop: known_desktop(),
            default_dir: env_dir("LOCALAPPDATA")?.join("Lumen"),
            temp: std::env::temp_dir(),
            run_tools: true,
        })
    }

    fn record(&self) -> Option<Record> {
        Record::load(self.record_file.as_deref()?)
    }

    /// The folder Lumen was installed to; `None` when it is not installed.
    fn installed_dir(&self) -> Option<PathBuf> {
        match self.origin() {
            Origin::Installed { record, .. } => Some(record.dir),
            _ => None,
        }
    }

    fn start_menu_link(&self) -> PathBuf {
        self.start_menu.join(LINK)
    }

    fn desktop_link(&self) -> Option<PathBuf> {
        Some(self.desktop.as_ref()?.join(LINK))
    }

    /// `HKCU\<software>\Classes\<rest>`, without the `HKCU\`.
    fn classes(&self, rest: &str) -> String {
        format!(r"{}\Classes\{rest}", self.software)
    }

    /// The command Win+E runs: Lumen's while it is the default, or another app's.
    fn win_e_command(&self) -> String {
        self.classes(&format!(r"CLSID\{EXPLORER_CLSID}\shell\opennewwindow\command"))
    }

    /// Whether Win+E starts `target`.
    fn win_e_is(&self, target: &Path) -> bool {
        let Ok(exe) = quotable(target) else { return false };
        matches!(read_value(&self.win_e_command(), ""), Ok(Some((command, _))) if command == format!("\"{exe}\""))
    }

    /// Whether Set as default left keys of Lumen's behind: another app took
    /// the folders' default, so the switch reads off, but Lumen's verbs and
    /// Win+E key are still there.
    fn default_leftovers(&self, target: &Path) -> bool {
        key_exists(&self.saved_root())
            || FOLDERS.iter().map(|kind| self.shell(kind)).any(|shell| key_exists(&format!(r"{shell}\{OLD_DEFAULT_VERB}")) || opens_lumen(&shell))
            || self.win_e_is(target)
    }

    /// Whether folders open in Lumen, but not as Setup writes it now: through
    /// the hidden verb of an older Lumen, or a Lumen in another folder.
    /// Only those of [`FOLDERS`]: another app may have taken the other one.
    fn default_outdated(&self, target: &Path) -> Vec<&'static str> {
        let Ok(exe) = quotable(target) else { return Vec::new() };
        let outdated = |kind: &&str| {
            let shell = self.shell(kind);
            default_is_lumen(&shell)
                && !(value_is(&shell, DEFAULT_VERB) && value_is(&format!(r"{shell}\{DEFAULT_VERB}\command"), &folder_command(&exe)))
        };
        FOLDERS.into_iter().filter(outdated).collect()
    }

    /// The verbs of `kind` (one of [`FOLDERS`]).
    fn shell(&self, kind: &str) -> String {
        self.classes(&format!(r"{kind}\shell"))
    }

    /// Where Set as default keeps what another app had, to give it back:
    /// under it, each of [`FOLDERS`] with its default verb and its `open`.
    fn saved_root(&self) -> String {
        format!(r"{}\LumenSetup", self.software)
    }

    fn saved(&self, kind: &str) -> String {
        format!(r"{}\{kind}", self.saved_root())
    }

    fn uninstall_key(&self) -> String {
        format!(r"{}\Microsoft\Windows\CurrentVersion\Uninstall\Lumen", self.software)
    }

    /// Tells Explorer that file types and their verbs changed, so it does not
    /// wait for a restart to show them.
    fn refresh_associations(&self) {
        if self.run_tools {
            use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
            // SAFETY: the event takes no items.
            unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
        }
    }

    /// Tells the running programs that the environment changed: Explorer
    /// starts the apps from its menus with it.
    fn refresh_environment(&self) {
        if self.run_tools {
            use windows::Win32::Foundation::{LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
            let area = wide("Environment");
            // SAFETY: `area` outlives the call, which is synchronous.
            unsafe {
                SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(area.as_ptr() as isize), SMTO_ABORTIFHUNG, BROADCAST_TIMEOUT_MS, None);
            }
        }
    }

    fn set_desktop_shortcut(&self, on: bool, target: &Path) -> Result<(), String> {
        let Some(file) = self.desktop_link() else {
            return if on { Err(tr!("This PC has no Desktop folder").into()) } else { Ok(()) };
        };
        if !on {
            return super::remove_file(&file).map_err(|err| tr!("Cannot remove {0}: {1}", file.display(), err));
        }
        write_shortcut(&file, target)
    }

    fn set_default(&self, on: bool, target: &Path) -> Result<(), String> {
        if !on {
            let mut errors: Vec<String> = FOLDERS.iter().filter_map(|kind| self.unset_folder(kind).err()).collect();
            if errors.is_empty() {
                errors.extend(delete_tree(&self.saved_root()).err());
            }
            // Only Lumen's Win+E: another app may have taken it since.
            if self.win_e_is(target) {
                errors.extend(delete_tree(&self.classes(&format!(r"CLSID\{EXPLORER_CLSID}"))).err());
            }
            return if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) };
        }
        self.set_folders(&FOLDERS, target)?;
        // Win+E opens a new window through this class's verb.
        let exe = quotable(target)?;
        let verb = self.win_e_command();
        write_value(&verb, "", REG_SZ, &format!("\"{exe}\""))?;
        write_value(&verb, "DelegateExecute", REG_SZ, "")
    }

    /// Makes `target` open `kinds` (of [`FOLDERS`]), keeping what another app had.
    fn set_folders(&self, kinds: &[&str], target: &Path) -> Result<(), String> {
        let command = folder_command(&quotable(target)?);
        for kind in kinds {
            let (shell, saved) = (self.shell(kind), self.saved(kind));
            let open = format!(r"{shell}\{DEFAULT_VERB}");
            let opens = opens_lumen(&shell);
            // What is Lumen's already is not another app's to give back.
            let moving = is_moving(&saved);
            if !default_was_lumen(&shell, &saved) {
                copy_default(&shell, &saved)?;
            }
            if !opens {
                let kept = format!(r"{saved}\{DEFAULT_VERB}");
                if !moving {
                    delete_tree(&kept)?;
                    if key_exists(&open) {
                        copy_tree(&open, &kept)?;
                    }
                }
                write_value(&saved, MOVING, REG_SZ, "")?;
                delete_tree(&open)?;
            }
            write_value(&format!(r"{open}\command"), "", REG_SZ, &command)?;
            write_value(&shell, "", REG_SZ, DEFAULT_VERB)?;
            delete_tree(&format!(r"{shell}\{OLD_DEFAULT_VERB}"))?;
            // The saved key stays even when empty: it tells the default is Lumen's.
            create(&saved, KEY_WRITE)?;
            delete_value(&saved, MOVING)?;
        }
        Ok(())
    }

    /// Gives `kind` back to what it had before Lumen. Only what is still
    /// Lumen's: what another app took since stays.
    fn unset_folder(&self, kind: &str) -> Result<(), String> {
        let (shell, saved) = (self.shell(kind), self.saved(kind));
        let swap = opens_lumen(&shell) || is_moving(&saved);
        if default_was_lumen(&shell, &saved) {
            copy_default(&saved, &shell)?;
        }
        if swap {
            write_value(&saved, MOVING, REG_SZ, "")?;
            let (open, kept) = (format!(r"{shell}\{DEFAULT_VERB}"), format!(r"{saved}\{DEFAULT_VERB}"));
            delete_tree(&open)?;
            if key_exists(&kept) {
                copy_tree(&kept, &open)?;
            }
        }
        delete_tree(&format!(r"{shell}\{OLD_DEFAULT_VERB}"))?;
        delete_tree(&saved)
    }

    /// The keys holding the right-click verb, with what each passes Lumen.
    fn right_click_keys(&self) -> [(String, &'static str); 3] {
        let key = |at: &str| self.classes(&format!(r"{at}\shell\{RIGHT_CLICK_VERB}"));
        [(key("Directory"), "%1"), (key(r"Directory\Background"), "%V"), (key("Drive"), "%1")]
    }

    fn set_right_click(&self, on: bool, target: &Path) -> Result<(), String> {
        if !on {
            let errors: Vec<String> = self.right_click_keys().iter().filter_map(|(key, _)| delete_tree(key).err()).collect();
            return if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) };
        }
        let exe = quotable(target)?;
        for (key, argument) in self.right_click_keys() {
            write_value(&key, "MUIVerb", REG_SZ, RIGHT_CLICK_LABEL)?;
            write_value(&key, "Icon", REG_SZ, &exe)?;
            write_value(&format!(r"{key}\command"), "", REG_SZ, &format!("\"{exe}\" \"{argument}\""))?;
        }
        Ok(())
    }

    fn set_path(&self, on: bool, dir: &Path) -> Result<(), String> {
        let dir = text(dir)?;
        if dir.contains(';') {
            return Err(tr!("A folder with a ; in its name cannot be on the PATH: {0}", dir));
        }
        // The value keeps its type: %USERPROFILE% and the like stay unexpanded.
        let (before, kind) = read_value(&self.environment, "Path")?.unwrap_or((String::new(), REG_EXPAND_SZ));
        let after = path_with(&before, &dir, on);
        if after == before {
            return Ok(());
        }
        if after.is_empty() && !on {
            // Lumen's was the last entry: no empty value stays behind.
            delete_value(&self.environment, "Path")?;
        } else {
            write_value(&self.environment, "Path", kind, &after)?;
        }
        self.refresh_environment();
        Ok(())
    }

    /// Windows cannot delete the exe that is running, but it can move it on
    /// the same drive: the exe goes to `%TEMP%`, which Windows cleans up, so
    /// the install folder is removed at once and no helper process outlives
    /// Lumen (a hidden shell deleting the exe made Defender call it a trojan).
    fn park_running(&self, exe: &Path) -> Result<(), String> {
        let parked = self.temp.join(format!("lumen-uninstalled-{}.exe", std::process::id()));
        std::fs::rename(exe, &parked)
            .map_err(|err| tr!("Cannot move {0} out of its folder: {1}. Delete it after closing Lumen.", exe.display(), err))
    }
}

impl System for Windows {
    fn origin(&self) -> Origin {
        // Windows has no package manager Lumen comes from.
        super::origin(&self.exe, false, self.record(), BINARY, self.default_dir.clone())
    }

    fn read(&self) -> Switches {
        match self.installed_dir() {
            Some(dir) => self.read_at(&dir),
            None => Switches::default(),
        }
    }

    fn install_script(&self, dir: &Path, want: Switches) -> Result<String, String> {
        if !dir.is_absolute() {
            return Err(tr!("Choose a full path, not {0}", dir.display()));
        }
        let record_file = self.record_file.as_deref().ok_or(tr!("Lumen has no settings folder to remember the install in"))?;
        let shown = quotable(&dir.join(BINARY))?;
        super::check_free(&self.exe, dir, BINARY, self.record().as_ref())?;
        let binary = dir.join(BINARY);
        let kb = std::fs::metadata(&self.exe).map(|meta| meta.len().div_ceil(1024)).unwrap_or(0);
        let mut body = vec!["# Copy Lumen, add it to the Start menu and to Settings > Apps".to_owned()];
        if !super::same_file(&self.exe, &binary) {
            body.push(format!("[IO.Directory]::CreateDirectory({}) | Out-Null", ps(&text(dir)?)));
            body.push(format!("[IO.File]::Copy({}, {}, $true)", ps(&text(&self.exe)?), ps(&shown)));
        }
        body.push(format!("Set-Shortcut {} {}", ps(&text(&self.start_menu_link())?), ps(&shown)));
        let key = ps(&self.uninstall_key());
        for (name, value) in [
            ("DisplayName", "Lumen".to_owned()),
            ("DisplayVersion", env!("CARGO_PKG_VERSION").to_owned()),
            ("Publisher", PUBLISHER.to_owned()),
            ("DisplayIcon", shown.clone()),
            ("InstallLocation", text(dir)?),
            ("UninstallString", format!("\"{shown}\" {SETUP_FLAG}")),
        ] {
            body.push(format!("Set-Text {key} '{name}' {}", ps(&value)));
        }
        for (name, value) in [("NoModify", 1), ("NoRepair", 1), ("EstimatedSize", u32::try_from(kb).unwrap_or(u32::MAX))] {
            body.push(format!("Set-Dword {key} '{name}' {value}"));
        }
        let record = Record { dir: dir.to_path_buf(), version: env!("CARGO_PKG_VERSION").into() }.to_text();
        body.push(format!("Write-Record {} {}", ps(&text(record_file)?), ps(&record)));
        // As install's apply: from what the machine has for that folder.
        body.extend(self.switch_steps(self.read_at(dir), want, dir)?);
        Ok(self.script("install Lumen", &body))
    }

    fn apply_script(&self, want: Switches) -> Result<String, String> {
        let dir = self.installed_dir().ok_or(tr!("Lumen is not installed"))?;
        let body = self.switch_steps(self.read(), want, &dir)?;
        Ok(self.script("change the switches", &body))
    }

    fn apply(&self, want: Switches) -> Result<(), String> {
        let dir = self.installed_dir().ok_or(tr!("Lumen is not installed"))?;
        let target = dir.join(BINARY);
        let now = self.read();
        let mut errors = Vec::new();
        let mut step = |result: Result<(), String>| {
            if let Err(err) = result {
                errors.push(err);
            }
        };
        if want.desktop_shortcut != now.desktop_shortcut {
            step(self.set_desktop_shortcut(want.desktop_shortcut, &target));
        }
        let mut associations = false;
        if want.default != now.default || (!want.default && self.default_leftovers(&target)) {
            step(self.set_default(want.default, &target));
            associations = true;
        } else if want.default {
            // Not Win+E: it works, or another app took it.
            let outdated = self.default_outdated(&target);
            if !outdated.is_empty() {
                step(self.set_folders(&outdated, &target));
                associations = true;
            }
        }
        if want.right_click != now.right_click {
            step(self.set_right_click(want.right_click, &target));
            associations = true;
        }
        if want.path != now.path {
            step(self.set_path(want.path, &dir));
        }
        if associations {
            self.refresh_associations();
        }
        if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
    }

    fn install(&self, dir: &Path, want: Switches) -> Result<(), String> {
        if !dir.is_absolute() {
            return Err(tr!("Choose a full path, not {0}", dir.display()));
        }
        let record_file = self.record_file.as_deref().ok_or(tr!("Lumen has no settings folder to remember the install in"))?;
        // Before anything is copied: the paths go quoted into the registry.
        let shown = quotable(&dir.join(BINARY))?;
        super::check_free(&self.exe, dir, BINARY, self.record().as_ref())?;
        let binary = super::copy_binary(&self.exe, dir, BINARY).map_err(|err| tr!("Cannot copy Lumen to {0}: {1}", dir.display(), err))?;
        write_shortcut(&self.start_menu_link(), &binary)?;
        self.register_uninstall(dir, &shown, &binary)?;
        Record { dir: dir.to_path_buf(), version: env!("CARGO_PKG_VERSION").into() }
            .save(record_file)
            .map_err(|err| tr!("Cannot write {0}: {1}", record_file.display(), err))?;
        self.apply(want)
    }

    fn uninstall(&self) -> Result<(), String> {
        let Origin::Installed { record, running_it } = self.origin() else {
            return Err(tr!("Lumen is not installed").into());
        };
        self.apply(Switches::default())?;
        let link = self.start_menu_link();
        super::remove_file(&link).map_err(|err| tr!("Cannot remove {0}: {1}", link.display(), err))?;
        delete_tree(&self.uninstall_key())?;
        if let Some(file) = &self.record_file {
            super::remove_file(file).map_err(|err| tr!("Cannot remove {0}: {1}", file.display(), err))?;
        }
        let exe = record.dir.join(BINARY);
        if running_it {
            self.park_running(&exe)?;
        } else {
            super::remove_file(&exe).map_err(|err| tr!("Cannot remove {0}: {1}", exe.display(), err))?;
        }
        // Only when empty: the folder may hold the user's own files.
        let _ = std::fs::remove_dir(&record.dir);
        Ok(())
    }
}

impl Windows {
    /// The switches as the machine has them for a Lumen in `dir`.
    fn read_at(&self, dir: &Path) -> Switches {
        let path = read_value(&self.environment, "Path");
        Switches {
            desktop_shortcut: self.desktop_link().is_some_and(|file| file.is_file()),
            default: default_is_lumen(&self.shell(FOLDERS[0])),
            right_click: key_exists(&self.right_click_keys()[0].0),
            path: matches!(path, Ok(Some((value, _))) if path_has(&value, &dir.to_string_lossy())),
        }
    }

    /// The script lines that turn each switch from `now` to `want`, writing
    /// what `apply` writes, for a Lumen in `dir`.
    fn switch_steps(&self, now: Switches, want: Switches, dir: &Path) -> Result<Vec<String>, String> {
        let target = quotable(&dir.join(BINARY))?;
        let exe = ps(&target);
        let mut body = Vec::new();
        let mut step = |name: &str, on: bool| body.push(format!("# {name}: {}", if on { "on" } else { "off" }));
        let mut lines = Vec::new();
        if want.desktop_shortcut != now.desktop_shortcut {
            step("Desktop shortcut", want.desktop_shortcut);
            match (self.desktop_link(), want.desktop_shortcut) {
                (None, true) => return Err(tr!("This PC has no Desktop folder").into()),
                (None, false) => {}
                (Some(link), true) => lines.push(vec![format!("Set-Shortcut {} {exe}", ps(&text(&link)?))]),
                (Some(link), false) => lines.push(vec![format!("Remove-File {}", ps(&text(&link)?))]),
            }
        }
        let changed = want.default != now.default || (!want.default && self.default_leftovers(&dir.join(BINARY)));
        let kinds = if changed { FOLDERS.to_vec() } else if want.default { self.default_outdated(&dir.join(BINARY)) } else { Vec::new() };
        if !kinds.is_empty() {
            step("Set as default", want.default);
            let mut part = Vec::new();
            for kind in kinds {
                let (shell, saved) = (ps(&self.shell(kind)), ps(&self.saved(kind)));
                if want.default {
                    part.push(format!("Set-FolderDefault {shell} {saved} {}", ps(&folder_command(&target))));
                } else {
                    part.push(format!("Remove-FolderDefault {shell} {saved}"));
                }
            }
            if !want.default {
                part.push(format!("Remove-Key {}", ps(&self.saved_root())));
            }
            if !changed {
                // Only the folders are outdated, as Modify.
            } else if want.default {
                // Win+E opens a new window through this class's verb.
                let verb = ps(&self.classes(&format!(r"CLSID\{EXPLORER_CLSID}\shell\opennewwindow\command")));
                part.push(format!("Set-Text {verb} '' {}", ps(&format!("\"{target}\""))));
                part.push(format!("Set-Text {verb} 'DelegateExecute' ''"));
            } else {
                // Only Lumen's Win+E, as Modify.
                let clsid = ps(&self.classes(&format!(r"CLSID\{EXPLORER_CLSID}")));
                part.push(format!("Remove-KeyIfOurs {clsid} {} {}", ps(&self.win_e_command()), ps(&format!("\"{target}\""))));
            }
            lines.push(part);
        }
        if want.right_click != now.right_click {
            step("Right-click entries", want.right_click);
            let mut part = Vec::new();
            for (key, argument) in self.right_click_keys() {
                if want.right_click {
                    part.push(format!("Set-Text {} 'MUIVerb' {}", ps(&key), ps(RIGHT_CLICK_LABEL)));
                    part.push(format!("Set-Text {} 'Icon' {exe}", ps(&key)));
                    part.push(format!("Set-Text {} '' {}", ps(&format!(r"{key}\command")), ps(&format!("\"{target}\" \"{argument}\""))));
                } else {
                    part.push(format!("Remove-Key {}", ps(&key)));
                }
            }
            lines.push(part);
        }
        if want.path != now.path {
            step("Add to PATH", want.path);
            let dir = text(dir)?;
            if dir.contains(';') {
                return Err(tr!("A folder with a ; in its name cannot be on the PATH: {0}", dir));
            }
            let mut part = vec![format!("Set-PathEntry {} {} ${}", ps(&self.environment), ps(&dir), want.path)];
            if self.run_tools {
                // Setting no variable still tells the running programs that the environment changed.
                part.push("[Environment]::SetEnvironmentVariable('LumenSetupRefresh', $null, 'User')".into());
            }
            lines.push(part);
        }
        // Each step's comment, then its lines.
        let comments = std::mem::take(&mut body);
        for (comment, part) in comments.into_iter().zip(lines) {
            body.push(comment);
            body.extend(part);
        }
        Ok(body)
    }

    /// The whole script around `body`: one block, so a step that fails stops the rest.
    fn script(&self, what: &str, body: &[String]) -> String {
        let mut out = format!("# Lumen {} Setup: {what}. Paste it into PowerShell; it needs no admin rights.\n& {{\n", env!("CARGO_PKG_VERSION"));
        out.push_str(SCRIPT_HELPERS);
        out.push_str("    try {\n");
        for line in body {
            out.push_str("    ");
            out.push_str(line);
            out.push('\n');
        }
        out.push_str(&format!("    Write-Host {}\n", ps(SCRIPT_DONE)));
        out.push_str("    } catch { Write-Host \"Lumen: stopped: $_\" -ForegroundColor Red }\n}\n");
        out
    }
}

impl Windows {
    /// The Apps & features entry. Its Uninstall button runs Lumen's Setup.
    fn register_uninstall(&self, dir: &Path, exe: &str, binary: &Path) -> Result<(), String> {
        let key = self.uninstall_key();
        let kb = std::fs::metadata(binary).map(|meta| meta.len().div_ceil(1024)).unwrap_or(0);
        write_value(&key, "DisplayName", REG_SZ, "Lumen")?;
        write_value(&key, "DisplayVersion", REG_SZ, env!("CARGO_PKG_VERSION"))?;
        write_value(&key, "Publisher", REG_SZ, PUBLISHER)?;
        write_value(&key, "DisplayIcon", REG_SZ, exe)?;
        write_value(&key, "InstallLocation", REG_SZ, &text(dir)?)?;
        write_value(&key, "UninstallString", REG_SZ, &format!("\"{exe}\" {SETUP_FLAG}"))?;
        write_dword(&key, "NoModify", 1)?;
        write_dword(&key, "NoRepair", 1)?;
        write_dword(&key, "EstimatedSize", u32::try_from(kb).unwrap_or(u32::MAX))
    }
}

/// The command that opens a folder in the Lumen at `exe`.
fn folder_command(exe: &str) -> String {
    format!("\"{exe}\" \"%1\"")
}

/// Whether the default value of `HKCU\<key>` is the text `want`, in any case.
fn value_is(key: &str, want: &str) -> bool {
    matches!(read_value(key, ""), Ok(Some((value, _))) if value.eq_ignore_ascii_case(want))
}

/// Whether the `open` verb under `shell` starts a Lumen, in any folder.
fn opens_lumen(shell: &str) -> bool {
    let Ok(Some((command, _))) = read_value(&format!(r"{shell}\{DEFAULT_VERB}\command"), "") else { return false };
    command.starts_with('"') && command.to_ascii_lowercase().ends_with(&folder_command(&format!(r"\{BINARY}"))[1..])
}

/// Whether the default verb under `shell` is one of Lumen's: `open` while it
/// starts Lumen, an older Lumen's, or the right-click entry's (the way around
/// the older one's bug, set by hand).
fn default_is_lumen(shell: &str) -> bool {
    value_is(shell, OLD_DEFAULT_VERB) || value_is(shell, RIGHT_CLICK_VERB) || (value_is(shell, DEFAULT_VERB) && opens_lumen(shell))
}

/// [`default_is_lumen`], or `open` with nothing behind it since another app
/// deleted Lumen's: what is `saved` still has to be given back.
fn default_was_lumen(shell: &str, saved: &str) -> bool {
    default_is_lumen(shell) || (value_is(shell, DEFAULT_VERB) && key_exists(saved) && !key_exists(&format!(r"{shell}\{DEFAULT_VERB}")))
}

/// Whether a swap of the verbs in `saved` was stopped halfway.
fn is_moving(saved: &str) -> bool {
    matches!(read_raw(saved, MOVING), Ok(Some(_)))
}

/// `path` as text for a registry value or a command line; refused when it
/// cannot be one, or holds a `"` (it could not be quoted in a command).
fn quotable(path: &Path) -> Result<String, String> {
    let shown = text(path)?;
    if shown.contains('"') {
        return Err(tr!("Lumen cannot start from a path holding \": {0}", shown));
    }
    Ok(shown)
}

fn text(path: &Path) -> Result<String, String> {
    path.to_str().map(str::to_owned).ok_or_else(|| tr!("Lumen cannot use a path that is not Unicode: {0}", path.display()))
}

/// Whether the `;`-separated PATH `value` already names `dir`: the case and a
/// trailing backslash do not tell folders apart on Windows.
fn path_has(value: &str, dir: &str) -> bool {
    value.split(';').any(|entry| same_entry(entry, dir))
}

fn same_entry(a: &str, b: &str) -> bool {
    let plain = |entry: &str| entry.trim().trim_end_matches(['\\', '/']).to_lowercase();
    plain(a) == plain(b)
}

/// The PATH `value` with `dir` added at the end, or removed, if it is not
/// already so. Every other entry stays exactly as it was.
fn path_with(value: &str, dir: &str, on: bool) -> String {
    let mut entries: Vec<&str> = value.split(';').collect();
    let has = entries.iter().any(|entry| same_entry(entry, dir));
    match (on, has) {
        (true, false) => {
            // A value that ends with ; has no entry after it.
            if entries.last() == Some(&"") {
                entries.pop();
            }
            entries.push(dir);
        }
        (false, true) => entries.retain(|entry| !same_entry(entry, dir)),
        _ => return value.to_owned(),
    }
    entries.join(";")
}

/// `text` as a PowerShell string that takes it literally: in single quotes,
/// its own quotes (and the typographic ones PowerShell also takes for
/// quotes) doubled. A line break is written "`n" between the lines: pasted
/// into the console, a string over several lines gets extra line breaks.
fn ps(text: &str) -> String {
    let quoted: Vec<String> = text
        .split('\n')
        .map(|line| {
            let mut out = String::from("'");
            for c in line.chars() {
                if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
                    out.push(c);
                }
                out.push(c);
            }
            out.push('\'');
            out
        })
        .collect();
    match quoted.as_slice() {
        [one] => one.clone(),
        // In parentheses: a command's argument, not three.
        lines => format!("({})", lines.join(" + \"`n\" + ")),
    }
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(Some(0)).collect()
}

/// The Desktop folder, wherever Windows has it (OneDrive moves it).
fn known_desktop() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: the string is the shell's, copied before it is freed.
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let folder = PathBuf::from(OsString::from_wide(path.as_wide()));
        CoTaskMemFree(Some(path.0 as *const _));
        Some(folder)
    }
}

/// COM on this thread for as long as it lives.
struct Com(bool);

impl Com {
    fn start() -> Self {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        // SAFETY: balanced by the drop when it worked. A thread that already
        // has another model (winit's) answers an error and keeps it.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the CoInitializeEx that worked.
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

/// A shortcut at `link` that starts `target`, with its icon.
fn write_shortcut(link: &Path, target: &Path) -> Result<(), String> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{Interface, PCWSTR};
    if let Some(dir) = link.parent() {
        std::fs::create_dir_all(dir).map_err(|err| tr!("Cannot create {0}: {1}", dir.display(), err))?;
    }
    let _com = Com::start();
    let (target_w, folder_w, link_w) = (wide(target), wide(target.parent().unwrap_or(target)), wide(link));
    // SAFETY: the wide strings outlive the calls, which are synchronous.
    let made = unsafe {
        (|| -> windows::core::Result<()> {
            let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shortcut.SetPath(PCWSTR(target_w.as_ptr()))?;
            shortcut.SetWorkingDirectory(PCWSTR(folder_w.as_ptr()))?;
            shortcut.SetIconLocation(PCWSTR(target_w.as_ptr()), 0)?;
            shortcut.SetDescription(PCWSTR(wide("Lumen").as_ptr()))?;
            shortcut.cast::<IPersistFile>()?.Save(PCWSTR(link_w.as_ptr()), true)
        })()
    };
    made.map_err(|err| tr!("Cannot write {0}: {1}", link.display(), err))
}

/// An open registry key, closed on drop.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful open or create.
        unsafe { RegCloseKey(self.0) };
    }
}

fn registry_error(action: &str, path: &str, code: u32) -> String {
    tr!("Cannot {0} HKCU\\{1}: {2}", action, path, std::io::Error::from_raw_os_error(code as i32))
}

/// `HKCU\<path>`; `None` when it does not exist.
fn open(path: &str, access: u32) -> Result<Option<Key>, String> {
    let mut key: HKEY = null_mut();
    // SAFETY: the path is nul-terminated and `key` receives the handle.
    let code = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide(path).as_ptr(), 0, access, &mut key) };
    match code {
        ERROR_SUCCESS => Ok(Some(Key(key))),
        ERROR_FILE_NOT_FOUND => Ok(None),
        _ => Err(registry_error(tr!("read"), path, code)),
    }
}

fn key_exists(path: &str) -> bool {
    matches!(open(path, KEY_READ), Ok(Some(_)))
}

/// The value `name` ("" is the key's default) of `HKCU\<path>` as it is, and
/// its type; `None` when the key or value is missing.
fn read_raw(path: &str, name: &str) -> Result<Option<(Vec<u8>, u32)>, String> {
    let Some(key) = open(path, KEY_READ)? else { return Ok(None) };
    let name_w = wide(name);
    let (mut kind, mut size) = (0, 0);
    // SAFETY: the first call only asks for the size; the second fills `buf`,
    // which holds `size` bytes.
    let code = unsafe { RegQueryValueExW(key.0, name_w.as_ptr(), null(), &mut kind, null_mut(), &mut size) };
    match code {
        ERROR_SUCCESS => {}
        ERROR_FILE_NOT_FOUND => return Ok(None),
        _ => return Err(registry_error(tr!("read"), path, code)),
    }
    let mut buf = vec![0u8; size as usize];
    let code = unsafe { RegQueryValueExW(key.0, name_w.as_ptr(), null(), &mut kind, buf.as_mut_ptr(), &mut size) };
    if code != ERROR_SUCCESS {
        return Err(registry_error(tr!("read"), path, code));
    }
    buf.truncate(size as usize);
    Ok(Some((buf, kind)))
}

/// The text value `name` of `HKCU\<path>` and its type (`REG_SZ` or
/// `REG_EXPAND_SZ`); `None` when the key or value is missing.
fn read_value(path: &str, name: &str) -> Result<Option<(String, u32)>, String> {
    let Some((data, kind)) = read_raw(path, name)? else { return Ok(None) };
    // A value that is not text is another program's: never to be overwritten.
    if kind != REG_SZ && kind != REG_EXPAND_SZ {
        return Err(tr!("HKCU\\{0} {1} is not text", path, name));
    }
    let units: Vec<u16> = data.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
    Ok(Some((String::from_utf16_lossy(&units).trim_end_matches('\0').to_owned(), kind)))
}

/// `HKCU\<path>`, created when it does not exist.
fn create(path: &str, access: u32) -> Result<Key, String> {
    let mut key: HKEY = null_mut();
    // SAFETY: the path is nul-terminated and `key` receives the handle.
    let code = unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, wide(path).as_ptr(), 0, null(), REG_OPTION_NON_VOLATILE, access, null(), &mut key, null_mut()) };
    if code != ERROR_SUCCESS {
        return Err(registry_error(tr!("write"), path, code));
    }
    Ok(Key(key))
}

/// Copies the values and keys under `HKCU\<from>` to `HKCU\<to>`.
fn copy_tree(from: &str, to: &str) -> Result<(), String> {
    let Some(source) = open(from, KEY_READ)? else { return Ok(()) };
    // Not RegCopyTreeW: it copies who may use the keys too, and is refused.
    let target = create(to, KEY_WRITE)?;
    // SAFETY: both handles are open; no subkey means the whole source.
    match unsafe { SHCopyKeyW(source.0, null(), target.0, 0) } {
        ERROR_SUCCESS => Ok(()),
        code => Err(registry_error(tr!("write"), to, code)),
    }
}

/// Makes the default value of `HKCU\<to>` that of `HKCU\<from>`: none when it has none.
fn copy_default(from: &str, to: &str) -> Result<(), String> {
    match read_raw(from, "")? {
        Some((value, kind)) => write_raw(to, "", kind, &value),
        None => delete_value(to, ""),
    }
}

fn write_raw(path: &str, name: &str, kind: u32, data: &[u8]) -> Result<(), String> {
    let key = create(path, KEY_WRITE)?;
    // SAFETY: `data` is `data.len()` bytes.
    let code = unsafe { RegSetValueExW(key.0, wide(name).as_ptr(), 0, kind, data.as_ptr(), data.len() as u32) };
    if code != ERROR_SUCCESS {
        return Err(registry_error(tr!("write"), path, code));
    }
    Ok(())
}

/// Sets the text value `name` ("" is the key's default) of `HKCU\<path>`,
/// creating the key.
fn write_value(path: &str, name: &str, kind: u32, value: &str) -> Result<(), String> {
    let data: Vec<u8> = wide(value).iter().flat_map(|unit| unit.to_le_bytes()).collect();
    write_raw(path, name, kind, &data)
}

fn write_dword(path: &str, name: &str, value: u32) -> Result<(), String> {
    write_raw(path, name, REG_DWORD, &value.to_le_bytes())
}

/// Removes the value `name` ("" is the key's default); already gone is no error.
fn delete_value(path: &str, name: &str) -> Result<(), String> {
    let Some(key) = open(path, KEY_SET_VALUE)? else { return Ok(()) };
    // SAFETY: the name is nul-terminated.
    match unsafe { RegDeleteValueW(key.0, wide(name).as_ptr()) } {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        code => Err(registry_error(tr!("remove"), path, code)),
    }
}

/// Removes `HKCU\<path>` and everything under it; already gone is no error.
fn delete_tree(path: &str) -> Result<(), String> {
    // An empty path would be HKCU itself.
    if path.is_empty() {
        return Err(tr!("Cannot remove HKCU").into());
    }
    // SAFETY: the path is nul-terminated.
    match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(path).as_ptr()) } {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        code => Err(registry_error(tr!("remove"), path, code)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::ops::tests::fresh_fixture;

    /// A Windows system on a fresh fixture folder and its own registry
    /// subkey, which is deleted when the test ends (and when the next run of
    /// it starts, in case it was stopped).
    struct Fixture {
        windows: Windows,
        home: PathBuf,
    }

    impl std::ops::Deref for Fixture {
        type Target = Windows;
        fn deref(&self) -> &Windows {
            &self.windows
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = delete_tree(&self.windows.software);
            // The last fixture to go takes the parent with it.
            delete_if_empty(TEST_ROOT);
        }
    }

    /// The key every fixture's own subkey is under.
    const TEST_ROOT: &str = r"Software\LumenTest";

    /// Removes `HKCU\<path>` unless it has keys under it.
    fn delete_if_empty(path: &str) {
        // SAFETY: the path is nul-terminated. Windows refuses a key that has subkeys.
        unsafe { windows_sys::Win32::System::Registry::RegDeleteKeyW(HKEY_CURRENT_USER, wide(path).as_ptr()) };
    }

    /// A system started from `exe` in the fixture.
    fn system(name: &str, exe: &str) -> Fixture {
        let home = fresh_fixture(name);
        let exe = home.join(exe);
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "MZ").unwrap();
        std::fs::create_dir_all(home.join(r"AppData\Local\Temp")).unwrap();
        let software = format!(r"{TEST_ROOT}\{name}");
        delete_tree(&software).unwrap();
        let windows = Windows {
            exe,
            record_file: Some(home.join(r"AppData\Roaming\lumen\install")),
            environment: format!(r"{software}\Environment"),
            software,
            start_menu: home.join(r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs"),
            desktop: Some(home.join("Desktop")),
            default_dir: home.join(r"AppData\Local\Lumen"),
            temp: home.join(r"AppData\Local\Temp"),
            run_tools: false,
        };
        Fixture { windows, home }
    }

    fn installed(name: &str) -> Fixture {
        let fixture = system(name, r"Downloads\lumen.exe");
        let dir = fixture.home.join(r"AppData\Local\Lumen");
        fixture.install(&dir, Switches::default()).unwrap();
        fixture
    }

    fn all() -> Switches {
        Switches { desktop_shortcut: true, default: true, right_click: true, path: true }
    }

    /// The text value, or `None`.
    fn value(win: &Windows, key: &str, name: &str) -> Option<String> {
        read_value(&format!(r"{}\{key}", win.software), name).unwrap().map(|(text, _)| text)
    }

    fn exists(win: &Windows, key: &str) -> bool {
        key_exists(&format!(r"{}\{key}", win.software))
    }

    /// The text value of a key under `Classes` (the switches' own tree).
    fn class_value(win: &Windows, key: &str, name: &str) -> Option<String> {
        read_value(&win.classes(key), name).unwrap().map(|(text, _)| text)
    }

    fn class_exists(win: &Windows, key: &str) -> bool {
        key_exists(&win.classes(key))
    }

    #[test]
    fn started_from_a_download_lumen_is_not_installed() {
        let win = system("setup-windows-download", r"Downloads\lumen.exe");
        assert_eq!(win.origin(), Origin::NotInstalled { default_dir: win.home.join(r"AppData\Local\Lumen") });
        assert_eq!(win.read(), Switches::default());
        assert_eq!(win.apply(Switches::INSTALL), Err("Lumen is not installed".into()));
        assert_eq!(win.uninstall(), Err("Lumen is not installed".into()));
    }

    #[test]
    fn install_copies_lumen_and_adds_it_to_the_start_menu_and_apps_and_features() {
        let win = installed("setup-windows-install");
        let dir = win.home.join(r"AppData\Local\Lumen");
        let exe = dir.join("lumen.exe");
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "MZ");
        assert!(win.start_menu.join("Lumen.lnk").is_file());
        let record = Record { dir: dir.clone(), version: env!("CARGO_PKG_VERSION").into() };
        assert_eq!(win.origin(), Origin::Installed { record, running_it: false });
        assert_eq!(win.read(), Switches::default(), "no switch asked for, none on");
        let key = r"Microsoft\Windows\CurrentVersion\Uninstall\Lumen";
        let text = |name: &str| value(&win, key, name).unwrap_or_else(|| panic!("{name} is missing"));
        assert_eq!(text("DisplayName"), "Lumen");
        assert_eq!(text("DisplayVersion"), env!("CARGO_PKG_VERSION"));
        assert_eq!(text("Publisher"), "Lumen");
        assert_eq!(text("DisplayIcon"), exe.to_str().unwrap());
        assert_eq!(text("InstallLocation"), dir.to_str().unwrap());
        assert_eq!(text("UninstallString"), format!("\"{}\" --setup", exe.display()));
        let dword = |name: &str| {
            let mut data = [0u8; 4];
            let mut size = 4u32;
            let mut kind = 0;
            let key = open(&format!(r"{}\{key}", win.software), KEY_READ).unwrap().unwrap();
            let code = unsafe { RegQueryValueExW(key.0, wide(name).as_ptr(), null(), &mut kind, data.as_mut_ptr(), &mut size) };
            assert_eq!((code, kind), (ERROR_SUCCESS, REG_DWORD), "{name} is a DWORD");
            u32::from_le_bytes(data)
        };
        assert_eq!((dword("NoModify"), dword("NoRepair")), (1, 1));
        assert_eq!(dword("EstimatedSize"), 1, "2 bytes round up to 1 KB");
    }

    #[test]
    fn install_turns_on_the_switches_asked_for() {
        let win = system("setup-windows-install-switches", r"Downloads\lumen.exe");
        let dir = win.home.join(r"Apps\Lumen");
        win.install(&dir, all()).unwrap();
        assert_eq!(win.read(), all());
        assert!(win.home.join(r"Desktop\Lumen.lnk").is_file());
        let exe = dir.join("lumen.exe");
        let command = |key: &str| class_value(&win, key, "").unwrap();
        assert_eq!(command(r"Directory\shell\OpenInLumen\command"), format!("\"{}\" \"%1\"", exe.display()));
        assert_eq!(command(r"Directory\Background\shell\OpenInLumen\command"), format!("\"{}\" \"%V\"", exe.display()));
        assert_eq!(command(r"Drive\shell\OpenInLumen\command"), format!("\"{}\" \"%1\"", exe.display()));
        assert_eq!(value(&win, r"Environment", "Path"), Some(dir.to_str().unwrap().to_owned()));
    }

    #[test]
    fn each_switch_turns_off_alone() {
        let win = installed("setup-windows-switch-off");
        win.apply(all()).unwrap();
        for off in [
            Switches { desktop_shortcut: false, ..all() },
            Switches { default: false, ..all() },
            Switches { right_click: false, ..all() },
            Switches { path: false, ..all() },
        ] {
            win.apply(off).unwrap();
            assert_eq!(win.read(), off);
            win.apply(all()).unwrap();
            assert_eq!(win.read(), all());
        }
    }

    #[test]
    fn each_switch_turns_on_alone() {
        let win = installed("setup-windows-switch-on");
        for on in [
            Switches { desktop_shortcut: true, ..Switches::default() },
            Switches { default: true, ..Switches::default() },
            Switches { right_click: true, ..Switches::default() },
            Switches { path: true, ..Switches::default() },
        ] {
            win.apply(on).unwrap();
            assert_eq!(win.read(), on);
            win.apply(Switches::default()).unwrap();
            assert_eq!(win.read(), Switches::default());
        }
    }

    #[test]
    fn set_as_default_writes_the_folder_drive_and_win_e_keys_and_off_removes_them() {
        let win = installed("setup-windows-default");
        let exe = win.home.join(r"AppData\Local\Lumen\lumen.exe");
        win.apply(Switches { default: true, ..Switches::default() }).unwrap();
        let command = format!("\"{}\" \"%1\"", exe.display());
        for kind in ["Directory", "Drive"] {
            assert_eq!(class_value(&win, &format!(r"{kind}\shell"), "").as_deref(), Some("open"));
            assert_eq!(class_value(&win, &format!(r"{kind}\shell\open\command"), "").as_deref(), Some(command.as_str()));
        }
        let win_e = format!(r"CLSID\{EXPLORER_CLSID}\shell\opennewwindow\command");
        assert_eq!(class_value(&win, &win_e, "").as_deref(), Some(format!("\"{}\"", exe.display()).as_str()));
        assert_eq!(class_value(&win, &win_e, "DelegateExecute").as_deref(), Some(""));
        assert!(!class_exists(&win, r"Directory\shell\OpenInLumen"), "the right-click entry is its own switch");

        win.apply(Switches::default()).unwrap();
        for kind in ["Directory", "Drive"] {
            assert_eq!(class_value(&win, &format!(r"{kind}\shell"), ""), None);
            assert!(!class_exists(&win, &format!(r"{kind}\shell\open")));
        }
        assert!(!class_exists(&win, &format!(r"CLSID\{EXPLORER_CLSID}")));
    }

    /// The verb the shell opens a folder of `kind` with: the default item of
    /// the menu it makes from the fixture's class, as the Run dialog does.
    fn shell_default_verb(win: &Windows, kind: &str) -> String {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::System::Registry::HKEY as ShellKey;
        use windows::Win32::UI::Shell::Common::ITEMIDLIST;
        use windows::Win32::UI::Shell::{
            CMF_DEFAULTONLY, DEFCONTEXTMENU, GCS_VERBW, IContextMenu, IShellFolder, SHBindToParent, SHCreateDefaultContextMenu, SHParseDisplayName,
        };
        use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, GMDI_USEDISABLED, GetMenuDefaultItem};
        use windows::core::{PCWSTR, PSTR};
        let _com = Com::start();
        let class = open(&win.classes(kind), KEY_READ).unwrap().unwrap();
        let keys = [ShellKey(class.0)];
        let folder = wide(&win.default_dir);
        // SAFETY: the item list, the key and the buffers outlive the calls;
        // the list and the menu are freed once.
        unsafe {
            let (mut list, mut last): (*mut ITEMIDLIST, *mut ITEMIDLIST) = (null_mut(), null_mut());
            SHParseDisplayName(PCWSTR(folder.as_ptr()), None, &mut list, 0, None).unwrap();
            let parent: IShellFolder = SHBindToParent(list, Some(&mut last)).unwrap();
            let mut items = [last];
            let asked = DEFCONTEXTMENU {
                psf: std::mem::ManuallyDrop::new(Some(parent)),
                cidl: 1,
                apidl: items.as_mut_ptr(),
                cKeys: 1,
                aKeys: keys.as_ptr(),
                ..Default::default()
            };
            let made: IContextMenu = SHCreateDefaultContextMenu(&asked).unwrap();
            drop(std::mem::ManuallyDrop::into_inner(asked.psf));
            let menu = CreatePopupMenu().unwrap();
            made.QueryContextMenu(menu, 0, 1, 0x7fff, CMF_DEFAULTONLY).unwrap();
            let id = GetMenuDefaultItem(menu, 0, GMDI_USEDISABLED);
            let mut verb = [0u16; 128];
            made.GetCommandString(id as usize - 1, GCS_VERBW, None, PSTR(verb.as_mut_ptr().cast()), verb.len() as u32).unwrap();
            DestroyMenu(menu).unwrap();
            CoTaskMemFree(Some(list as *const _));
            String::from_utf16_lossy(verb.split(|unit| *unit == 0).next().unwrap())
        }
    }

    /// Another app's verbs on folders and drives, as Visual Studio's.
    fn add_other_verb(win: &Windows) {
        for kind in FOLDERS {
            write_value(&win.classes(&format!(r"{kind}\shell\AnyCode\command")), "", REG_SZ, r#""C:\VS\vs.exe" "%1""#).unwrap();
        }
    }

    /// Set as default as Lumen 0.23.2 wrote it, with `verb` as the default.
    fn old_default(win: &Windows, verb: &str) {
        let command = folder_command(win.default_dir.join("lumen.exe").to_str().unwrap());
        for kind in FOLDERS {
            write_value(&win.shell(kind), "", REG_SZ, verb).unwrap();
            write_value(&win.classes(&format!(r"{kind}\shell\lumen")), "ProgrammaticAccessOnly", REG_SZ, "").unwrap();
            write_value(&win.classes(&format!(r"{kind}\shell\lumen\command")), "", REG_SZ, &command).unwrap();
        }
    }

    #[test]
    fn as_default_the_shell_opens_folders_in_lumen_beside_another_apps_verb() {
        let win = installed("setup-windows-shell-opens");
        add_other_verb(&win);
        win.apply(Switches { default: true, ..Switches::default() }).unwrap();
        for kind in FOLDERS {
            let verb = shell_default_verb(&win, kind);
            let command = class_value(&win, &format!(r"{kind}\shell\{verb}\command"), "");
            assert_eq!(command, Some(folder_command(win.default_dir.join("lumen.exe").to_str().unwrap())), "{kind}: {verb}");
        }
    }

    #[test]
    fn default_off_gives_back_the_open_verb_another_app_had() {
        let win = installed("setup-windows-default-restore");
        for kind in FOLDERS {
            let open = win.classes(&format!(r"{kind}\shell\open"));
            write_value(&win.shell(kind), "", REG_SZ, "open").unwrap();
            write_value(&open, "Icon", REG_SZ, r"C:\FileMan\fileman.exe").unwrap();
            write_value(&format!(r"{open}\command"), "", REG_EXPAND_SZ, r#""%ProgramFiles%\fileman.exe" "%1""#).unwrap();
            write_dword(&format!(r"{open}\command"), "Flags", 7).unwrap();
        }
        // Win+E leaves its empty parent behind.
        create(&win.classes("CLSID"), KEY_WRITE).unwrap();
        let before = registry(&win);
        let on = Switches { default: true, ..Switches::default() };
        assert!(!win.read().default, "folders open in FileMan");
        win.apply(on).unwrap();
        assert!(win.read().default);
        assert_eq!(class_value(&win, r"Directory\shell\open", "Icon"), None, "nothing of FileMan's on Lumen's verb");
        let applied = registry(&win);
        // Again, as an update does: Lumen's own verb does not replace what was kept.
        win.set_default(true, &win.default_dir.join("lumen.exe")).unwrap();
        assert_eq!(registry(&win), applied);
        win.apply(Switches::default()).unwrap();
        assert_eq!(registry(&win), before, "Modify");

        run_setup_script("setup-windows-default-restore-on", &win.apply_script(on).unwrap());
        assert_eq!(registry(&win), applied, "the script turns it on as Modify");
        run_setup_script("setup-windows-default-restore-off", &win.apply_script(Switches::default()).unwrap());
        assert_eq!(registry(&win), before, "the script");

        win.apply(on).unwrap();
        win.uninstall().unwrap();
        assert_eq!(class_value(&win, r"Directory\shell\open\command", "").as_deref(), Some(r#""%ProgramFiles%\fileman.exe" "%1""#), "Uninstall");
        assert!(!exists(&win, "LumenSetup"));
    }

    #[test]
    fn default_off_leaves_an_open_verb_another_app_took_since() {
        let win = installed("setup-windows-open-taken");
        win.apply(Switches { default: true, ..Switches::default() }).unwrap();
        let fileman = r#""C:\FileMan\fileman.exe" "%1""#;
        for kind in FOLDERS {
            write_value(&win.classes(&format!(r"{kind}\shell\open\command")), "", REG_SZ, fileman).unwrap();
        }
        assert!(!win.read().default, "folders open in FileMan");
        win.apply(Switches::default()).unwrap();
        for kind in FOLDERS {
            assert_eq!(class_value(&win, &format!(r"{kind}\shell"), "").as_deref(), Some("open"));
            assert_eq!(class_value(&win, &format!(r"{kind}\shell\open\command"), "").as_deref(), Some(fileman));
        }
    }

    #[test]
    fn the_hidden_default_of_an_older_lumen_is_replaced_by_modify_and_update() {
        let win = installed("setup-windows-default-old");
        add_other_verb(&win);
        let on = Switches { default: true, ..Switches::default() };
        let command = folder_command(win.default_dir.join("lumen.exe").to_str().unwrap());
        // "OpenInLumen": the way around the bug, set by hand.
        for verb in ["lumen", "OpenInLumen"] {
            let check = |how: &str| {
                assert_eq!(win.read(), on, "{verb}, {how}");
                for kind in FOLDERS {
                    assert_eq!(shell_default_verb(&win, kind), "open", "{verb}, {how}: {kind}");
                    assert_eq!(class_value(&win, &format!(r"{kind}\shell\open\command"), "").as_deref(), Some(command.as_str()), "{verb}, {how}");
                    assert_eq!(class_value(&win, &format!(r"{kind}\shell"), "").as_deref(), Some("open"), "{verb}, {how}");
                    assert!(!class_exists(&win, &format!(r"{kind}\shell\lumen")), "{verb}, {how}");
                }
                assert!(!class_exists(&win, WIN_E), "Win+E is not the folders': {verb}, {how}");
                win.apply(Switches::default()).unwrap();
                assert_eq!(class_value(&win, r"Directory\shell", ""), None, "{verb}, {how}: Lumen's own is not given back");
            };
            old_default(&win, verb);
            assert_eq!(win.read(), on, "{verb}: still on");
            win.apply(on).unwrap();
            check("Modify");
            old_default(&win, verb);
            run_setup_script("setup-windows-default-old-modify", &win.apply_script(on).unwrap());
            check("the Modify script");
            old_default(&win, verb);
            run_setup_script("setup-windows-default-old-update", &win.install_script(&win.default_dir, on).unwrap());
            check("the update script");
            old_default(&win, verb);
            win.apply(Switches::default()).unwrap();
            for kind in FOLDERS {
                assert_eq!(class_value(&win, &format!(r"{kind}\shell"), ""), None, "{verb}: off");
                assert!(!class_exists(&win, &format!(r"{kind}\shell\lumen")), "{verb}: off");
            }
        }
    }

    #[test]
    fn migrating_the_folders_leaves_drives_another_app_took() {
        let win = installed("setup-windows-migrate-drive-taken");
        let on = Switches { default: true, ..Switches::default() };
        for script in [false, true] {
            old_default(&win, "lumen");
            write_value(&win.shell("Drive"), "", REG_SZ, "FileMan").unwrap();
            switch(&win, on, script);
            assert_eq!(class_value(&win, r"Directory\shell", "").as_deref(), Some("open"), "script: {script}");
            assert_eq!(class_value(&win, r"Drive\shell", "").as_deref(), Some("FileMan"), "script: {script}");
            win.apply(Switches::default()).unwrap();
        }
    }

    /// Turns the switches to `want`, through the script or as Modify.
    fn switch(win: &Windows, want: Switches, script: bool) {
        if script {
            let name = win.software.rsplit('\\').next().unwrap();
            run_setup_script(&format!("{name}-run"), &win.apply_script(want).unwrap());
        } else {
            win.apply(want).unwrap();
        }
    }

    #[test]
    fn default_off_gives_back_the_default_after_another_app_deletes_open() {
        let win = installed("setup-windows-open-deleted");
        let on = Switches { default: true, ..Switches::default() };
        for script in [false, true] {
            for again in [false, true] {
                for kind in FOLDERS {
                    write_value(&win.shell(kind), "", REG_SZ, "AnyCode").unwrap();
                    write_value(&format!(r"{}\open\command", win.shell(kind)), "", REG_SZ, "fileman.exe").unwrap();
                }
                switch(&win, on, script);
                // FileMan's uninstaller takes the key it once made.
                for kind in FOLDERS {
                    delete_tree(&format!(r"{}\open", win.shell(kind))).unwrap();
                }
                assert!(!win.read().default, "nothing opens in Lumen");
                if again {
                    switch(&win, on, script);
                }
                switch(&win, Switches::default(), script);
                for kind in FOLDERS {
                    assert_eq!(class_value(&win, &format!(r"{kind}\shell"), "").as_deref(), Some("AnyCode"), "script: {script}, again: {again}");
                    assert!(!class_exists(&win, &format!(r"{kind}\shell\open")), "FileMan is gone; script: {script}, again: {again}");
                }
            }
        }
    }

    #[test]
    fn a_switch_stopped_halfway_keeps_the_verb_another_app_had() {
        let win = installed("setup-windows-default-halfway");
        let on = Switches { default: true, ..Switches::default() };
        for script in [false, true] {
            for again in [false, true] {
                for kind in FOLDERS {
                    write_value(&win.shell(kind), "", REG_SZ, "open").unwrap();
                    write_value(&format!(r"{}\open\command", win.shell(kind)), "", REG_SZ, "fileman.exe").unwrap();
                }
                switch(&win, on, script);
                // As a stop between removing a verb and writing the next one.
                for kind in FOLDERS {
                    write_value(&win.saved(kind), MOVING, REG_SZ, "").unwrap();
                    delete_tree(&format!(r"{}\open", win.shell(kind))).unwrap();
                }
                if again {
                    switch(&win, on, script);
                    assert_eq!(read_value(&win.saved("Drive"), MOVING), Ok(None));
                }
                switch(&win, Switches::default(), script);
                for kind in FOLDERS {
                    assert_eq!(class_value(&win, &format!(r"{kind}\shell\open\command"), "").as_deref(), Some("fileman.exe"), "script: {script}, again: {again}");
                }
                assert!(!exists(&win, "LumenSetup"));
            }
        }
    }

    #[test]
    fn a_default_that_is_not_text_is_given_back_too() {
        const REG_BINARY: u32 = 3;
        let win = installed("setup-windows-default-binary");
        let on = Switches { default: true, ..Switches::default() };
        for script in [false, true] {
            for kind in FOLDERS {
                write_raw(&win.shell(kind), "", REG_BINARY, &[1, 2]).unwrap();
            }
            switch(&win, on, script);
            assert!(win.read().default);
            switch(&win, Switches::default(), script);
            for kind in FOLDERS {
                assert_eq!(read_raw(&win.shell(kind), ""), Ok(Some((vec![1, 2], REG_BINARY))), "script: {script}");
            }
        }
    }

    #[test]
    fn right_click_writes_the_verb_on_folders_backgrounds_and_drives() {
        let win = installed("setup-windows-right-click");
        let exe = win.home.join(r"AppData\Local\Lumen\lumen.exe");
        win.apply(Switches { right_click: true, ..Switches::default() }).unwrap();
        for key in [r"Directory\shell\OpenInLumen", r"Directory\Background\shell\OpenInLumen", r"Drive\shell\OpenInLumen"] {
            assert_eq!(class_value(&win, key, "MUIVerb").as_deref(), Some("Open in Lumen"));
            assert_eq!(class_value(&win, key, "Icon").as_deref(), exe.to_str());
        }
        assert!(!class_exists(&win, r"Directory\shell\open"), "the default is its own switch");
        win.apply(Switches::default()).unwrap();
        for key in [r"Directory\shell\OpenInLumen", r"Directory\Background\shell\OpenInLumen", r"Drive\shell\OpenInLumen"] {
            assert!(!class_exists(&win, key), "{key} is still there");
        }
    }

    #[test]
    fn path_keeps_the_other_entries_and_the_values_type() {
        let win = installed("setup-windows-path");
        let dir = win.home.join(r"AppData\Local\Lumen");
        let before = r"%USERPROFILE%\bin;;C:\Tools\";
        write_value(&win.environment, "Path", REG_EXPAND_SZ, before).unwrap();
        win.apply(Switches { path: true, ..Switches::default() }).unwrap();
        let (on, kind) = read_value(&win.environment, "Path").unwrap().unwrap();
        assert_eq!(on, format!("{before};{}", dir.display()));
        assert_eq!(kind, REG_EXPAND_SZ);
        win.apply(Switches::default()).unwrap();
        assert_eq!(read_value(&win.environment, "Path").unwrap(), Some((before.to_owned(), REG_EXPAND_SZ)));

        write_value(&win.environment, "Path", REG_SZ, r"C:\Tools").unwrap();
        win.apply(Switches { path: true, ..Switches::default() }).unwrap();
        assert_eq!(read_value(&win.environment, "Path").unwrap().unwrap().1, REG_SZ, "a plain value stays plain");
    }

    #[test]
    fn path_finds_the_folder_whatever_its_case_or_trailing_backslash() {
        let win = installed("setup-windows-path-case");
        let dir = win.home.join(r"AppData\Local\Lumen");
        let spelled = format!(r"C:\Tools;{}\", dir.to_str().unwrap().to_uppercase());
        write_value(&win.environment, "Path", REG_EXPAND_SZ, &spelled).unwrap();
        assert!(win.read().path);
        win.apply(Switches { path: true, ..Switches::default() }).unwrap();
        assert_eq!(value(&win, "Environment", "Path").as_deref(), Some(spelled.as_str()), "already there: untouched");
        win.apply(Switches::default()).unwrap();
        assert_eq!(value(&win, "Environment", "Path").as_deref(), Some(r"C:\Tools"));
    }

    #[test]
    fn default_off_leaves_another_apps_default() {
        let win = installed("setup-windows-default-other");
        write_value(&win.classes(r"Directory\shell"), "", REG_SZ, "FileMan").unwrap();
        write_value(&win.classes(r"Drive\shell"), "", REG_SZ, "FileMan").unwrap();
        assert!(!win.read().default);
        win.apply(Switches::default()).unwrap();
        assert_eq!(class_value(&win, r"Directory\shell", "").as_deref(), Some("FileMan"));
        assert_eq!(class_value(&win, r"Drive\shell", "").as_deref(), Some("FileMan"));
    }

    #[test]
    fn uninstall_removes_lumen_and_every_switch_but_keeps_the_settings() {
        let win = installed("setup-windows-uninstall");
        let home = win.home.clone();
        write_value(&win.environment, "Path", REG_EXPAND_SZ, r"C:\Tools").unwrap();
        win.apply(all()).unwrap();
        std::fs::write(home.join(r"AppData\Roaming\lumen\config"), "bookmarks").unwrap();
        win.uninstall().unwrap();
        for gone in [
            r"AppData\Local\Lumen",
            r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Lumen.lnk",
            r"Desktop\Lumen.lnk",
            r"AppData\Roaming\lumen\install",
        ] {
            assert!(home.join(gone).symlink_metadata().is_err(), "{gone} is still there");
        }
        for key in [
            r"Microsoft\Windows\CurrentVersion\Uninstall\Lumen",
            r"Directory\shell\open",
            r"Drive\shell\open",
            r"Directory\shell\OpenInLumen",
            r"Directory\Background\shell\OpenInLumen",
            r"Drive\shell\OpenInLumen",
        ] {
            assert!(!class_exists(&win, key), "{key} is still there");
        }
        assert!(!class_exists(&win, &format!(r"CLSID\{EXPLORER_CLSID}")));
        assert_eq!(value(&win, "Environment", "Path").as_deref(), Some(r"C:\Tools"));
        assert_eq!(std::fs::read_to_string(home.join(r"AppData\Roaming\lumen\config")).unwrap(), "bookmarks");
        assert_eq!(win.origin(), Origin::NotInstalled { default_dir: home.join(r"AppData\Local\Lumen") });
        assert!(home.join(r"Downloads\lumen.exe").is_file(), "the download stays");
    }

    #[test]
    fn uninstall_leaves_a_folder_that_holds_other_files() {
        let win = system("setup-windows-uninstall-shared", r"Downloads\lumen.exe");
        let dir = win.home.join("Apps");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.txt"), "mine").unwrap();
        win.install(&dir, Switches::default()).unwrap();
        win.uninstall().unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("notes.txt")).unwrap(), "mine");
        assert!(!dir.join("lumen.exe").exists());
    }

    #[test]
    fn install_refuses_a_path_a_command_cannot_quote() {
        let win = system("setup-windows-bad-path", r"Downloads\lumen.exe");
        let dir = win.home.join("say \"hi\"");
        let err = win.install(&dir, Switches::default()).unwrap_err();
        assert_eq!(err, format!("Lumen cannot start from a path holding \": {}", dir.join("lumen.exe").display()));
        assert!(!dir.exists(), "nothing copied");
        assert!(!win.start_menu.join("Lumen.lnk").exists());
        assert!(!exists(&win, r"Microsoft\Windows\CurrentVersion\Uninstall\Lumen"));
        assert!(!win.home.join(r"AppData\Roaming\lumen\install").exists(), "nothing recorded");
    }

    #[test]
    fn install_refuses_a_relative_path() {
        let win = system("setup-windows-relative", r"Downloads\lumen.exe");
        assert_eq!(win.install(Path::new(r"Apps\Lumen"), Switches::default()), Err(r"Choose a full path, not Apps\Lumen".into()));
        assert_eq!(win.origin(), Origin::NotInstalled { default_dir: win.home.join(r"AppData\Local\Lumen") });
    }

    #[test]
    fn a_folder_with_a_semicolon_is_not_added_to_the_path() {
        let win = system("setup-windows-semicolon", r"Downloads\lumen.exe");
        let dir = win.home.join("a;b");
        win.install(&dir, Switches::default()).unwrap();
        let err = win.apply(Switches { path: true, ..Switches::default() }).unwrap_err();
        assert_eq!(err, format!("A folder with a ; in its name cannot be on the PATH: {}", dir.display()));
        assert_eq!(value(&win, "Environment", "Path"), None);
    }

    #[test]
    fn a_path_entry_is_added_and_removed_without_touching_the_rest() {
        assert_eq!(path_with("", r"C:\L", true), r"C:\L");
        assert_eq!(path_with(r"C:\A;C:\B", r"C:\L", true), r"C:\A;C:\B;C:\L");
        assert_eq!(path_with(r"C:\A;", r"C:\L", true), r"C:\A;C:\L");
        assert_eq!(path_with(r"C:\A;c:\l\;C:\B", r"C:\L", true), r"C:\A;c:\l\;C:\B", "already there");
        assert_eq!(path_with(r"C:\A;c:\l\;;C:\B", r"C:\L", false), r"C:\A;;C:\B");
        assert_eq!(path_with(r"C:\A;;C:\B", r"C:\L", false), r"C:\A;;C:\B", "not there");
    }

    #[test]
    fn install_leaves_another_lumen_exe_in_the_folder_alone() {
        let win = system("setup-windows-install-other", r"Downloads\lumen.exe");
        let dir = win.home.join("bin");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("lumen.exe"), "another program").unwrap();
        let refused = format!("{} is another file: choose another folder or remove it", dir.join("lumen.exe").display());
        assert_eq!(win.install(&dir, all()), Err(refused.clone()));
        assert_eq!(win.install_script(&dir, all()), Err(refused));
        assert_eq!(std::fs::read_to_string(dir.join("lumen.exe")).unwrap(), "another program");
        assert!(!win.start_menu.join("Lumen.lnk").exists());
        assert!(!exists(&win, r"Microsoft\Windows\CurrentVersion\Uninstall\Lumen"));
        assert!(!win.home.join(r"AppData\Roaming\lumen\install").exists(), "nothing recorded");
        assert_eq!(win.read(), Switches::default());
    }

    #[test]
    fn install_again_over_the_recorded_copy_upgrades_it() {
        let win = installed("setup-windows-install-upgrade");
        std::fs::write(win.default_dir.join("lumen.exe"), "older").unwrap();
        win.install(&win.default_dir, Switches::default()).unwrap();
        assert_eq!(std::fs::read(win.default_dir.join("lumen.exe")).unwrap(), b"MZ");
        assert!(win.install_script(&win.default_dir, Switches::default()).is_ok());
    }

    const WIN_E: &str = r"CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command";

    #[test]
    fn default_off_leaves_a_win_e_key_another_app_took() {
        let win = installed("setup-windows-win-e-other");
        win.apply(Switches { default: true, ..Switches::default() }).unwrap();
        write_value(&win.classes(WIN_E), "", REG_SZ, r#""C:\FileMan\fileman.exe""#).unwrap();
        win.apply(Switches::default()).unwrap();
        assert_eq!(class_value(&win, WIN_E, "").as_deref(), Some(r#""C:\FileMan\fileman.exe""#), "Modify keeps it");
        assert!(!class_exists(&win, r"Directory\shell\open"));
        // The script too.
        win.apply(Switches { default: true, ..Switches::default() }).unwrap();
        write_value(&win.classes(WIN_E), "", REG_SZ, r#""C:\FileMan\fileman.exe""#).unwrap();
        run_setup_script("setup-windows-win-e-other-run", &win.apply_script(Switches::default()).unwrap());
        assert_eq!(class_value(&win, WIN_E, "").as_deref(), Some(r#""C:\FileMan\fileman.exe""#), "the script keeps it");
        assert!(!class_exists(&win, r"Directory\shell\open"));
    }

    #[test]
    fn another_app_taking_the_folders_default_leaves_no_lumen_keys_behind() {
        let win = installed("setup-windows-default-taken");
        let lumens = [r"Directory\shell\open", r"Drive\shell\open", r"CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}"];
        let take = |win: &Windows| {
            win.apply(Switches { default: true, ..Switches::default() }).unwrap();
            write_value(&win.classes(r"Directory\shell"), "", REG_SZ, "FileMan").unwrap();
            write_value(&win.classes(r"Drive\shell"), "", REG_SZ, "FileMan").unwrap();
            assert!(!win.read().default, "folders open in FileMan");
        };
        take(&win);
        let script = win.apply_script(Switches::default()).unwrap();
        assert!(script.contains("# Set as default: off"), "{script}");
        run_setup_script("setup-windows-default-taken-run", &script);
        for key in lumens {
            assert!(!class_exists(&win, key), "the script left {key}");
        }
        take(&win);
        win.uninstall().unwrap();
        for key in lumens {
            assert!(!class_exists(&win, key), "uninstall left {key}");
        }
        assert_eq!(class_value(&win, r"Directory\shell", "").as_deref(), Some("FileMan"));
        assert_eq!(class_value(&win, r"Drive\shell", "").as_deref(), Some("FileMan"));
    }

    #[test]
    fn removing_lumens_only_path_entry_removes_the_value() {
        let win = installed("setup-windows-path-only");
        let dir = win.default_dir.to_str().unwrap().to_owned();
        win.apply(Switches { path: true, ..Switches::default() }).unwrap();
        assert_eq!(value(&win, "Environment", "Path"), Some(dir.clone()));
        win.apply(Switches::default()).unwrap();
        assert_eq!(value(&win, "Environment", "Path"), None, "Modify");
        win.apply(Switches { path: true, ..Switches::default() }).unwrap();
        run_setup_script("setup-windows-path-only-run", &win.apply_script(Switches::default()).unwrap());
        assert_eq!(value(&win, "Environment", "Path"), None, "the script");
        write_value(&win.environment, "Path", REG_EXPAND_SZ, &format!("{dir};")).unwrap();
        win.uninstall().unwrap();
        assert_eq!(value(&win, "Environment", "Path"), None, "Uninstall");
    }

    #[test]
    fn the_tests_parent_key_goes_only_when_empty() {
        let parent = format!(r"{TEST_ROOT}\parent-probe");
        write_value(&format!(r"{parent}\child"), "x", REG_SZ, "y").unwrap();
        delete_if_empty(&parent);
        assert!(key_exists(&format!(r"{parent}\child")), "a key under it keeps it");
        delete_tree(&format!(r"{parent}\child")).unwrap();
        delete_if_empty(&parent);
        assert!(!key_exists(&parent));
        delete_if_empty(TEST_ROOT);
    }

    /// The installed copy of `fixture`, as if it were the one running.
    fn running_installed(fixture: &Fixture) -> Windows {
        Windows {
            exe: fixture.default_dir.join("lumen.exe"),
            record_file: fixture.record_file.clone(),
            software: fixture.software.clone(),
            environment: fixture.environment.clone(),
            start_menu: fixture.start_menu.clone(),
            desktop: fixture.desktop.clone(),
            default_dir: fixture.default_dir.clone(),
            temp: fixture.temp.clone(),
            run_tools: false,
        }
    }

    #[test]
    fn uninstalling_the_running_copy_moves_it_to_temp_and_removes_the_folder() {
        let fixture = installed("setup-windows-uninstall-running");
        let win = running_installed(&fixture);
        assert!(matches!(win.origin(), Origin::Installed { running_it: true, .. }));
        win.uninstall().unwrap();
        let parked = fixture.temp.join(format!("lumen-uninstalled-{}.exe", std::process::id()));
        assert_eq!(std::fs::read(&parked).unwrap(), b"MZ", "the running exe is moved out, not deleted");
        assert!(!fixture.default_dir.exists(), "the install folder is gone at once");
        assert!(!exists(&win, r"Microsoft\Windows\CurrentVersion\Uninstall\Lumen"));
        assert_eq!(win.origin(), Origin::NotInstalled { default_dir: fixture.default_dir.clone() });
    }

    /// Runs `script` in Windows PowerShell 5.1, the one every Windows has;
    /// its output, after checking it ran to the end.
    fn run_script(name: &str, script: &str) -> String {
        let file = fresh_fixture(name).join("pasted.ps1");
        // With a BOM, or PowerShell 5.1 reads the file as ANSI.
        std::fs::write(&file, ["\u{feff}", script].concat()).unwrap();
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&file)
            .output()
            .unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success(), "{text}");
        text
    }

    /// Runs a script Setup made: it says it is done, and nothing failed.
    fn run_setup_script(name: &str, script: &str) {
        let text = run_script(name, script);
        assert!(text.contains(SCRIPT_DONE) && !text.contains("Lumen: stopped"), "{text}\n--- script:\n{script}");
    }

    /// Everything under the fixture's registry subkey, values and types.
    fn registry(win: &Windows) -> String {
        let out = std::process::Command::new("reg").args(["query", &format!(r"HKCU\{}", win.software), "/s"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// The fixture's files under its home, but the scripts run from it.
    fn files(fixture: &Fixture) -> Vec<String> {
        fn walk(dir: &Path, home: &Path, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, home, out);
                } else if path.extension().is_none_or(|ext| ext != "ps1") {
                    let shown = path.strip_prefix(home).unwrap().display().to_string();
                    // The record is text: what it says counts too.
                    out.push(if path.file_name() == Some(OsStr::new("install")) { format!("{shown}: {}", std::fs::read_to_string(&path).unwrap()) } else { shown });
                }
            }
        }
        let mut out = Vec::new();
        walk(&fixture.home, &fixture.home, &mut out);
        out.sort();
        out
    }

    #[test]
    fn a_script_string_keeps_every_quote_and_sign() {
        let dir = fresh_fixture("setup-windows-script-quotes");
        let out = dir.join("it's [here]").join("out.txt");
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        let text = "it's \u{2018}a\u{2019} \"b\" $c `d %1 \u{201a}e\u{201b}\nnext line\n";
        // Pasted into the console, a string over several lines gets extra line breaks.
        assert!(!ps(text).contains('\n'), "{}", ps(text));
        run_script("setup-windows-script-quotes-run", &format!("[IO.File]::WriteAllText({}, {})", ps(&out.to_string_lossy()), ps(text)));
        assert_eq!(std::fs::read_to_string(&out).unwrap(), text);
    }

    #[test]
    fn the_switch_script_writes_what_modify_writes_and_only_what_changes() {
        let win = installed("setup-windows-script-switches");
        write_value(&win.environment, "Path", REG_EXPAND_SZ, r"%USERPROFILE%\bin;;C:\Tools\;").unwrap();
        let some = Switches { default: true, desktop_shortcut: true, ..Switches::default() };
        let other = Switches { right_click: true, path: true, ..Switches::default() };
        for (from, to) in [(Switches::default(), all()), (all(), Switches::default()), (some, other), (other, some)] {
            win.apply(from).unwrap();
            win.apply(to).unwrap();
            let modified = (registry(&win), files(&win));
            win.apply(from).unwrap();
            let script = win.apply_script(to).unwrap();
            assert_eq!(win.read(), from, "making the script changes nothing");
            run_setup_script("setup-windows-script-switches-run", &script);
            assert_eq!(win.read(), to, "{from:?} -> {to:?}");
            assert_eq!((registry(&win), files(&win)), modified, "{from:?} -> {to:?}\n{script}");
        }
        // One switch changed: the script names it alone.
        win.apply(Switches::default()).unwrap();
        let script = win.apply_script(Switches { path: true, ..Switches::default() }).unwrap();
        let steps: Vec<&str> = script.lines().filter(|line| line.starts_with("    # ")).collect();
        assert_eq!(steps, ["    # Add to PATH: on"], "{script}");
    }

    #[test]
    fn the_install_script_installs_as_install_does() {
        let win = system("setup-windows-script-install", r"Downloads\lumen.exe");
        // A quote PowerShell must keep, in the folder's name.
        let dir = win.home.join(r"Lumen's apps\Lumen");
        let script = win.install_script(&dir, all()).unwrap();
        assert!(script.lines().any(|line| line.contains("Write-Record") && line.contains("version=")), "the record on one line, to paste: {script}");
        assert_eq!(win.origin(), Origin::NotInstalled { default_dir: win.default_dir.clone() }, "making the script installs nothing");
        run_setup_script("setup-windows-script-install-run", &script);
        let record = Record { dir: dir.clone(), version: env!("CARGO_PKG_VERSION").into() };
        assert_eq!(win.origin(), Origin::Installed { record, running_it: false });
        assert_eq!(win.read(), all(), "Setup reads the machine as installed");
        let scripted = (registry(&win), files(&win));
        win.uninstall().unwrap();
        win.install(&dir, all()).unwrap();
        assert_eq!((registry(&win), files(&win)), scripted, "{script}");
    }

    #[test]
    fn scripts_refuse_what_install_and_modify_refuse() {
        let win = system("setup-windows-script-refuse", r"Downloads\lumen.exe");
        assert_eq!(win.apply_script(all()), Err("Lumen is not installed".into()));
        assert_eq!(win.install_script(Path::new(r"Apps\Lumen"), all()), Err(r"Choose a full path, not Apps\Lumen".into()));
        let quoted = win.home.join("say \"hi\"");
        assert_eq!(win.install_script(&quoted, all()), Err(format!("Lumen cannot start from a path holding \": {}", quoted.join("lumen.exe").display())));
        let semicolon = win.home.join("a;b");
        assert_eq!(
            win.install_script(&semicolon, Switches { path: true, ..Switches::default() }),
            Err(format!("A folder with a ; in its name cannot be on the PATH: {}", semicolon.display()))
        );
        assert!(win.install_script(&semicolon, Switches::default()).is_ok(), "off the PATH it may");
    }

    #[test]
    fn uninstalling_the_running_copy_keeps_a_folder_that_holds_other_files() {
        let fixture = installed("setup-windows-uninstall-running-shared");
        std::fs::write(fixture.default_dir.join("notes.txt"), "mine").unwrap();
        let win = running_installed(&fixture);
        win.uninstall().unwrap();
        assert_eq!(std::fs::read_to_string(fixture.default_dir.join("notes.txt")).unwrap(), "mine");
        assert!(!fixture.default_dir.join("lumen.exe").exists());
    }
}
