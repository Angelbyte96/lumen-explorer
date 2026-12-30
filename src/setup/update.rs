//! The update button's core: the latest release on GitHub, and its binary
//! downloaded, verified, staged beside the installed one and swapped in.

use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::i18n::tr;

/// GitHub's answer about the newest release.
pub const LATEST: &str = "https://api.github.com/repos/Angelbyte96/lumen-explorer/releases/latest";
/// The only place a download may come from.
const DOWNLOADS: &str = "https://github.com/Angelbyte96/lumen-explorer/releases/download/";
/// A release's own page, before its tag.
const PAGES: &str = "https://github.com/Angelbyte96/lumen-explorer/releases/tag/";
/// The most a download may weigh.
pub const MAX_DOWNLOAD: u64 = 64 * 1024 * 1024;
/// The most the binary taken out of it may weigh.
const MAX_BINARY: u64 = 256 * 1024 * 1024;
/// The most GitHub's answer may weigh.
const MAX_ANSWER: u64 = 1024 * 1024;
/// The one entry taken out of the release's archive.
const MEMBER: &str = "lumen/lumen";
/// The folder a download works in, beside the installed binary, before the
/// process id and the download's number.
const WORK: &str = ".lumen-update-";
/// The folders downloads of this process are working in: never swept.
static LIVE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
/// The next download's number.
static NEXT: AtomicU64 = AtomicU64::new(0);

/// The network: the body of a GET. Faked under test.
pub trait Net: Send + Sync {
    fn get(&self, url: &str) -> Result<Box<dyn Read>, String>;
}

/// The real network: HTTPS only, redirects included, and nothing about this
/// machine but `lumen/<version>`.
pub struct Https(ureq::Agent);

impl Https {
    // rustls marks ring deprecated for lacking post-quantum key exchange;
    // aws-lc, which has it, makes the binary much larger (ADR 0005).
    #[allow(deprecated)]
    pub fn new() -> Self {
        let crypto = Arc::new(rustls::crypto::ring::default_provider());
        let tls = ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(crypto).build();
        let wait = Some(Duration::from_secs(30));
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .tls_config(tls)
            .user_agent(concat!("lumen/", env!("CARGO_PKG_VERSION")))
            .timeout_resolve(wait)
            .timeout_connect(wait)
            .timeout_recv_response(wait)
            // A download that stalls, and one that only trickles.
            .timeout_per_read(wait)
            .timeout_global(Some(Duration::from_secs(600)))
            .build();
        Self(config.new_agent())
    }
}

impl Net for Https {
    fn get(&self, url: &str) -> Result<Box<dyn Read>, String> {
        let response = self.0.get(url).call().map_err(|err| err.to_string())?;
        Ok(Box::new(response.into_body().into_reader()))
    }
}

/// A release newer than the running Lumen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// Its page on GitHub.
    pub page: String,
    tag: String,
    /// Its Linux download, if it has one.
    asset: Option<Asset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Asset {
    url: String,
    /// `sha256:<hex>`, as GitHub gives it.
    digest: Option<String>,
    size: u64,
}

/// How far a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Downloading(u8),
    Installing,
}

/// A download's own folder, removed with it.
#[derive(Debug)]
struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        live().retain(|path| *path != self.0);
    }
}

fn live() -> MutexGuard<'static, Vec<PathBuf>> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The work folders in `dir`, each with the id of the process that made it.
fn work_dirs(dir: &Path) -> std::io::Result<impl Iterator<Item = (PathBuf, u32)>> {
    Ok(std::fs::read_dir(dir)?.flatten().filter_map(|entry| {
        let name = entry.file_name();
        let rest = name.to_str()?.strip_prefix(WORK)?;
        let pid = rest.split_once('-').map_or(rest, |(pid, _)| pid).parse().ok()?;
        entry.file_type().is_ok_and(|kind| kind.is_dir()).then(|| (entry.path(), pid))
    }))
}

/// The new binary beside the installed one, waiting to take its place.
/// Dropped without [`Staged::swap`], it is removed.
#[derive(Debug)]
pub struct Staged {
    binary: PathBuf,
    installed: PathBuf,
    _work: Work,
}

impl Staged {
    /// Renames the new binary over the installed one, and says where that is.
    pub fn swap(self) -> Result<PathBuf, String> {
        let failed = |err: std::io::Error| tr!("Cannot replace {0}: {1}", self.installed.display(), err);
        // Uninstalled meanwhile: nothing comes back.
        std::fs::metadata(&self.installed).map_err(failed)?;
        std::fs::rename(&self.binary, &self.installed).map_err(failed)?;
        Ok(self.installed)
    }
}

/// How long the new binary has to say its version.
const START: Duration = Duration::from_secs(10);

/// Whether the downloaded `binary` starts on this system (a missing library,
/// an older glibc) and is `version`: asked before it replaces one that does.
fn starts(binary: &Path, version: &str) -> Result<(), String> {
    use crate::fs::preview::{RunError, run_for};
    // Just written: a program starting meanwhile may still hold it open.
    for _ in 0..5 {
        let mut command = Command::new(binary);
        command.arg(crate::VERSION_FLAG);
        match run_for(command, START) {
            Ok(said) if String::from_utf8_lossy(&said).trim() == format!("lumen {version}") => return Ok(()),
            Err(RunError::Failed) => std::thread::sleep(Duration::from_millis(20)),
            _ => break,
        }
    }
    Err(tr!("Lumen {0} does not start on this system: nothing was installed", version))
}

/// Which file `path` leads to.
fn identity(path: &Path) -> Option<(u64, u64)> {
    std::fs::metadata(path).ok().map(|meta| (meta.dev(), meta.ino()))
}

