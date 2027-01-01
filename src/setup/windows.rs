//! Setup on Windows, all under HKCU and the user's folders (no admin rights).
//! Lumen's installer (packaging/windows/installer.iss) installs it, sets the
//! switches and brings its own uninstaller: Setup reads them and starts that
//! uninstaller. An install made by the script Setup once gave has none, so
//! Setup removes that one itself. What an install holds:
//!   `%LOCALAPPDATA%\Programs\Lumen\lumen.exe`              the installed binary (by default; the script's: `%LOCALAPPDATA%\Lumen`)
//!   `%APPDATA%\...\Start Menu\Programs\Lumen.lnk`          its Start menu entry
//!   `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumen`   the script's "Apps & features" entry; the installer's is under its AppId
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
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, KEY_WRITE, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows_sys::Win32::UI::Shell::SHCopyKeyW;

use crate::i18n::tr;

use super::{Origin, Record, Switches, System};

/// The binary's name in the install folder.
const BINARY: &str = "lumen.exe";
/// The installer's "Apps & features" key: the AppId of packaging/windows/installer.iss
/// as Inno Setup names it. The two must stay the same.
const INSTALLER_KEY: &str = "{3C1D9E52-8A47-4E2B-9F16-5B7C2D4A8E31}_is1";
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
/// How long each window may take to answer the PATH change broadcast.
const BROADCAST_TIMEOUT_MS: u32 = 1000;
pub struct Windows {
    /// The running binary.
    pub exe: PathBuf,
    /// Where the install's folder is remembered; `None` when there are no settings.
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
    /// Where the installer goes by default: `%LOCALAPPDATA%\Programs\Lumen`.
    pub default_dir: PathBuf,
    /// `%TEMP%`: where uninstalling the running copy moves its exe, and where
    /// the installer's uninstaller starts.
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
            default_dir: env_dir("LOCALAPPDATA")?.join(r"Programs\Lumen"),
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

    /// The "Apps & features" key of an install made by the script.
    fn uninstall_key(&self) -> String {
        format!(r"{}\Microsoft\Windows\CurrentVersion\Uninstall\Lumen", self.software)
    }

    /// The installer's own "Apps & features" key.
    fn installer_key(&self) -> String {
        format!(r"{}\Microsoft\Windows\CurrentVersion\Uninstall\{INSTALLER_KEY}", self.software)
    }

