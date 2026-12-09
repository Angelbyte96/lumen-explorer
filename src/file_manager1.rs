//! `org.freedesktop.FileManager1` on the session bus: what browsers and
//! editors call to show a downloaded file "in its folder" (`ShowItems`),
//! instead of opening `inode/directory`'s default app. Lumen Setup's "Set as
//! default" installs a D-Bus service file that starts `lumen --file-manager1`
//! when the name is asked for: it takes the name, starts one Lumen window per
//! call (at most `MAX_WINDOWS`) and leaves after a few idle seconds, when D-Bus
//! starts it again.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::path::Path;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(target_os = "linux")]
use std::sync::{Arc, Mutex};
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

/// The flag the D-Bus service file starts Lumen with.
pub const FLAG: &str = "--file-manager1";
/// The bus name and the object path the interface is served at.
pub const NAME: &str = "org.freedesktop.FileManager1";
#[cfg(target_os = "linux")]
const PATH: &str = "/org/freedesktop/FileManager1";
/// How long the service waits for another call before it leaves.
#[cfg(target_os = "linux")]
const IDLE: Duration = Duration::from_secs(10);
/// How often the service looks at whether it has been idle long enough.
#[cfg(target_os = "linux")]
const TICK: Duration = Duration::from_secs(1);
/// How long the service keeps listening after it let go of the bus name, for
/// calls the bus had already sent it.
#[cfg(target_os = "linux")]
const DRAIN: Duration = Duration::from_millis(500);
/// The most windows one call opens; the rest of its list is ignored.
#[cfg(target_os = "linux")]
const MAX_WINDOWS: usize = 8;

/// One Lumen window to start: `folder`, with the entry `select` selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub folder: PathBuf,
    pub select: Option<String>,
}

impl Launch {
    /// The command line after the program name.
    pub fn args(&self) -> Vec<std::ffi::OsString> {
        let mut args = vec![self.folder.clone().into_os_string()];
        if let Some(name) = &self.select {
            args.push(format!("{}{name}", crate::app::SELECT).into());
        }
        args
    }
}

/// The path of a local `file://` URI (`file:///p` or `file://localhost/p`),
/// percent-decoded; `None` for anything else.
pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
            out.push(u8::from_str_radix(hex?, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(PathBuf::from(OsStr::from_bytes(&out)))
}

/// The windows `ShowFolders` starts: one per folder, in order, without repeats.
pub fn show_folders(uris: &[String]) -> Vec<Launch> {
    let mut launches: Vec<Launch> = Vec::new();
    for folder in uris.iter().filter_map(|uri| uri_to_path(uri)) {
        if !launches.iter().any(|l| l.folder == folder) {
            launches.push(Launch { folder, select: None });
        }
    }
    launches
}

/// The windows `ShowItems` starts: one per folder the items are in, with the
/// first item there selected. The root has no folder: it opens itself. An item
/// whose name is not UTF-8 cannot go in `--select=` (a command-line argument
/// Lumen reads as text): its folder opens with nothing selected.
pub fn show_items(uris: &[String]) -> Vec<Launch> {
    let mut launches: Vec<Launch> = Vec::new();
    for item in uris.iter().filter_map(|uri| uri_to_path(uri)) {
        let launch = match (item.parent(), item.file_name()) {
            (Some(folder), Some(name)) => Launch { folder: folder.to_path_buf(), select: name.to_str().map(str::to_owned) },
            _ => Launch { folder: item.clone(), select: None },
        };
        if !launches.iter().any(|l| l.folder == launch.folder) {
            launches.push(launch);
        }
    }
    launches
}

/// When the service last heard a call, and how many are being served now.
#[cfg(target_os = "linux")]
struct Activity {
    last_call: Mutex<Instant>,
    in_flight: AtomicUsize,
}

/// A call being served: the service does not leave while one is alive.
#[cfg(target_os = "linux")]
struct Serving<'a>(&'a Activity);

#[cfg(target_os = "linux")]
impl Drop for Serving<'_> {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Ordering::SeqCst);
        *self.0.last_call.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }
}

#[cfg(target_os = "linux")]
impl Activity {
    fn new() -> Self {
        Activity { last_call: Mutex::new(Instant::now()), in_flight: AtomicUsize::new(0) }
    }

    /// A call starts (and, when the guard drops, ends).
    fn begin(&self) -> Serving<'_> {
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        *self.last_call.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        Serving(self)
    }

    fn last_call(&self) -> Instant {
        *self.last_call.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn busy(&self) -> bool {
        self.in_flight.load(Ordering::SeqCst) > 0
    }
}

