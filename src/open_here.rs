//! The folder menu's Open Console and Open File Explorer: the system's own
//! terminal and file manager, started in the folder on screen. Neither may be
//! Lumen itself, which Lumen Setup can make the folders' default.

use std::path::Path;

use crate::i18n::tr;

/// Opens a terminal in `folder`: as "Open Terminal Here".
#[cfg(not(windows))]
pub fn open_console(folder: &Path) -> Result<(), String> {
    crate::apps::open_terminal(folder)
}

/// The menu entry Lumen's install and the `.deb` add: never the system's file manager.
#[cfg(not(windows))]
const LUMEN_ENTRY: &str = "lumen.desktop";

/// The first file manager registered for folders that is not Lumen: Files on
/// Ubuntu. Editors open folders too, and may come first.
#[cfg(not(windows))]
pub fn file_manager(dirs: &crate::apps::Dirs) -> Option<crate::apps::App> {
    crate::apps::apps_for(dirs, "", true).into_iter().find(|app| {
        app.desktop.file_name().is_none_or(|name| name != LUMEN_ENTRY) && std::fs::read_to_string(&app.desktop).is_ok_and(|text| crate::apps::is_file_manager(&text))
    })
}

/// Opens `folder` in the system's file manager.
#[cfg(not(windows))]
pub fn open_file_manager(folder: &Path) -> Result<(), String> {
    let app = file_manager(&crate::apps::Dirs::from_env()).ok_or(tr!("No file manager found besides Lumen"))?;
    crate::apps::open_with(&app, folder)
}