    /// The installer's uninstaller for the Lumen in `dir`. Read from its key,
    /// not looked for in the folder: another program's may be there too.
    fn uninstaller(&self, dir: &Path) -> Option<PathBuf> {
        let (command, _) = read_value(&self.installer_key(), "UninstallString").ok()??;
        let exe = PathBuf::from(command.trim_matches('"'));
        (exe.is_file() && super::same_file(exe.parent()?, dir)).then_some(exe)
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

    /// Only the installer installs: a Lumen that copies itself is what Defender quarantined.
    fn install(&self, _dir: &Path, _want: Switches) -> Result<(), String> {
        Err(tr!("On Windows, Lumen is installed with its installer").into())
    }

    fn has_uninstaller(&self) -> bool {
        self.installed_dir().is_some_and(|dir| self.uninstaller(&dir).is_some())
    }

    /// Only the version the record and "Apps & features" show: the update
    /// swapped the exe and nothing else changed. Not over an install whose key
    /// is not the installer's for that folder.
    fn after_update(&self, dir: &Path) -> Result<(), String> {
        if self.uninstaller(dir).is_none() {
            return Ok(());
        }
        let version = env!("CARGO_PKG_VERSION");
        write_value(&self.installer_key(), "DisplayVersion", REG_SZ, version)?;
        let Some(file) = &self.record_file else { return Ok(()) };
        let record = Record { dir: dir.to_path_buf(), version: version.into() };
        record.save(file).map_err(|err| tr!("Cannot write {0}: {1}", file.display(), err))
    }

    fn uninstall(&self) -> Result<(), String> {
        let Origin::Installed { record, running_it } = self.origin() else {
            return Err(tr!("Lumen is not installed").into());
        };
        // The installer's own removes what the installer wrote. It starts in
        // %TEMP%: from the install folder, that folder could not go.
        if let Some(uninstaller) = self.uninstaller(&record.dir) {
            return std::process::Command::new(&uninstaller)
                .current_dir(&self.temp)
                .spawn()
                .map(drop)
                .map_err(|err| tr!("Cannot open {0}: {1}", uninstaller.display(), err));
        }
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
        super::update::sweep(&record.dir, std::time::Duration::from_secs(1));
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

#[cfg(test)]
fn write_dword(path: &str, name: &str, value: u32) -> Result<(), String> {
    write_raw(path, name, windows_sys::Win32::System::Registry::REG_DWORD, &value.to_le_bytes())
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

    impl Windows {
        /// An install as the script Setup once gave left it, with no uninstaller of its own.
        fn install(&self, dir: &Path, want: Switches) -> Result<(), String> {
            let binary = crate::setup::copy_binary(&self.exe, dir, BINARY).map_err(|err| err.to_string())?;
            write_shortcut(&self.start_menu_link(), &binary)?;
            let key = self.uninstall_key();
            write_value(&key, "DisplayName", REG_SZ, "Lumen")?;
            write_value(&key, "UninstallString", REG_SZ, &format!("\"{}\" --setup", binary.display()))?;
            let record = Record { dir: dir.to_path_buf(), version: env!("CARGO_PKG_VERSION").into() };
            record.save(self.record_file.as_deref().unwrap()).map_err(|err| err.to_string())?;
            self.apply(want)
        }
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
    fn the_hidden_default_of_an_older_lumen_is_replaced_by_modify() {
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
        old_default(&win, "lumen");
        write_value(&win.shell("Drive"), "", REG_SZ, "FileMan").unwrap();
        win.apply(on).unwrap();
        assert_eq!(class_value(&win, r"Directory\shell", "").as_deref(), Some("open"));
        assert_eq!(class_value(&win, r"Drive\shell", "").as_deref(), Some("FileMan"));
        win.apply(Switches::default()).unwrap();
    }

    #[test]
    fn default_off_gives_back_the_default_after_another_app_deletes_open() {
        let win = installed("setup-windows-open-deleted");
        let on = Switches { default: true, ..Switches::default() };
        for again in [false, true] {
            for kind in FOLDERS {
                write_value(&win.shell(kind), "", REG_SZ, "AnyCode").unwrap();
                write_value(&format!(r"{}\open\command", win.shell(kind)), "", REG_SZ, "fileman.exe").unwrap();
            }
            win.apply(on).unwrap();
            // FileMan's uninstaller takes the key it once made.
            for kind in FOLDERS {
                delete_tree(&format!(r"{}\open", win.shell(kind))).unwrap();
            }
            assert!(!win.read().default, "nothing opens in Lumen");
            if again {
                win.apply(on).unwrap();
            }
            win.apply(Switches::default()).unwrap();
            for kind in FOLDERS {
                assert_eq!(class_value(&win, &format!(r"{kind}\shell"), "").as_deref(), Some("AnyCode"), "again: {again}");
                assert!(!class_exists(&win, &format!(r"{kind}\shell\open")), "FileMan is gone; again: {again}");
            }
        }
    }

    #[test]
    fn a_switch_stopped_halfway_keeps_the_verb_another_app_had() {
        let win = installed("setup-windows-default-halfway");
        let on = Switches { default: true, ..Switches::default() };
        for again in [false, true] {
            for kind in FOLDERS {
                write_value(&win.shell(kind), "", REG_SZ, "open").unwrap();
                write_value(&format!(r"{}\open\command", win.shell(kind)), "", REG_SZ, "fileman.exe").unwrap();
            }
            win.apply(on).unwrap();
            // As a stop between removing a verb and writing the next one.
            for kind in FOLDERS {
                write_value(&win.saved(kind), MOVING, REG_SZ, "").unwrap();
                delete_tree(&format!(r"{}\open", win.shell(kind))).unwrap();
            }
            if again {
                win.apply(on).unwrap();
                assert_eq!(read_value(&win.saved("Drive"), MOVING), Ok(None));
            }
            win.apply(Switches::default()).unwrap();
            for kind in FOLDERS {
                assert_eq!(class_value(&win, &format!(r"{kind}\shell\open\command"), "").as_deref(), Some("fileman.exe"), "again: {again}");
            }
            assert!(!exists(&win, "LumenSetup"));
        }
    }

    #[test]
    fn a_default_that_is_not_text_is_given_back_too() {
        const REG_BINARY: u32 = 3;
        let win = installed("setup-windows-default-binary");
        let on = Switches { default: true, ..Switches::default() };
        for kind in FOLDERS {
            write_raw(&win.shell(kind), "", REG_BINARY, &[1, 2]).unwrap();
        }
        win.apply(on).unwrap();
        assert!(win.read().default);
        win.apply(Switches::default()).unwrap();
        for kind in FOLDERS {
            assert_eq!(read_raw(&win.shell(kind), ""), Ok(Some((vec![1, 2], REG_BINARY))));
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
    fn uninstall_takes_the_folder_with_what_a_download_left_in_it() {
        let win = system("setup-windows-uninstall-download", r"Downloads\lumen.exe");
        let dir = win.home.join("Apps");
        win.install(&dir, Switches::default()).unwrap();
        // Another window's, still running as far as this one knows.
        let left = dir.join(format!(".lumen-update-{}-7", std::process::id()));
        std::fs::create_dir(&left).unwrap();
        std::fs::write(left.join("download"), "half").unwrap();
        win.uninstall().unwrap();
        assert!(!dir.exists());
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

    const WIN_E: &str = r"CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command";

    #[test]
    fn default_off_leaves_a_win_e_key_another_app_took() {
        let win = installed("setup-windows-win-e-other");
        win.apply(Switches { default: true, ..Switches::default() }).unwrap();
        write_value(&win.classes(WIN_E), "", REG_SZ, r#""C:\FileMan\fileman.exe""#).unwrap();
        win.apply(Switches::default()).unwrap();
        assert_eq!(class_value(&win, WIN_E, "").as_deref(), Some(r#""C:\FileMan\fileman.exe""#), "Modify keeps it");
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
        win.apply(Switches::default()).unwrap();
        for key in lumens {
            assert!(!class_exists(&win, key), "Modify left {key}");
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

    /// Everything under the fixture's registry subkey, values and types.
    fn registry(win: &Windows) -> String {
        let out = std::process::Command::new("reg").args(["query", &format!(r"HKCU\{}", win.software), "/s"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    #[test]
    fn production_install_copies_nothing() {
        let win = system("setup-windows-no-install", r"Downloads\lumen.exe");
        let refused = Err("On Windows, Lumen is installed with its installer".into());
        assert_eq!(System::install(&win.windows, &win.default_dir, all()), refused);
        assert!(!win.default_dir.exists());
        assert!(!win.start_menu.join("Lumen.lnk").exists());
        assert!(!exists(&win, r"Microsoft\Windows\CurrentVersion\Uninstall\Lumen"));
        assert!(!win.home.join(r"AppData\Roaming\lumen\install").exists(), "nothing recorded");
        assert_eq!(win.read(), Switches::default());
    }

    /// What an install is made of: its registry keys, its record and whether its files are there.
    fn install_state(win: &Fixture) -> (String, Option<String>, [bool; 3]) {
        let record = std::fs::read_to_string(win.record_file.as_deref().unwrap()).ok();
        let files = [win.default_dir.join("lumen.exe"), win.start_menu.join("Lumen.lnk"), win.home.join(r"Desktop\Lumen.lnk")];
        (registry(win), record, files.map(|file| file.is_file()))
    }

    /// The key Inno Setup writes for Lumen's installer.
    fn register_installer(win: &Windows, uninstaller: &Path) {
        write_value(&win.installer_key(), "UninstallString", REG_SZ, &format!("\"{}\"", uninstaller.display())).unwrap();
    }

    /// An install the installer left at `version`, updated to the running one.
    fn updated(name: &str, uninstaller_dir: &str) -> (Fixture, PathBuf) {
        let win = installed(name);
        let dir = win.default_dir.clone();
        let uninstaller = win.home.join(uninstaller_dir).join("unins000.exe");
        std::fs::create_dir_all(uninstaller.parent().unwrap()).unwrap();
        std::fs::write(&uninstaller, "MZ").unwrap();
        register_installer(&win, &uninstaller);
        write_value(&win.installer_key(), "DisplayVersion", REG_SZ, "0.1.0").unwrap();
        // As the installer writes it.
        let record = format!("dir={}\r\nversion=0.1.0\r\n", dir.display());
        std::fs::write(win.record_file.as_deref().unwrap(), record).unwrap();
        (win, dir)
    }

    #[test]
    fn after_an_update_the_record_and_the_apps_entry_tell_the_new_version() {
        let (win, dir) = updated("setup-windows-after-update", r"AppData\Local\Lumen");
        let (before, _, files) = install_state(&win);
        assert_eq!(System::after_update(&win.windows, &dir), Ok(()));
        let record = Record::load(win.record_file.as_deref().unwrap()).unwrap();
        assert_eq!(record, Record { dir, version: env!("CARGO_PKG_VERSION").into() });
        // Only that one value changed: no other key, and no shortcut.
        let (after, _, files_after) = install_state(&win);
        assert_eq!(after, before.replace("0.1.0", env!("CARGO_PKG_VERSION")));
        assert_ne!(after, before);
        assert_eq!(files_after, files);
    }

    #[test]
    fn after_an_update_nothing_is_written_over_another_folders_installer() {
        let (win, dir) = updated("setup-windows-after-update-elsewhere", "Elsewhere");
        let before = install_state(&win);
        assert_eq!(System::after_update(&win.windows, &dir), Ok(()));
        assert_eq!(install_state(&win), before);
        // Nor without the installer's key at all: a script install.
        let win = installed("setup-windows-after-update-script");
        let before = install_state(&win);
        assert_eq!(System::after_update(&win.windows, &win.default_dir), Ok(()));
        assert_eq!(install_state(&win), before);
    }

    #[test]
    fn with_the_installers_uninstaller_uninstall_only_starts_it() {
        let win = installed("setup-windows-uninstaller");
        win.apply(all()).unwrap();
        // A program that only prints a name and ends.
        let harmless = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\hostname.exe");
        let uninstaller = win.default_dir.join("unins000.exe");
        std::fs::copy(harmless, &uninstaller).unwrap();
        assert!(!win.has_uninstaller(), "another program's: Lumen's installer did not register it");
        register_installer(&win, &uninstaller);
        assert!(win.has_uninstaller());
        let before = install_state(&win);
        assert_eq!(before.2, [true; 3]);
        win.uninstall().unwrap();
        assert_eq!(install_state(&win), before);
        assert_eq!(win.read(), all());
    }

    #[test]
    fn an_uninstaller_that_cannot_start_removes_nothing() {
        let win = installed("setup-windows-uninstaller-broken");
        win.apply(all()).unwrap();
        let uninstaller = win.default_dir.join("unins000.exe");
        std::fs::write(&uninstaller, "MZ").unwrap();
        register_installer(&win, &uninstaller);
        let before = install_state(&win);
        let err = win.uninstall().unwrap_err();
        assert!(err.starts_with(&format!("Cannot open {}: ", uninstaller.display())), "{err}");
        assert_eq!(install_state(&win), before);
    }

    #[test]
    fn a_script_install_has_no_uninstaller_of_its_own() {
        let win = installed("setup-windows-no-uninstaller");
        assert!(!win.has_uninstaller());
        // The installer's own, but of a Lumen in another folder.
        let elsewhere = win.home.join("unins000.exe");
        std::fs::write(&elsewhere, "MZ").unwrap();
        register_installer(&win, &elsewhere);
        assert!(!win.has_uninstaller());
        assert!(!system("setup-windows-no-uninstaller-download", r"Downloads\lumen.exe").has_uninstaller(), "not installed");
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
