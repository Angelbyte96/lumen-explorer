//! "Send with Tailscale": the devices of the user's tailnet that take files
//! (Taildrop), and sending files to one, through the `tailscale` command.
//! Everything that waits for it runs on threads of its own.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

use serde_json::Value;

pub use crate::menu::Device;

/// How long Tailscale has to list the devices.
const STATUS_TIMEOUT: Duration = Duration::from_secs(5);

/// `TaildropTarget` in Tailscale's status (`ipnstate.TaildropTargetStatus`):
/// every other value means the device takes no files from here.
const AVAILABLE: u64 = 1;
const OFFLINE: u64 = 5;

/// A send that ended: to which device, and Tailscale's error if it failed.
pub type Sent = (Device, Result<(), String>);

/// A send under way: its files, sorted, and where they go.
type Transfer = (Vec<PathBuf>, Device);
type Ended = (Transfer, Result<(), String>);

/// The `tailscale` command, and what it answered so far.
pub struct Tailscale {
    program: PathBuf,
    /// Called from the threads when there is something to read.
    wake: Arc<dyn Fn() + Send + Sync>,
    devices: Vec<Device>,
    /// The devices being asked for.
    asking: Option<Receiver<Vec<Device>>>,
    /// The sends under way.
    sending: Vec<Transfer>,
    sent: (Sender<Ended>, Receiver<Ended>),
}

impl Tailscale {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        // Tests never reach the Tailscale of the machine they run on.
        Self::with_program(if cfg!(test) { "/no/tailscale/under/test" } else { "tailscale" }, wake)
    }

    pub fn with_program(program: impl Into<PathBuf>, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self { program: program.into(), wake: Arc::new(wake), devices: Vec::new(), asking: None, sending: Vec::new(), sent: channel() }
    }

    /// The devices as of the last answer.
    pub fn devices(&self) -> &[Device] {
        &self.devices
    }

    /// Asks for the devices again, unless an answer is already on its way.
    pub fn ask(&mut self) {
        if self.asking.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.asking = Some(rx);
        let (program, wake) = (self.program.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let mut command = Command::new(program);
            command.args(["status", "--json"]);
            // Not installed, its service down, too slow: no devices.
            let json = crate::fs::preview::run_for(command, STATUS_TIMEOUT).unwrap_or_default();
            let _ = tx.send(devices(&json));
            wake();
        });
    }

    /// Whether an answer to `ask` just came in.
    pub fn poll_devices(&mut self) -> bool {
        let Some(asking) = &self.asking else { return false };
        self.devices = match asking.try_recv() {
            Ok(devices) => devices,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Vec::new(),
        };
        self.asking = None;
        true
    }

    #[cfg(test)]
    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// The names of the devices something is being sent to, each once.
    pub fn sending(&self) -> Vec<&str> {
        let mut names: Vec<&str> = Vec::new();
        for (_, device) in &self.sending {
            if !names.contains(&device.name.as_str()) {
                names.push(&device.name);
            }
        }
        names
    }

    /// Sends `files` to `device`; `poll_sent` tells how it went. It takes as
    /// long as it takes, and goes on if Lumen closes meanwhile. Nothing new
    /// starts while the same files are already on their way there.
    pub fn send(&mut self, files: Vec<PathBuf>, device: Device) {
        let mut sorted = files.clone();
        sorted.sort();
        if self.sending.iter().any(|(sending, to)| *sending == sorted && to.address == device.address) {
            return;
        }
        let transfer = (sorted, device);
        self.sending.push(transfer.clone());
        let (program, wake, tx) = (self.program.clone(), self.wake.clone(), self.sent.0.clone());
        std::thread::spawn(move || {
            let result = send(&program, &files, &transfer.1.address);
            let _ = tx.send((transfer, result));
            wake();
        });
    }

    /// The next send that ended, if any.
    pub fn poll_sent(&mut self) -> Option<Sent> {
        let (transfer, result) = self.sent.1.try_recv().ok()?;
        self.sending.retain(|sending| *sending != transfer);
        Some((transfer.1, result))
    }
}

