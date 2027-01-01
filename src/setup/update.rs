//! The update button's core: the latest release on GitHub, and its binary
//! downloaded, verified, staged beside the installed one and swapped in.

use std::fs::File;
use std::io::{Read, Write};
#[cfg(target_os = "linux")]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(any(target_os = "linux", test))]
use std::process::Stdio;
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
#[cfg(target_os = "linux")]
const MAX_BINARY: u64 = 256 * 1024 * 1024;
/// The most GitHub's answer may weigh.
const MAX_ANSWER: u64 = 1024 * 1024;
/// The one entry taken out of the release's archive.
#[cfg(target_os = "linux")]
const MEMBER: &str = "lumen/lumen";
/// The binary's name in the install folder.
pub(crate) const BINARY: &str = if cfg!(windows) { "lumen.exe" } else { "lumen" };
/// The download's name in its work folder: on Windows it is the binary itself.
const DOWNLOAD: &str = if cfg!(windows) { BINARY } else { "download.tar.gz" };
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

// rustls marks ring deprecated for lacking post-quantum key exchange;
// aws-lc, which has it, makes the binary much larger (ADR 0005).
#[cfg(target_os = "linux")]
#[allow(deprecated)]
fn tls() -> ureq::tls::TlsConfig {
    let crypto = Arc::new(rustls::crypto::ring::default_provider());
    ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(crypto).build()
}

/// Windows' own TLS (Schannel) and certificates: ring needs a C compiler to
/// build for Windows GNU.
#[cfg(windows)]
fn tls() -> ureq::tls::TlsConfig {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build()
}

