//! Lumen Setup: Lumen installs itself for the current user (no sudo; on
//! Windows its installer does it) and four switches tie it into the desktop.
//! Each platform's [`System`] reads what the machine has and changes it; the
//! screen (`ui::setup_view`) only shows that and asks for changes.

#[cfg(not(windows))]
pub mod linux;
#[cfg(any(windows, target_os = "linux"))]
pub mod update;
#[cfg(windows)]
pub mod windows;

use std::path::{Path, PathBuf};

#[cfg(any(not(windows), test))]
use crate::i18n::tr;

/// The switches, as the machine has them or as the user wants them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Switches {
    /// A shortcut on the desktop.
    pub desktop_shortcut: bool,
    /// Folders open in Lumen.
    pub default: bool,
    /// "Open in Lumen" in the system file manager's right-click menu.
    pub right_click: bool,
    /// `lumen` runs from a terminal.
    pub path: bool,
}

impl Switches {
    /// What Install starts with: everything but the desktop shortcut.
    pub const INSTALL: Self = Self { desktop_shortcut: false, default: true, right_click: true, path: true };
}

/// Where the running Lumen came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// From the system's package manager (the `.deb`'s /usr/bin/lumen): it
    /// owns the files, so Setup neither installs nor uninstalls.
    Package { exe: PathBuf },
    /// Lumen is installed (by Setup) in `record.dir`; `running_it` when this
    /// is that copy, not another one started from elsewhere.
    Installed { record: Record, running_it: bool },
    /// Not installed: Setup offers to install it, by default to `default_dir`.
    NotInstalled { default_dir: PathBuf },
}

/// On Windows Lumen comes from its installer, which also changes the switches:
/// Setup only shows the install, points to the installer and uninstalls. A
/// Lumen that copied itself and added shortcuts was quarantined by Defender.
pub const BY_INSTALLER: bool = cfg!(windows);

/// The page Lumen's releases are downloaded from.
pub const RELEASES_URL: &str = "https://github.com/Angelbyte96/lumen-explorer/releases/latest";

/// What Install remembers, in the file `install` next to the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// The folder Lumen was copied to.
    pub dir: PathBuf,
    /// The version copied there.
    pub version: String,
}

impl Record {
    pub fn parse(text: &str) -> Option<Self> {
        let mut dir = None;
        let mut version = None;
        for line in text.lines() {
            match line.split_once('=') {
                Some(("dir", value)) if !value.is_empty() => dir = Some(PathBuf::from(value)),
                Some(("version", value)) => version = Some(value.to_owned()),
                _ => {}
            }
        }
        Some(Self { dir: dir?, version: version.unwrap_or_default() })
    }

    pub fn to_text(&self) -> String {
        format!("dir={}\nversion={}\n", self.dir.display(), self.version)
    }

    pub fn load(path: &Path) -> Option<Self> {
        Self::parse(&std::fs::read_to_string(path).ok()?)
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        write_atomic(path, self.to_text().as_bytes())
    }
}

/// The record's file: `install` in the settings folder.
pub fn record_path(config_file: &Path) -> Option<PathBuf> {
    Some(config_file.parent()?.join("install"))
}