fn send(program: &Path, files: &[PathBuf], address: &str) -> Result<(), String> {
    let output = Command::new(program).args(send_args(files, address)).stdin(Stdio::null()).output().map_err(|e| format!("tailscale: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(reason(&output.stderr).unwrap_or_else(|| output.status.to_string()))
}

/// The devices `tailscale status --json` lists that take files, the ones
/// online first; none unless Tailscale is running.
fn devices(json: &[u8]) -> Vec<Device> {
    let Ok(status) = serde_json::from_slice::<Value>(json) else { return Vec::new() };
    if status["BackendState"] != "Running" {
        return Vec::new();
    }
    let me = &status["Self"]["UserID"];
    // Each with the first part of its DNS name, unique in the tailnet.
    let mut found: Vec<(Device, &str)> = status["Peer"]
        .as_object()
        .into_iter()
        .flat_map(|peers| peers.values())
        .filter_map(|peer| {
            let online = match peer["TaildropTarget"].as_u64()? {
                AVAILABLE => true,
                // Tailscale looks at this before the owner and the system, so
                // it also says it of devices that never take files from here.
                OFFLINE if peer["UserID"] == *me && peer["OS"] != "tvOS" => false,
                _ => return None,
            };
            // The IP: `file cp` takes it as it is, without looking a name up.
            let ip = peer["TailscaleIPs"][0].as_str()?;
            let address = if ip.contains(':') { format!("[{ip}]") } else { ip.to_owned() };
            let dns = peer["DNSName"].as_str().and_then(|name| name.split('.').next()).unwrap_or_default();
            let name = peer["HostName"].as_str().filter(|name| !name.is_empty()).unwrap_or(dns).to_owned();
            Some((Device { name, address, online }, dns))
        })
        .collect();
    let names: Vec<String> = found.iter().map(|(device, _)| device.name.clone()).collect();
    for (device, dns) in &mut found {
        // Phones may all be called "localhost".
        if names.iter().filter(|name| **name == device.name).count() > 1 {
            device.name = format!("{} ({dns})", device.name);
        }
    }
    let mut devices: Vec<Device> = found.into_iter().map(|(device, _)| device).collect();
    devices.sort_by_cached_key(|device| (!device.online, device.name.to_lowercase()));
    devices
}

/// The `tailscale` arguments that send `files` to `address`.
fn send_args(files: &[PathBuf], address: &str) -> Vec<OsString> {
    ["file", "cp", "--update-interval=0", "--"]
        .into_iter()
        .map(OsString::from)
        // "./-": a bare "-" would be stdin. An absolute path stays as it is.
        .chain(files.iter().map(|file| Path::new(".").join(file).into_os_string()))
        .chain([OsString::from(format!("{address}:"))])
        .collect()
}

/// Why `tailscale file cp` failed, out of what it wrote to stderr: all of it
/// but its "not replying; trying anyway" warnings.
fn reason(stderr: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stderr).replace("\x1b[K", "");
    let lines: Vec<&str> = text.split(['\n', '\r']).map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("# warning:")).collect();
    (!lines.is_empty()).then(|| lines.join(" "))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const FAKE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake-tailscale");

    /// A folder with the fake command (a link: a program just written may still
    /// be busy) and its status; returns the folder and the command.
    pub(crate) fn fake(name: &str) -> (PathBuf, PathBuf) {
        let dir = crate::fs::ops::tests::fresh_fixture(name);
        let program = dir.join("tailscale");
        std::os::unix::fs::symlink(Path::new(FAKE).join("tailscale"), &program).unwrap();
        std::fs::copy(Path::new(FAKE).join("status.json"), dir.join("status.json")).unwrap();
        (dir, program)
    }

    fn device(name: &str, address: &str, online: bool) -> Device {
        Device { name: name.into(), address: address.into(), online }
    }

    /// Calls `poll` until it answers, up to 10 s.
    fn wait<T>(mut poll: impl FnMut() -> Option<T>) -> T {
        for _ in 0..1000 {
            if let Some(answer) = poll() {
                return answer;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("Tailscale never answered");
    }

    #[test]
    fn only_devices_that_take_files_are_listed_the_ones_online_first() {
        let json = std::fs::read(Path::new(FAKE).join("status.json")).unwrap();
        assert_eq!(
            devices(&json),
            [device("S26 Ultra", "100.64.0.2", true), device("Tablet", "100.64.0.4", true), device("notebook", "100.64.0.3", false)],
            "not another user's, nor an Apple TV, even while offline"
        );
    }

    /// The status of a tailnet with one device of mine: its Taildrop state is `target`.
    fn status(state: &str, target: &str) -> String {
        format!(
            r#"{{"BackendState":"{state}","Self":{{"UserID":7}},"Peer":{{"a":{{"HostName":"pc","OS":"linux","UserID":7,"TailscaleIPs":["100.64.0.2"],"Online":true,"TaildropTarget":{target}}}}}}}"#
        )
    }

    #[test]
    fn every_other_taildrop_state_leaves_the_device_out() {
        assert_eq!(devices(status("Running", "1").as_bytes()).len(), 1);
        assert_eq!(devices(status("Running", "5").as_bytes()), [device("pc", "100.64.0.2", false)]);
        for target in ["0", "2", "3", "4", "6", "7", "8", "9", "10", "null"] {
            assert_eq!(devices(status("Running", target).as_bytes()), [], "{target}");
        }
    }

    #[test]
    fn no_devices_when_tailscale_is_off_or_answers_something_else() {
        for state in ["Stopped", "NeedsLogin", "Starting", "NoState"] {
            assert_eq!(devices(status(state, "1").as_bytes()), [], "{state}");
        }
        for json in ["", "not json", "[]", "{}", r#"{"BackendState":"Running","Self":{"UserID":7},"Peer":null}"#] {
            assert_eq!(devices(json.as_bytes()), [], "{json}");
        }
        let no_address = status("Running", "1").replace(r#"["100.64.0.2"]"#, "null");
        assert_eq!(devices(no_address.as_bytes()), [], "nothing to send to");
    }

    #[test]
    fn devices_of_the_same_name_are_told_apart_by_their_dns_name() {
        let json = r#"{"BackendState":"Running","Self":{"UserID":7},"Peer":{
            "a":{"HostName":"localhost","DNSName":"phone.x.ts.net.","UserID":7,"TailscaleIPs":["100.64.0.2"],"TaildropTarget":1},
            "b":{"HostName":"localhost","DNSName":"tablet.x.ts.net.","UserID":7,"TailscaleIPs":["fd7a::3"],"TaildropTarget":1},
            "c":{"HostName":"","DNSName":"nas.x.ts.net.","UserID":7,"TailscaleIPs":["100.64.0.4"],"TaildropTarget":1}}}"#;
        let expected = [device("localhost (phone)", "100.64.0.2", true), device("localhost (tablet)", "[fd7a::3]", true), device("nas", "100.64.0.4", true)];
        assert_eq!(devices(json.as_bytes()), expected);
    }

    #[test]
    fn every_file_goes_as_its_own_argument_whatever_its_name() {
        use std::os::unix::ffi::OsStrExt;
        use std::ffi::OsStr;
        let odd = PathBuf::from(OsStr::from_bytes(b"/x/\xff.txt"));
        let files = ["/x/Canción número 1.txt", "/x/-rf", "-", "-n", "/x/$(id);'\".txt"].map(PathBuf::from);
        let files: Vec<PathBuf> = files.into_iter().chain([odd.clone()]).collect();
        let expected = ["file", "cp", "--update-interval=0", "--", "/x/Canción número 1.txt", "/x/-rf", "./-", "./-n", "/x/$(id);'\".txt"];
        let expected: Vec<OsString> = expected.map(OsString::from).into_iter().chain([odd.into(), "100.64.0.2:".into()]).collect();
        assert_eq!(send_args(&files, "100.64.0.2"), expected, "'-' alone would be stdin");
    }

    #[test]
    fn the_reason_of_a_failure_is_tailscales_own_without_its_warnings() {
        let text = "\r\x1b[K# warning: 100.64.0.2 is not replying; trying anyway\ncan't send to 100.64.0.2: cannot send files: target is not advertising a file sharing API\n";
        assert_eq!(reason(text.as_bytes()).as_deref(), Some("can't send to 100.64.0.2: cannot send files: target is not advertising a file sharing API"));
        assert_eq!(reason(b"one\n\ntwo\n").as_deref(), Some("one two"));
        assert_eq!(reason(b" \n"), None);
    }

    #[test]
    fn the_devices_are_asked_for_in_the_background_and_kept() {
        let (dir, program) = fake("tailscale-ask");
        let mut tailscale = Tailscale::with_program(program, || {});
        tailscale.ask();
        assert_eq!(tailscale.devices(), [], "not waited for");
        wait(|| tailscale.poll_devices().then_some(()));
        assert_eq!(tailscale.devices().len(), 3);
        assert!(!tailscale.poll_devices(), "told once");
        // Tailscale fails (its service is down): nothing to offer.
        std::fs::remove_file(dir.join("status.json")).unwrap();
        tailscale.ask();
        assert_eq!(tailscale.devices().len(), 3, "the last ones, until the answer");
        wait(|| tailscale.poll_devices().then_some(()));
        assert_eq!(tailscale.devices(), []);
    }

    #[test]
    fn without_tailscale_there_are_no_devices_and_a_send_says_why() {
        let mut tailscale = Tailscale::with_program("/no/such/tailscale", || {});
        tailscale.ask();
        wait(|| tailscale.poll_devices().then_some(()));
        assert_eq!(tailscale.devices(), []);
        tailscale.send(vec!["/x/a.txt".into()], device("pc", "100.64.0.2", true));
        let (_, result) = wait(|| tailscale.poll_sent());
        assert!(result.unwrap_err().contains("No such file"));
    }

    #[test]
    fn a_send_under_way_is_told_and_never_started_twice() {
        let (dir, program) = fake("tailscale-twice");
        let mut tailscale = Tailscale::with_program(program, || {});
        let (phone, tablet) = (device("S26 Ultra", "100.64.0.2", true), device("Tablet", "100.64.0.4", true));
        std::fs::write(dir.join("hold"), "").unwrap();
        let [a, b] = ["/x/a.txt", "/x/b.txt"].map(PathBuf::from);
        assert_eq!(tailscale.sending(), [""; 0]);
        tailscale.send(vec![a.clone(), b.clone()], phone.clone());
        tailscale.send(vec![b.clone(), a.clone()], phone.clone());
        assert_eq!(tailscale.sending(), ["S26 Ultra"]);
        // Other files, or another device, are another send.
        tailscale.send(vec![a.clone()], phone.clone());
        tailscale.send(vec![a.clone(), b], tablet);
        assert_eq!(tailscale.sending(), ["S26 Ultra", "Tablet"]);
        std::fs::remove_file(dir.join("hold")).unwrap();
        for _ in 0..3 {
            assert_eq!(wait(|| tailscale.poll_sent()).1, Ok(()));
        }
        assert_eq!(tailscale.sending(), [""; 0]);
        tailscale.send(vec![a], phone);
        assert_eq!(wait(|| tailscale.poll_sent()).1, Ok(()));
        assert_eq!(std::fs::read_to_string(dir.join("runs")).unwrap().lines().count(), 4, "once it ended, it can be sent again");
    }

    #[test]
    fn a_send_ends_well_or_with_tailscales_error() {
        let (dir, program) = fake("tailscale-send");
        let mut tailscale = Tailscale::with_program(program, || {});
        let phone = device("S26 Ultra", "100.64.0.2", true);
        tailscale.send(vec!["/x/a b.txt".into(), "/x/ñ.txt".into()], phone.clone());
        assert_eq!(wait(|| tailscale.poll_sent()), (phone.clone(), Ok(())));
        let sent = std::fs::read_to_string(dir.join("sent")).unwrap();
        assert_eq!(sent, "file\ncp\n--update-interval=0\n--\n/x/a b.txt\n/x/ñ.txt\n100.64.0.2:\n");
        std::fs::write(dir.join("error"), "open /x/a b.txt: permission denied\n").unwrap();
        tailscale.send(vec!["/x/a b.txt".into()], phone.clone());
        assert_eq!(wait(|| tailscale.poll_sent()), (phone.clone(), Err("open /x/a b.txt: permission denied".into())));
        std::fs::write(dir.join("error"), "").unwrap();
        tailscale.send(vec!["/x/a b.txt".into()], phone.clone());
        assert_eq!(wait(|| tailscale.poll_sent()), (phone, Err("exit status: 1".into())), "never a silent failure");
    }
}