/// The bus name the service answers calls under.
#[cfg(target_os = "linux")]
trait BusName {
    /// Lets go of the name: the bus sends no new call here.
    fn release(&self);
    /// Takes the name again; `false` when somebody else holds it now.
    fn reclaim(&self) -> bool;
}

#[cfg(target_os = "linux")]
impl BusName for zbus::blocking::Connection {
    fn release(&self) {
        let _ = self.release_name(NAME);
    }

    fn reclaim(&self) -> bool {
        took_name(self.request_name_with_flags(NAME, RECLAIM.into()))
    }
}

/// The one flag taking the name back asks with: no `ReplaceExisting` (a
/// manager that holds the name keeps it, even if it allows replacing) and no
/// queueing (the service does not wait for it).
#[cfg(target_os = "linux")]
const RECLAIM: zbus::fdo::RequestNameFlags = zbus::fdo::RequestNameFlags::DoNotQueue;

/// Whether the bus made this service the owner of the name.
#[cfg(target_os = "linux")]
fn took_name(reply: zbus::Result<zbus::fdo::RequestNameReply>) -> bool {
    use zbus::fdo::RequestNameReply::{AlreadyOwner, PrimaryOwner};
    matches!(reply, Ok(PrimaryOwner | AlreadyOwner))
}

/// Returns when the service can leave without losing a call. A call can reach
/// the service just as it decides to go: so, once it has been idle for `idle`,
/// it first lets go of the bus name (no new call is sent here from then on;
/// D-Bus starts a fresh service for the next one), listens `drain` more for
/// calls the bus had already sent, and only leaves if none came. If one did,
/// it takes the name again and keeps serving; when somebody else holds the
/// name by then, it leaves once that call is done.
#[cfg(target_os = "linux")]
fn wait_until_idle(activity: &Activity, name: &dyn BusName, idle: Duration, tick: Duration, drain: Duration) {
    loop {
        std::thread::sleep(tick);
        if activity.busy() || activity.last_call().elapsed() < idle {
            continue;
        }
        let seen = activity.last_call();
        name.release();
        std::thread::sleep(drain);
        if !activity.busy() && activity.last_call() == seen {
            return;
        }
        if !name.reclaim() {
            while activity.busy() {
                std::thread::sleep(tick.min(Duration::from_millis(50)));
            }
            return;
        }
    }
}

/// The processes to start for a call: at most `MAX_WINDOWS` of `launches`, and
/// how many were left out. The activation token goes to the first window only:
/// the desktop lets one window use it.
#[cfg(target_os = "linux")]
fn commands(exe: &Path, launches: Vec<Launch>, startup_id: &str) -> (Vec<std::process::Command>, usize) {
    let skipped = launches.len().saturating_sub(MAX_WINDOWS);
    let mut commands = Vec::new();
    for (i, launch) in launches.into_iter().take(MAX_WINDOWS).enumerate() {
        let mut command = std::process::Command::new(exe);
        command.args(launch.args());
        if i == 0 && !startup_id.is_empty() {
            command.env("DESKTOP_STARTUP_ID", startup_id).env("XDG_ACTIVATION_TOKEN", startup_id);
        }
        commands.push(command);
    }
    (commands, skipped)
}

#[cfg(target_os = "linux")]
struct FileManager1 {
    exe: PathBuf,
    activity: Arc<Activity>,
}

#[cfg(target_os = "linux")]
impl FileManager1 {
    /// Starts every window of `launches` (up to `MAX_WINDOWS`); `startup_id`
    /// lets the desktop give the first one focus (X11 startup notification and
    /// Wayland activation).
    fn start(&self, launches: Vec<Launch>, startup_id: &str) {
        let _serving = self.activity.begin();
        let (commands, skipped) = commands(&self.exe, launches, startup_id);
        if skipped > 0 {
            eprintln!("[lumen] one call asked for more than {MAX_WINDOWS} windows: {skipped} skipped");
        }
        for mut command in commands {
            if let Err(err) = command.spawn() {
                eprintln!("[lumen] cannot start {}: {err}", self.exe.display());
            }
        }
    }
}

#[cfg(target_os = "linux")]
#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl FileManager1 {
    fn show_folders(&self, uris: Vec<String>, startup_id: &str) {
        self.start(show_folders(&uris), startup_id);
    }

    fn show_items(&self, uris: Vec<String>, startup_id: &str) {
        self.start(show_items(&uris), startup_id);
    }

    /// Lumen has no properties dialog: the items are shown instead.
    fn show_item_properties(&self, uris: Vec<String>, startup_id: &str) {
        self.start(show_items(&uris), startup_id);
    }
}