/// Which [`Origin`] the running `exe` has: a package's when `packaged`, else
/// installed when the record names a folder that still holds the binary.
pub fn origin(exe: &Path, packaged: bool, record: Option<Record>, binary_name: &str, default_dir: PathBuf) -> Origin {
    if packaged {
        return Origin::Package { exe: exe.to_path_buf() };
    }
    match record.filter(|r| r.dir.join(binary_name).is_file()) {
        Some(record) => {
            let running_it = same_file(&record.dir.join(binary_name), exe);
            Origin::Installed { record, running_it }
        }
        None => Origin::NotInstalled { default_dir },
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Whether Setup offers to check for a newer release: to the installed copy
/// running itself and to apt's. Where the installer installs, only to its own
/// install, which an update leaves as the installer made it.
#[cfg(any(windows, target_os = "linux"))]
pub fn offers_updates(origin: &Origin, by_installer: bool, has_uninstaller: bool) -> bool {
    match origin {
        Origin::Installed { running_it: true, .. } => !by_installer || has_uninstaller,
        Origin::Package { .. } => !by_installer,
        _ => false,
    }
}

/// What a platform does for Setup. Errors are messages for the screen.
pub trait System {
    fn origin(&self) -> Origin;
    /// The switches as the machine has them now.
    fn read(&self) -> Switches;
    /// Turns each switch to `want`, leaving the others as they are.
    fn apply(&self, want: Switches) -> Result<(), String>;
    /// Copies the running Lumen into `dir` and turns the switches to `want`.
    fn install(&self, dir: &Path, want: Switches) -> Result<(), String>;
    /// Removes the installed copy, its menu entry and every switch. The
    /// settings (bookmarks, tabs) stay.
    fn uninstall(&self) -> Result<(), String>;
    /// Whether the installer's own uninstaller removes the installed copy:
    /// [`Self::uninstall`] then only starts it.
    fn has_uninstaller(&self) -> bool {
        false
    }
    /// Refreshes the install in `dir` once a new version started in its place:
    /// all that installing writes, the switches as they are.
    fn after_update(&self, dir: &Path) -> Result<(), String> {
        self.install(dir, self.read())
    }
}

/// Writes `bytes` to `path` through a temporary file beside it, so a failed
/// write leaves the old file. A symlink at `path` is followed: its target is
/// replaced, not the link (~/.config/mimeapps.list is often one into dotfiles).
/// The replaced file's mode stays (a private 0600 file stays private).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.clone().into_os_string();
    tmp.push(".lumen-tmp");
    let tmp = PathBuf::from(tmp);
    let written = std::fs::write(&tmp, bytes).and_then(|()| keep_mode(&path, &tmp)).and_then(|()| std::fs::rename(&tmp, &path));
    written.inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Gives `tmp` the mode of the file at `path`, when there is one.
#[cfg(unix)]
fn keep_mode(path: &Path, tmp: &Path) -> std::io::Result<()> {
    match std::fs::metadata(path) {
        Ok(old) => std::fs::set_permissions(tmp, old.permissions()),
        Err(_) => Ok(()),
    }
}

/// Windows has no mode to keep: only the read-only flag, which would stop the rename.
#[cfg(not(unix))]
fn keep_mode(_path: &Path, _tmp: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Whether Install may copy Lumen into `dir`: a `name` already there must be
/// Lumen's own install (the record's folder) or the running file itself.
#[cfg(any(not(windows), test))]
pub fn check_free(exe: &Path, dir: &Path, name: &str, record: Option<&Record>) -> Result<(), String> {
    let to = dir.join(name);
    if to.symlink_metadata().is_err() || same_file(exe, &to) || record.is_some_and(|record| same_file(&record.dir, dir)) {
        return Ok(());
    }
    Err(tr!("{0} is another file: choose another folder or remove it", to.display()))
}

/// Removes `path`; a file that is already gone is no error.
pub fn remove_file(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// Copies the running binary to `dir/name` through a temporary file, so a
/// failed copy leaves an older install whole.
#[cfg(any(not(windows), test))]
pub fn copy_binary(exe: &Path, dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let to = dir.join(name);
    if same_file(exe, &to) {
        return Ok(to);
    }
    let tmp = dir.join(format!("{name}.lumen-tmp"));
    std::fs::copy(exe, &tmp)?;
    std::fs::rename(&tmp, &to).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::ops::tests::fresh_fixture;

    #[test]
    fn a_record_reads_back_what_it_wrote() {
        let record = Record { dir: PathBuf::from("/home/me/.local/share/lumen"), version: "0.7.0".into() };
        assert_eq!(Record::parse(&record.to_text()), Some(record));
    }

    #[test]
    fn a_record_without_a_folder_is_no_record() {
        assert_eq!(Record::parse("version=0.7.0\n"), None);
        assert_eq!(Record::parse("dir=\nversion=0.7.0\n"), None);
        assert_eq!(Record::parse(""), None);
    }

    #[test]
    fn the_record_sits_next_to_the_settings() {
        assert_eq!(record_path(Path::new("/home/me/.config/lumen/config")), Some(PathBuf::from("/home/me/.config/lumen/install")));
    }

    #[test]
    fn a_package_is_neither_installed_nor_offered_an_install() {
        let dir = fresh_fixture("setup-origin-package");
        let record = Record { dir: dir.clone(), version: "0.7.0".into() };
        std::fs::write(dir.join("lumen"), "bin").unwrap();
        let origin = origin(Path::new("/usr/bin/lumen"), true, Some(record), "lumen", dir.join("default"));
        assert_eq!(origin, Origin::Package { exe: PathBuf::from("/usr/bin/lumen") });
    }

    #[test]
    fn installed_from_the_copy_itself_or_from_another() {
        let dir = fresh_fixture("setup-origin-installed");
        std::fs::write(dir.join("lumen"), "bin").unwrap();
        std::fs::write(dir.join("download"), "bin").unwrap();
        let record = Record { dir: dir.clone(), version: "0.7.0".into() };
        let from_it = origin(&dir.join("lumen"), false, Some(record.clone()), "lumen", dir.join("default"));
        assert_eq!(from_it, Origin::Installed { record: record.clone(), running_it: true });
        let from_elsewhere = origin(&dir.join("download"), false, Some(record.clone()), "lumen", dir.join("default"));
        assert_eq!(from_elsewhere, Origin::Installed { record, running_it: false });
    }

    #[test]
    fn a_record_whose_binary_is_gone_means_not_installed() {
        let dir = fresh_fixture("setup-origin-gone");
        let record = Record { dir: dir.join("lumen-dir"), version: "0.7.0".into() };
        let origin = origin(&dir.join("download"), false, Some(record), "lumen", dir.join("default"));
        assert_eq!(origin, Origin::NotInstalled { default_dir: dir.join("default") });
    }

    #[cfg(unix)]
    #[test]
    fn writing_through_a_symlink_keeps_the_link() {
        let dir = fresh_fixture("setup-write-symlink");
        std::fs::write(dir.join("real"), "old").unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
        write_atomic(&dir.join("link"), b"new").unwrap();
        assert!(dir.join("link").symlink_metadata().unwrap().file_type().is_symlink(), "still a link");
        assert_eq!(std::fs::read_to_string(dir.join("real")).unwrap(), "new");
    }

    #[cfg(unix)]
    #[test]
    fn writing_keeps_the_mode_of_the_file_it_replaces() {
        use std::os::unix::fs::PermissionsExt;
        let dir = fresh_fixture("setup-write-mode");
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        std::fs::write(dir.join("private"), "old").unwrap();
        std::fs::set_permissions(dir.join("private"), std::fs::Permissions::from_mode(0o600)).unwrap();
        write_atomic(&dir.join("private"), b"new").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("private")).unwrap(), "new");
        assert_eq!(mode(&dir.join("private")), 0o600, "the old file's mode stays");
        // A new file gets the mode any new file gets.
        std::fs::write(dir.join("plain"), "x").unwrap();
        write_atomic(&dir.join("fresh"), b"new").unwrap();
        assert_eq!(mode(&dir.join("fresh")), mode(&dir.join("plain")));
    }

    #[test]
    fn install_may_replace_only_lumens_own_copy() {
        let dir = fresh_fixture("setup-check-free");
        std::fs::create_dir_all(dir.join("to")).unwrap();
        let (exe, to) = (dir.join("download"), dir.join("to"));
        std::fs::write(&exe, "v2").unwrap();
        assert_eq!(check_free(&exe, &to, "lumen", None), Ok(()), "an empty folder");
        std::fs::write(to.join("lumen"), "someone else's").unwrap();
        assert_eq!(
            check_free(&exe, &to, "lumen", None),
            Err(format!("{} is another file: choose another folder or remove it", to.join("lumen").display()))
        );
        let elsewhere = Record { dir: dir.join("other"), version: "0.7.0".into() };
        assert!(check_free(&exe, &to, "lumen", Some(&elsewhere)).is_err(), "a record of another folder");
        let here = Record { dir: to.clone(), version: "0.7.0".into() };
        assert_eq!(check_free(&exe, &to, "lumen", Some(&here)), Ok(()), "the recorded install upgrades");
        assert_eq!(check_free(&to.join("lumen"), &to, "lumen", None), Ok(()), "the running file itself");
    }

    #[test]
    fn copying_the_binary_replaces_an_older_one() {
        let dir = fresh_fixture("setup-copy");
        std::fs::write(dir.join("new"), "v2").unwrap();
        std::fs::create_dir_all(dir.join("to")).unwrap();
        std::fs::write(dir.join("to/lumen"), "v1").unwrap();
        let to = copy_binary(&dir.join("new"), &dir.join("to"), "lumen").unwrap();
        assert_eq!(std::fs::read_to_string(to).unwrap(), "v2");
        assert!(!dir.join("to/lumen.lumen-tmp").exists());
    }
}