/// `x.y.z`, with or without a `v`, as numbers.
fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.');
    let mut out = [0; 3];
    for number in &mut out {
        let part = parts.next().filter(|p| p.bytes().all(|b| b.is_ascii_digit()))?;
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

/// The name of release `version`'s Linux download.
fn file_name(version: &str) -> String {
    format!("lumen-v{version}-linux-x86_64.tar.gz")
}

/// The release `answer` tells of, when it is a stable one newer than `running`.
fn newer(answer: &Value, running: &str) -> Option<Release> {
    if answer["draft"] == true || answer["prerelease"] == true {
        return None;
    }
    let tag = answer["tag_name"].as_str()?;
    if numbers(tag)? <= numbers(running)? {
        return None;
    }
    let version = tag.strip_prefix('v').unwrap_or(tag);
    let name = file_name(version);
    let asset = answer["assets"].as_array().into_iter().flatten().find(|a| a["name"] == name.as_str()).and_then(|a| {
        Some(Asset {
            url: a["browser_download_url"].as_str()?.to_owned(),
            digest: a["digest"].as_str().map(str::to_owned),
            size: a["size"].as_u64().unwrap_or(0),
        })
    });
    Some(Release { version: version.to_owned(), page: format!("{PAGES}{tag}"), tag: tag.to_owned(), asset })
}

/// Asks GitHub for the release newer than `running`, if there is one.
pub fn check(net: &dyn Net, running: &str) -> Result<Option<Release>, String> {
    let failed = |err: String| tr!("Cannot check for updates: {0}", err);
    let mut body = Vec::new();
    let answer = net.get(LATEST).map_err(failed)?;
    answer.take(MAX_ANSWER).read_to_end(&mut body).map_err(|err| failed(err.to_string()))?;
    let answer = serde_json::from_slice(&body).map_err(|err| failed(err.to_string()))?;
    Ok(newer(&answer, running))
}

/// Downloads `release`, verifies it and stages its binary in `dir`, the
/// install folder. The installed binary is not touched.
pub fn download(net: &dyn Net, release: &Release, dir: &Path, progress: &mut dyn FnMut(Step)) -> Result<Staged, String> {
    download_capped(net, release, dir, MAX_DOWNLOAD, progress)
}

fn download_capped(net: &dyn Net, release: &Release, dir: &Path, max: u64, progress: &mut dyn FnMut(Step)) -> Result<Staged, String> {
    let asset = release.asset.as_ref().ok_or_else(|| tr!("The release has no download for this system").to_owned())?;
    // The whole address, not only its start: a `..` would leave the repository.
    if asset.url != format!("{DOWNLOADS}{}/{}", release.tag, file_name(&release.version)) {
        return Err(tr!("The download is not from Lumen's releases: nothing was installed").into());
    }
    let want = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| tr!("The release gives no SHA-256 for its download: nothing was installed").to_owned())?;
    let failed = |err: std::io::Error| tr!("Cannot download the update: {0}", err);

    let work = work_dir(dir).map_err(failed)?;
    let archive = work.0.join("download.tar.gz");
    let mut file = File::create(&archive).map_err(failed)?;
    let mut body = net.get(&asset.url).map_err(|err| tr!("Cannot download the update: {0}", err))?;
    let mut hash = Sha256::new();
    let mut chunk = vec![0; 64 * 1024];
    let (mut got, mut shown) = (0u64, None);
    loop {
        let n = match body.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(failed(err)),
        };
        got += n as u64;
        if got > max {
            return Err(tr!("The download is larger than {0} MB: nothing was installed", max / (1024 * 1024)));
        }
        hash.update(&chunk[..n]);
        file.write_all(&chunk[..n]).map_err(failed)?;
        if let Some(percent) = got.saturating_mul(100).checked_div(asset.size) {
            let percent = percent.min(100) as u8;
            if shown != Some(percent) {
                shown = Some(percent);
                progress(Step::Downloading(percent));
            }
        }
    }
    drop(file);
    let have: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !have.eq_ignore_ascii_case(want) {
        return Err(tr!("The download does not match its SHA-256: nothing was installed").into());
    }

    progress(Step::Installing);
    let binary = work.0.join("lumen");
    unpack(&archive, &binary)?;
    Ok(Staged { binary, installed: dir.join("lumen"), _work: work })
}