impl Https {
    pub fn new() -> Self {
        let wait = Some(Duration::from_secs(30));
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .tls_config(tls())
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
    /// Its download for this system, if it has one.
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
    /// Renames the new binary over the installed one, and says where that is,
    /// with the one it replaced when it could be kept.
    pub fn swap(self) -> Result<(PathBuf, Option<Previous>), String> {
        let failed = |err: std::io::Error| tr!("Cannot replace {0}: {1}", self.installed.display(), err);
        // Uninstalled meanwhile: nothing comes back.
        std::fs::metadata(&self.installed).map_err(failed)?;
        #[cfg(windows)]
        let kept = Some(replace_by(&self.binary, &self.installed, |from, to| std::fs::rename(from, to))?);
        #[cfg(target_os = "linux")]
        let kept = {
            let kept = self._work.0.join("previous");
            // Some file systems have no hard links. An update that cannot be
            // undone is still an update.
            let linked = std::fs::hard_link(&self.installed, &kept).or_else(|_| std::fs::copy(&self.installed, &kept).map(drop));
            std::fs::rename(&self.binary, &self.installed).map_err(failed)?;
            linked.is_ok().then_some(kept)
        };
        let previous = kept.map(|file| Previous { file, new: identity(&self.installed), installed: self.installed.clone(), _work: self._work });
        Ok((self.installed, previous))
    }
}

/// The binary an update replaced, kept until the new one is seen to open. On
/// Linux it goes when this is dropped; on Windows, where it is still running,
/// the next start removes it ([`remove_old`]).
#[derive(Debug)]
pub struct Previous {
    file: PathBuf,
    installed: PathBuf,
    /// The binary that replaced it.
    new: Option<(u64, u64)>,
    _work: Work,
}

impl Previous {
    /// Puts it back over the new one, unless Lumen was uninstalled or changed
    /// again meanwhile.
    pub fn put_back(self) -> Result<(), String> {
        let failed = |err: std::io::Error| tr!("Cannot replace {0}: {1}", self.installed.display(), err);
        std::fs::metadata(&self.installed).map_err(failed)?;
        if identity(&self.installed) != self.new {
            return Err(tr!("Lumen was changed since this window opened: reopen Lumen to update").into());
        }
        // The system may still hold an exe that just crashed.
        #[cfg(windows)]
        patiently(Duration::from_secs(5), || std::fs::rename(&self.file, &self.installed)).map_err(failed)?;
        #[cfg(target_os = "linux")]
        std::fs::rename(&self.file, &self.installed).map_err(failed)?;
        Ok(())
    }
}

/// The names a running exe may be set aside under, in the order tried.
#[cfg(windows)]
fn old_names() -> impl Iterator<Item = String> {
    std::iter::once(format!("{BINARY}.old")).chain((1..10).map(|n| format!("{BINARY}.{n}.old")))
}

/// Windows cannot write over a running exe but can rename it: the installed one
/// is set aside, `new` takes its name, and it comes back if that fails. Says
/// where it was set aside.
#[cfg(windows)]
fn replace_by(new: &Path, installed: &Path, rename: impl Fn(&Path, &Path) -> std::io::Result<()>) -> Result<PathBuf, String> {
    let failed = |err: std::io::Error| tr!("Cannot replace {0}: {1}", installed.display(), err);
    let set_aside = || {
        let mut aside = Err(std::io::ErrorKind::Other.into());
        // Another window may still run one set aside before.
        for name in old_names() {
            let old = installed.with_file_name(name);
            aside = rename(installed, &old).map(|()| old);
            if aside.is_ok() {
                break;
            }
        }
        aside
    };
    let second = Duration::from_secs(1);
    let old = patiently(second, set_aside).map_err(failed)?;
    if let Err(err) = patiently(second, || rename(new, installed)) {
        return Err(match patiently(second, || rename(&old, installed)) {
            Ok(()) => failed(err),
            Err(_) => tr!("Cannot replace {0}: {1}. The previous Lumen is in {2}", installed.display(), err, old.display()),
        });
    }
    Ok(old)
}

/// Runs `run` again for about `patience` while something holds a file, as an
/// antivirus does a new one.
#[cfg(windows)]
pub fn patiently<T>(patience: Duration, mut run: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
    let end = std::time::Instant::now() + patience;
    loop {
        let result = run();
        let held = result.as_ref().err().and_then(std::io::Error::raw_os_error).is_some_and(|code| [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION].contains(&(code as u32)));
        if !held || std::time::Instant::now() >= end {
            return result;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Removes what swaps set aside in `dir`, trying for `patience`: the window
/// that is closing still holds one. One another window runs stays.
#[cfg(windows)]
pub fn remove_old(dir: &Path, patience: Duration) {
    let end = std::time::Instant::now() + patience;
    let mut left: Vec<PathBuf> = old_names().map(|name| dir.join(name)).collect();
    loop {
        left.retain(|old| super::remove_file(old).is_err());
        if left.is_empty() || std::time::Instant::now() >= end {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// How long the new binary has to say its version: on Windows an antivirus may
/// hold a new exe.
const START: Duration = Duration::from_secs(if cfg!(windows) { 60 } else { 10 });

/// Whether the downloaded `binary` starts on this system (a missing library,
/// an older glibc) and is `version`: asked before it replaces one that does,
/// for `time` at most.
fn starts(binary: &Path, version: &str, time: Duration) -> Result<(), String> {
    use crate::fs::preview::{RunError, run_for};
    // Just written: a program starting meanwhile may still hold it open.
    for _ in 0..5 {
        let mut command = Command::new(binary);
        command.arg(crate::VERSION_FLAG);
        match run_for(command, time) {
            Ok(said) if String::from_utf8_lossy(&said).trim() == format!("lumen {version}") => return Ok(()),
            Ok(_) => return Err(tr!("The download does not say it is Lumen {0}: nothing was installed", version)),
            Err(RunError::TimedOut) => return Err(tr!("Lumen {0} did not answer in time: nothing was installed", version)),
            Err(RunError::Failed) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => break,
        }
    }
    Err(tr!("Lumen {0} does not start on this system: nothing was installed", version))
}

/// Which file `path` leads to.
#[cfg(target_os = "linux")]
fn identity(path: &Path) -> Option<(u64, u64)> {
    std::fs::metadata(path).ok().map(|meta| (meta.dev(), meta.ino()))
}

/// Which file `path` leads to: its volume and its index there.
#[cfg(windows)]
fn identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
    // No access rights: enough to read it, whoever holds the file.
    let file = std::fs::OpenOptions::new().access_mode(0).open(path).ok()?;
    // SAFETY: an all-zero BY_HANDLE_FILE_INFORMATION is valid; the handle stays
    // open while `file` lives.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return None;
    }
    Some((info.dwVolumeSerialNumber.into(), (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow)))
}

/// Which file this window runs, asked at the swap.
type Running = Box<dyn Fn() -> Option<(u64, u64)>>;

/// That of the window started from `exe`.
#[cfg(target_os = "linux")]
fn runs(exe: PathBuf) -> Running {
    Box::new(move || identity(&exe))
}

/// That of the window started from `exe`, taken now: after a rename its path,
/// which `current_exe()` keeps, would name the new file.
#[cfg(windows)]
fn runs(exe: PathBuf) -> Running {
    let was = identity(&exe);
    Box::new(move || was)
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

/// The name of release `version`'s download for this system: on Windows the
/// bare exe, never the -setup.exe.
fn file_name(version: &str) -> String {
    let platform = if cfg!(windows) { "windows-x86_64.exe" } else { "linux-x86_64.tar.gz" };
    format!("lumen-v{version}-{platform}")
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
    let archive = work.0.join(DOWNLOAD);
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
    // The swap may follow at once: whole on the disk before that.
    #[cfg(windows)]
    file.sync_all().map_err(failed)?;
    drop(file);
    let have: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !have.eq_ignore_ascii_case(want) {
        return Err(tr!("The download does not match its SHA-256: nothing was installed").into());
    }

    progress(Step::Installing);
    let binary = unpack(&archive, &work.0)?;
    Ok(Staged { binary, installed: dir.join(BINARY), _work: work })
}

/// A new folder in `dir` for one download, after removing the ones that
/// processes now gone left there, and this one's that no download works in.
fn work_dir(dir: &Path) -> std::io::Result<Work> {
    let own = std::process::id();
    let mut live = live();
    for (path, pid) in work_dirs(dir)? {
        let left = if pid == own { !live.contains(&path) } else { !alive(pid) };
        if left {
            let _ = std::fs::remove_dir_all(path);
        }
    }
    let path = dir.join(format!("{WORK}{own}-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
    #[cfg(target_os = "linux")]
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700).create(&path)?;
    #[cfg(windows)]
    std::fs::create_dir(&path)?;
    live.push(path.clone());
    Ok(Work(path))
}

#[cfg(target_os = "linux")]
fn alive(pid: u32) -> bool {
    Path::new("/proc").join(pid.to_string()).exists()
}

/// Whether process `pid` runs; in any doubt it does.
#[cfg(windows)]
fn alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GetLastError, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: the call takes no pointers; a null handle is checked.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        // SAFETY: reads this thread's last error. No process has this id.
        return unsafe { GetLastError() } != ERROR_INVALID_PARAMETER;
    }
    let mut code = 0;
    // SAFETY: the handle is open until closed here; `code` receives the value.
    let asked = unsafe { GetExitCodeProcess(process, &mut code) } != 0;
    unsafe { CloseHandle(process) };
    !asked || code == STILL_ACTIVE as u32
}

/// Removes what this process's downloads still have in `dir`, once they are
/// cancelled: for a Lumen closing or uninstalling in the middle of one.
pub fn discard(dir: &Path) {
    let own = std::process::id();
    for (path, _) in work_dirs(dir).into_iter().flatten().filter(|(_, pid)| *pid == own) {
        drop(Work(path));
    }
}

/// Removes every download's folder in `dir`, whoever made it, trying for
/// `patience`: Lumen is being uninstalled, and a download that still runs, or a
/// Lumen that died in the middle of one, would keep the install folder there.
pub fn sweep(dir: &Path, patience: Duration) {
    let end = std::time::Instant::now() + patience;
    loop {
        let mut left = false;
        for (path, _) in work_dirs(dir).into_iter().flatten() {
            left |= std::fs::remove_dir_all(path).is_err();
        }
        if !left || std::time::Instant::now() >= end {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The system's tar reading `archive` from its input, so no path of it is
/// ever read as anything else.
#[cfg(target_os = "linux")]
fn tar(mode: &str, archive: &Path) -> std::io::Result<Command> {
    let mut command = Command::new("tar");
    command.args([mode, "-f", "-", "--", MEMBER]).stdin(File::open(archive)?).stderr(Stdio::null());
    // Empty: the user's own tar options must not change what these do.
    command.envs([("LC_ALL", "C"), ("TAR_OPTIONS", "")]);
    Ok(command)
}

/// Writes the archive's `lumen/lumen` to `to`, runnable. It must be one
/// regular file with something in it: never a link, which is not followed.
#[cfg(target_os = "linux")]
fn unpack(archive: &Path, work: &Path) -> Result<PathBuf, String> {
    let to = work.join(BINARY);
    let failed = |err: std::io::Error| tr!("Cannot unpack the download: {0}", err);
    let wrong = not_lumen;
    // The listing's first letter is the entry's kind: `-` a plain file.
    let listing = tar("-tvz", archive).and_then(|mut c| c.output()).map_err(failed)?;
    let lines = String::from_utf8_lossy(&listing.stdout);
    let mut lines = lines.lines();
    if !listing.status.success() || !lines.next().is_some_and(|line| line.starts_with('-')) || lines.next().is_some() {
        return Err(wrong());
    }
    // To its output, so tar itself creates nothing on the disk.
    let mut child = tar("-xzO", archive).and_then(|mut c| c.stdout(Stdio::piped()).spawn()).map_err(failed)?;
    let mut file = File::create(&to).map_err(failed)?;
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
    file.set_permissions(std::fs::Permissions::from_mode(0o755)).and_then(|()| file.sync_all()).map_err(failed)?;
    Ok(to)
}

/// The release's Windows file is the binary itself: only an empty one is refused.
#[cfg(windows)]
fn unpack(download: &Path, _work: &Path) -> Result<PathBuf, String> {
    if std::fs::metadata(download).is_ok_and(|meta| meta.len() > 0) { Ok(download.to_path_buf()) } else { Err(not_lumen()) }
}

fn not_lumen() -> String {
    tr!("The download does not hold a Lumen binary: nothing was installed").to_owned()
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
    running_exe: Option<Running>,
    /// Whether a download has to start before it is offered; off under test,
    /// where the binaries are plain text.
    try_it: bool,
    open: Open,
    /// Lumen can put the new version in place itself: the releases are x86_64.
    pub installs: bool,
    status: Status,
    release: Option<Release>,
    staged: Option<Staged>,
    /// What the last swap replaced.
    previous: Option<Previous>,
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
        #[cfg(target_os = "linux")]
        let exe = PathBuf::from("/proc/self/exe");
        // Unknown, it names no file and the swap is refused.
        #[cfg(windows)]
        let exe = std::env::current_exe().unwrap_or_default();
        Self { running_exe: Some(runs(exe)), try_it: true, ..Self::with(net, env!("CARGO_PKG_VERSION"), wake) }
    }

    pub fn with(net: Arc<dyn Net>, running: &str, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            net,
            wake: Arc::new(wake),
            running: running.to_owned(),
            running_exe: None,
            try_it: false,
            open: Box::new(crate::open_here::open_web_page),
            installs: cfg!(target_arch = "x86_64"),
            status: Status::Idle,
            release: None,
            staged: None,
            previous: None,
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
            .and_then(|staged| if try_it { starts(&staged.binary, &release.version, START).map(|()| staged) } else { Ok(staged) });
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
        let changed = self.running_exe.as_ref().is_some_and(|running| identity(&staged.installed).is_some_and(|installed| running() != Some(installed)));
        let swapped = if changed { Err(tr!("Lumen was changed since this window opened: reopen Lumen to update").to_owned()) } else { staged.swap() };
        match swapped {
            Ok((installed, previous)) => {
                self.status = Status::Idle;
                // Its folder is no download's any more: `cancel` leaves it.
                (self.previous, self.dir) = (previous, None);
                Some(installed)
            }
            Err(err) => {
                self.status = self.available();
                self.error = Some(err);
                None
            }
        }
    }

    /// The binary the last swap replaced, once.
    pub fn take_previous(&mut self) -> Option<Previous> {
        self.previous.take()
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
        self.running_exe = Some(runs(exe.to_path_buf()));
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
    #[cfg(target_os = "linux")]
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Mutex;

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::fs::ops::tests::fresh_fixture;

    #[cfg(target_os = "linux")]
    pub(crate) const URL: &str = "https://github.com/Angelbyte96/lumen-explorer/releases/download/v9.0.0/lumen-v9.0.0-linux-x86_64.tar.gz";
    #[cfg(windows)]
    pub(crate) const URL: &str = "https://github.com/Angelbyte96/lumen-explorer/releases/download/v9.0.0/lumen-v9.0.0-windows-x86_64.exe";

    /// The name the release gives this system's download.
    fn asset_name(version: &str) -> String {
        let platform = if cfg!(windows) { "windows-x86_64.exe" } else { "linux-x86_64.tar.gz" };
        format!("lumen-v{version}-{platform}")
    }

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

    /// The API's answer for release `tag`, this system's file at `url` with `digest`.
    pub(crate) fn answer(tag: &str, url: &str, digest: Option<&str>, size: usize) -> Vec<u8> {
        let version = tag.trim_start_matches('v');
        let name = asset_name(version);
        let digest = digest.map_or("null".into(), |d| format!("\"{d}\""));
        format!(
            r#"{{"tag_name":"{tag}","draft":false,"prerelease":false,"assets":[
            {{"name":"lumen_{version}_amd64.deb","browser_download_url":"https://example.invalid/deb","digest":null,"size":1}},
            {{"name":"lumen-v{version}-windows-x86_64-setup.exe","browser_download_url":"https://example.invalid/setup","digest":null,"size":1}},
            {{"name":"{name}","browser_download_url":"{url}","digest":{digest},"size":{size}}}]}}"#
        )
        .into_bytes()
    }

    /// A `.tar.gz` of what `fill` puts in a folder, as the release packs `lumen`.
    #[cfg(target_os = "linux")]
    pub(crate) fn pack(name: &str, fill: impl FnOnce(&Path)) -> Vec<u8> {
        let dir = fresh_fixture(name);
        std::fs::create_dir_all(dir.join("pack/lumen")).unwrap();
        fill(&dir.join("pack"));
        let out = dir.join("out.tar.gz");
        let status = std::process::Command::new("tar").arg("--sort=name").arg("-czf").arg(&out).arg("-C").arg(dir.join("pack")).arg("lumen").status().unwrap();
        assert!(status.success());
        std::fs::read(out).unwrap()
    }

    /// What a good release's download holds.
    #[cfg(target_os = "linux")]
    pub(crate) fn good_archive(name: &str) -> Vec<u8> {
        pack(name, |dir| std::fs::write(dir.join("lumen/lumen"), "new binary").unwrap())
    }

    /// On Windows the download is the exe itself.
    #[cfg(windows)]
    pub(crate) fn good_archive(_name: &str) -> Vec<u8> {
        b"new binary".to_vec()
    }

    /// A network offering 9.0.0 whose download is `archive`, with `digest`.
    pub(crate) fn offering(archive: &[u8], digest: Option<&str>) -> Fake {
        Fake::default().with(LATEST, answer("v9.0.0", URL, digest, archive.len())).with(URL, archive)
    }

    /// An install folder holding the old binary.
    pub(crate) fn install_dir(name: &str) -> PathBuf {
        let dir = fresh_fixture(name);
        std::fs::write(dir.join(BINARY), "old binary").unwrap();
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
        assert_eq!(std::fs::read(dir.join(BINARY)).unwrap(), b"old binary");
        assert_eq!(entries(dir), [BINARY], "no temporary file stays");
    }

    /// The new binary took the old one's place; on Windows the old one is set aside.
    fn replaced(dir: &Path, new: &[u8]) {
        assert_eq!(std::fs::read(dir.join(BINARY)).unwrap(), new);
        if cfg!(windows) {
            assert_eq!(entries(dir), ["lumen.exe", "lumen.exe.old"]);
            assert_eq!(std::fs::read(dir.join("lumen.exe.old")).unwrap(), b"old binary");
        } else {
            assert_eq!(entries(dir), [BINARY]);
        }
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
        assert_eq!(std::fs::read(dir.join(BINARY)).unwrap(), b"old binary", "not yet");
        assert_eq!(std::fs::read(&staged.binary).unwrap(), b"new binary");
        assert_eq!(staged.binary.file_name().unwrap(), BINARY);
        assert_eq!(staged.binary.parent().unwrap().parent(), Some(dir.as_path()), "beside the installed one");
        #[cfg(target_os = "linux")]
        assert_eq!(std::fs::metadata(&staged.binary).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(steps.last(), Some(&Step::Installing));
        assert_eq!(steps[steps.len() - 2], Step::Downloading(100));
        let (installed, previous) = staged.swap().unwrap();
        assert_eq!(installed, dir.join(BINARY));
        let previous = previous.expect("the old one is kept");
        assert_eq!(std::fs::read(&previous.file).unwrap(), b"old binary");
        drop(previous);
        replaced(&dir, b"new binary");
    }

    /// An update swapped into `dir`, and what it replaced.
    fn swapped(dir: &Path, name: &str) -> Previous {
        let archive = good_archive(name);
        let net = offering(&archive, Some(&digest(&archive)));
        download(&net, &found(&net), dir, &mut |_| {}).unwrap().swap().unwrap().1.expect("kept")
    }

    #[test]
    fn the_previous_binary_goes_back_whole_and_leaves_nothing_else() {
        let dir = install_dir("update-put-back");
        let previous = swapped(&dir, "update-put-back-pack");
        assert_eq!(std::fs::read(dir.join(BINARY)).unwrap(), b"new binary");
        assert_eq!(previous.put_back(), Ok(()));
        untouched(&dir);
    }

    #[test]
    fn the_previous_binary_never_replaces_another_install_nor_comes_back_after_an_uninstall() {
        let dir = install_dir("update-put-back-other");
        let previous = swapped(&dir, "update-put-back-other-pack");
        replaced_by_another(&dir);
        assert!(previous.put_back().is_err());
        assert_eq!(std::fs::read(dir.join(BINARY)).unwrap(), b"newer binary");

        let dir = install_dir("update-put-back-gone");
        let previous = swapped(&dir, "update-put-back-gone-pack");
        std::fs::remove_file(dir.join(BINARY)).unwrap();
        assert!(previous.put_back().is_err());
        assert!(!dir.join(BINARY).exists());
    }

    /// As when the window that updated puts back the exe it runs itself.
    #[cfg(windows)]
    #[test]
    fn a_previous_binary_still_running_goes_back() {
        let dir = install_dir("update-put-back-running");
        let _window = Process::start(&dir.join(BINARY));
        let old = std::fs::read(dir.join(BINARY)).unwrap();
        assert_eq!(swapped(&dir, "").put_back(), Ok(()));
        assert_eq!(std::fs::read(dir.join(BINARY)).unwrap(), old);
        assert_eq!(entries(&dir), [BINARY]);
    }

    #[test]
    fn a_sweep_removes_every_downloads_folder_and_nothing_else() {
        let dir = install_dir("update-sweep");
        // One of a process that runs, one of a dead one, one under way here.
        let live = work_dir(&dir).unwrap();
        for name in [".lumen-update-1-0", ".lumen-update-999999999-3"] {
            std::fs::create_dir(dir.join(name)).unwrap();
            std::fs::write(dir.join(name).join("lumen"), "half").unwrap();
        }
        std::fs::create_dir(dir.join(".lumen-update-mine")).unwrap();
        sweep(&dir, Duration::from_secs(1));
        assert!(!live.0.exists());
        assert_eq!(entries(&dir), [".lumen-update-mine", BINARY]);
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
        std::fs::remove_file(dir.join(BINARY)).unwrap();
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
        let name = asset_name("9.0.0");
        for url in [
            format!("https://evil.example/{name}"),
            URL.replace("https://", "http://"),
            URL.replace("Angelbyte96", "someone"),
            format!("{prefix}../../../../someone/else/releases/download/v9.0.0/{name}"),
            format!("{URL}?x=1"),
            format!("{prefix}v9.0.0/lumen-v9.0.0-windows-x86_64-setup.exe"),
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
    fn a_release_without_this_systems_file_installs_nothing() {
        let setup_only = r#"{"tag_name":"v9.0.0","assets":[{"name":"lumen-v9.0.0-windows-x86_64-setup.exe","browser_download_url":"x","size":1}]}"#;
        for answer in [r#"{"tag_name":"v9.0.0","assets":[]}"#, setup_only] {
            let dir = install_dir("update-no-asset");
            let net = Fake::default().with(LATEST, answer);
            let err = download(&net, &found(&net), &dir, &mut |_| {}).unwrap_err();
            assert_eq!(err, "The release has no download for this system");
            untouched(&dir);
        }
    }

    #[test]
    fn the_download_is_this_systems_file_never_the_setup() {
        let dir = install_dir("update-asset-choice");
        let body = good_archive("update-asset-choice-pack");
        let net = offering(&body, Some(&digest(&body)));
        drop(download(&net, &found(&net), &dir, &mut |_| {}).unwrap());
        assert_eq!(*net.asked.lock().unwrap(), [LATEST, URL]);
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

    #[cfg(windows)]
    #[test]
    fn an_empty_download_is_refused() {
        let err = refused("update-empty-exe", Vec::new(), Some(&digest(b"")));
        assert_eq!(err, "The download does not hold a Lumen binary: nothing was installed");
    }

    #[cfg(target_os = "linux")]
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
        // Another process that always runs: init, or Windows' System.
        let live = format!(".lumen-update-{}", if cfg!(windows) { 4 } else { 1 });
        std::fs::create_dir(dir.join(&live)).unwrap();
        let archive = good_archive("update-stale-pack");
        let net = offering(&archive, Some(&digest(&archive)));
        drop(download(&net, &found(&net), &dir, &mut |_| {}).unwrap());
        assert_eq!(entries(&dir), [live.as_str(), ".lumen-update-mine", BINARY], "a live process's and others' folders stay");
    }

    #[test]
    fn the_real_network_speaks_only_https() {
        let err = Https::new().get("http://127.0.0.1:9/").err().expect("refused");
        assert!(err.to_lowercase().contains("https"), "{err}");
    }

    /// Tells whether this system's TLS and certificates take GitHub's.
    #[test]
    #[ignore = "needs the internet"]
    fn the_real_network_reaches_github() {
        let mut text = String::new();
        match Https::new().get(LATEST) {
            Ok(mut body) => body.read_to_string(&mut text).unwrap(),
            // GitHub's own refusal (too many requests from a shared address, or
            // an outage) came through its TLS, which is what is asked here.
            Err(err) if ["403", "429", "500", "502", "503", "504"].iter().any(|code| err == format!("http status: {code}")) => {
                println!("GitHub was reached, and answered {err}");
                return;
            }
            Err(err) => panic!("{err}"),
        };
        let answer: Value = serde_json::from_str(&text).unwrap();
        assert!(answer["tag_name"].as_str().is_some_and(|tag| tag.starts_with('v')), "{text}");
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
        assert_eq!(std::fs::read(dir.join(BINARY)).unwrap(), b"old binary");
        assert_eq!(updater.swap(), Some(dir.join(BINARY)));
        // Closing cancels what is under way: not what is kept to go back to.
        updater.cancel();
        let previous = updater.take_previous().expect("kept");
        assert_eq!(std::fs::read(&previous.file).unwrap(), b"old binary");
        assert!(updater.take_previous().is_none(), "once");
        drop(previous);
        replaced(&dir, b"new binary");
        assert_eq!(updater.status(), &Status::Available { version: "9.0.0".into() });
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
        std::fs::remove_file(dir.join(BINARY)).unwrap();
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
        let own = if cfg!(windows) { std::env::current_exe().unwrap() } else { PathBuf::from("/proc/self/exe") };
        let running = updater.running_exe.as_ref().and_then(|running| running());
        assert!(running.is_some() && running == identity(&own), "what the swap may replace");
    }

    #[test]
    fn the_page_is_opened_as_lumen_opens_web_pages() {
        let (mut updater, _) = updater(offering(b"x", None));
        updater.check(false);
        settle(&mut updater);
        crate::open_here::PAGES.take();
        updater.open_page();
        assert_eq!(crate::open_here::PAGES.take().0, ["https://github.com/Angelbyte96/lumen-explorer/releases/tag/v9.0.0"]);
        assert_eq!(updater.take_error(), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_download_windows_cannot_run_or_of_another_version_is_not_offered() {
        // A program of Windows' own, which answers --version with no version.
        let other = std::fs::read(system32("hostname.exe")).unwrap();
        for (name, body) in [("update-not-a-program", b"not a program".to_vec()), ("update-other-program", other)] {
            let dir = install_dir(name);
            let (mut updater, _) = updater(offering(&body, Some(&digest(&body))));
            updater.try_it = true;
            updater.check(false);
            settle(&mut updater);
            updater.download(&dir);
            settle(&mut updater);
            assert_eq!(updater.error(), Some("Lumen 9.0.0 does not start on this system: nothing was installed"), "{name}");
            assert_eq!(updater.status(), &Status::Available { version: "9.0.0".into() }, "{name}");
            untouched(&dir);
        }
        assert!(Updater::new(|| {}).try_it);
    }

    #[cfg(windows)]
    #[test]
    fn a_download_starts_when_it_answers_its_version() {
        assert_eq!(START, Duration::from_secs(60), "an antivirus may hold a new exe");
        let script = fresh_fixture("update-answers").join("says.cmd");
        std::fs::write(&script, "@echo lumen 9.0.0\r\n").unwrap();
        assert_eq!(starts(&script, "9.0.0", START), Ok(()));
        assert_eq!(starts(&script, "8.0.0", START), Err("The download does not say it is Lumen 8.0.0: nothing was installed".into()));
    }

    #[cfg(windows)]
    fn system32(name: &str) -> PathBuf {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join(name)
    }

    /// A program of Windows' own copied to `at` and left waiting for its
    /// input, with no window; stopped when dropped.
    #[cfg(windows)]
    struct Process(std::process::Child);

    #[cfg(windows)]
    impl Process {
        fn start(at: &Path) -> Self {
            use std::os::windows::process::CommandExt;
            std::fs::copy(system32("findstr.exe"), at).unwrap();
            let mut command = Command::new(at);
            command.arg("x").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
            Self(command.spawn().unwrap())
        }
    }

    #[cfg(windows)]
    impl Drop for Process {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// `path` held open as an antivirus would: it can be read, not renamed or removed.
    #[cfg(windows)]
    fn held(path: &Path) -> File {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(path).unwrap()
    }

    /// Holds `path` from now, and lets it go after `time` on another thread.
    #[cfg(windows)]
    fn held_for(path: &Path, time: Duration) -> std::thread::JoinHandle<()> {
        let file = held(path);
        std::thread::spawn(move || {
            std::thread::sleep(time);
            drop(file);
        })
    }

    /// A staged 9.0.0 in `dir`, whose installed binary is the old one.
    #[cfg(windows)]
    fn staged(dir: &Path) -> Staged {
        let body = b"new binary";
        let net = offering(body, Some(&digest(body)));
        download(&net, &found(&net), dir, &mut |_| {}).unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn an_old_name_still_held_is_passed_over() {
        let dir = install_dir("update-old-held");
        // Another window still runs the first one set aside; something holds the second.
        let running = Process::start(&dir.join("lumen.exe.old"));
        std::fs::write(dir.join("lumen.exe.1.old"), "held").unwrap();
        let second = held(&dir.join("lumen.exe.1.old"));
        let first = std::fs::read(dir.join("lumen.exe.old")).unwrap();
        assert_eq!(staged(&dir).swap().unwrap().0, dir.join("lumen.exe"));
        assert_eq!(entries(&dir), ["lumen.exe", "lumen.exe.1.old", "lumen.exe.2.old", "lumen.exe.old"]);
        assert_eq!(std::fs::read(dir.join("lumen.exe")).unwrap(), b"new binary");
        assert_eq!(std::fs::read(dir.join("lumen.exe.2.old")).unwrap(), b"old binary");
        assert_eq!(std::fs::read(dir.join("lumen.exe.old")).unwrap(), first, "the running one is untouched");
        drop((running, second));
    }

    #[cfg(windows)]
    #[test]
    fn with_every_old_name_held_nothing_is_installed() {
        let dir = install_dir("update-old-full");
        let names = ["lumen.exe.old".to_owned()].into_iter().chain((1..10).map(|n| format!("lumen.exe.{n}.old")));
        let holds: Vec<File> = names.map(|name| {
            std::fs::write(dir.join(&name), "held").unwrap();
            held(&dir.join(name))
        }).collect();
        let err = staged(&dir).swap().unwrap_err();
        assert!(err.starts_with(&format!("Cannot replace {}: ", dir.join("lumen.exe").display())), "{err}");
        assert_eq!(std::fs::read(dir.join("lumen.exe")).unwrap(), b"old binary");
        assert_eq!(entries(&dir).len(), 11, "the ten and the installed one: {:?}", entries(&dir));
        drop(holds);
    }

    #[cfg(windows)]
    #[test]
    fn a_new_binary_held_for_a_moment_is_tried_again() {
        let dir = install_dir("update-held-moment");
        let staged = staged(&dir);
        let let_go = held_for(&staged.binary, Duration::from_millis(300));
        assert_eq!(staged.swap().unwrap().0, dir.join("lumen.exe"));
        let_go.join().unwrap();
        assert_eq!(std::fs::read(dir.join("lumen.exe")).unwrap(), b"new binary");
    }

    #[cfg(windows)]
    #[test]
    fn an_installed_binary_held_for_a_moment_is_tried_again() {
        let dir = install_dir("update-installed-held");
        let staged = staged(&dir);
        let let_go = held_for(&dir.join(BINARY), Duration::from_millis(300));
        assert_eq!(staged.swap().unwrap().0, dir.join(BINARY));
        let_go.join().unwrap();
        assert_eq!(std::fs::read(dir.join(BINARY)).unwrap(), b"new binary");
        assert_eq!(entries(&dir), ["lumen.exe", "lumen.exe.old"]);
    }

    #[cfg(windows)]
    #[test]
    fn a_rename_that_fails_puts_the_old_binary_back() {
        let dir = install_dir("update-rename-fails");
        let staged = staged(&dir);
        let held = held(&staged.binary);
        let started = std::time::Instant::now();
        let err = staged.swap().unwrap_err();
        assert!(started.elapsed() >= Duration::from_millis(900), "tried for about a second: {:?}", started.elapsed());
        assert!(err.starts_with(&format!("Cannot replace {}: ", dir.join("lumen.exe").display())), "{err}");
        assert!(!err.contains(".old"), "{err}");
        assert_eq!(std::fs::read(dir.join("lumen.exe")).unwrap(), b"old binary");
        assert!(!dir.join("lumen.exe.old").exists());
        drop(held);
    }

    #[cfg(windows)]
    #[test]
    fn when_the_old_binary_cannot_come_back_the_error_says_where_it_is() {
        let dir = install_dir("update-put-back-fails");
        std::fs::write(dir.join("new"), "new binary").unwrap();
        let exe = dir.join("lumen.exe");
        // Nothing can take the installed name once it is free.
        let err = replace_by(&dir.join("new"), &exe, |from, to| {
            if to == exe { Err(std::io::Error::other("taken")) } else { std::fs::rename(from, to) }
        })
        .unwrap_err();
        let old = dir.join("lumen.exe.old");
        assert_eq!(err, format!("Cannot replace {}: taken. The previous Lumen is in {}", exe.display(), old.display()));
        assert_eq!(std::fs::read(old).unwrap(), b"old binary");
    }

    #[cfg(windows)]
    #[test]
    fn the_old_names_are_removed_and_nothing_else() {
        let dir = install_dir("update-remove-old");
        let names = ["lumen.exe.old".to_owned()].into_iter().chain((1..10).map(|n| format!("lumen.exe.{n}.old")));
        names.for_each(|name| std::fs::write(dir.join(name), "old").unwrap());
        let others = ["lumen.exe", "lumen.exe.0.old", "lumen.exe.10.old", "lumen.exe.old.bak", "notes.old", "unins000.exe"];
        others[1..].iter().for_each(|name| std::fs::write(dir.join(name), "mine").unwrap());
        remove_old(&dir, Duration::ZERO);
        assert_eq!(entries(&dir), others);
    }

    #[cfg(windows)]
    #[test]
    fn one_another_window_runs_stays_and_one_let_go_in_time_is_removed() {
        let dir = install_dir("update-remove-old-held");
        let running = Process::start(&dir.join("lumen.exe.old"));
        std::fs::write(dir.join("lumen.exe.1.old"), "closing").unwrap();
        let let_go = held_for(&dir.join("lumen.exe.1.old"), Duration::from_millis(300));
        let started = std::time::Instant::now();
        remove_old(&dir, Duration::from_secs(1));
        assert!(started.elapsed() >= Duration::from_secs(1), "tried until the end: {:?}", started.elapsed());
        let_go.join().unwrap();
        assert_eq!(entries(&dir), ["lumen.exe", "lumen.exe.old"]);
        drop(running);
        remove_old(&dir, Duration::from_secs(5));
        assert_eq!(entries(&dir), ["lumen.exe"]);
    }

    /// Two windows of the same exe: the second must not touch what the first put there.
    #[cfg(windows)]
    #[test]
    fn of_two_windows_running_the_same_exe_only_the_first_swaps() {
        let dir = install_dir("updater-two-windows");
        let exe = dir.join(BINARY);
        let _window = Process::start(&exe);
        let old = std::fs::read(&exe).unwrap();
        let ready = || {
            let (mut updater, _) = updater(offering(b"new binary", Some(&digest(b"new binary"))));
            updater.set_running(&exe);
            updater.check(false);
            settle(&mut updater);
            updater.download(&dir);
            settle(&mut updater);
            updater
        };
        let (mut first, mut second) = (ready(), ready());
        assert_eq!(first.swap(), Some(exe.clone()));
        assert_eq!(second.swap(), None);
        assert_eq!(second.take_error().as_deref(), Some("Lumen was changed since this window opened: reopen Lumen to update"));
        assert_eq!(std::fs::read(&exe).unwrap(), b"new binary");
        remove_old(&dir, Duration::ZERO);
        assert_eq!(std::fs::read(dir.join("lumen.exe.old")).unwrap(), old, "still running");
    }

    #[cfg(windows)]
    #[test]
    fn a_process_is_alive_until_it_ends() {
        let dir = fresh_fixture("update-alive");
        let mut running = Process::start(&dir.join("waits.exe"));
        let pid = running.0.id();
        assert!(alive(pid));
        assert!(alive(4), "one this user may not open: in doubt, alive");
        running.0.kill().unwrap();
        running.0.wait().unwrap();
        // The handle is still open here, so the process can be opened: it ended.
        assert!(!alive(pid));
        assert!(!alive(999_999_999));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_download_that_does_not_start_or_is_another_version_is_not_offered() {
        const NOT_IT: &str = "The download does not say it is Lumen 9.0.0: nothing was installed";
        const NO_START: &str = "Lumen 9.0.0 does not start on this system: nothing was installed";
        for (name, script, refused) in [
            ("update-starts", "#!/bin/sh\n[ \"$1\" = --version ] && echo 'lumen 9.0.0'\n", None),
            ("update-other-version", "#!/bin/sh\necho 'lumen 8.0.0'\n", Some(NOT_IT)),
            ("update-not-runnable", "not a program", Some(NO_START)),
            ("update-no-library", "#!/no/such/interpreter\n", Some(NO_START)),
            ("update-dies", "#!/bin/sh\nexit 3\n", Some(NO_START)),
        ] {
            let dir = install_dir(name);
            let archive = pack(&format!("{name}-pack"), |pack| std::fs::write(pack.join("lumen/lumen"), script).unwrap());
            let (mut updater, _) = updater(offering(&archive, Some(&digest(&archive))));
            updater.try_it = true;
            updater.check(false);
            settle(&mut updater);
            updater.download(&dir);
            settle(&mut updater);
            if refused.is_none() {
                assert_eq!((updater.status(), updater.error()), (&Status::Ready, None), "{name}");
                updater.cancel();
            } else {
                assert_eq!(updater.error(), refused, "{name}");
                assert_eq!(updater.status(), &Status::Available { version: "9.0.0".into() }, "{name}");
            }
            untouched(&dir);
        }
        assert!(Updater::new(|| {}).try_it);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_download_that_does_not_answer_says_so() {
        let script = fresh_fixture("update-silent").join("lumen");
        std::fs::write(&script, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A busy file fails the first tries: the answer must still be this one.
        assert_eq!(starts(&script, "9.0.0", Duration::from_millis(200)), Err("Lumen 9.0.0 did not answer in time: nothing was installed".into()));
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

    #[cfg(windows)]
    #[test]
    fn a_binary_swapped_in_after_this_window_started_is_not_taken_for_its_own() {
        let dir = install_dir("update-own-renamed");
        // The window runs the installed path itself, which another's swap renames.
        let mut updater = staged_by(&dir, &dir.join(BINARY), "update-own-renamed-pack");
        std::fs::rename(dir.join(BINARY), dir.join("lumen.exe.old")).unwrap();
        std::fs::write(dir.join(BINARY), "newer binary").unwrap();
        assert_eq!(updater.swap(), None);
        assert_eq!(updater.take_error().as_deref(), Some("Lumen was changed since this window opened: reopen Lumen to update"));
        assert_eq!(std::fs::read(dir.join(BINARY)).unwrap(), b"newer binary");
    }

    #[cfg(windows)]
    #[test]
    fn a_window_that_cannot_tell_which_file_it_runs_replaces_none() {
        let dir = install_dir("update-own-unknown");
        let mut updater = staged_by(&dir, &dir.join("gone.exe"), "update-own-unknown-pack");
        assert_eq!(updater.swap(), None);
        assert!(updater.take_error().is_some());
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
        std::fs::rename(dir.join("other"), dir.join(BINARY)).unwrap();
    }

    #[test]
    fn a_binary_replaced_since_this_window_started_is_never_replaced() {
        const WHY: &str = "Lumen was changed since this window opened: reopen Lumen to update";
        for before_download in [true, false] {
            let dir = install_dir("update-replaced");
            let running = fresh_fixture("update-replaced-running").join(BINARY);
            std::fs::hard_link(dir.join(BINARY), &running).unwrap();
            if before_download {
                replaced_by_another(&dir);
            }
            let mut updater = staged_by(&dir, &running, "update-replaced-pack");
            if !before_download {
                replaced_by_another(&dir);
            }
            assert_eq!(updater.swap(), None, "before the download: {before_download}");
            assert_eq!(updater.take_error().as_deref(), Some(WHY));
            assert_eq!(std::fs::read(dir.join(BINARY)).unwrap(), b"newer binary");
            assert_eq!(entries(&dir), [BINARY]);
        }
        // The window's own binary, still in place, is replaced.
        let dir = install_dir("update-not-replaced");
        let running = fresh_fixture("update-not-replaced-running").join(BINARY);
        std::fs::hard_link(dir.join(BINARY), &running).unwrap();
        let mut updater = staged_by(&dir, &running, "update-not-replaced-pack");
        assert_eq!(updater.swap(), Some(dir.join(BINARY)));
        drop(updater);
        replaced(&dir, b"new binary");
    }
}