/// Windows' consoles to try, in order, with their arguments and creation
/// flags: Windows Terminal in the folder it starts in (`-d .`: its own
/// argument parsing would split a folder holding `;`), then PowerShell in a
/// console of its own (Lumen has none to share). By full path, from
/// `%LOCALAPPDATA%` and `%SystemRoot%`: Windows looks for a bare name in the
/// running exe's folder first, and a downloaded Lumen runs from Downloads.
#[cfg(windows)]
fn consoles(local_app_data: Option<std::path::PathBuf>, system_root: Option<std::path::PathBuf>) -> Vec<(std::path::PathBuf, &'static [&'static str], u32)> {
    use windows_sys::Win32::System::Threading::CREATE_NEW_CONSOLE;
    let terminal = local_app_data.map(|dir| (dir.join(r"Microsoft\WindowsApps\wt.exe"), &["-d", "."][..], 0));
    let powershell = system_root.map(|dir| (dir.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"), &[][..], CREATE_NEW_CONSOLE));
    terminal.into_iter().chain(powershell).collect()
}

#[cfg(windows)]
pub fn open_console(folder: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let env_dir = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(std::path::PathBuf::from).filter(|p| p.is_absolute());
    for (program, args, flags) in consoles(env_dir("LOCALAPPDATA"), env_dir("SystemRoot")) {
        match std::process::Command::new(&program).args(args).current_dir(folder).creation_flags(flags).spawn() {
            Ok(mut child) => {
                // Reaped in the background so no handle is left behind.
                std::thread::spawn(move || child.wait());
                return Ok(());
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(tr!("Cannot open {0}: {1}", program.display(), e)),
        }
    }
    Err(tr!("No console found").into())
}

/// Opens `folder` in File Explorer through the shell's `explore` verb, which
/// is File Explorer's own: Lumen's Set as default changes only the folders'
/// default verb and `open`, so `explorer.exe <folder>` could open Lumen again.
#[cfg(windows)]
pub fn open_file_manager(folder: &Path) -> Result<(), String> {
    shell_execute("explore", folder.as_os_str()).map_err(|err| tr!("Cannot open {0} in File Explorer: {1}", folder.display(), err))
}

/// The shell's `verb` on `file`.
#[cfg(windows)]
fn shell_execute(verb: &str, file: &std::ffi::OsStr) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{SHELLEXECUTEINFOW, ShellExecuteExW};
    const SW_SHOWNORMAL: i32 = 1;
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (verb, file) = (wide(verb.as_ref()), wide(file));
    // SAFETY: an all-zero SHELLEXECUTEINFOW is valid (null pointers and handles).
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.nShow = SW_SHOWNORMAL;
    // SAFETY: `info` is sized and filled above; `verb` and `file` outlive the call.
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// The pages this test asked [`open_web_page`] for, and why it cannot open one.
    pub static PAGES: std::cell::RefCell<(Vec<String>, Option<String>)> = Default::default();
}

/// Opens `url` in the browser. Not through the `open` crate on Windows: it
/// goes through PowerShell. A test never reaches the real browser.
pub fn open_web_page(url: &str) -> Result<(), String> {
    #[cfg(test)]
    let failed = PAGES.with_borrow_mut(|(asked, fails)| {
        asked.push(url.to_owned());
        fails.clone()
    });
    #[cfg(not(test))]
    let failed = browse(url).err();
    failed.map_or(Ok(()), Err)
}

#[cfg(all(windows, not(test)))]
fn browse(url: &str) -> Result<(), String> {
    shell_execute("open", url.as_ref()).map_err(|err| tr!("Cannot open {0}: {1}", url, err))
}

#[cfg(all(not(windows), not(test)))]
fn browse(url: &str) -> Result<(), String> {
    open::that_detached(url).map_err(|err| tr!("Cannot open {0}: {1}", url, err))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An XDG tree whose folders open with `default` first, Nautilus listed too.
    #[cfg(not(windows))]
    fn dirs(name: &str, default: &str, apps: &[(&str, &str, &str)]) -> crate::apps::Dirs {
        let root = crate::fs::ops::tests::fresh_fixture(name);
        let write = |rel: &str, text: &str| {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let listed: Vec<&str> = apps.iter().map(|(id, _, _)| *id).collect();
        write("system/applications/mimeinfo.cache", &format!("[MIME Cache]\ninode/directory={};\n", listed.join(";")));
        for (id, name, categories) in apps {
            write(&format!("system/applications/{id}"), &format!("[Desktop Entry]\nType=Application\nName={name}\nCategories={categories}\n"));
        }
        if !default.is_empty() {
            write("config/mimeapps.list", &format!("[Default Applications]\ninode/directory={default};\n"));
        }
        crate::apps::Dirs { config: vec![root.join("config")], data: vec![root.join("user"), root.join("system")], lang: "en_US.UTF-8".into() }
    }

    #[cfg(not(windows))]
    #[test]
    fn the_file_manager_is_the_folders_app_that_is_not_lumen() {
        let both = [("lumen.desktop", "Lumen", "System;FileTools;FileManager;"), ("org.gnome.Nautilus.desktop", "Files", "GNOME;GTK;Utility;Core;FileManager;")];
        let found = file_manager(&dirs("open-here-default-lumen", "lumen.desktop", &both)).map(|app| app.name);
        assert_eq!(found.as_deref(), Some("Files"), "with Lumen as the default, the one after it");
        let found = file_manager(&dirs("open-here-default-files", "", &both)).map(|app| app.name);
        assert_eq!(found.as_deref(), Some("Files"), "without a default, the first listed but Lumen");
        let only = [("lumen.desktop", "Lumen", "System;FileTools;FileManager;")];
        assert_eq!(file_manager(&dirs("open-here-only-lumen", "lumen.desktop", &only)), None, "Lumen alone is no system file manager");
        assert_eq!(file_manager(&dirs("open-here-none", "", &[])), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn an_editor_that_opens_folders_is_no_file_manager() {
        let editor_first = [
            ("antigravity-ide.desktop", "Antigravity", "TextEditor;Development;IDE;"),
            ("lumen.desktop", "Lumen", "System;FileTools;FileManager;"),
            ("org.gnome.baobab.desktop", "Disk Usage Analyzer", "GTK;GNOME;System;Filesystem;Utility;"),
            ("org.gnome.Nautilus.desktop", "Files", "GNOME;GTK;Utility;Core;FileManager;"),
        ];
        let found = file_manager(&dirs("open-here-editor-first", "lumen.desktop", &editor_first)).map(|app| app.name);
        assert_eq!(found.as_deref(), Some("Files"), "only an app in the FileManager category");
        let editor_only = [("lumen.desktop", "Lumen", "System;FileTools;FileManager;"), ("code.desktop", "Visual Studio Code", "TextEditor;Development;IDE;")];
        assert_eq!(file_manager(&dirs("open-here-editor-only", "lumen.desktop", &editor_only)), None, "an editor alone is no file manager");
    }

    #[cfg(windows)]
    #[test]
    fn windows_terminal_first_then_powershell_in_a_console_of_its_own_by_full_path() {
        use std::path::PathBuf;
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        let found = consoles(Some(r"C:\Users\u\AppData\Local".into()), Some(r"C:\Windows".into()));
        assert_eq!(
            found,
            [
                (PathBuf::from(r"C:\Users\u\AppData\Local\Microsoft\WindowsApps\wt.exe"), &["-d", "."][..], 0),
                (PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"), &[][..], CREATE_NEW_CONSOLE),
            ],
            "full paths: a powershell.exe beside lumen.exe (in Downloads) is never run"
        );
        assert!(consoles(None, None).is_empty(), "without those folders, none");
    }
}
