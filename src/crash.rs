//! `crash.log`, beside the settings file: every panic, with where it happened.
//! The release .exe has no console on Windows, and started from a menu Lumen
//! has none on Linux either, so what Rust prints is lost there.
//!
//! No backtrace: a release has no function names (`strip` in Cargo.toml), and
//! a build that keeps them comes out laid out differently, so the addresses
//! could not be turned into names later either.

use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const FILE: &str = "crash.log";
/// The log before the current one, kept once [`FILE`] fills up.
const OLD: &str = "crash.old.log";
/// The size at which the log becomes the old one.
const MAX_BYTES: u64 = 512 * 1024;

/// Writes every panic from now on to the log beside `settings`, then hands it
/// to the hook that was there (Rust's own, which prints it).
pub fn install(settings: &Path) {
    let path = settings.with_file_name(FILE);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let text = entry(&Crash {
            unix_secs: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs()),
            thread: std::thread::current().name().unwrap_or("<unnamed>"),
            location: &info.location().map(ToString::to_string).unwrap_or_default(),
            message: info.payload_as_str().unwrap_or("(not a text)"),
        });
        // A log that cannot be written changes nothing: the panic goes on. A
        // panic in here would hide the first one, so nothing in it unwraps.
        let _ = append(&path, &text, MAX_BYTES);
        previous(info);
    }));
}

struct Crash<'a> {
    unix_secs: u64,
    thread: &'a str,
    location: &'a str,
    message: &'a str,
}

fn entry(crash: &Crash) -> String {
    let (version, os, arch) = (env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH);
    let Crash { unix_secs, thread, location, message } = crash;
    let when = utc(*unix_secs);
    format!("== {when}, Lumen {version} ({os} {arch})\nthread '{thread}' panicked at {location}:\n{message}\n\n")
}

/// `2024-02-29 23:59:58 UTC`. Its own arithmetic (Howard Hinnant's
/// `civil_from_days`), as the local time needs files and locks a panic may hold.
fn utc(unix_secs: u64) -> String {
    let (days, secs) = (unix_secs / 86_400 + 719_468, unix_secs % 86_400);
    // Years start in March here, so a leap day is a year's last.
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = era * 400 + year + u64::from(month <= 2);
    format!("{year}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC", secs / 3_600, secs / 60 % 60, secs % 60)
}

/// Adds `entry` to the log at `path`. If that would take it past `max` bytes,
/// the log first becomes [`OLD`], in place of the one there.
fn append(path: &Path, entry: &str, max: u64) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() > 0 && meta.len() + entry.len() as u64 > max) {
        // If it cannot, past the limit is better than losing this panic.
        let _ = std::fs::rename(path, path.with_file_name(OLD));
    }
    std::fs::OpenOptions::new().create(true).append(true).open(path)?.write_all(entry.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn dir(name: &str) -> PathBuf {
        crate::fs::ops::tests::fresh_fixture(name)
    }

    #[test]
    fn an_entry_says_when_which_version_and_where() {
        // 2024-02-29 23:59:58 UTC: a leap day.
        let crash = Crash { unix_secs: 1_709_251_198, thread: "lumen-x", location: "src/a.rs:1:2", message: "no\nway" };
        let expected = format!(
            "== 2024-02-29 23:59:58 UTC, Lumen {} ({} {})\nthread 'lumen-x' panicked at src/a.rs:1:2:\nno\nway\n\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        assert_eq!(entry(&crash), expected);
    }

    #[test]
    fn a_full_log_becomes_the_old_one() {
        let dir = dir("crash-rotate");
        let (log, old) = (dir.join("lumen").join(FILE), dir.join("lumen").join(OLD));
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        append(&log, "one", 6).unwrap();
        append(&log, "two", 6).unwrap();
        assert_eq!(read(&log), "onetwo", "the limit itself still fits");
        assert!(!old.exists());
        append(&log, "3", 6).unwrap();
        assert_eq!((read(&log), read(&old)), ("3".into(), "onetwo".into()));
        append(&log, "longer than all", 6).unwrap();
        assert_eq!((read(&log), read(&old)), ("longer than all".into(), "3".into()), "only one old log is kept");
    }

    #[test]
    fn a_log_that_cannot_be_set_aside_keeps_growing() {
        let log = dir("crash-stuck").join(FILE);
        // A folder with something in it: no file can take its name.
        std::fs::create_dir_all(log.with_file_name(OLD).join("inside")).unwrap();
        append(&log, "one", 3).unwrap();
        let _ = append(&log, "two", 3);
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "onetwo");
    }

    /// Runs itself again as a child: a hook is the whole process's.
    #[test]
    fn a_panic_is_written_and_still_printed() {
        const CHILD: &str = "LUMEN_TEST_CRASH_SETTINGS";
        if let Some(settings) = std::env::var_os(CHILD) {
            install(Path::new(&settings));
            std::thread::Builder::new().name("lumen-test".into()).spawn(|| panic!("lost {}", 42)).unwrap().join().unwrap_err();
            return;
        }
        let settings = dir("crash-hook").join("lumen/config");
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crash::tests::a_panic_is_written_and_still_printed", "--nocapture"])
            .env(CHILD, &settings)
            .output()
            .unwrap();
        let printed = String::from_utf8_lossy(&child.stderr);
        assert!(child.status.success() && printed.contains("lost 42"), "{printed}");
        let log = std::fs::read_to_string(settings.with_file_name(FILE)).expect("crash.log beside the settings");
        assert!(log.contains("thread 'lumen-test' panicked at src"), "{log}");
        assert!(log.contains("crash.rs:") && log.contains("\nlost 42\n"), "{log}");
        assert_eq!(log.matches("== ").count(), 1, "{log}");
        assert!(!settings.exists(), "the settings are left alone");
    }
}