/// Serves the interface until it has been idle for a while. Fails when the
/// session bus is not there or another file manager holds the name.
#[cfg(target_os = "linux")]
pub fn serve(exe: &Path) -> Result<(), String> {
    let activity = Arc::new(Activity::new());
    let service = FileManager1 { exe: exe.to_path_buf(), activity: activity.clone() };
    // zbus asks to replace the owner by default: a file manager already
    // running keeps the name (a second Lumen too, which serves the same calls).
    let connection = zbus::blocking::connection::Builder::session()
        .map(|b| b.replace_existing_names(false))
        .and_then(|b| b.name(NAME))
        .and_then(|b| b.serve_at(PATH, service))
        .and_then(|b| b.build())
        .map_err(|err| format!("cannot serve {NAME}: {err}"))?;
    wait_until_idle(&activity, &connection, IDLE, TICK, DRAIN);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uris(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_file_uri_becomes_its_decoded_path_and_other_uris_none() {
        assert_eq!(uri_to_path("file:///home/u/Downloads/a%20b%C3%B1.pdf"), Some(PathBuf::from("/home/u/Downloads/a bñ.pdf")));
        assert_eq!(uri_to_path("file://localhost/tmp/x"), Some(PathBuf::from("/tmp/x")));
        assert_eq!(uri_to_path("file:///tmp/%ff"), Some(PathBuf::from(OsStr::from_bytes(b"/tmp/\xff"))), "not UTF-8 is still a path");
        assert_eq!(uri_to_path("https://example.com/a"), None);
        assert_eq!(uri_to_path("file://otherhost/tmp/x"), None, "another machine's file");
        assert_eq!(uri_to_path("file:///tmp/%zz"), None, "a broken escape");
        assert_eq!(uri_to_path("file:///tmp/%4"), None, "a cut escape");
    }

    #[test]
    fn show_items_opens_each_items_folder_with_the_first_item_there_selected() {
        let launches = show_items(&uris(&[
            "file:///home/u/Downloads/report.pdf",
            "file:///home/u/Downloads/other.pdf",
            "file:///tmp/x%20y",
            "https://example.com/skipped",
            "file:///",
        ]));
        assert_eq!(
            launches,
            [
                Launch { folder: "/home/u/Downloads".into(), select: Some("report.pdf".into()) },
                Launch { folder: "/tmp".into(), select: Some("x y".into()) },
                Launch { folder: "/".into(), select: None },
            ]
        );
    }

    #[test]
    fn show_folders_opens_each_folder_once_with_nothing_selected() {
        let launches = show_folders(&uris(&["file:///home/u", "file:///tmp", "file:///home/u", "nope"]));
        assert_eq!(launches, [Launch { folder: "/home/u".into(), select: None }, Launch { folder: "/tmp".into(), select: None }]);
    }

    #[test]
    fn a_launch_passes_the_folder_then_the_entry_to_select() {
        let launch = Launch { folder: "/home/u/My Files".into(), select: Some("a b.pdf".into()) };
        assert_eq!(launch.args(), ["/home/u/My Files", "--select=a b.pdf"]);
        assert_eq!(Launch { folder: "/tmp".into(), select: None }.args(), ["/tmp"]);
    }

    #[test]
    fn an_item_whose_name_is_not_utf8_opens_its_folder_with_nothing_selected() {
        let launches = show_items(&uris(&["file:///tmp/dir/%ff%fe.bin", "file:///tmp/other/ok.txt"]));
        assert_eq!(
            launches,
            [Launch { folder: "/tmp/dir".into(), select: None }, Launch { folder: "/tmp/other".into(), select: Some("ok.txt".into()) }]
        );
        assert_eq!(launches[0].args(), ["/tmp/dir"], "no --select, and the item itself is never the folder");
        assert_eq!(show_items(&uris(&["file:///tmp/%ff"])), [Launch { folder: "/tmp".into(), select: None }]);
    }

    #[cfg(target_os = "linux")]
    fn folders(n: usize) -> Vec<Launch> {
        (0..n).map(|i| Launch { folder: format!("/d{i}").into(), select: None }).collect()
    }

    #[cfg(target_os = "linux")]
    fn args_of(command: &std::process::Command) -> Vec<String> {
        command.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_call_opens_at_most_eight_windows_and_counts_the_rest() {
        let (started, skipped) = commands(Path::new("/bin/lumen"), folders(11), "");
        assert_eq!(started.len(), 8);
        assert_eq!(skipped, 3);
        let first: Vec<_> = started.iter().map(args_of).collect();
        let want: Vec<_> = (0..8).map(|i| vec![format!("/d{i}")]).collect();
        assert_eq!(first, want, "the first eight, in order");
        assert!(started.iter().all(|c| c.get_program() == "/bin/lumen"));
        let (commands, skipped) = commands_of(folders(8));
        assert_eq!((commands.len(), skipped), (8, 0), "eight is still allowed");
        let (commands, skipped) = commands_of(Vec::new());
        assert_eq!((commands.len(), skipped), (0, 0));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_cap_counts_windows_after_repeated_folders_are_dropped() {
        let mut list: Vec<String> = (0..9).flat_map(|i| [format!("file:///d{i}"), format!("file:///d{i}")]).collect();
        let (started, skipped) = commands_of(show_folders(&list));
        assert_eq!((started.len(), skipped), (8, 1), "18 URIs, 9 folders");
        list.truncate(16);
        let (started, skipped) = commands_of(show_folders(&list));
        assert_eq!((started.len(), skipped), (8, 0), "16 URIs, 8 folders: nothing is skipped");
    }

    #[cfg(target_os = "linux")]
    fn commands_of(launches: Vec<Launch>) -> (Vec<std::process::Command>, usize) {
        commands(Path::new("/bin/lumen"), launches, "")
    }

    #[cfg(target_os = "linux")]
    fn token_of(command: &std::process::Command, var: &str) -> Option<String> {
        command.get_envs().find(|(k, _)| *k == var).and_then(|(_, v)| v).map(|v| v.to_string_lossy().into_owned())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_the_first_window_of_a_call_gets_the_activation_token() {
        let (started, _) = commands(Path::new("/bin/lumen"), folders(3), "tok_42");
        for var in ["DESKTOP_STARTUP_ID", "XDG_ACTIVATION_TOKEN"] {
            assert_eq!(token_of(&started[0], var).as_deref(), Some("tok_42"), "{var} on the first");
            assert_eq!(token_of(&started[1], var), None, "{var} on the second");
            assert_eq!(token_of(&started[2], var), None, "{var} on the third");
        }
        // Existing behavior: one window gets it, and an empty id sets nothing.
        let (one, _) = commands(Path::new("/bin/lumen"), folders(1), "tok_42");
        assert_eq!(token_of(&one[0], "XDG_ACTIVATION_TOKEN").as_deref(), Some("tok_42"));
        let (none, _) = commands(Path::new("/bin/lumen"), folders(2), "");
        assert!(none.iter().all(|c| c.get_envs().next().is_none()), "no id, no variables");
    }

    #[cfg(target_os = "linux")]
    mod bus {
        use super::super::*;
        use std::io::BufRead;

        /// A private session bus, or `None` where there is no `dbus-daemon`.
        struct Daemon(std::process::Child, String);

        impl Daemon {
            fn start() -> Option<Daemon> {
                let mut child = std::process::Command::new("dbus-daemon")
                    .args(["--session", "--nofork", "--print-address=1"])
                    .stdout(std::process::Stdio::piped())
                    .spawn()
                    .ok()?;
                let mut address = String::new();
                std::io::BufReader::new(child.stdout.take()?).read_line(&mut address).ok()?;
                Some(Daemon(child, address.trim().to_owned()))
            }

            fn connect(&self) -> zbus::blocking::Connection {
                zbus::blocking::connection::Builder::address(self.1.as_str()).unwrap().build().unwrap()
            }
        }

        impl Drop for Daemon {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        fn owner(connection: &zbus::blocking::Connection) -> Option<String> {
            let bus = zbus::blocking::fdo::DBusProxy::new(connection).unwrap();
            bus.get_name_owner(NAME.try_into().unwrap()).ok().map(|o| o.to_string())
        }

        #[test]
        fn taking_the_name_back_never_replaces_another_manager_that_allows_it() {
            let Some(daemon) = Daemon::start() else {
                eprintln!("no dbus-daemon: skipped");
                return;
            };
            // Another manager holds the name and, as zbus does by default, allows replacing it.
            let other = zbus::blocking::connection::Builder::address(daemon.1.as_str()).unwrap().name(NAME).unwrap().build().unwrap();
            let other_id = other.unique_name().unwrap().to_string();
            let ours = daemon.connect();
            assert!(!ours.reclaim(), "the name is not free");
            assert_eq!(owner(&ours), Some(other_id), "the manager that had it keeps it");
        }

        #[test]
        fn taking_the_name_back_works_when_it_is_free() {
            let Some(daemon) = Daemon::start() else { return };
            let ours = daemon.connect();
            assert!(ours.reclaim());
            assert_eq!(owner(&ours), ours.unique_name().map(|n| n.to_string()));
            ours.release();
            assert_eq!(owner(&ours), None);
            assert!(ours.reclaim(), "it can be taken again after letting go");
        }

        #[test]
        fn only_becoming_the_owner_counts_as_having_the_name() {
            use zbus::fdo::RequestNameReply::*;
            assert!(took_name(Ok(PrimaryOwner)) && took_name(Ok(AlreadyOwner)));
            assert!(!took_name(Ok(Exists)) && !took_name(Ok(InQueue)));
            assert!(!took_name(Err(zbus::Error::NameTaken)));
            assert_eq!(RECLAIM, zbus::fdo::RequestNameFlags::DoNotQueue, "only that: it never replaces an owner, and never waits in line");
        }
    }

    #[cfg(target_os = "linux")]
    mod idle {
        use super::super::*;
        use std::sync::atomic::AtomicBool;

        /// A bus name that runs `on_release` when it is let go, as a call
        /// that was already on its way would arrive.
        struct Name<'a> {
            on_release: Box<dyn Fn() + 'a>,
            released: AtomicUsize,
            reclaimed: AtomicUsize,
            free: AtomicBool,
        }

        impl<'a> Name<'a> {
            fn new(free: bool, on_release: impl Fn() + 'a) -> Self {
                Name { on_release: Box::new(on_release), released: AtomicUsize::new(0), reclaimed: AtomicUsize::new(0), free: AtomicBool::new(free) }
            }
        }

        impl BusName for Name<'_> {
            fn release(&self) {
                self.released.fetch_add(1, Ordering::SeqCst);
                (self.on_release)();
            }

            fn reclaim(&self) -> bool {
                self.reclaimed.fetch_add(1, Ordering::SeqCst);
                self.free.load(Ordering::SeqCst)
            }
        }

        const IDLE: Duration = Duration::from_millis(60);
        const TICK: Duration = Duration::from_millis(10);
        const DRAIN: Duration = Duration::from_millis(30);

        fn idle_for_a_while() -> Activity {
            let activity = Activity::new();
            *activity.last_call.lock().unwrap() = Instant::now() - IDLE;
            activity
        }

        #[test]
        fn an_idle_service_lets_go_of_the_name_then_leaves() {
            let activity = idle_for_a_while();
            let name = Name::new(true, || {});
            wait_until_idle(&activity, &name, IDLE, TICK, DRAIN);
            assert_eq!(name.released.load(Ordering::SeqCst), 1, "the name is released before leaving");
            assert_eq!(name.reclaimed.load(Ordering::SeqCst), 0, "nothing came: it is not taken back");
        }

        #[test]
        fn a_call_that_arrives_as_the_name_is_released_keeps_the_service_serving() {
            let activity = idle_for_a_while();
            let served = AtomicUsize::new(0);
            let name = Name::new(true, || {
                if served.fetch_add(1, Ordering::SeqCst) == 0 {
                    drop(activity.begin());
                }
            });
            wait_until_idle(&activity, &name, IDLE, TICK, DRAIN);
            assert_eq!(name.reclaimed.load(Ordering::SeqCst), 1, "the name is taken back");
            assert_eq!(name.released.load(Ordering::SeqCst), 2, "and released again when idle for good");
        }

        #[test]
        fn a_call_in_flight_is_finished_before_leaving_when_somebody_else_took_the_name() {
            let activity = idle_for_a_while();
            let held = Mutex::new(None);
            let finished = AtomicBool::new(false);
            let name = Name::new(false, || *held.lock().unwrap() = Some(activity.begin()));
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let give_up = Instant::now() + Duration::from_secs(2);
                    while held.lock().unwrap().is_none() && Instant::now() < give_up {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    std::thread::sleep(Duration::from_millis(150));
                    finished.store(true, Ordering::SeqCst);
                    drop(held.lock().unwrap().take());
                });
                wait_until_idle(&activity, &name, IDLE, TICK, DRAIN);
                assert!(finished.load(Ordering::SeqCst), "it does not leave in the middle of a call");
            });
            assert_eq!(name.reclaimed.load(Ordering::SeqCst), 1);
        }
    }
}