/// A new folder in `dir` for one download, after removing the ones that
/// processes now gone left there, and this one's that no download works in.
fn work_dir(dir: &Path) -> std::io::Result<Work> {
    let own = std::process::id();
    let mut live = live();
    for (path, pid) in work_dirs(dir)? {
        let left = if pid == own { !live.contains(&path) } else { !Path::new("/proc").join(pid.to_string()).exists() };
        if left {
            let _ = std::fs::remove_dir_all(path);
        }
    }
    let path = dir.join(format!("{WORK}{own}-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::DirBuilder::new().mode(0o700).create(&path)?;
    live.push(path.clone());
    Ok(Work(path))
}

/// Removes what this process's downloads still have in `dir`, once they are
/// cancelled: for a Lumen closing or uninstalling in the middle of one.
pub fn discard(dir: &Path) {
    let own = std::process::id();
    for (path, _) in work_dirs(dir).into_iter().flatten().filter(|(_, pid)| *pid == own) {
        drop(Work(path));
    }
}

/// The system's tar reading `archive` from its input, so no path of it is
/// ever read as anything else.
fn tar(mode: &str, archive: &Path) -> std::io::Result<Command> {
    let mut command = Command::new("tar");
    command.args([mode, "-f", "-", "--", MEMBER]).stdin(File::open(archive)?).stderr(Stdio::null());
    // Empty: the user's own tar options must not change what these do.
    command.envs([("LC_ALL", "C"), ("TAR_OPTIONS", "")]);
    Ok(command)
}

/// Writes the archive's `lumen/lumen` to `to`, runnable. It must be one
/// regular file with something in it: never a link, which is not followed.
fn unpack(archive: &Path, to: &Path) -> Result<(), String> {
    let failed = |err: std::io::Error| tr!("Cannot unpack the download: {0}", err);
    let wrong = || tr!("The download does not hold a Lumen binary: nothing was installed").to_owned();
    // The listing's first letter is the entry's kind: `-` a plain file.
    let listing = tar("-tvz", archive).and_then(|mut c| c.output()).map_err(failed)?;
    let lines = String::from_utf8_lossy(&listing.stdout);
    let mut lines = lines.lines();
    if !listing.status.success() || !lines.next().is_some_and(|line| line.starts_with('-')) || lines.next().is_some() {
        return Err(wrong());
    }
    // To its output, so tar itself creates nothing on the disk.
    let mut child = tar("-xzO", archive).and_then(|mut c| c.stdout(Stdio::piped()).spawn()).map_err(failed)?;
    let mut file = File::create(to).map_err(failed)?;
    let out = child.stdout.take().expect("the output is piped");
    let copied = std::io::copy(&mut out.take(MAX_BINARY + 1), &mut file);
    if !matches!(copied, Ok(n) if n <= MAX_BINARY) {
        let _ = child.kill();
    }
    let status = child.wait().map_err(failed)?;
    let size = copied.map_err(failed)?;
    if !status.success() || size == 0 || size > MAX_BINARY {
        return Err(wrong());
    }
    file.set_permissions(std::fs::Permissions::from_mode(0o755)).and_then(|()| file.sync_all()).map_err(failed)
}

/// Where the update stands, as Setup's button shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available { version: String },
    Downloading { percent: u8 },
    Installing,
    /// Staged: Lumen restarts once no file operation runs.
    Ready,
}

/// What the threads send back.
enum Message {
    Checked(Result<Option<Release>, String>),
    Step(Step),
    Downloaded(Result<Staged, String>),
}

/// How the download page is opened.
type Open = Box<dyn Fn(&str) -> Result<(), String>>;

/// Stands for the network in tests, which never reach GitHub.
struct NoNet;

impl Net for NoNet {
    fn get(&self, _: &str) -> Result<Box<dyn Read>, String> {
        Err("no network under test".into())
    }
}

/// The check for a newer release and its download, each on a thread of its
/// own. It lives as long as the window: leaving Setup loses nothing.
pub struct Updater {
    net: Arc<dyn Net>,
    /// Called from the threads when there is something to read.
    wake: Arc<dyn Fn() + Send + Sync>,
    /// The running version.
    running: String,
    /// The running binary, the only file an update may replace: when the
    /// installed one is another, a second window or an install put it there,
    /// maybe a newer version than the one staged.
    running_exe: Option<PathBuf>,
    /// Whether a download has to start before it is offered; off under test,
    /// where the binaries are plain text.
    try_it: bool,
    open: Open,
    /// Lumen can put the new version in place itself: the releases are x86_64.
    pub installs: bool,
    status: Status,
    release: Option<Release>,
    staged: Option<Staged>,
    /// Where the download under way, or the staged one, is.
    dir: Option<PathBuf>,
    inbox: Option<Receiver<Message>>,
    error: Option<String>,
    /// The check under way tells of nothing but a newer version.
    quiet: bool,
}

impl Updater {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let net: Arc<dyn Net> = if cfg!(test) { Arc::new(NoNet) } else { Arc::new(Https::new()) };
        // Still the binary this window started from, however its path changed since.
        Self { running_exe: Some("/proc/self/exe".into()), try_it: true, ..Self::with(net, env!("CARGO_PKG_VERSION"), wake) }
    }

    pub fn with(net: Arc<dyn Net>, running: &str, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            net,
            wake: Arc::new(wake),
            running: running.to_owned(),
            running_exe: None,
            try_it: false,
            open: Box::new(|url| {
                if cfg!(test) {
                    return Ok(());
                }
                open::that_detached(url).map_err(|err| tr!("Cannot open {0}: {1}", url, err))
            }),
            installs: cfg!(target_arch = "x86_64"),
            status: Status::Idle,
            release: None,
            staged: None,
            dir: None,
            inbox: None,
            error: None,
            quiet: false,
        }
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// The newer release found, as long as there is one.
    fn available(&self) -> Status {
        self.release.as_ref().map_or(Status::Idle, |r| Status::Available { version: r.version.clone() })
    }

    /// Asks for a newer release, unless a check or an update is under way.
    /// `quiet`, a failure is not told, and [`Self::poll`] says what was found.
    pub fn check(&mut self, quiet: bool) {
        if matches!(self.status, Status::Checking | Status::Downloading { .. } | Status::Installing | Status::Ready) {
            return;
        }
        (self.status, self.quiet, self.error) = (Status::Checking, quiet, None);
        let (tx, rx) = channel();
        self.inbox = Some(rx);
        let (net, running, wake) = (self.net.clone(), self.running.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Message::Checked(check(net.as_ref(), &running)));
            wake();
        });
    }

    /// Downloads and stages the release found into the install folder `dir`.
    pub fn download(&mut self, dir: &Path) {
        let (Status::Available { .. }, Some(release)) = (&self.status, self.release.clone()) else { return };
        (self.status, self.error) = (Status::Downloading { percent: 0 }, None);
        self.dir = Some(dir.to_path_buf());
        let (tx, rx) = channel();
        self.inbox = Some(rx);
        let (net, dir, wake, try_it) = (self.net.clone(), dir.to_path_buf(), self.wake.clone(), self.try_it);
        std::thread::spawn(move || {
            let result = download(net.as_ref(), &release, &dir, &mut |step| {
                let _ = tx.send(Message::Step(step));
                wake();
            })
            .and_then(|staged| if try_it { starts(&staged.binary, &release.version).map(|()| staged) } else { Ok(staged) });
            // Cancelled meanwhile: what was staged is dropped with the message.
            let _ = tx.send(Message::Downloaded(result));
            wake();
        });
    }

    /// Takes in what the threads sent; the version a quiet check just found.
    pub fn poll(&mut self) -> Option<String> {
        let mut found = None;
        while let Some(message) = self.inbox.as_ref().and_then(|inbox| inbox.try_recv().ok()) {
            match message {
                Message::Checked(Ok(release)) => {
                    self.release = release;
                    self.status = if self.release.is_some() { self.available() } else { Status::UpToDate };
                    if self.quiet {
                        found = self.release.as_ref().map(|r| r.version.clone());
                    }
                }
                Message::Checked(Err(err)) => {
                    self.status = self.available();
                    self.error = (!self.quiet).then_some(err);
                }
                Message::Step(Step::Downloading(percent)) => self.status = Status::Downloading { percent },
                Message::Step(Step::Installing) => self.status = Status::Installing,
                Message::Downloaded(Ok(staged)) => {
                    self.staged = Some(staged);
                    self.status = Status::Ready;
                }
                Message::Downloaded(Err(err)) => {
                    self.status = self.available();
                    self.error = Some(err);
                }
            }
        }
        found
    }

    /// Why the last check or update failed, once.
    pub fn take_error(&mut self) -> Option<String> {
        self.error.take()
    }

    /// Why the last check or update failed, still to be taken.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Puts the staged binary in place; where it is, to start it.
    pub fn swap(&mut self) -> Option<PathBuf> {
        let staged = self.staged.take()?;
        let changed = self.running_exe.as_deref().is_some_and(|exe| identity(&staged.installed).is_some_and(|installed| identity(exe) != Some(installed)));
        let swapped = if changed { Err(tr!("Lumen was changed since this window opened: reopen Lumen to update").to_owned()) } else { staged.swap() };
        match swapped {
            Ok(installed) => {
                self.status = Status::Idle;
                Some(installed)
            }
            Err(err) => {
                self.status = self.available();
                self.error = Some(err);
                None
            }
        }
    }

    /// Drops the check or the update under way and removes what it downloaded.
    pub fn cancel(&mut self) {
        self.inbox = None;
        self.staged = None;
        if let Some(dir) = self.dir.take() {
            discard(&dir);
        }
        self.status = self.available();
    }

    #[cfg(test)]
    pub fn set_running(&mut self, exe: &Path) {
        self.running_exe = Some(exe.to_path_buf());
    }

    #[cfg(test)]
    pub fn set_open(&mut self, open: Open) {
        self.open = open;
    }

    /// Shows the found release's page, for what Lumen does not install itself.
    pub fn open_page(&mut self) {
        if let Some(release) = &self.release {
            self.error = (self.open)(&release.page).err();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Mutex;

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::fs::ops::tests::fresh_fixture;

    pub(crate) const URL: &str = "https://github.com/Angelbyte96/lumen-explorer/releases/download/v9.0.0/lumen-v9.0.0-linux-x86_64.tar.gz";

    /// The network in memory: what each URL answers, and what was asked.
    #[derive(Default)]
    pub(crate) struct Fake {
        answers: HashMap<String, Vec<u8>>,
        /// The URLs whose body breaks off after what they answer.
        broken: Vec<String>,
        pub(crate) asked: Mutex<Vec<String>>,
    }

    impl Fake {
        pub(crate) fn with(mut self, url: &str, body: impl Into<Vec<u8>>) -> Self {
            self.answers.insert(url.into(), body.into());
            self
        }
    }

    struct Broken;

    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("the connection stalled"))
        }
    }

    impl Net for Fake {
        fn get(&self, url: &str) -> Result<Box<dyn Read>, String> {
            self.asked.lock().unwrap().push(url.into());
            let body = std::io::Cursor::new(self.answers.get(url).ok_or("http status: 404")?.clone());
            Ok(if self.broken.iter().any(|b| b == url) { Box::new(body.chain(Broken)) } else { Box::new(body) })
        }
    }

    pub(crate) fn digest(bytes: &[u8]) -> String {
        format!("sha256:{}", Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect::<String>())
    }

    /// The API's answer for release `tag`, its Linux file at `url` with `digest`.
    pub(crate) fn answer(tag: &str, url: &str, digest: Option<&str>, size: usize) -> Vec<u8> {
        let version = tag.trim_start_matches('v');
        let digest = digest.map_or("null".into(), |d| format!("\"{d}\""));
        format!(
            r#"{{"tag_name":"{tag}","draft":false,"prerelease":false,"assets":[
            {{"name":"lumen_{version}_amd64.deb","browser_download_url":"https://example.invalid/deb","digest":null,"size":1}},
            {{"name":"lumen-v{version}-linux-x86_64.tar.gz","browser_download_url":"{url}","digest":{digest},"size":{size}}}]}}"#
        )
        .into_bytes()
    }

    /// A `.tar.gz` of what `fill` puts in a folder, as the release packs `lumen`.
    pub(crate) fn pack(name: &str, fill: impl FnOnce(&Path)) -> Vec<u8> {
        let dir = fresh_fixture(name);
        std::fs::create_dir_all(dir.join("pack/lumen")).unwrap();
        fill(&dir.join("pack"));
        let out = dir.join("out.tar.gz");
        let status = std::process::Command::new("tar").arg("--sort=name").arg("-czf").arg(&out).arg("-C").arg(dir.join("pack")).arg("lumen").status().unwrap();
        assert!(status.success());
        std::fs::read(out).unwrap()
    }

    pub(crate) fn good_archive(name: &str) -> Vec<u8> {
        pack(name, |dir| std::fs::write(dir.join("lumen/lumen"), "new binary").unwrap())
    }

    /// A network offering 9.0.0 whose download is `archive`, with `digest`.
    pub(crate) fn offering(archive: &[u8], digest: Option<&str>) -> Fake {
        Fake::default().with(LATEST, answer("v9.0.0", URL, digest, archive.len())).with(URL, archive)
    }

    /// An install folder holding the old binary.
    pub(crate) fn install_dir(name: &str) -> PathBuf {
        let dir = fresh_fixture(name);
        std::fs::write(dir.join("lumen"), "old binary").unwrap();
        dir
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    fn found(net: &Fake) -> Release {
        check(net, "0.30.0").unwrap().expect("a newer release")
    }

    /// Nothing was installed: the old binary is whole and alone.
    fn untouched(dir: &Path) {
        assert_eq!(std::fs::read(dir.join("lumen")).unwrap(), b"old binary");
        assert_eq!(entries(dir), ["lumen"], "no temporary file stays");
    }

    fn refused(name: &str, archive: Vec<u8>, digest: Option<&str>) -> String {
        let dir = install_dir(name);
        let net = offering(&archive, digest);
        let err = download(&net, &found(&net), &dir, &mut |_| {}).expect_err("refused");
        untouched(&dir);
        err
    }

    #[test]
    fn only_a_newer_stable_release_counts() {
        let offer = |tag: &str, running: &str| {
            let net = Fake::default().with(LATEST, answer(tag, URL, None, 1));
            check(&net, running).unwrap().map(|r| r.version)
        };
        assert_eq!(offer("v0.10.0", "0.9.0"), Some("0.10.0".into()), "numbers, not text");
        assert_eq!(offer("1.0.0", "0.99.99"), Some("1.0.0".into()));
        assert_eq!(offer("v0.30.1", "0.30.0"), Some("0.30.1".into()));
        for (tag, running) in [("v0.30.0", "0.30.0"), ("v0.9.0", "0.10.0"), ("v1.0.0-rc.1", "0.30.0"), ("v1.0", "0.30.0"), ("v1.0.0.1", "0.30.0"), ("nightly", "0.30.0"), ("v1.+2.0", "0.30.0"), ("v1..0", "0.30.0")] {
            assert_eq!(offer(tag, running), None, "{tag} over {running}");
        }
        for flag in ["draft", "prerelease"] {
            let text = String::from_utf8(answer("v9.0.0", URL, None, 1)).unwrap().replace(&format!("\"{flag}\":false"), &format!("\"{flag}\":true"));
            let net = Fake::default().with(LATEST, text);
            assert_eq!(check(&net, "0.30.0").unwrap(), None, "{flag}");
        }
        let net = Fake::default().with(LATEST, answer("v9.0.0", URL, None, 1));
        assert_eq!(found(&net).page, "https://github.com/Angelbyte96/lumen-explorer/releases/tag/v9.0.0");
        assert_eq!(*net.asked.lock().unwrap(), [LATEST], "a check asks GitHub and nothing else");
    }

    #[test]
    fn a_check_that_fails_says_why() {
        let err = check(&Fake::default(), "0.30.0").unwrap_err();
        assert_eq!(err, "Cannot check for updates: http status: 404");
        let err = check(&Fake::default().with(LATEST, "<html>"), "0.30.0").unwrap_err();
        assert!(err.starts_with("Cannot check for updates: "), "{err}");
        let endless = Fake::default().with(LATEST, vec![b' '; 2 * 1024 * 1024]);
        assert!(check(&endless, "0.30.0").is_err(), "an answer without end is cut");
    }

    #[test]
    fn a_verified_download_is_staged_beside_and_swapped_in_only_when_told() {
        let dir = install_dir("update-good");
        let archive = good_archive("update-good-pack");
        let net = offering(&archive, Some(&digest(&archive)));
        let mut steps = Vec::new();
        let staged = download(&net, &found(&net), &dir, &mut |step| steps.push(step)).unwrap();
        assert_eq!(std::fs::read(dir.join("lumen")).unwrap(), b"old binary", "not yet");
        assert_eq!(std::fs::read(&staged.binary).unwrap(), b"new binary");
        assert_eq!(staged.binary.parent().unwrap().parent(), Some(dir.as_path()), "beside the installed one");
        assert_eq!(std::fs::metadata(&staged.binary).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(steps.last(), Some(&Step::Installing));
        assert_eq!(steps[steps.len() - 2], Step::Downloading(100));
        assert_eq!(staged.swap(), Ok(dir.join("lumen")));
        assert_eq!(std::fs::read(dir.join("lumen")).unwrap(), b"new binary");
        assert_eq!(entries(&dir), ["lumen"]);
    }

    #[test]
    fn a_staged_binary_left_unused_is_removed() {
        let dir = install_dir("update-dropped");
        let archive = good_archive("update-dropped-pack");
        let net = offering(&archive, Some(&digest(&archive)));
        drop(download(&net, &found(&net), &dir, &mut |_| {}).unwrap());
        untouched(&dir);
    }

    #[test]
    fn a_swap_after_an_uninstall_installs_nothing() {
        let dir = install_dir("update-uninstalled");
        let archive = good_archive("update-uninstalled-pack");
        let net = offering(&archive, Some(&digest(&archive)));
        let staged = download(&net, &found(&net), &dir, &mut |_| {}).unwrap();
        std::fs::remove_file(dir.join("lumen")).unwrap();
        assert!(staged.swap().is_err());
        assert_eq!(entries(&dir), [""; 0]);
    }

    #[test]
    fn a_missing_or_different_digest_installs_nothing() {
        let archive = good_archive("update-digest-pack");
        let err = refused("update-no-digest", archive.clone(), None);
        assert_eq!(err, "The release gives no SHA-256 for its download: nothing was installed");
        for bad in [digest(b"something else"), "sha256:".into(), digest(&archive).replace("sha256:", "md5:")] {
            let err = refused("update-wrong-digest", archive.clone(), Some(&bad));
            assert!(err.ends_with("nothing was installed"), "{bad}: {err}");
        }
    }

    #[test]
    fn only_the_releases_own_address_is_downloaded() {
        let archive = good_archive("update-host-pack");
        let prefix = "https://github.com/Angelbyte96/lumen-explorer/releases/download/";
        for url in [
            "https://evil.example/lumen-v9.0.0-linux-x86_64.tar.gz".to_owned(),
            URL.replace("https://", "http://"),
            URL.replace("Angelbyte96", "someone"),
            format!("{prefix}../../../../someone/else/releases/download/v9.0.0/lumen-v9.0.0-linux-x86_64.tar.gz"),
            format!("{URL}?x=1"),
        ] {
            let dir = install_dir("update-host");
            let net = Fake::default().with(LATEST, answer("v9.0.0", &url, Some(&digest(&archive)), archive.len())).with(&url, archive.clone());
            let err = download(&net, &found(&net), &dir, &mut |_| {}).unwrap_err();
            assert_eq!(err, "The download is not from Lumen's releases: nothing was installed", "{url}");
            assert_eq!(*net.asked.lock().unwrap(), [LATEST], "{url} is never asked for");
            untouched(&dir);
        }
    }

    #[test]
    fn a_release_without_a_linux_file_installs_nothing() {
        let dir = install_dir("update-no-asset");
        let net = Fake::default().with(LATEST, r#"{"tag_name":"v9.0.0","assets":[]}"#);
        let err = download(&net, &found(&net), &dir, &mut |_| {}).unwrap_err();
        assert_eq!(err, "The release has no download for this system");
        untouched(&dir);
    }

    #[test]
    fn a_download_larger_than_the_cap_stops_while_streaming() {
        assert_eq!(MAX_DOWNLOAD, 64 * 1024 * 1024);
        let dir = install_dir("update-large");
        let body = vec![0; 3000];
        // The API's size and the headers may say anything.
        let net = Fake::default().with(LATEST, answer("v9.0.0", URL, Some(&digest(&body)), 10)).with(URL, body);
        let err = download_capped(&net, &found(&net), &dir, 2999, &mut |_| {}).unwrap_err();
        assert!(err.starts_with("The download is larger than "), "{err}");
        untouched(&dir);
    }

    #[test]
    fn a_download_that_breaks_off_leaves_the_binary_and_no_temporary_file() {
        let dir = install_dir("update-broken");
        let archive = good_archive("update-broken-pack");
        let mut net = offering(&archive, Some(&digest(&archive)));
        net.broken = vec![URL.into()];
        let err = download(&net, &found(&net), &dir, &mut |_| {}).unwrap_err();
        assert_eq!(err, "Cannot download the update: the connection stalled");
        untouched(&dir);
        let net = Fake::default().with(LATEST, answer("v9.0.0", URL, Some(&digest(&archive)), archive.len()));
        let err = download(&net, &found(&net), &dir, &mut |_| {}).unwrap_err();
        assert_eq!(err, "Cannot download the update: http status: 404");
        untouched(&dir);
    }

    #[test]
    fn only_a_regular_non_empty_lumen_lumen_is_taken() {
        let link = |name, to: &'static str| pack(name, move |dir| std::os::unix::fs::symlink(to, dir.join("lumen/lumen")).unwrap());
        let cases = [
            ("a link", link("update-pack-link", "/bin/sh")),
            ("a relative link", link("update-pack-rellink", "other")),
            // Stored as a link: `a` comes before it in the archive.
            ("a hard link", pack("update-pack-hard", |dir| {
                std::fs::write(dir.join("lumen/a"), "x").unwrap();
                std::fs::hard_link(dir.join("lumen/a"), dir.join("lumen/lumen")).unwrap();
            })),
            ("nothing there", pack("update-pack-missing", |dir| std::fs::write(dir.join("lumen/other"), "x").unwrap())),
            ("empty", pack("update-pack-empty", |dir| std::fs::write(dir.join("lumen/lumen"), "").unwrap())),
            ("a folder", pack("update-pack-folder", |dir| {
                std::fs::create_dir(dir.join("lumen/lumen")).unwrap();
                std::fs::write(dir.join("lumen/lumen/lumen"), "x").unwrap();
            })),
            ("no archive", b"not a tar.gz".to_vec()),
        ];
        for (case, archive) in cases {
            let digest = digest(&archive);
            let err = refused("update-bad-archive", archive, Some(&digest));
            assert_eq!(err, "The download does not hold a Lumen binary: nothing was installed", "{case}");
        }
    }

    #[test]
    fn what_a_dead_lumen_left_is_cleared_by_the_next_update() {
        let dir = install_dir("update-stale");
        // No process has this id: Linux stops at 4194304.
        std::fs::create_dir(dir.join(".lumen-update-999999999")).unwrap();
        std::fs::write(dir.join(".lumen-update-999999999/archive"), "x").unwrap();
        std::fs::create_dir(dir.join(".lumen-update-mine")).unwrap();
        std::fs::create_dir(dir.join(".lumen-update-1")).unwrap();
        let archive = good_archive("update-stale-pack");
        let net = offering(&archive, Some(&digest(&archive)));
        download(&net, &found(&net), &dir, &mut |_| {}).unwrap().swap().unwrap();
        assert_eq!(entries(&dir), [".lumen-update-1", ".lumen-update-mine", "lumen"], "a live process's and others' folders stay");
    }

    #[test]
    fn the_real_network_speaks_only_https() {
        let err = Https::new().get("http://127.0.0.1:9/").err().expect("refused");
        assert!(err.to_lowercase().contains("https"), "{err}");
    }

    pub(crate) fn updater(net: Fake) -> (Updater, Arc<Fake>) {
        let net = Arc::new(net);
        (Updater::with(net.clone(), "0.30.0", || {}), net)
    }

    /// Polls until the check or the download under way ends; what a quiet check found.
    pub(crate) fn settle(updater: &mut Updater) -> Option<String> {
        let mut found = None;
        for _ in 0..1000 {
            found = updater.poll().or(found);
            if !matches!(updater.status(), Status::Checking | Status::Downloading { .. } | Status::Installing) {
                return found;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the update never ended: {:?}", updater.status());
    }

    fn asked(net: &Fake) -> Vec<String> {
        net.asked.lock().unwrap().clone()
    }

    fn available() -> Status {
        Status::Available { version: "9.0.0".into() }
    }

    #[test]
    fn a_check_runs_once_at_a_time_and_tells_what_it_found() {
        let (mut updater, net) = updater(offering(b"x", None));
        assert_eq!(updater.status(), &Status::Idle);
        assert_eq!(asked(&net), [""; 0], "nothing is asked until told");
        updater.check(false);
        assert_eq!(updater.status(), &Status::Checking);
        updater.check(false);
        assert_eq!(settle(&mut updater), None, "only a quiet check announces");
        assert_eq!(updater.status(), &available());
        assert_eq!(asked(&net), [LATEST]);
        updater.check(true);
        assert_eq!(settle(&mut updater), Some("9.0.0".into()));

        let (mut same, _) = self::updater(Fake::default().with(LATEST, answer("v0.30.0", URL, None, 1)));
        same.check(false);
        settle(&mut same);
        assert_eq!(same.status(), &Status::UpToDate);
        assert_eq!(same.take_error(), None);
    }

    #[test]
    fn a_failed_check_is_told_unless_it_was_quiet() {
        let (mut updater, _) = updater(Fake::default());
        updater.check(false);
        settle(&mut updater);
        assert_eq!(updater.status(), &Status::Idle);
        assert_eq!(updater.take_error().as_deref(), Some("Cannot check for updates: http status: 404"));
        assert_eq!(updater.take_error(), None, "told once");
        updater.check(true);
        assert_eq!(settle(&mut updater), None);
        assert_eq!((updater.take_error(), updater.status()), (None, &Status::Idle));
    }

    #[test]
    fn a_download_is_asked_once_and_swapped_in_only_when_told() {
        let dir = install_dir("updater-good");
        let archive = good_archive("updater-good-pack");
        let (mut updater, net) = updater(offering(&archive, Some(&digest(&archive))));
        updater.download(&dir);
        assert_eq!(asked(&net), [""; 0], "nothing to download before a check");
        updater.check(false);
        settle(&mut updater);
        assert_eq!(updater.swap(), None, "nothing staged");
        updater.download(&dir);
        assert_eq!(updater.status(), &Status::Downloading { percent: 0 });
        updater.download(&dir);
        settle(&mut updater);
        assert_eq!(updater.status(), &Status::Ready);
        updater.check(false);
        assert_eq!(updater.status(), &Status::Ready, "a staged update is not checked away");
        assert_eq!(asked(&net), [LATEST, URL]);
        assert_eq!(std::fs::read(dir.join("lumen")).unwrap(), b"old binary");
        assert_eq!(updater.swap(), Some(dir.join("lumen")));
        assert_eq!(std::fs::read(dir.join("lumen")).unwrap(), b"new binary");
        assert_eq!(updater.status(), &Status::Idle);
    }

    #[test]
    fn a_failed_download_or_swap_offers_the_update_again() {
        let dir = install_dir("updater-fails");
        let (mut updater, net) = updater(offering(b"not the archive", Some(&digest(b"another"))));
        updater.check(false);
        settle(&mut updater);
        updater.download(&dir);
        settle(&mut updater);
        assert_eq!(updater.status(), &available());
        assert_eq!(updater.take_error().as_deref(), Some("The download does not match its SHA-256: nothing was installed"));
        untouched(&dir);
        updater.download(&dir);
        settle(&mut updater);
        assert_eq!(asked(&net), [LATEST, URL, URL], "it can be tried again");

        let dir = install_dir("updater-swap-fails");
        let archive = good_archive("updater-swap-pack");
        let (mut updater, _) = self::updater(offering(&archive, Some(&digest(&archive))));
        updater.check(false);
        settle(&mut updater);
        updater.download(&dir);
        settle(&mut updater);
        std::fs::remove_file(dir.join("lumen")).unwrap();
        assert_eq!(updater.swap(), None);
        assert_eq!(updater.status(), &available());
        assert!(updater.take_error().unwrap().starts_with("Cannot replace "));
    }

    #[test]
    fn cancelling_removes_what_was_staged() {
        let dir = install_dir("updater-cancel");
        let archive = good_archive("updater-cancel-pack");
        let (mut updater, _) = updater(offering(&archive, Some(&digest(&archive))));
        updater.check(false);
        settle(&mut updater);
        updater.download(&dir);
        settle(&mut updater);
        updater.cancel();
        assert_eq!(updater.status(), &available());
        untouched(&dir);
        updater.cancel();
    }

    #[test]
    fn the_download_page_is_the_releases_own() {
        let (mut updater, _) = updater(offering(b"x", None));
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = opened.clone();
        updater.set_open(Box::new(move |url| {
            seen.borrow_mut().push(url.to_owned());
            Err("no browser".into())
        }));
        updater.open_page();
        assert_eq!(opened.borrow().len(), 0, "no release, no page");
        updater.check(false);
        settle(&mut updater);
        updater.open_page();
        assert_eq!(*opened.borrow(), ["https://github.com/Angelbyte96/lumen-explorer/releases/tag/v9.0.0"]);
        assert_eq!(updater.take_error().as_deref(), Some("no browser"));
        assert_eq!(updater.status(), &available());
    }

    #[test]
    fn under_test_the_updater_never_reaches_github() {
        let mut updater = Updater::new(|| {});
        updater.check(false);
        settle(&mut updater);
        assert_eq!(updater.take_error().as_deref(), Some("Cannot check for updates: no network under test"));
        assert_eq!(updater.running_exe.as_deref(), Some(Path::new("/proc/self/exe")), "what the swap may replace");
    }

    #[test]
    fn a_download_that_does_not_start_or_is_another_version_is_not_offered() {
        for (name, script, ready) in [
            ("update-starts", "#!/bin/sh\n[ \"$1\" = --version ] && echo 'lumen 9.0.0'\n", true),
            ("update-other-version", "#!/bin/sh\necho 'lumen 8.0.0'\n", false),
            ("update-not-runnable", "not a program", false),
            ("update-no-library", "#!/no/such/interpreter\n", false),
        ] {
            let dir = install_dir(name);
            let archive = pack(&format!("{name}-pack"), |pack| std::fs::write(pack.join("lumen/lumen"), script).unwrap());
            let (mut updater, _) = updater(offering(&archive, Some(&digest(&archive))));
            updater.try_it = true;
            updater.check(false);
            settle(&mut updater);
            updater.download(&dir);
            settle(&mut updater);
            if ready {
                assert_eq!((updater.status(), updater.error()), (&Status::Ready, None), "{name}");
                updater.cancel();
            } else {
                assert_eq!(updater.error(), Some("Lumen 9.0.0 does not start on this system: nothing was installed"), "{name}");
                assert_eq!(updater.status(), &Status::Available { version: "9.0.0".into() }, "{name}");
            }
            untouched(&dir);
        }
        assert!(Updater::new(|| {}).try_it);
    }

    #[test]
    fn every_download_works_in_a_folder_of_its_own() {
        let dir = install_dir("update-own-folders");
        let own = std::process::id();
        // A leftover of an earlier process that had this id.
        std::fs::create_dir(dir.join(format!(".lumen-update-{own}-999999"))).unwrap();
        let first = work_dir(&dir).unwrap();
        let second = work_dir(&dir).unwrap();
        assert_ne!(first.0, second.0);
        assert!(first.0.is_dir() && second.0.is_dir(), "a live one is never swept");
        assert_eq!(entries(&dir).len(), 3, "the leftover is: {:?}", entries(&dir));
        // What a cancelled download drops late is its own only.
        drop(first);
        assert!(second.0.is_dir());
        discard(&dir);
        untouched(&dir);
        drop(second);
        std::fs::create_dir(dir.join(".lumen-update-999999999-0")).unwrap();
        drop(work_dir(&dir).unwrap());
        untouched(&dir);
    }

    /// An updater staged in `dir`, as a window running `running` would be.
    fn staged_by(dir: &Path, running: &Path, pack_name: &str) -> Updater {
        let archive = good_archive(pack_name);
        let (mut updater, _) = updater(offering(&archive, Some(&digest(&archive))));
        updater.set_running(running);
        updater.check(false);
        settle(&mut updater);
        updater.download(dir);
        settle(&mut updater);
        assert_eq!(updater.status(), &Status::Ready);
        updater
    }

    /// Another window's swap: a new file takes the installed one's place.
    fn replaced_by_another(dir: &Path) {
        std::fs::write(dir.join("other"), "newer binary").unwrap();
        std::fs::rename(dir.join("other"), dir.join("lumen")).unwrap();
    }

    #[test]
    fn a_binary_replaced_since_this_window_started_is_never_replaced() {
        const WHY: &str = "Lumen was changed since this window opened: reopen Lumen to update";
        for before_download in [true, false] {
            let dir = install_dir("update-replaced");
            let running = fresh_fixture("update-replaced-running").join("lumen");
            std::fs::hard_link(dir.join("lumen"), &running).unwrap();
            if before_download {
                replaced_by_another(&dir);
            }
            let mut updater = staged_by(&dir, &running, "update-replaced-pack");
            if !before_download {
                replaced_by_another(&dir);
            }
            assert_eq!(updater.swap(), None, "before the download: {before_download}");
            assert_eq!(updater.take_error().as_deref(), Some(WHY));
            assert_eq!(std::fs::read(dir.join("lumen")).unwrap(), b"newer binary");
            assert_eq!(entries(&dir), ["lumen"]);
        }
        // The window's own binary, still in place, is replaced.
        let dir = install_dir("update-not-replaced");
        let running = fresh_fixture("update-not-replaced-running").join("lumen");
        std::fs::hard_link(dir.join("lumen"), &running).unwrap();
        let mut updater = staged_by(&dir, &running, "update-not-replaced-pack");
        assert_eq!(updater.swap(), Some(dir.join("lumen")));
        assert_eq!(std::fs::read(dir.join("lumen")).unwrap(), b"new binary");
    }
}
