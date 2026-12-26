#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{
    Manager,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

type Result<T> = std::result::Result<T, String>;
type Shared = Arc<Mutex<Supervisor>>;
type Log = Arc<Mutex<VecDeque<String>>>;
fn error(e: impl ToString) -> String {
    e.to_string()
}

/// How long the agent may take to print its dashboard port and owner key.
const READY_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a clean shutdown waits after closing the agent's stdin.
const STOP_GRACE: Duration = Duration::from_secs(10);
/// Running this long without a crash earns back the automatic restarts.
const HEALTHY_RESET: Duration = Duration::from_secs(600);
const MAX_RESTARTS: u8 = 3;
/// Bounded diagnostics: the last lines the agent wrote to stderr.
const LOG_LINES: usize = 200;
const MAX_LINE: usize = 4096;
const POLL: Duration = Duration::from_secs(4);
const HIDDEN_POLL: Duration = Duration::from_secs(30);
const SHORT_TIMEOUT: Duration = Duration::from_secs(15);
const LONG_TIMEOUT: Duration = Duration::from_secs(6 * 3600);
/// Operations that download or scan whole objects, or wait for local
/// authentication (Windows Hello, macOS or polkit). Everything else must
/// answer quickly so a hung agent surfaces as an error instead of a frozen UI.
const LONG_OPS: &[&str] = &[
    "restore",
    "verify",
    "restore_group",
    "new_version",
    "preview",
    "queue",
    "browse",
    "kit",
    "scrub",
    "audit",
    "repair",
    "reconnect",
    "review_archive",
    "archive_local",
    "review_cleanup",
    "apply_cleanup",
    "review_retention",
    "apply_retention",
    "permissions",
    "revoke",
    "settings",
    "diff",
];
fn timeout_for(op: &str) -> Duration {
    if LONG_OPS.contains(&op) {
        LONG_TIMEOUT
    } else {
        SHORT_TIMEOUT
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
struct Config {
    source: PathBuf,
    restore: PathBuf,
    device: String,
    #[serde(default)]
    peers: Vec<String>,
    #[serde(default)]
    encrypt: bool,
    #[serde(default)]
    tls_dir: Option<PathBuf>,
    #[serde(default)]
    individual_keys: bool,
}
fn valid_device_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}
fn validate_peer(peer: &str, own_device: &str) -> Result<String> {
    if peer.is_empty()
        || peer.len() > 320
        || peer.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("Enter a device and address for each peer, such as spark=spark:7440.".into());
    }
    let Some((name, addr)) = peer.split_once('=') else {
        return Err("Enter a device and address for each peer, such as spark=spark:7440.".into());
    };
    if addr.contains('=') || !valid_device_name(name) {
        return Err(format!(
            "Invalid peer name in '{peer}'. Use letters, digits, underscores or dashes (not starting with '-')."
        ));
    }
    if name == own_device {
        return Err(format!(
            "Peer '{name}' cannot have the same name as this device."
        ));
    }
    let Some((host, port_str)) = addr.rsplit_once(':') else {
        return Err(format!(
            "Include a host and port for peer '{name}', such as {name}=100.64.0.10:7440."
        ));
    };
    let port: u16 = port_str.parse().map_err(|_| {
        format!("Peer '{name}' has an invalid port '{port_str}'. Use a port between 1 and 65535.")
    })?;
    if port == 0 {
        return Err(format!(
            "Peer '{name}' has an invalid port '0'. Use a port between 1 and 65535."
        ));
    }
    if host.is_empty() || host.starts_with('-') || host.contains(['/', '\\', '?', '#', '@']) {
        return Err(format!(
            "Peer '{name}' has an invalid host '{host}'. Use a hostname or Tailscale IP."
        ));
    }
    Ok(name.to_owned())
}
impl Config {
    fn check(&self) -> Result<()> {
        if !self.source.is_absolute()
            || !self.source.is_dir()
            || !self.restore.is_absolute()
            || !self.restore.is_dir()
        {
            return Err("Choose two existing local folders.".into());
        }
        let source = self.source.canonicalize().map_err(error)?;
        let restore = self.restore.canonicalize().map_err(error)?;
        if source.parent().is_none() || source.starts_with(&restore) || restore.starts_with(&source)
        {
            return Err("Use separate folders and avoid sharing an entire drive.".into());
        }
        if !valid_device_name(&self.device) {
            return Err(
                "Use a short device name with letters, digits, underscores or dashes (not starting with '-').".into(),
            );
        }
        if self.peers.len() > 32 {
            return Err("Configure at most 32 paired agents.".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for peer in &self.peers {
            let name = validate_peer(peer, &self.device)?;
            if !seen.insert(name.clone()) {
                return Err(format!("Duplicate peer name '{name}'."));
            }
        }
        if self.individual_keys && self.peers.is_empty() {
            return Err(
                "Add at least one paired agent to require individual per-peer keys.".into(),
            );
        }
        if let Some(tls_dir) = &self.tls_dir {
            if self.peers.is_empty() {
                return Err(
                    "Add at least one paired agent when using a mutual TLS identity folder.".into(),
                );
            }
            if !tls_dir.is_absolute() || !tls_dir.is_dir() {
                return Err("Choose an existing mutual TLS identity folder.".into());
            }
            let tls = tls_dir.canonicalize().map_err(error)?;
            if tls.starts_with(&source)
                || source.starts_with(&tls)
                || tls.starts_with(&restore)
                || restore.starts_with(&tls)
            {
                return Err(
                    "Keep the mutual TLS identity folder outside backup and restore folders."
                        .into(),
                );
            }
            if !tls.join("public.pem").is_file() || !tls.join("key.pem").is_file() {
                return Err(
                    "The mutual TLS folder must contain public.pem and key.pem (created with `jalantol drive identity`).".into(),
                );
            }
        }
        Ok(())
    }
}
fn base() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .ok_or("Local storage unavailable")?
        .join(".jalantol/Drive"))
}
fn settings() -> Result<PathBuf> {
    Ok(base()?.join("desktop.json"))
}
/// Replaces a small settings file atomically, so a crash or full disk leaves
/// either the old file or the new one, never a torn one.
fn save(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("json.tmp");
    let written = std::fs::File::create(&temp).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    match written.and_then(|()| std::fs::rename(&temp, path)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&temp);
            Err(e)
        }
    }
}
/// The `jalantol` executable next to the desktop app, with no window.
fn executable() -> Result<Command> {
    let path = std::env::current_exe()
        .map_err(error)?
        .with_file_name(if cfg!(windows) {
            "jalantol.exe"
        } else {
            "jalantol"
        });
    if !path.is_file() {
        return Err("Place the Jalantol agent executable next to the desktop app.".into());
    }
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command.stdin(Stdio::null());
    Ok(command)
}
fn agent() -> Result<Command> {
    let mut command = executable()?;
    command.arg("drive");
    Ok(command)
}

/// Children of the desktop app live in a Windows Job Object that kills them
/// when the last handle closes, so a crashed desktop never orphans the agent.
#[cfg(windows)]
mod job {
    use std::{os::windows::io::AsRawHandle, process::Child, sync::OnceLock};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        },
    };
    // The handle is stored as an address so the static is Send and Sync. It is
    // deliberately never closed: process exit closes it and kills the job.
    static JOB: OnceLock<Option<usize>> = OnceLock::new();
    fn handle() -> Option<HANDLE> {
        let job = JOB.get_or_init(|| {
            // SAFETY: plain Win32 calls with valid arguments; failures are checked.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                // Silent breakaway keeps processes the agent launches on the
                // user's behalf, such as the browser for Google sign-in, alive.
                info.BasicLimitInformation.LimitFlags =
                    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
                let ok = SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 {
                    CloseHandle(job);
                    return None;
                }
                Some(job as usize)
            }
        });
        job.map(|h| h as HANDLE)
    }
    pub fn assign(child: &Child) {
        if let Some(job) = handle() {
            // SAFETY: both handles are valid for the duration of the call.
            unsafe {
                AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::System::JobObjects::{IsProcessInJob, QueryInformationJobObject};

        #[test]
        fn children_are_killed_with_the_desktop() {
            let mut child = std::process::Command::new("cmd")
                .args(["/C", "ping", "-n", "30", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            assign(&child);
            let job = handle().expect("job object");
            let mut inside = 0;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            // SAFETY: valid handles and a correctly sized output buffer.
            let (checked, queried) = unsafe {
                (
                    IsProcessInJob(child.as_raw_handle() as HANDLE, job, &mut inside),
                    QueryInformationJobObject(
                        job,
                        JobObjectExtendedLimitInformation,
                        (&raw mut info).cast(),
                        size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                        std::ptr::null_mut(),
                    ),
                )
            };
            let _ = child.kill();
            let _ = child.wait();
            assert!(checked != 0 && inside != 0, "child is not in the job");
            assert!(queried != 0);
            let flags = info.BasicLimitInformation.LimitFlags;
            assert_ne!(flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, 0);
            assert_ne!(flags & JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, 0);
        }
    }
}
#[cfg(not(windows))]
mod job {
    pub fn assign(_: &std::process::Child) {}
}

/// Keeps the computer from sleeping while a folder is shared, so the share
/// stays reachable. Display sleep is still allowed. Released on drop.
#[cfg(windows)]
mod awake {
    use std::{sync::mpsc, thread};
    use windows_sys::Win32::System::Power::{
        ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };
    /// The request belongs to one thread, which holds it until the sender drops.
    pub struct Awake(#[allow(dead_code)] mpsc::Sender<()>);
    pub fn hold(_pid: u32) -> Option<Awake> {
        let (tx, rx) = mpsc::channel::<()>();
        thread::Builder::new()
            .name("keep-awake".into())
            .spawn(move || {
                // SAFETY: plain Win32 calls with constant flags.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
                let _ = rx.recv();
                // SAFETY: as above; clears this thread's request.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            })
            .ok()?;
        Some(Awake(tx))
    }
}
#[cfg(not(windows))]
mod awake {
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};
    /// An inhibitor process that also ends on its own when the share exits.
    pub struct Awake(Child);
    impl Drop for Awake {
        /// The share has stopped by now, so the inhibitor and its watcher
        /// (`tail` under systemd-inhibit) end within a second. Killing it
        /// first would leave that watcher behind until the share is gone.
        fn drop(&mut self) {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if !matches!(self.0.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    pub fn hold(pid: u32) -> Option<Awake> {
        let pid = pid.to_string();
        let mut cmd = if cfg!(target_os = "macos") {
            let mut c = Command::new("caffeinate");
            c.args(["-i", "-w", &pid]);
            c
        } else {
            let mut c = Command::new("systemd-inhibit");
            c.args([
                "--what=sleep:idle",
                "--who=Jalantol",
                "--why=Sharing a folder",
                "--mode=block",
                "tail",
                &format!("--pid={pid}"),
                "-f",
                "/dev/null",
            ]);
            c
        };
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
            .map(Awake)
    }
}

/// Calls `f` for every line, lossily decoded and capped in length, until EOF.
/// Reading continues for the child's lifetime so its pipe never fills or breaks.
fn each_line(source: impl Read, mut f: impl FnMut(String)) {
    let mut reader = BufReader::new(source);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader
            .by_ref()
            .take(MAX_LINE as u64)
            .read_until(b'\n', &mut buf)
        {
            Ok(0) => return,
            Ok(_) => f(String::from_utf8_lossy(&buf)
                .trim_end_matches(['\r', '\n'])
                .to_owned()),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}
/// Hides long hexadecimal runs, such as keys or tokens, from diagnostics.
fn redact(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.len() >= 32 {
            out.push_str("[redacted]");
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in line.chars() {
        if c.is_ascii_hexdigit() {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}
fn record(log: &Log, line: &str) {
    let line: String = redact(line).chars().take(500).collect();
    let mut log = log.lock().unwrap();
    while log.len() >= LOG_LINES {
        log.pop_front();
    }
    log.push_back(line);
}

struct Running {
    child: Child,
    stdin: Option<ChildStdin>,
    port: u16,
    owner: String,
    stopped: bool,
}
impl Running {
    /// Closes stdin (the agent exits on EOF), waits up to `grace`, then kills.
    fn stop(&mut self, grace: Duration) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        drop(self.stdin.take());
        let deadline = Instant::now() + grace;
        while Instant::now() < deadline {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) => thread::sleep(Duration::from_millis(100)),
                Err(_) => break,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        self.stop(STOP_GRACE);
    }
}

/// A folder shared with `jalantol serve`, started from the desktop app.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
struct ShareOptions {
    folder: PathBuf,
    #[serde(default)]
    write: bool,
    #[serde(default)]
    tailscale: bool,
    /// Keep the same access key across restarts, for scheduled syncs.
    #[serde(default)]
    keep: bool,
    /// Share the folder again when the app starts (with a kept key only):
    /// with "Launch at sign-in", the desktop's way to keep a share running.
    #[serde(default)]
    resume: bool,
}
/// The credential-store entry for a folder's kept share key.
fn kept_entry(folder: &Path) -> Result<keyring::Entry> {
    keyring::Entry::new("jalantol-desktop-share", &folder.display().to_string()).map_err(error)
}
/// The folder's kept key, made and stored the first time.
fn kept_key(folder: &Path) -> Result<String> {
    let entry = kept_entry(folder)?;
    if let Ok(key) = entry.get_password() {
        return Ok(key);
    }
    let mut bytes = [0; 24];
    getrandom::fill(&mut bytes).map_err(error)?;
    let key = hex::encode(bytes);
    entry
        .set_password(&key)
        .map_err(|e| format!("Could not store the key in this computer's credential store: {e}"))?;
    Ok(key)
}
/// Turning "keep" off retires the old key: the next kept key is a new one.
fn forget_kept_key(folder: &Path) {
    if let Ok(entry) = kept_entry(folder) {
        let _ = entry.delete_credential();
    }
}
impl ShareOptions {
    fn check(&self) -> Result<PathBuf> {
        if !self.folder.is_absolute() || !self.folder.is_dir() {
            return Err("Choose an existing local folder.".into());
        }
        let folder = self.folder.canonicalize().map_err(error)?;
        if folder.parent().is_none() {
            return Err("Share a folder, not an entire drive.".into());
        }
        // Never expose Jalantol's own state (catalog, sign-in, keys).
        if let Some(state) = dirs::data_local_dir().map(|d| d.join(".jalantol"))
            && let Ok(state) = state.canonicalize()
            && folder.starts_with(&state)
        {
            return Err("Choose a folder outside Jalantol's own data.".into());
        }
        Ok(folder)
    }
}
fn share_settings() -> Result<PathBuf> {
    Ok(base()?.join("share.json"))
}

struct Sharing {
    child: Child,
    stdin: Option<ChildStdin>,
    options: ShareOptions,
    url: String,
    key: String,
    stopped: bool,
    /// Dropped after `stop`, so the computer may sleep once the share ends.
    _awake: Option<awake::Awake>,
}
impl Sharing {
    /// Closes stdin (the share stops as on Ctrl+C), waits up to `grace`, then kills.
    fn stop(&mut self, grace: Duration) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        drop(self.stdin.take());
        let deadline = Instant::now() + grace;
        while Instant::now() < deadline {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) => thread::sleep(Duration::from_millis(100)),
                Err(_) => break,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
    /// What the share page shows. A locked desktop hides the address and key.
    fn info(&self, locked: bool) -> Value {
        let mut info = json!({"folder":self.options.folder,"write":self.options.write,
            "tailscale":self.options.tailscale,"keep":self.options.keep});
        if !locked {
            info["url"] = json!(self.url);
            info["key"] = json!(self.key);
        }
        info
    }
    /// The shared folder's name, short enough for a menu or a question.
    fn name(&self) -> String {
        let name = self
            .options
            .folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.options.folder.display().to_string());
        name.chars().take(40).collect()
    }
    /// The tray item that stops this share.
    fn label(&self) -> String {
        let name = self.name();
        let access = if self.options.write {
            "read + write"
        } else {
            "read only"
        };
        format!("Stop sharing {name} ({access})")
    }
}
impl Drop for Sharing {
    fn drop(&mut self) {
        self.stop(STOP_GRACE);
    }
}

/// The address and key a share prints once it listens.
#[derive(Default, Debug, PartialEq)]
struct Banner {
    url: String,
    key: String,
}
impl Banner {
    /// Reads one line of `jalantol serve` output; true once the share is ready.
    fn read(&mut self, line: &str) -> bool {
        if let Some(url) = line.strip_prefix("Open: ")
            && url.starts_with("http://")
        {
            self.url = url.trim().into();
        }
        if let Some(key) = line.strip_prefix("Access key: ")
            && !key.trim().contains(' ')
        {
            self.key = key.trim().into();
        }
        line.starts_with("Press Ctrl") && !self.url.is_empty() && !self.key.is_empty()
    }
}

/// The port a share uses when it is free.
const SHARE_PORT: u16 = 7433;
/// The inactivity lock for a share when Drive has set none: the dashboard's default.
const SHARE_IDLE_SECONDS: u64 = 900;
fn start_sharing(options: ShareOptions, log: &Log) -> Result<Sharing> {
    start_sharing_with(executable, options, log)
}
/// Starts `jalantol serve` from `base`, on the usual port when it is free and
/// on any free port when another program holds it. A share that keeps its key
/// is for computers that sync from it unattended: they know only the usual
/// port, so it refuses to move instead.
fn start_sharing_with(
    base: impl Fn() -> Result<Command>,
    options: ShareOptions,
    log: &Log,
) -> Result<Sharing> {
    let folder = options.check()?;
    // A quick probe; the share itself reports the address it really bound,
    // and one that turns out to be taken is retried on a free port.
    let taken = || {
        format!(
            "Port {SHARE_PORT} is in use by another program. A share that keeps its key stays on port {SHARE_PORT}, \
             so computers that sync from it find it: close the other program, or turn off \"Keep the same access key\""
        )
    };
    if TcpListener::bind(("0.0.0.0", SHARE_PORT)).is_ok() {
        match serve(base()?, &folder, &options, SHARE_PORT, log) {
            Err(e) if in_use(&e) && options.keep => return Err(taken()),
            Err(e) if in_use(&e) => record(log, "share: port 7433 is taken; using a free port"),
            other => return other,
        }
    } else if options.keep {
        return Err(taken());
    }
    serve(base()?, &folder, &options, 0, log)
}
/// True for a bind error saying the address is already taken.
fn in_use(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    m.contains("already in use")
        || m.contains("os error 10048")
        || m.contains("os error 98)")
        || m.contains("os error 48)")
}
fn serve(
    mut cmd: Command,
    folder: &Path,
    options: &ShareOptions,
    port: u16,
    log: &Log,
) -> Result<Sharing> {
    let options = options.clone();
    // A fresh random key for every share unless the folder keeps its key;
    // never one inherited from the environment.
    let kept = if options.keep {
        Some(kept_key(folder)?)
    } else {
        forget_kept_key(folder);
        None
    };
    match &kept {
        Some(key) => cmd.env("JALANTOL_TOKEN", key),
        None => cmd.env_remove("JALANTOL_TOKEN"),
    };
    cmd.arg("serve")
        .arg(folder)
        .arg("--port")
        .arg(port.to_string())
        .arg("--desktop-child")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if options.write {
        cmd.arg("--write");
    }
    if options.tailscale {
        cmd.arg("--tailscale");
    }
    let mut child = cmd.spawn().map_err(error)?;
    job::assign(&child);
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().ok_or("Share output unavailable")?;
    let stderr = child.stderr.take().ok_or("Share output unavailable")?;
    let _awake = awake::hold(child.id());
    let mut sharing = Sharing {
        child,
        stdin,
        options,
        url: String::new(),
        key: String::new(),
        stopped: false,
        _awake,
    };
    let detail = Arc::new(Mutex::new(String::new()));
    {
        let (detail, log) = (detail.clone(), log.clone());
        thread::spawn(move || {
            each_line(stderr, |line| {
                if line.starts_with("Error:") {
                    *detail.lock().unwrap() = line.chars().take(230).collect();
                }
                record(&log, &format!("share: {line}"));
            });
        });
    }
    let (tx, lines) = mpsc::channel::<String>();
    thread::spawn(move || {
        each_line(stdout, |line| {
            let _ = tx.send(line);
        })
    });
    // A kept key is not printed by the share: the app already knows it.
    let mut banner = Banner {
        key: kept.unwrap_or_default(),
        ..Banner::default()
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                if banner.read(&line) {
                    sharing.url = banner.url;
                    sharing.key = banner.key;
                    return Ok(sharing);
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                sharing.stop(Duration::ZERO);
                return Err("The share did not start within 20 seconds. See diagnostics.".into());
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    sharing.stop(Duration::from_secs(2));
    thread::sleep(Duration::from_millis(200));
    let detail = detail.lock().unwrap().clone();
    Err(if detail.is_empty() {
        if sharing.options.tailscale {
            "Could not start the share. Check that Tailscale is connected.".into()
        } else {
            "Could not start the share. See diagnostics.".into()
        }
    } else {
        detail.trim_start_matches("Error:").trim().to_owned()
    })
}

#[derive(Default)]
struct Supervisor {
    running: Option<Running>,
    starting: bool,
    restarts: u8,
    notice: String,
    locked: bool,
    last_input: Option<Instant>,
    idle_seconds: u64,
    config: Option<Config>,
    healthy_since: Option<Instant>,
    /// A sign-in or unlock helper in progress; it blocks other helpers and starts.
    busy: Option<&'static str>,
    helper: Option<Child>,
    /// The last progress line a long helper printed, such as a restore's.
    progress: String,
    /// The person stopped the running restore.
    cancelled: bool,
    quitting: bool,
    log: Log,
    share: Option<Sharing>,
    /// Why the last share stopped on its own, shown until the next start.
    share_notice: String,
    share_starting: bool,
    /// A share started again at startup keeps its key hidden until someone
    /// unlocks with this computer's sign-in; the rest of the app stays open.
    key_hidden: bool,
    /// The running `jalantol sync` of the sync page, its last output line and
    /// its last result. Apart from `helper`, so a long sync never blocks Unlock.
    sync: Option<Child>,
    /// Set from the check until the process is recorded in `sync`, so two
    /// syncs started at once cannot both pass the check.
    sync_starting: bool,
    sync_progress: String,
    sync_last: Option<Value>,
}

impl Supervisor {
    /// Locks after the dashboard's inactivity limit, then reports the lock.
    /// The limit is unknown (0) until the dashboard has read its preferences.
    fn lock_now(&mut self) -> bool {
        if self.idle_seconds > 0
            && self
                .last_input
                .is_some_and(|t| t.elapsed().as_secs() >= self.idle_seconds)
        {
            self.locked = true;
        }
        self.locked
    }
    /// A started share is input too. Without Drive the dashboard never set a
    /// limit, so the share brings its own: the key must not stay on screen.
    fn share_started(&mut self) {
        self.last_input = Some(Instant::now());
        if self.idle_seconds == 0 {
            self.idle_seconds = SHARE_IDLE_SECONDS;
        }
    }
    /// Notices a share that stopped on its own.
    fn reap_share(&mut self) {
        if self
            .share
            .as_mut()
            .is_some_and(|r| r.child.try_wait().ok().flatten().is_some())
        {
            self.share.take();
            self.share_notice = "The share stopped. See diagnostics, then start it again.".into();
        }
    }
}

/// Clears the busy flag when the guarded operation ends, however it ends.
struct Busy(Shared);
impl Drop for Busy {
    fn drop(&mut self) {
        self.0.lock().unwrap().busy = None;
    }
}
fn claim(state: &Shared, kind: &'static str, stopped: bool) -> Result<Busy> {
    let mut s = state.lock().unwrap();
    if s.quitting {
        return Err("Jalantol is closing.".into());
    }
    if let Some(other) = s.busy {
        return Err(format!("Wait for the current {other} to finish."));
    }
    if stopped && (s.running.is_some() || s.starting) {
        return Err("Stop the current agent first.".into());
    }
    s.busy = Some(kind);
    drop(s);
    Ok(Busy(state.clone()))
}
/// Runs a short-lived agent command, tracked so quitting kills it.
fn run_helper(state: &Shared, mut cmd: Command, limit: Duration) -> Result<ExitStatus> {
    let child = cmd.spawn().map_err(error)?;
    wait_helper(state, child, limit)
}
/// What a helper printed, and whether it succeeded.
struct Output {
    ok: bool,
    code: Option<i32>,
    out: String,
    err: String,
}
impl Output {
    /// The helper's own explanation of a failure, or `fallback`.
    fn failure(&self, fallback: &str) -> String {
        let line = self
            .err
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or_default()
            .trim()
            .trim_start_matches("Error: ");
        if line.is_empty() {
            fallback.into()
        } else {
            line.into()
        }
    }
}
/// Like `run_helper`, but feeds `input` to the command and keeps what it
/// prints (at most 1 MiB of each stream).
fn run_capture(
    state: &Shared,
    mut cmd: Command,
    input: Option<String>,
    limit: Duration,
) -> Result<Output> {
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(error)?;
    if let (Some(text), Some(mut pipe)) = (input, child.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes());
        let _ = pipe.write_all(b"\n");
    }
    // Keeps the first MiB of each stream and drains the rest, so a chatty
    // helper never blocks on a full pipe. Each stderr line becomes progress.
    let read = |pipe: Option<Box<dyn Read + Send>>, progress: Option<Shared>| {
        thread::spawn(move || {
            let mut kept = Vec::new();
            let Some(pipe) = pipe else {
                return String::new();
            };
            let mut lines = std::io::BufReader::new(pipe);
            let mut line = Vec::new();
            while lines.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                if let Some(state) = &progress {
                    let text = String::from_utf8_lossy(&line).trim().to_owned();
                    if !text.is_empty() {
                        state.lock().unwrap().progress = text;
                    }
                }
                if kept.len() < 1 << 20 {
                    kept.extend_from_slice(&line[..line.len().min((1 << 20) - kept.len())]);
                }
                line.clear();
            }
            String::from_utf8_lossy(&kept).into_owned()
        })
    };
    state.lock().unwrap().progress.clear();
    let out = read(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        None,
    );
    let err = read(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        Some(state.clone()),
    );
    let status = wait_helper(state, child, limit)?;
    Ok(Output {
        ok: status.success(),
        code: status.code(),
        out: out.join().unwrap_or_default(),
        err: err.join().unwrap_or_default(),
    })
}
fn wait_helper(state: &Shared, child: Child, limit: Duration) -> Result<ExitStatus> {
    job::assign(&child);
    state.lock().unwrap().helper = Some(child);
    let deadline = Instant::now() + limit;
    loop {
        {
            let mut s = state.lock().unwrap();
            let Some(child) = s.helper.as_mut() else {
                return Err("Cancelled because Jalantol is closing.".into());
            };
            if let Some(status) = child.try_wait().map_err(error)? {
                s.helper = None;
                return Ok(status);
            }
            if Instant::now() >= deadline {
                if let Some(mut child) = s.helper.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                return Err("The operation timed out.".into());
            }
        }
        thread::sleep(Duration::from_millis(200));
    }
}

fn start(config: &Config, log: &Log) -> Result<Running> {
    config.check()?;
    let port = if TcpListener::bind(("127.0.0.1", 7440)).is_ok() {
        "7440"
    } else {
        "0"
    };
    let mut cmd = agent()?;
    cmd.arg("run")
        .arg(&config.source)
        .arg("--restore-dir")
        .arg(&config.restore)
        .arg("--device")
        .arg(&config.device)
        .args(["--port", port, "--desktop-child"])
        .stdin(Stdio::piped());
    for peer in &config.peers {
        cmd.arg("--peer").arg(peer);
    }
    if config.encrypt {
        cmd.arg("--encrypt");
    }
    if let Some(tls_dir) = &config.tls_dir {
        cmd.arg("--tls-dir").arg(tls_dir);
    }
    if config.individual_keys {
        cmd.arg("--individual-keys");
    }
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(error)?;
    job::assign(&child);
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().ok_or("Agent output unavailable")?;
    let stderr = child.stderr.take().ok_or("Agent output unavailable")?;
    let mut running = Running {
        child,
        stdin,
        port: 0,
        owner: String::new(),
        stopped: false,
    };
    let detail = Arc::new(Mutex::new(String::new()));
    let (done, finished) = mpsc::channel::<()>();
    {
        let (detail, log) = (detail.clone(), log.clone());
        thread::spawn(move || {
            each_line(stderr, |line| {
                if line.starts_with("Error:") {
                    *detail.lock().unwrap() = line.chars().take(230).collect();
                }
                record(&log, &line);
            });
            let _ = done.send(());
        });
    }
    let (tx, lines) = mpsc::channel::<String>();
    // Keeps draining stdout after startup; sends simply fail once nobody listens.
    thread::spawn(move || {
        each_line(stdout, |line| {
            let _ = tx.send(line);
        })
    });
    let deadline = Instant::now() + READY_TIMEOUT;
    loop {
        match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                if let Some(s) = line.strip_prefix("Dashboard: http://127.0.0.1:") {
                    match s.trim_end_matches('/').parse() {
                        Ok(port) => running.port = port,
                        Err(e) => {
                            running.stop(Duration::ZERO);
                            return Err(error(e));
                        }
                    }
                }
                if let Some(k) = line.strip_prefix("Owner key: ")
                    && running.port != 0
                    && k.len() == 64
                    && k.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    running.owner = k.into();
                    return Ok(running);
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                running.stop(Duration::ZERO);
                return Err(format!(
                    "The agent did not become ready within {} seconds and was stopped. See diagnostics.",
                    READY_TIMEOUT.as_secs()
                ));
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    running.stop(Duration::from_secs(2));
    // Grandchildren may hold the pipe open, so never wait unboundedly.
    let _ = finished.recv_timeout(Duration::from_secs(2));
    let detail = detail.lock().unwrap().clone();
    Err(if detail.is_empty() {
        "Could not start the agent. Check Google sign-in and connectivity.".into()
    } else {
        detail
    })
}
fn launch(state: &Shared, config: Config, manual: bool) -> Result<()> {
    let log = {
        let mut s = state.lock().unwrap();
        if s.quitting {
            return Err("Jalantol is closing.".into());
        }
        if s.running.is_some() || s.starting {
            return Err("The device is already running or connecting.".into());
        }
        if let Some(other) = s.busy {
            return Err(format!("Wait for the current {other} to finish."));
        }
        s.starting = true;
        if manual {
            s.restarts = 0;
        }
        s.notice.clear();
        s.log.clone()
    };
    let result = start(&config, &log);
    let mut s = state.lock().unwrap();
    s.starting = false;
    match result {
        Ok(r) => {
            if s.quitting {
                drop(s);
                drop(r);
                return Err("Jalantol is closing.".into());
            }
            s.running = Some(r);
            s.healthy_since = Some(Instant::now());
            s.config = Some(config.clone());
            // Starting the agent never unlocks: only `unlock`, with this
            // computer's sign-in, does. The setup page starts it by itself.
            if manual && !s.locked {
                s.last_input = Some(Instant::now());
                s.idle_seconds = 900;
            }
            if manual && save(&settings()?, &serde_json::to_vec(&config).map_err(error)?).is_err() {
                s.notice = "Running. Could not save folder preferences.".into();
            }
            Ok(())
        }
        Err(e) => {
            s.notice = e.clone();
            Err(e)
        }
    }
}

/// One pooled client for every call to the loopback agent; timeouts are set
/// per request.
static CLIENT: OnceLock<std::result::Result<reqwest::blocking::Client, String>> = OnceLock::new();
fn client() -> Result<&'static reqwest::blocking::Client> {
    CLIENT
        .get_or_init(|| {
            reqwest::blocking::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(5))
                .timeout(None::<Duration>)
                .pool_max_idle_per_host(4)
                .pool_idle_timeout(Duration::from_secs(60))
                .build()
                .map_err(error)
        })
        .as_ref()
        .map_err(Clone::clone)
}
fn request(port: u16, key: &str, body: &Value, timeout: Duration) -> Result<Value> {
    let describe = |e: reqwest::Error| {
        if e.is_timeout() {
            format!(
                "The agent did not answer within {} seconds. Check the agent and try again.",
                timeout.as_secs()
            )
        } else {
            error(e)
        }
    };
    let response = client()?
        .post(format!("http://127.0.0.1:{port}/api"))
        .bearer_auth(key)
        .timeout(timeout)
        .json(body)
        .send()
        .map_err(describe)?;
    if !response.status().is_success() {
        return Err(format!("Agent returned {}", response.status()));
    }
    response.json().map_err(describe)
}
/// The device name a new setup starts with: this computer's name, so two Macs
/// (or PCs) on one Drive do not both start as "mac". The OS name otherwise.
fn default_device() -> String {
    let os = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    };
    let name = if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()
    } else if cfg!(target_os = "macos") {
        // The Bonjour name, e.g. "Budis-MacBook-Air", not the hostname DHCP may set.
        std::process::Command::new("/usr/sbin/scutil")
            .args(["--get", "LocalHostName"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        std::fs::read_to_string("/proc/sys/kernel/hostname").ok()
    };
    device_name(name.as_deref().unwrap_or(""), os)
}
/// `raw` as a device name the agent accepts: lowercase letters, digits, - and
/// _, at most 50 characters.
fn device_name(raw: &str, fallback: &str) -> String {
    let mut out = String::new();
    for c in raw.trim().trim_end_matches(".local").chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(50);
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        fallback.into()
    } else {
        out.into()
    }
}
#[tauri::command]
fn diagnostics(app: tauri::AppHandle, state: tauri::State<Shared>) -> Result<Value> {
    let s = state.lock().unwrap();
    let configured = settings()?;
    let config = std::fs::read(configured)
        .ok()
        .and_then(|v| serde_json::from_slice::<Config>(&v).ok());
    let fallback = default_device();
    let log: Vec<String> = s.log.lock().unwrap().iter().cloned().collect();
    Ok(
        json!({"config":config,"device":fallback,"signedIn":base()?.join("oauth.bin").is_file(),
        "available":agent().is_ok(),"starting":s.starting,"notice":s.notice,"restarts":s.restarts,
        "busy":s.busy,"port":s.running.as_ref().map(|r|r.port),"locked":s.locked,
        "startup":app.autolaunch().is_enabled().unwrap_or(false),"log":log}),
    )
}
#[tauri::command]
fn startup(app: tauri::AppHandle, enable: bool) -> Result<()> {
    if enable {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    }
    .map_err(error)
}
#[tauri::command]
async fn pick(app: tauri::AppHandle, client: bool, purpose: Option<String>) -> Option<PathBuf> {
    let mut dialog = app.dialog().file();
    if let Some(title) = match purpose.as_deref() {
        Some("share") => Some("Choose the folder to share"),
        Some("sync") => Some("Choose the folder to sync"),
        Some("source") => Some("Choose the folder to back up"),
        Some("restore") => Some("Choose where restored files go"),
        Some("kit") => Some("Choose a recovery kit (.jtkit)"),
        Some("kit_out") => Some("Choose where the recovered files go"),
        Some("tls_dir") => Some("Choose your mutual TLS identity folder"),
        _ if client => Some("Choose your Desktop OAuth client JSON"),
        _ => None,
    } {
        dialog = dialog.set_title(title);
    }
    let p = if client {
        dialog
            .add_filter("Google Desktop OAuth", &["json"])
            .blocking_pick_file()
    } else if purpose.as_deref() == Some("kit") {
        dialog
            .add_filter("Jalantol recovery kit", &["jtkit"])
            .blocking_pick_file()
    } else {
        dialog.blocking_pick_folder()
    }?;
    p.into_path().ok()
}
#[tauri::command]
async fn connect_google(state: tauri::State<'_, Shared>, path: PathBuf) -> Result<Value> {
    // The first sign-in creates this computer's vault key. Its recovery code is
    // offered right after, because the desktop never shows the agent's output.
    let first = !base()?.join("oauth.bin").is_file();
    let shared = state.inner().clone();
    let busy = claim(&shared, "Google sign-in", true)?;
    if !path.is_absolute()
        || !path.is_file()
        || path
            .extension()
            .is_none_or(|s| !s.eq_ignore_ascii_case("json"))
        || path.metadata().map_err(error)?.len() > 65536
    {
        return Err("Select a Desktop OAuth client JSON file.".into());
    }
    let client: Value =
        serde_json::from_reader(std::fs::File::open(&path).map_err(error)?.take(65537))
            .map_err(|_| "Invalid client JSON")?;
    if !client["installed"]["client_id"].is_string()
        || !client["installed"]["client_secret"].is_string()
    {
        return Err("Google Cloud must issue this client for a Desktop app.".into());
    }
    let mut cmd = agent()?;
    cmd.arg("login")
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let ok = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_helper(&shared, cmd, Duration::from_secs(600))
    })
    .await
    .map_err(error)??;
    if !ok.success() {
        return Err("Google sign-in failed or timed out. Check the Drive API, test user and operating system keyring.".into());
    }
    Ok(json!({"first":first}))
}
/// This computer's vault recovery code, after local sign-in (Windows Hello,
/// Touch ID or polkit). It reopens the catalog and sign-in if the keyring is lost.
#[tauri::command]
async fn recovery_code(state: tauri::State<'_, Shared>) -> Result<String> {
    let shared = state.inner().clone();
    let busy = claim(&shared, "recovery code", false)?;
    let mut cmd = agent()?;
    cmd.args(["unlock", "--show-recovery-code"]);
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_capture(&shared, cmd, None, Duration::from_secs(300))
    })
    .await
    .map_err(error)??;
    let code = o.out.trim();
    if !o.ok || code.is_empty() {
        return Err(o.failure("Authenticate locally to show the recovery code."));
    }
    Ok(code.to_owned())
}
fn key_name(name: &str) -> Result<&'static str> {
    match name {
        "backup" => Ok("backup"),
        "recovery" => Ok("recovery"),
        "pair" => Ok("pair"),
        _ => Err("Unknown key".into()),
    }
}
/// Which keys this computer has, and their fingerprints (never the keys).
#[tauri::command]
async fn keys_status(state: tauri::State<'_, Shared>) -> Result<String> {
    let shared = state.inner().clone();
    // Every helper claims the one helper slot, so none can replace another's.
    let busy = claim(&shared, "key check", false)?;
    let mut cmd = agent()?;
    cmd.args(["keys", "status"]);
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_capture(&shared, cmd, None, Duration::from_secs(120))
    })
    .await
    .map_err(error)??;
    if !o.ok {
        return Err(o.failure("Could not read the stored keys."));
    }
    Ok(o.out.trim().to_owned())
}
/// Seals a backup, recovery or pairing key in this computer's vault, after local sign-in.
#[tauri::command]
async fn store_key(
    state: tauri::State<'_, Shared>,
    name: String,
    value: String,
    replace: bool,
    peer: Option<String>,
) -> Result<String> {
    let name = key_name(&name)?;
    let peer = match peer.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) {
        Some(p) => {
            if name != "pair" {
                return Err("A peer name can only be given for a pairing key.".into());
            }
            if !valid_device_name(&p) {
                return Err(
                    "Use a short peer name with letters, digits, underscores or dashes (not starting with '-').".into(),
                );
            }
            Some(p)
        }
        None => None,
    };
    let clean: String = value
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    if clean.len() != 64 || !clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("A key is 64 hexadecimal characters, as drive keygen prints it.".into());
    }
    let shared = state.inner().clone();
    let busy = claim(&shared, "key storage", false)?;
    let mut cmd = agent()?;
    cmd.args(["keys", "set", name]);
    if let Some(p) = &peer {
        cmd.args(["--peer", p]);
    }
    if replace {
        cmd.arg("--replace");
    }
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_capture(&shared, cmd, Some(clean), Duration::from_secs(300))
    })
    .await
    .map_err(error)??;
    if !o.ok {
        return Err(o.failure("Authenticate locally to store the key."));
    }
    Ok(o.out.trim().to_owned())
}
/// Tailscale peers discovered via `jalantol devices --json` for autocomplete.
/// Returns an empty list gracefully when Tailscale is unavailable.
#[tauri::command]
async fn tailscale_devices() -> Vec<Value> {
    tauri::async_runtime::spawn_blocking(|| {
        let Ok(mut cmd) = executable() else {
            return vec![];
        };
        cmd.args(["devices", "--json"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let Ok(mut child) = cmd.spawn() else {
            return vec![];
        };
        job::assign(&child);
        // Drain stdout concurrently on a reader thread so a large peer list
        // never fills the OS pipe buffer and deadlocks `try_wait`.
        let reader = child.stdout.take().map(|stdout| {
            thread::spawn(move || {
                let mut out = String::new();
                let _ = stdout.take(128 * 1024).read_to_string(&mut out);
                out
            })
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        let ok = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
            }
        };
        let out = reader.and_then(|h| h.join().ok()).unwrap_or_default();
        if !ok {
            return vec![];
        }
        serde_json::from_str::<Vec<Value>>(&out).unwrap_or_default()
    })
    .await
    .unwrap_or_default()
}
/// Removes a stored backup, recovery or pairing key from this computer.
#[tauri::command]
async fn forget_key(
    state: tauri::State<'_, Shared>,
    name: String,
    peer: Option<String>,
) -> Result<String> {
    let name = key_name(&name)?;
    let peer = match peer.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) {
        Some(p) => {
            if name != "pair" {
                return Err("A peer name can only be given for a pairing key.".into());
            }
            if !valid_device_name(&p) {
                return Err(
                    "Use a short peer name with letters, digits, underscores or dashes (not starting with '-').".into(),
                );
            }
            Some(p)
        }
        None => None,
    };
    let shared = state.inner().clone();
    let busy = claim(&shared, "key removal", false)?;
    let mut cmd = agent()?;
    cmd.args(["keys", "forget", name]);
    if let Some(p) = &peer {
        cmd.args(["--peer", p]);
    }
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_capture(&shared, cmd, None, Duration::from_secs(300))
    })
    .await
    .map_err(error)??;
    if !o.ok {
        return Err(o.failure("Authenticate locally to remove the key."));
    }
    Ok(o.out.trim().to_owned())
}
/// A kit name as the agent writes them, never a path.
fn kit_name(file: &str) -> Result<()> {
    if file.starts_with("jalantol-")
        && file.ends_with(".jtkit")
        && file.len() <= 200
        && file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        Ok(())
    } else {
        Err("Invalid recovery kit name".into())
    }
}
/// Copies a kit the agent exported into the restore folder to a place the
/// person picks, such as a USB drive.
#[tauri::command]
async fn save_kit(
    app: tauri::AppHandle,
    state: tauri::State<'_, Shared>,
    file: String,
) -> Result<Option<String>> {
    kit_name(&file)?;
    let restore = state
        .lock()
        .unwrap()
        .config
        .as_ref()
        .map(|c| c.restore.clone())
        .ok_or("Start the Drive agent first.")?;
    let from = restore.join(&file);
    if !std::fs::symlink_metadata(&from).is_ok_and(|m| m.is_file()) {
        return Err("Recovery kit not found in the restore folder.".into());
    }
    let Some(to) = app
        .dialog()
        .file()
        .set_title("Save a copy of the recovery kit")
        .set_file_name(&file)
        .add_filter("Jalantol recovery kit", &["jtkit"])
        .blocking_save_file()
        .and_then(|p| p.into_path().ok())
    else {
        return Ok(None);
    };
    if to.canonicalize().ok() == from.canonicalize().ok() {
        return Err("Choose another place than the restore folder.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::copy(&from, &to).map_err(error)?;
        std::fs::File::open(&to)
            .and_then(|f| f.sync_all())
            .map_err(error)?;
        Ok::<_, String>(to.display().to_string())
    })
    .await
    .map_err(error)?
    .map(Some)
}
/// Keys typed into the restore form; empty ones fall back to stored keys.
fn with_keys(cmd: &mut Command, recovery: &str, backup: &str) {
    for (name, value) in [
        ("JALANTOL_RECOVERY_KEY", recovery.trim()),
        ("JALANTOL_BACKUP_KEY", backup.trim()),
    ] {
        if !value.is_empty() {
            cmd.env(name, value);
        }
    }
}
/// The snapshots in a recovery kit, read offline with the recovery key.
#[tauri::command]
async fn kit_summary(
    state: tauri::State<'_, Shared>,
    kit: PathBuf,
    recovery: String,
) -> Result<Value> {
    if !kit.is_absolute() || !kit.is_file() {
        return Err("Choose a recovery kit file.".into());
    }
    let shared = state.inner().clone();
    let busy = claim(&shared, "kit check", false)?;
    let mut cmd = agent()?;
    cmd.arg("unpack").arg(&kit).args(["--summary", "--json"]);
    with_keys(&mut cmd, &recovery, "");
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_capture(&shared, cmd, None, Duration::from_secs(600))
    })
    .await
    .map_err(error)??;
    if !o.ok {
        return Err(o.failure("Could not open the recovery kit. Check the recovery key."));
    }
    serde_json::from_str(o.out.trim()).map_err(|_| "Unexpected kit summary".into())
}
/// Restores one snapshot from a kit into a new folder inside `into`.
#[tauri::command]
async fn restore_from_kit(
    state: tauri::State<'_, Shared>,
    kit: PathBuf,
    into: PathBuf,
    snapshot: i64,
    recovery: String,
    backup: String,
) -> Result<Value> {
    if !kit.is_absolute() || !kit.is_file() || !into.is_absolute() || !into.is_dir() {
        return Err("Choose a recovery kit and an existing folder.".into());
    }
    if snapshot <= 0 {
        return Err("Choose a snapshot.".into());
    }
    // A new folder each time: restores never write into existing files.
    let output = (1..1000)
        .map(|n| {
            into.join(if n == 1 {
                format!("Restored snapshot {snapshot}")
            } else {
                format!("Restored snapshot {snapshot} ({n})")
            })
        })
        .find(|p| !p.exists())
        .ok_or("Too many restored folders here")?;
    let shared = state.inner().clone();
    let busy = claim(&shared, "restore", false)?;
    shared.lock().unwrap().cancelled = false;
    let mut cmd = agent()?;
    cmd.arg("restore-kit")
        .arg(&kit)
        .arg(&output)
        .arg("--snapshot")
        .arg(snapshot.to_string());
    with_keys(&mut cmd, &recovery, &backup);
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_capture(&shared, cmd, None, Duration::from_secs(48 * 3600))
    })
    .await
    .map_err(error)??;
    if std::mem::take(&mut state.lock().unwrap().cancelled) {
        if output.exists() {
            reveal(&output);
        }
        return Err(format!(
            "Restore stopped. Files restored so far are in {}.",
            output.display()
        ));
    }
    if !o.ok {
        return Err(o.failure("Restore failed. Check the keys and the Google account."));
    }
    reveal(&output);
    Ok(json!({"folder":output,"summary":o.out.trim()}))
}
/// The last progress line of the running restore, or nothing.
#[tauri::command]
fn restore_progress(state: tauri::State<'_, Shared>) -> String {
    let s = state.lock().unwrap();
    if s.busy == Some("restore") {
        s.progress.clone()
    } else {
        String::new()
    }
}
/// Stops the running restore. Files already verified stay where they are.
#[tauri::command]
fn cancel_restore(state: tauri::State<'_, Shared>) -> Result<()> {
    let mut s = state.lock().unwrap();
    if s.busy != Some("restore") {
        return Err("No restore is running.".into());
    }
    s.cancelled = true;
    if let Some(child) = s.helper.as_mut() {
        let _ = child.kill();
    }
    Ok(())
}
/// Devices whose newest recovery kit is kept on Drive.
#[tauri::command]
async fn drive_kits(state: tauri::State<'_, Shared>) -> Result<Value> {
    let shared = state.inner().clone();
    let busy = claim(&shared, "kit search", false)?;
    let mut cmd = agent()?;
    cmd.args(["fetch-kit", "--json"]);
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_capture(&shared, cmd, None, Duration::from_secs(300))
    })
    .await
    .map_err(error)??;
    if !o.ok {
        return Err(o.failure("Could not look for kits. Connect Google Drive in step 1 first."));
    }
    serde_json::from_str(o.out.trim()).map_err(|_| "Unexpected kit list".into())
}
/// Downloads a device's newest kit from Drive next to Jalantol's own data,
/// and returns where it is, for the restore form.
#[tauri::command]
async fn fetch_drive_kit(state: tauri::State<'_, Shared>, device: String) -> Result<String> {
    if device.is_empty()
        || device.len() > 50
        || !device
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("Invalid device name".into());
    }
    let folder = base()?.join("kits");
    std::fs::create_dir_all(&folder).map_err(error)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(error)?
        .as_secs();
    let output = folder.join(format!("jalantol-{device}-from-drive-{stamp}.jtkit"));
    let shared = state.inner().clone();
    let busy = claim(&shared, "kit download", false)?;
    let mut cmd = agent()?;
    cmd.args(["fetch-kit", "--device", &device]).arg(&output);
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_capture(&shared, cmd, None, Duration::from_secs(3600))
    })
    .await
    .map_err(error)??;
    if !o.ok {
        return Err(o.failure("Could not download the recovery kit."));
    }
    Ok(output.display().to_string())
}
/// Opens a folder in the file manager, best effort.
fn reveal(folder: &Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = Command::new(program)
        .arg(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}
#[tauri::command]
async fn start_drive(state: tauri::State<'_, Shared>, config: Config) -> Result<()> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || launch(&shared, config, true))
        .await
        .map_err(error)?
}
#[tauri::command]
async fn drive_request(state: tauri::State<'_, Shared>, body: Value) -> Result<Value> {
    let op = body["op"].as_str().ok_or("Invalid request")?.to_owned();
    let (port, owner) = {
        let mut s = state.lock().unwrap();
        if op == "lock" {
            s.locked = true;
            return Ok(json!({}));
        }
        if s.lock_now() {
            return Err("Desktop locked".into());
        }
        if op == "activity" {
            s.last_input = Some(Instant::now());
            return Ok(json!({}));
        }
        let r = s
            .running
            .as_mut()
            .ok_or("Agent unavailable. Check the desktop setup screen.")?;
        if r.child.try_wait().map_err(error)?.is_some() {
            return Err("Agent restarting".into());
        }
        (r.port, r.owner.clone())
    };
    if op == "login" {
        return Ok(json!({"session":"desktop"}));
    }
    if op == "events" {
        return Err("Use desktop refresh".into());
    }
    let timeout = timeout_for(&op);
    let result =
        tauri::async_runtime::spawn_blocking(move || request(port, &owner, &body, timeout))
            .await
            .map_err(error)??;
    if op == "overview"
        && let Some(minutes) = result["prefs"]["idle_minutes"].as_u64()
    {
        state.lock().unwrap().idle_seconds = minutes.clamp(1, 1440) * 60;
    }
    Ok(result)
}
#[tauri::command]
async fn unlock(state: tauri::State<'_, Shared>) -> Result<()> {
    let shared = state.inner().clone();
    let busy = claim(&shared, "unlock", false)?;
    let mut cmd = agent()?;
    cmd.arg("unlock")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let task = shared.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_helper(&task, cmd, Duration::from_secs(300))
    })
    .await
    .map_err(error)??;
    if !result.success() {
        return Err(
            "Authenticate locally with Windows Hello, macOS or polkit, and unlock the OS keyring."
                .into(),
        );
    }
    let mut s = shared.lock().unwrap();
    s.last_input = Some(Instant::now());
    s.locked = false;
    s.key_hidden = false;
    Ok(())
}

/// The running share, after noticing if it stopped on its own.
fn share_state(s: &mut Supervisor) -> Value {
    s.reap_share();
    let locked = s.lock_now() || s.key_hidden;
    let saved = share_settings()
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|v| serde_json::from_slice::<ShareOptions>(&v).ok());
    json!({"running":s.share.as_ref().map(|r| r.info(locked)),"starting":s.share_starting,
        "notice":s.share_notice,"saved":if locked { None } else { saved },"locked":locked,
        "windows":cfg!(windows),"available":executable().is_ok()})
}
#[tauri::command]
fn share_status(app: tauri::AppHandle, state: tauri::State<Shared>) -> Value {
    let mut v = share_state(&mut state.lock().unwrap());
    if let Some(obj) = v.as_object_mut() {
        obj.insert(
            "startup".into(),
            json!(app.autolaunch().is_enabled().unwrap_or(false)),
        );
    }
    v
}
/// Lists CLI background share services (`jalantol service list --json`) so the
/// Share page has a single source of truth without duplicating unit parsing.
#[tauri::command]
async fn cli_services(state: tauri::State<'_, Shared>) -> Result<Value> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if shared.lock().unwrap().lock_now() {
            return Ok(json!([]));
        }
        let out = executable()?
            .args(["service", "list", "--json"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .map_err(error)?;
        if !out.status.success() {
            return Ok(json!([]));
        }
        Ok(serde_json::from_slice(&out.stdout).unwrap_or_else(|_| json!([])))
    })
    .await
    .map_err(error)?
}
/// Uninstalls a named CLI background share service from the Share page.
#[tauri::command]
async fn stop_cli_service(state: tauri::State<'_, Shared>, name: String) -> Result<String> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "remove a background share service")?;
        if name.is_empty()
            || name.len() > 32
            || name.starts_with('-')
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err("Invalid service name.".into());
        }
        let out = executable()?
            .args(["service", "uninstall", "--name", &name])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(error)?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(err.trim().trim_start_matches("Error: ").to_owned());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    })
    .await
    .map_err(error)?
}
#[tauri::command]
async fn start_share(state: tauri::State<'_, Shared>, options: ShareOptions) -> Result<Value> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let log = {
            let mut s = shared.lock().unwrap();
            if s.quitting {
                return Err("Jalantol is closing.".into());
            }
            if s.lock_now() {
                return Err("Jalantol is locked. Unlock it to share a folder.".into());
            }
            if s.share.is_some() || s.share_starting {
                return Err("Stop the current share first.".into());
            }
            s.share_starting = true;
            s.share_notice.clear();
            s.log.clone()
        };
        let result = start_sharing(options.clone(), &log);
        let mut s = shared.lock().unwrap();
        s.share_starting = false;
        let sharing = result.inspect_err(|e| s.share_notice = e.clone())?;
        if s.quitting {
            return Err("Jalantol is closing.".into());
        }
        let info = sharing.info(false);
        s.share = Some(sharing);
        s.share_started();
        drop(s);
        // Remembered for next time; the key never is.
        if let Ok(path) = share_settings() {
            let _ = save(&path, &serde_json::to_vec(&options).unwrap_or_default());
        }
        Ok(info)
    })
    .await
    .map_err(error)?
}
/// Input on the share page keeps the desktop unlocked, as on the dashboard.
#[tauri::command]
fn share_activity(state: tauri::State<Shared>) {
    let mut s = state.lock().unwrap();
    if !s.lock_now() {
        s.last_input = Some(Instant::now());
    }
}
/// Stopping is always allowed, even while locked: it only takes access away.
#[tauri::command]
async fn stop_share(state: tauri::State<'_, Shared>) -> Result<()> {
    let sharing = state.lock().unwrap().share.take();
    // Open transfers get a few seconds to finish; stopping blocks, so not here.
    tauri::async_runtime::spawn_blocking(move || drop(sharing))
        .await
        .map_err(error)
}
/// The share to start again when the app starts, if the person asked for it.
fn resumed_share() -> Option<ShareOptions> {
    let options: ShareOptions =
        serde_json::from_slice(&std::fs::read(share_settings().ok()?).ok()?).ok()?;
    (options.resume && options.keep).then_some(options)
}

/// Starts the remembered share in the background. Its key stays hidden until
/// someone unlocks with this computer's sign-in.
fn resume_share(shared: Shared) {
    let Some(options) = resumed_share() else {
        return;
    };
    let log = {
        let mut s = shared.lock().unwrap();
        s.key_hidden = true;
        s.share_starting = true;
        s.log.clone()
    };
    thread::spawn(move || {
        let folder = options.folder.display().to_string();
        let result = start_sharing(options, &log);
        let mut s = shared.lock().unwrap();
        s.share_starting = false;
        match result {
            Ok(sharing) if !s.quitting => {
                s.share = Some(sharing);
                if s.idle_seconds == 0 {
                    s.idle_seconds = SHARE_IDLE_SECONDS;
                }
                record(&log, &format!("share: shared {folder} again at startup"));
            }
            Ok(_) => {}
            Err(e) => s.share_notice = format!("Could not share {folder} again: {e}"),
        }
    });
}

fn default_max_change() -> Option<u8> {
    Some(30)
}
fn default_interval() -> String {
    "1h".into()
}

/// A sync the sync page runs: `jalantol sync HOST FOLDER …`, remembered for
/// next time.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
struct SyncOptions {
    host: String,
    folder: PathBuf,
    /// "two-way", "get" (copy from the share) or "push" (send to it).
    mode: String,
    /// Two-way: deletions go to the other side's trash.
    #[serde(default)]
    delete: bool,
    /// One-way: replace files that differ.
    #[serde(default)]
    replace: bool,
    /// Ransomware/corruption guard percent for two-way or --replace (1..=100; None/0 disables).
    #[serde(default = "default_max_change")]
    max_change: Option<u8>,
    /// Background schedule interval: 15m, 30m, 1h, 6h or 1d.
    #[serde(default = "default_interval")]
    interval: String,
}
impl SyncOptions {
    fn schedule_interval(&self) -> Result<&'static str> {
        match self.interval.trim() {
            "" | "1h" => Ok("1h"),
            "15m" => Ok("15m"),
            "30m" => Ok("30m"),
            "6h" => Ok("6h"),
            "1d" => Ok("1d"),
            _ => Err("Choose a schedule interval of 15m, 30m, 1h, 6h or 1d.".into()),
        }
    }
    /// The share as `jalantol` takes it: a Tailscale name or address, and an
    /// optional port. Nothing that could read as an option or a path.
    fn host(&self) -> Result<String> {
        let host = self.host.trim();
        let (name, port) = match host.rsplit_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (host, None),
        };
        let name_ok = !name.is_empty()
            && name.len() <= 253
            && name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c));
        let port_ok = port.is_none_or(|p| p.parse::<u16>().is_ok_and(|p| p > 0));
        if !(name_ok && port_ok) {
            return Err(
                "Enter the share's Tailscale name or 100.x address, with :port if it is not 7433."
                    .into(),
            );
        }
        Ok(host.to_owned())
    }
    fn args(&self) -> Result<Vec<std::ffi::OsString>> {
        if !self.folder.is_absolute() {
            return Err("Choose a local folder.".into());
        }
        if self.mode == "push" && !self.folder.is_dir() {
            return Err("Choose an existing folder to send.".into());
        }
        let mut args: Vec<std::ffi::OsString> = vec![
            "sync".into(),
            self.host()?.into(),
            self.folder.clone().into(),
        ];
        match self.mode.as_str() {
            "two-way" => {
                args.push("--two-way".into());
                if self.delete {
                    args.push("--delete".into());
                }
            }
            "get" | "push" => {
                if self.mode == "push" {
                    args.push("--push".into());
                }
                if self.replace {
                    args.push("--replace".into());
                }
            }
            _ => return Err("Choose how to sync.".into()),
        }
        // A changed folder that looks like ransomware is not spread unless turned off.
        if (self.mode == "two-way" || self.replace)
            && let Some(limit) = self.max_change.filter(|&n| (1..=100).contains(&n))
        {
            args.push(format!("--max-change={limit}").into());
        }
        Ok(args)
    }
}
fn sync_settings() -> Result<PathBuf> {
    Ok(base()?.join("sync.json"))
}
/// The paths a two-way run left in conflict, from its `CONFLICT  path  (…)` lines.
fn conflicts(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| l.strip_prefix("CONFLICT  "))
        .filter(|rest| rest.ends_with("(both versions kept)"))
        .filter_map(|rest| rest.rsplit_once("  (").map(|(path, _)| path.to_owned()))
        .collect()
}
#[tauri::command]
fn sync_status(state: tauri::State<Shared>) -> Value {
    let mut s = state.lock().unwrap();
    let locked = s.lock_now();
    let saved: Option<SyncOptions> = sync_settings()
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok());
    let running = s.sync_starting
        || s.sync
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
    json!({"saved": if locked { None } else { saved }, "locked": locked,
        "available": executable().is_ok(), "running": running,
        "progress": s.sync_progress, "last": if locked { None } else { s.sync_last.clone() }})
}
fn unlocked(shared: &Shared, what: &str) -> Result<()> {
    if shared.lock().unwrap().lock_now() {
        return Err(format!("Jalantol is locked. Unlock it to {what}."));
    }
    Ok(())
}
/// Runs `cmd` as the sync page's sync: one at a time, apart from the other
/// helpers, with each output line as progress, stopped by `cancel_sync` or
/// by quitting. Keeps the first MiB of each stream.
fn run_tracked_sync(shared: &Shared, mut cmd: Command) -> Result<Output> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    {
        let mut s = shared.lock().unwrap();
        if s.quitting {
            return Err("Jalantol is closing.".into());
        }
        if s.sync_starting
            || s.sync
                .as_mut()
                .is_some_and(|c| matches!(c.try_wait(), Ok(None)))
        {
            return Err("A sync is already running.".into());
        }
        s.sync_starting = true;
        s.sync_progress.clear();
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            shared.lock().unwrap().sync_starting = false;
            return Err(error(e));
        }
    };
    job::assign(&child);
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        let shared = shared.clone();
        thread::spawn(move || {
            let mut kept = Vec::new();
            let Some(pipe) = pipe else {
                return String::new();
            };
            let mut lines = std::io::BufReader::new(pipe);
            let mut line = Vec::new();
            while lines.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                let text = String::from_utf8_lossy(&line).trim().to_owned();
                if !text.is_empty() {
                    shared.lock().unwrap().sync_progress = text.chars().take(300).collect();
                }
                if kept.len() < 1 << 20 {
                    kept.extend_from_slice(&line[..line.len().min((1 << 20) - kept.len())]);
                }
                line.clear();
            }
            String::from_utf8_lossy(&kept).into_owned()
        })
    };
    let out = read(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err = read(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    {
        let mut s = shared.lock().unwrap();
        s.sync = Some(child);
        s.sync_starting = false;
    }
    let status = loop {
        {
            let mut s = shared.lock().unwrap();
            let Some(child) = s.sync.as_mut() else {
                break None;
            };
            if let Some(status) = child.try_wait().map_err(error)? {
                s.sync = None;
                break Some(status);
            }
        }
        thread::sleep(Duration::from_millis(200));
    };
    let (out, err) = (
        out.join().unwrap_or_default(),
        err.join().unwrap_or_default(),
    );
    match status {
        Some(status) => Ok(Output {
            ok: status.success(),
            code: status.code(),
            out,
            err,
        }),
        None => {
            Err("Sync stopped. What it finished is kept; the next sync goes on from there.".into())
        }
    }
}
/// Runs one sync, or its plan with `dry`. `keep` ("local" or "remote") with
/// `path` settles that conflict with one side's version.
#[tauri::command]
async fn run_sync(
    state: tauri::State<'_, Shared>,
    options: SyncOptions,
    dry: bool,
    keep: Option<String>,
    path: Option<String>,
) -> Result<Value> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "sync")?;
        let mut cmd = executable()?;
        cmd.args(options.args()?);
        if dry {
            cmd.arg("--dry-run");
        }
        match (keep.as_deref(), path) {
            (None, None) => {}
            (Some(side @ ("local" | "remote")), Some(path))
                if options.mode == "two-way" && !path.is_empty() && !path.starts_with('-') =>
            {
                cmd.arg(format!("--keep-{side}")).arg(path);
            }
            _ => return Err("Choose a version to keep.".into()),
        }
        if let Ok(path) = sync_settings() {
            let _ = save(&path, &serde_json::to_vec(&options).unwrap_or_default());
        }
        let result = run_tracked_sync(&shared, cmd)?;
        let value = json!({"ok": result.ok, "code": result.code, "out": result.out, "err": result.err,
            "conflicts": conflicts(&result.out), "dry": dry});
        shared.lock().unwrap().sync_last = Some(value.clone());
        Ok(value)
    })
    .await
    .map_err(error)?
}
/// Stops the running sync. Finished files stay; the next sync continues.
#[tauri::command]
fn cancel_sync(state: tauri::State<Shared>) {
    if let Some(mut child) = state.lock().unwrap().sync.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}
/// Whether this computer has a key for the share, as `jalantol key status`
/// says it (with its fingerprint, never the key).
#[tauri::command]
async fn sync_key_status(host: String) -> Result<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let options = SyncOptions {
            host,
            folder: PathBuf::new(),
            mode: String::new(),
            delete: false,
            replace: false,
            max_change: default_max_change(),
            interval: default_interval(),
        };
        let host = options.host()?;
        let out = executable()?
            .args(["key", "status", &host])
            .output()
            .map_err(error)?;
        let text = String::from_utf8_lossy(if out.status.success() {
            &out.stdout
        } else {
            &out.stderr
        });
        Ok(text
            .lines()
            .next()
            .unwrap_or_default()
            .trim_start_matches("Error: ")
            .to_owned())
    })
    .await
    .map_err(error)?
}
/// Checks a share's key against it and keeps it in this computer's
/// credential store, for this page and for scheduled syncs.
#[tauri::command]
async fn save_sync_key(
    state: tauri::State<'_, Shared>,
    host: String,
    key: String,
) -> Result<String> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "save a key")?;
        let options = SyncOptions {
            host,
            folder: PathBuf::new(),
            mode: String::new(),
            delete: false,
            replace: false,
            max_change: default_max_change(),
            interval: default_interval(),
        };
        let host = options.host()?;
        let key = key.trim().to_owned();
        if key.is_empty() || key.contains(char::is_whitespace) {
            return Err("Paste the access key the share shows.".into());
        }
        let mut cmd = executable()?;
        cmd.args(["key", "save", &host]);
        let _busy = claim(&shared, "key check", false)?;
        let result = run_capture(&shared, cmd, Some(key), Duration::from_secs(60))?;
        if !result.ok {
            return Err(result.failure("The key could not be checked or saved."));
        }
        Ok(result.out.lines().next().unwrap_or("Key saved.").to_owned())
    })
    .await
    .map_err(error)?
}
/// Turns the hourly background sync of these options on or off, or reads
/// its state (`action` "on", "off" or "status").
#[tauri::command]
async fn sync_schedule(
    state: tauri::State<'_, Shared>,
    options: SyncOptions,
    action: String,
) -> Result<String> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "change the schedule")?;
        let mut cmd = executable()?;
        // The scheduled run adds its own logging and time limit.
        cmd.args(options.args()?);
        match action.as_str() {
            "on" => cmd.args(["--schedule", options.schedule_interval()?]),
            "off" => cmd.arg("--unschedule"),
            "status" => cmd.arg("--schedule-status"),
            _ => return Err("Unknown schedule action.".into()),
        };
        let out = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(error)?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let line = err
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("The schedule could not be changed.");
            return Err(line.trim().trim_start_matches("Error: ").to_owned());
        }
        if action != "status"
            && let Ok(path) = sync_settings()
        {
            let _ = save(&path, &serde_json::to_vec(&options).unwrap_or_default());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    })
    .await
    .map_err(error)?
}

/// Reads the last lines of the scheduled sync's log file for these options.
#[tauri::command]
async fn sync_log(state: tauri::State<'_, Shared>, options: SyncOptions) -> Result<String> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "view the sync log")?;
        let mut cmd = executable()?;
        cmd.args(options.args()?).arg("--schedule-status");
        let out = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(error)?;
        let text = String::from_utf8_lossy(&out.stdout);
        let log_path = text
            .lines()
            .find_map(|l| l.strip_prefix("Log: "))
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .ok_or("No scheduled sync log found for this share and folder.")?;
        let raw = std::fs::read(log_path)
            .map_err(|_| "No sync log entries yet. Wait for the first scheduled run.")?;
        let tail = if raw.len() > 65_536 {
            &raw[raw.len() - 65_536..]
        } else {
            &raw[..]
        };
        let content = String::from_utf8_lossy(tail);
        let lines: Vec<&str> = content.lines().collect();
        let start = lines.len().saturating_sub(100);
        Ok(lines[start..].join("\n"))
    })
    .await
    .map_err(error)?
}

/// Lists files currently in FOLDER's `.jalantol-trash`.
#[tauri::command]
async fn sync_trash_list(state: tauri::State<'_, Shared>, folder: PathBuf) -> Result<String> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "check trash")?;
        if !folder.is_absolute() || !folder.is_dir() {
            return Err("Choose an existing local folder.".into());
        }
        let out = executable()?
            .args(["trash", "list"])
            .arg(&folder)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(error)?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(err.trim().trim_start_matches("Error: ").to_owned());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    })
    .await
    .map_err(error)?
}

/// Restores one deleted file or an entire day (`day = YYYY-MM-DD`) from
/// FOLDER's `.jalantol-trash`.
#[tauri::command]
async fn sync_trash_restore(
    state: tauri::State<'_, Shared>,
    folder: PathBuf,
    path: Option<String>,
    day: Option<String>,
) -> Result<String> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "restore from trash")?;
        if !folder.is_absolute() || !folder.is_dir() {
            return Err("Choose an existing local folder.".into());
        }
        let mut cmd = executable()?;
        cmd.args(["trash", "restore"]).arg(&folder);
        if let Some(d) = day {
            let d = d.trim();
            let b = d.as_bytes();
            if b.len() != 10
                || b[4] != b'-'
                || b[7] != b'-'
                || !b
                    .iter()
                    .enumerate()
                    .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
            {
                return Err("Choose a valid trash day (YYYY-MM-DD).".into());
            }
            cmd.args(["--day", d]);
        } else if let Some(p) = path {
            let p = p.trim();
            if p.is_empty() || p.starts_with('-') {
                return Err("Choose a file path to restore.".into());
            }
            cmd.arg(p);
        } else {
            return Err("Choose a file path or trash day to restore.".into());
        }
        let out = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(error)?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(err.trim().trim_start_matches("Error: ").to_owned());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    })
    .await
    .map_err(error)?
}

/// Opens the running share in the default browser. Only that address, never
/// one from the page.
#[tauri::command]
fn open_share(state: tauri::State<Shared>) -> Result<()> {
    let url = {
        let mut s = state.lock().unwrap();
        if s.lock_now() {
            return Err("Jalantol is locked. Unlock it first.".into());
        }
        s.share
            .as_ref()
            .map(|r| r.url.clone())
            .ok_or("No folder is shared.")?
    };
    if !url.starts_with("http://") || url.contains(['"', ' ', '&', '^', '|', '<', '>']) {
        return Err("Unexpected share address.".into());
    }
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", &url]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(&url);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(&url);
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(error)
}

fn show(handle: &tauri::AppHandle) {
    if let Some(win) = handle.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}
fn hidden(handle: &tauri::AppHandle) -> bool {
    handle
        .get_webview_window("main")
        .is_none_or(|w| !w.is_visible().unwrap_or(true) || w.is_minimized().unwrap_or(false))
}

/// Shows the running share in the tray, where it stays visible with the
/// window closed, and offers to stop it.
fn share_item(item: &MenuItem<tauri::Wry>, s: &Supervisor) {
    let (text, enabled) = match &s.share {
        Some(r) => (r.label(), true),
        None if s.share_starting => ("Starting share…".into(), false),
        None => ("Not sharing a folder".into(), false),
    };
    if item.text().ok().as_deref() != Some(text.as_str()) {
        let _ = item.set_text(text);
    }
    let _ = item.set_enabled(enabled);
}
/// Counts active Drive alerts (held uploads, Drive health/OAuth errors,
/// outside deletions/invalid copies, and failing schedules) from an
/// `op: "status"` payload so the system tray surfaces them even when the
/// dashboard window is closed.
fn drive_alerts(v: &Value) -> usize {
    let info = &v["info"];
    let held = info["held"].as_array().map_or(0, Vec::len);
    let health = usize::from(!info["health"].as_str().unwrap_or_default().is_empty());
    let damaged = usize::from(
        info["trashed"].as_u64().unwrap_or(0) > 0
            || info["deleted"].as_u64().unwrap_or(0) > 0
            || info["invalid"].as_u64().unwrap_or(0) > 0,
    );
    let held_list = info["held"].as_array();
    let failing = v["schedules"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|s| {
                    !s["error"].as_str().unwrap_or_default().is_empty()
                        && !held_list.is_some_and(|h| {
                            h.iter()
                                .any(|x| x["source"] == s["source"] && x["dest"] == s["dest"])
                        })
                })
                .count()
        })
        .unwrap_or(0);
    held + health + damaged + failing
}

fn monitor(
    app: tauri::AppHandle,
    state: Shared,
    tray: Option<tauri::tray::TrayIcon<tauri::Wry>>,
    open: MenuItem<tauri::Wry>,
    label: MenuItem<tauri::Wry>,
    share: MenuItem<tauri::Wry>,
) {
    let mut probed: Option<Instant> = None;
    let mut last_tip = String::from("Jalantol Drive");
    let mut set_tip = |tip: &str| {
        if last_tip != tip {
            if let Some(t) = &tray {
                let _ = t.set_tooltip(Some(tip));
            }
            last_tip.clear();
            last_tip.push_str(tip);
        }
    };
    loop {
        thread::sleep(POLL);
        let (restart, probe) = {
            let mut s = state.lock().unwrap();
            if s.quitting {
                return;
            }
            s.reap_share();
            share_item(&share, &s);
            if s.running
                .as_mut()
                .is_some_and(|r| r.child.try_wait().ok().flatten().is_some())
            {
                s.running.take();
                s.healthy_since = None;
                s.notice = "Agent stopped. Retrying connection.".into();
            }
            if s.restarts > 0
                && s.running.is_some()
                && s.healthy_since
                    .is_some_and(|t| t.elapsed() >= HEALTHY_RESET)
            {
                s.restarts = 0;
            }
            let idle = s.running.is_none() && !s.starting && s.busy.is_none();
            let restart = if idle && s.config.is_some() && s.restarts < MAX_RESTARTS {
                s.restarts += 1;
                s.config.clone()
            } else {
                if idle && s.config.is_some() && !s.notice.starts_with("Agent stopped repeatedly") {
                    // Keep the last start error: it usually explains the crashes.
                    s.notice = format!(
                        "Agent stopped repeatedly. Open setup to start it again. {}",
                        s.notice
                    )
                    .trim_end()
                    .into();
                }
                None
            };
            let probe = s
                .running
                .as_ref()
                .zip(s.config.as_ref())
                .map(|(r, c)| (r.port, r.owner.clone(), c.device.clone()));
            (restart, probe)
        };
        if let Some(cfg) = restart {
            let _ = label.set_text("Restarting agent…");
            let _ = launch(&state, cfg, false);
            continue;
        }
        if let Some((port, key, device)) = probe {
            // The tray label is the only reader while the window is hidden.
            if hidden(&app) && probed.is_some_and(|t| t.elapsed() < HIDDEN_POLL) {
                continue;
            }
            probed = Some(Instant::now());
            let body = json!({"op":"status","device":device});
            match request(port, &key, &body, Duration::from_secs(5)) {
                Ok(v) => {
                    let alerts = drive_alerts(&v);
                    let base = format!(
                        "{} pending · {:.1} MB left · port {port}",
                        v["count"].as_u64().unwrap_or(0),
                        v["info"]["remaining"].as_u64().unwrap_or(0) as f64 / 1e6
                    );
                    let msg = if alerts > 0 {
                        format!(
                            "{alerts} {} · {base}",
                            if alerts == 1 { "alert" } else { "alerts" }
                        )
                    } else {
                        base
                    };
                    let _ = label.set_text(msg);
                    let open_text = if alerts > 0 {
                        format!(
                            "Open Jalantol ({alerts} {})",
                            if alerts == 1 { "alert" } else { "alerts" }
                        )
                    } else {
                        "Open Jalantol".into()
                    };
                    if open.text().ok().as_deref() != Some(open_text.as_str()) {
                        let _ = open.set_text(open_text);
                    }
                    let tip = if alerts > 0 {
                        format!(
                            "Jalantol Drive · {alerts} {}",
                            if alerts == 1 { "alert" } else { "alerts" }
                        )
                    } else {
                        "Jalantol Drive".into()
                    };
                    set_tip(&tip);
                }
                Err(_) => {
                    // Keep the previous alert badge & tooltip across transient timeouts.
                    let _ = label.set_text("Checking connection…");
                }
            }
        } else {
            let _ = label.set_text("Open setup to connect");
            if open.text().ok().as_deref() != Some("Open Jalantol") {
                let _ = open.set_text("Open Jalantol");
            }
            set_tip("Jalantol Drive");
        }
    }
}

/// Stops helpers immediately and gives the agent a clean shutdown.
fn shutdown(state: &Shared) {
    let (running, helper, share) = {
        let mut s = state.lock().unwrap();
        s.quitting = true;
        (
            s.running.take(),
            [s.helper.take(), s.sync.take()],
            s.share.take(),
        )
    };
    // The share and the agent each get their grace period at the same time.
    let share = thread::spawn(move || drop(share));
    // A stopped sync keeps what it finished; the rest resumes next time.
    for mut child in helper.into_iter().flatten() {
        let _ = child.kill();
        let _ = child.wait();
    }
    drop(running);
    let _ = share.join();
}

/// Hidden Task Scheduler runner on Windows (`jalantol-desktop.exe --run-hidden
/// sync ...`): runs `jalantol.exe` with `CREATE_NO_WINDOW` and exits with its
/// exact exit code so Task Scheduler sees real failures instead of conhost's 0.
#[cfg(windows)]
fn run_hidden_agent(args: &[std::ffi::OsString]) -> i32 {
    if args.first().is_none_or(|a| a != "sync") {
        return 2;
    }
    let Ok(mut cmd) = executable() else {
        return 1;
    };
    let Ok(mut child) = cmd
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return 1;
    };
    // Assign to the kill-on-close Job Object so ending the Task Scheduler task
    // never orphans `jalantol.exe`.
    job::assign(&child);
    child.wait().ok().and_then(|s| s.code()).unwrap_or(1)
}

fn main() {
    #[cfg(windows)]
    {
        let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
        if args.get(1).is_some_and(|a| a == "--run-hidden") {
            std::process::exit(run_hidden_agent(&args[2..]));
        }
    }
    // WebKitGTK's DMA-BUF renderer can leave the window blank on NVIDIA's driver
    // ("Failed to create GBM buffer"). An existing setting wins.
    #[cfg(target_os = "linux")]
    if std::path::Path::new("/proc/driver/nvidia").exists()
        && std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none()
    {
        // SAFETY: first thing in main, before any other thread exists.
        unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
    }
    // Build the shared client before the async runtime exists.
    let _ = client();
    let state = Shared::default();
    let shared = state.clone();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg("--startup")
                .build(),
        )
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            diagnostics,
            startup,
            pick,
            connect_google,
            recovery_code,
            keys_status,
            store_key,
            forget_key,
            tailscale_devices,
            save_kit,
            kit_summary,
            restore_from_kit,
            restore_progress,
            cancel_restore,
            drive_kits,
            fetch_drive_kit,
            start_drive,
            drive_request,
            unlock,
            share_activity,
            share_status,
            cli_services,
            stop_cli_service,
            start_share,
            stop_share,
            open_share,
            sync_status,
            run_sync,
            cancel_sync,
            sync_key_status,
            save_sync_key,
            sync_schedule,
            sync_log,
            sync_trash_list,
            sync_trash_restore
        ])
        .setup(move |app| {
            // A login item keeps the path the app had when it was turned on,
            // so after an update moved the app (0.8.4 and earlier ran from
            // the folder, later ones from Jalantol.app) it would keep starting
            // the old copy. Point it at this one. Not for development builds.
            if cfg!(not(debug_assertions)) && app.autolaunch().is_enabled().unwrap_or(false) {
                let _ = app.autolaunch().enable();
            }
            // "Share this folder again when Jalantol starts".
            resume_share(app.state::<Shared>().inner().clone());
            let show_item = MenuItem::with_id(app, "show", "Open Jalantol", true, None::<&str>)?;
            let progress =
                MenuItem::with_id(app, "progress", "Checking connection…", false, None::<&str>)?;
            let sharing =
                MenuItem::with_id(app, "share", "Not sharing a folder", false, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit and stop agent", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &progress, &sharing, &quit])?;
            let tray = TrayIconBuilder::new()
                .icon(tauri::image::Image::from_bytes(include_bytes!(
                    "../icons/icon.png"
                ))?)
                .menu(&menu)
                .tooltip("Jalantol Drive")
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show" => show(app),
                    "share" => {
                        let state = app.state::<Shared>().inner().clone();
                        let app = app.clone();
                        // The question and the wait for open transfers both
                        // block, so not on the UI thread.
                        thread::spawn(move || {
                            let asked = state.lock().unwrap().share.as_ref().map(|r| (r.child.id(), r.name()));
                            let Some((id, name)) = asked else {
                                return;
                            };
                            let stop = app
                                .dialog()
                                .message(format!(
                                    "Stop sharing {name}? Everyone using it loses access, and the next share gets a new key."
                                ))
                                .title("Stop sharing")
                                .kind(MessageDialogKind::Warning)
                                .buttons(MessageDialogButtons::OkCancelCustom(
                                    "Stop sharing".into(),
                                    "Keep sharing".into(),
                                ))
                                .blocking_show();
                            if stop {
                                // Only the share the question named; taken
                                // first, so the lock is free while it stops.
                                let share = {
                                    let mut s = state.lock().unwrap();
                                    s.share
                                        .take_if(|r| r.child.id() == id)
                                };
                                drop(share);
                            }
                        });
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app);
            let tray_icon = tray.ok();
            if tray_icon.is_some()
                && let Some(w) = app.get_webview_window("main")
            {
                let win = w.clone();
                w.on_window_event(move |e| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                        api.prevent_close();
                        let _ = win.hide();
                    }
                });
            }
            let handle = app.handle().clone();
            thread::spawn(move || monitor(handle, shared, tray_icon, show_item, progress, sharing));
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Jalantol could not open");
    app.run(|app, event| {
        if let tauri::RunEvent::Exit = event {
            shutdown(app.state::<Shared>().inner());
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_names_come_from_the_computer_name() {
        assert_eq!(device_name("Budis-MacBook-Air", "mac"), "budis-macbook-air");
        assert_eq!(
            device_name("DESKTOP-4F2K9QH\n", "windows"),
            "desktop-4f2k9qh"
        );
        assert_eq!(device_name("studio mac.local", "mac"), "studio-mac");
        assert_eq!(device_name("--", "linux"), "linux");
        assert_eq!(device_name("", "mac"), "mac");
        assert_eq!(device_name(&"a".repeat(80), "mac").len(), 50);
    }
    #[test]
    fn rejects_nested_folders_and_bad_device_names() {
        let base = std::env::current_dir().unwrap();
        let mut cfg = Config {
            source: base.join("src"),
            restore: base.clone(),
            device: "windows".into(),
            encrypt: false,
            peers: vec![],
            tls_dir: None,
            individual_keys: false,
        };
        assert!(cfg.check().is_err());
        cfg.restore = base.join("icons");
        assert!(cfg.check().is_ok());
        cfg.device = "../other".into();
        assert!(cfg.check().is_err());
    }
    #[test]
    fn reads_quickly_and_waits_only_for_long_operations() {
        for op in [
            "status",
            "overview",
            "inventory",
            "pause",
            "thumb",
            "anything",
        ] {
            assert_eq!(timeout_for(op), SHORT_TIMEOUT, "{op}");
        }
        for op in [
            "restore", "verify", "kit", "preview", "queue", "settings", "scrub",
        ] {
            assert_eq!(timeout_for(op), LONG_TIMEOUT, "{op}");
        }
    }
    #[test]
    fn diagnostics_log_is_bounded_and_redacted() {
        let log = Log::default();
        for i in 0..LOG_LINES + 50 {
            record(&log, &format!("line {i}"));
        }
        record(&log, &format!("key {} end", "a1".repeat(32)));
        record(&log, &"x".repeat(10_000));
        let log = log.lock().unwrap();
        assert_eq!(log.len(), LOG_LINES);
        assert_eq!(log[log.len() - 2], "key [redacted] end");
        assert_eq!(log.back().unwrap().len(), 500);
        assert_eq!(log.front().unwrap(), "line 52");
        assert_eq!(redact("id 42 · beef"), "id 42 · beef");
    }
    #[test]
    fn splits_long_and_invalid_lines_without_stopping() {
        let mut input = b"first\r\n\xff\xfebad\n".to_vec();
        input.extend(std::iter::repeat_n(b'y', MAX_LINE + 10));
        input.extend(b"\nlast");
        let mut lines = vec![];
        each_line(&input[..], |l| lines.push(l));
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0], "first");
        assert!(lines[1].ends_with("bad"));
        assert_eq!(lines[2].len(), MAX_LINE);
        assert_eq!(lines[3], "y".repeat(10));
        assert_eq!(lines[4], "last");
    }
    #[test]
    fn sync_options_become_safe_arguments() {
        // Any existing absolute folder.
        let folder = std::env::temp_dir().canonicalize().unwrap();
        let options = |host: &str, mode: &str, delete: bool, replace: bool| SyncOptions {
            host: host.into(),
            folder: folder.clone(),
            mode: mode.into(),
            delete,
            replace,
            max_change: default_max_change(),
            interval: default_interval(),
        };
        let words = |o: SyncOptions| -> Vec<String> {
            o.args()
                .unwrap()
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let path = folder.to_string_lossy().into_owned();
        assert_eq!(
            words(options("100.64.0.10", "two-way", true, true)),
            [
                "sync",
                "100.64.0.10",
                &path,
                "--two-way",
                "--delete",
                "--max-change=30"
            ]
        );
        assert_eq!(
            words(options("kantor-pc:7434", "push", true, false)),
            ["sync", "kantor-pc:7434", &path, "--push"]
        );
        assert_eq!(
            words(options(" studio ", "get", false, true)),
            ["sync", "studio", &path, "--replace", "--max-change=30"]
        );
        assert_eq!(
            words(SyncOptions {
                max_change: Some(50),
                ..options("studio", "get", false, true)
            }),
            ["sync", "studio", &path, "--replace", "--max-change=50"]
        );
        assert_eq!(
            words(SyncOptions {
                max_change: None,
                ..options("studio", "get", false, true)
            }),
            ["sync", "studio", &path, "--replace"]
        );
        assert_eq!(
            options("studio", "get", false, false)
                .schedule_interval()
                .unwrap(),
            "1h"
        );
        assert_eq!(
            SyncOptions {
                interval: "15m".into(),
                ..options("studio", "get", false, false)
            }
            .schedule_interval()
            .unwrap(),
            "15m"
        );
        assert!(
            SyncOptions {
                interval: "2m".into(),
                ..options("studio", "get", false, false)
            }
            .schedule_interval()
            .is_err()
        );
        for bad in [
            "",
            "-x",
            "--help",
            "a b",
            "host:0",
            "host:99999",
            "../etc",
            "h;rm",
        ] {
            assert!(options(bad, "get", false, false).args().is_err(), "{bad}");
        }
        assert!(options("h", "mirror", false, false).args().is_err());
        let relative = SyncOptions {
            folder: "rel".into(),
            ..options("h", "get", false, false)
        };
        assert!(relative.args().is_err());
    }
    #[test]
    fn a_share_started_at_startup_hides_only_its_key() {
        let mut s = Supervisor {
            key_hidden: true,
            ..Supervisor::default()
        };
        assert_eq!(share_state(&mut s)["locked"], true);
        // The rest of the app (Drive, sync) is not locked.
        assert!(!s.lock_now());
        s.key_hidden = false;
        assert_eq!(share_state(&mut s)["locked"], false);
    }
    #[test]
    fn conflicts_are_read_from_the_sync_output() {
        let out = "[2026-12-25 10:00:00] Sync started\nGET  a.txt\nCONFLICT  notes/plan  (2).md  (both versions kept)\nCONFLICT  Foto.jpg  (name differs only by case or Unicode form)\nSync: 0 sent, 1 received, 2 conflicts\n";
        assert_eq!(conflicts(out), ["notes/plan  (2).md"]);
    }
    #[test]
    fn reads_the_share_banner() {
        let mut banner = Banner::default();
        for line in [
            "Jalantol  |  read + write",
            "Folder: \\\\?\\D:\\Berbagi",
            "Open: http://100.64.0.10:7433/",
        ] {
            assert!(!banner.read(line));
        }
        assert!(!banner.read("Press Ctrl+C to stop."), "no key yet");
        assert!(!banner.read("Access key: 0123456789abcdef0123456789abcdef0123456789abcdef"));
        assert!(banner.read("Press Ctrl+C to stop."));
        assert_eq!(banner.url, "http://100.64.0.10:7433/");
        assert_eq!(banner.key.len(), 48);
        // A kept key is filled in by the app; the share prints only a fingerprint.
        let mut kept = Banner {
            key: "kept".into(),
            ..Banner::default()
        };
        kept.read("Open: http://100.64.0.10:7433/");
        kept.read("Access key: set by JALANTOL_TOKEN (fingerprint 0a1b2c3d4e5f)");
        assert!(kept.read("Press Ctrl+C to stop."));
        assert_eq!(kept.key, "kept");
    }
    #[test]
    fn shares_only_ordinary_folders() {
        let base = std::env::current_dir().unwrap();
        let share = |folder: PathBuf| ShareOptions {
            folder,
            write: false,
            tailscale: false,
            keep: false,
            resume: false,
        };
        assert!(share(base.join("src")).check().is_ok());
        assert!(share(PathBuf::from("src")).check().is_err(), "relative");
        assert!(share(base.join("missing")).check().is_err());
        let root = base.ancestors().last().unwrap().to_path_buf();
        assert!(share(root).check().is_err(), "an entire drive");
        let saved: ShareOptions = serde_json::from_str(r#"{"folder":"/x"}"#).unwrap();
        assert!(!saved.write && !saved.tailscale);
    }
    /// The newest `jalantol` built by this workspace that knows desktop
    /// shares: CI builds release first, and an older build lacks the flag.
    fn built_agent() -> Option<PathBuf> {
        let name = if cfg!(windows) {
            "jalantol.exe"
        } else {
            "jalantol"
        };
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target");
        ["release", "debug"]
            .iter()
            .map(|p| root.join(p).join(name))
            .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
            .filter(|(_, p)| {
                // An unknown flag fails before --help is reached.
                Command::new(p)
                    .args(["serve", "--desktop-child", "--help"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success())
            })
            .max()
            .map(|(_, p)| p)
    }
    /// A scratch folder removed however the test ends.
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn a_kept_share_does_not_move_off_its_port() {
        let scratch =
            Scratch(std::env::temp_dir().join(format!("jalantol-keep-{}", std::process::id())));
        std::fs::create_dir_all(&scratch.0).unwrap();
        // Holding the port (or another program holding it) makes the probe fail
        // before the share touches the key store or starts a process.
        let _held = TcpListener::bind(("0.0.0.0", SHARE_PORT));
        let options = ShareOptions {
            folder: scratch.0.clone(),
            write: false,
            tailscale: false,
            keep: true,
            resume: false,
        };
        let started = start_sharing_with(
            || panic!("a kept share must not start on another port"),
            options,
            &Log::default(),
        );
        let message = started.err().expect("refused");
        assert!(message.contains("Port 7433 is in use"), "{message}");
        assert!(message.contains("Keep the same access key"), "{message}");
    }
    #[test]
    fn a_desktop_share_starts_locks_and_stops() {
        let Some(agent) = built_agent() else {
            eprintln!("skipped: build jalantol first");
            return;
        };
        let scratch =
            Scratch(std::env::temp_dir().join(format!("jalantol-share-{}", std::process::id())));
        let folder = scratch.0.clone();
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("hello.txt"), "hello").unwrap();
        // Holding the usual port proves a taken port falls back to a free one.
        let held = TcpListener::bind(("127.0.0.1", SHARE_PORT));
        let log = Log::default();
        let options = ShareOptions {
            folder: folder.clone(),
            write: false,
            tailscale: false,
            keep: false,
            resume: false,
        };
        let sharing = start_sharing_with(|| Ok(Command::new(&agent)), options, &log)
            .unwrap_or_else(|e| panic!("{e}: {:?}", log.lock().unwrap()));
        drop(held);
        assert!(
            sharing.url.starts_with("http://127.0.0.1:"),
            "{}",
            sharing.url
        );
        assert!(!sharing.url.ends_with(":7433/"), "{}", sharing.url);
        assert_eq!(sharing.key.len(), 48);
        let list = reqwest::blocking::Client::new()
            .get(format!("{}list?path=", sharing.url))
            .bearer_auth(&sharing.key)
            .send()
            .unwrap();
        assert!(list.status().is_success());
        assert!(list.text().unwrap().contains("hello.txt"));
        assert!(sharing.label().starts_with("Stop sharing jalantol-share-"));
        assert!(sharing.label().ends_with("(read only)"));
        let address = sharing
            .url
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_owned();
        let mut s = Supervisor {
            share: Some(sharing),
            ..Default::default()
        };
        let open = share_state(&mut s);
        assert_eq!(open["running"]["key"].as_str().map(str::len), Some(48));
        s.locked = true;
        let locked = share_state(&mut s);
        assert_eq!(locked["locked"], true);
        assert!(locked["running"]["key"].is_null() && locked["running"]["url"].is_null());
        assert!(locked["saved"].is_null());
        let start = Instant::now();
        drop(s.share.take());
        assert!(
            start.elapsed() < STOP_GRACE,
            "the share ignored its closed stdin"
        );
        assert!(std::net::TcpStream::connect(&address).is_err());
    }
    #[test]
    fn a_share_without_drive_still_locks() {
        let mut s = Supervisor::default();
        s.share_started();
        assert_eq!(s.idle_seconds, SHARE_IDLE_SECONDS);
        assert!(!s.lock_now());
        s.last_input = Some(Instant::now() - Duration::from_secs(SHARE_IDLE_SECONDS));
        assert!(s.lock_now());
        let mut drive = Supervisor {
            idle_seconds: 120,
            ..Default::default()
        };
        drive.share_started();
        assert_eq!(drive.idle_seconds, 120, "the dashboard's limit wins");
    }
    #[test]
    fn lock_waits_for_the_dashboard_limit() {
        let mut s = Supervisor {
            last_input: Some(Instant::now() - Duration::from_secs(120)),
            ..Default::default()
        };
        assert!(!s.lock_now(), "no limit read yet");
        s.idle_seconds = 600;
        assert!(!s.lock_now());
        s.idle_seconds = 60;
        assert!(s.lock_now());
        s.idle_seconds = 600;
        assert!(s.lock_now(), "a lock stays until unlocked");
    }
    #[test]
    fn recognises_a_taken_port() {
        assert!(in_use(
            "Only one usage of each socket address (protocol/network address/port) is normally permitted. (os error 10048)"
        ));
        assert!(in_use("Address already in use (os error 98)"));
        assert!(in_use("Address already in use (os error 48)"));
        assert!(!in_use("No Tailscale IPv4 address found"));
        // The error this platform really gives, as the agent prints it.
        let held = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let taken = TcpListener::bind(held.local_addr().unwrap()).unwrap_err();
        assert!(in_use(&format!("Error: bind: {taken}")), "{taken}");
    }
    #[test]
    fn settings_are_replaced_whole() {
        let dir = std::env::temp_dir().join(format!("jalantol-save-{}", std::process::id()));
        let path = dir.join("nested/share.json");
        save(&path, b"{\"folder\":\"/a\"}").unwrap();
        save(&path, b"{\"folder\":\"/b\"}").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            r#"{"folder":"/b"}"#
        );
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn claims_reject_concurrent_helpers() {
        let state = Shared::default();
        let first = claim(&state, "Google sign-in", true).unwrap();
        assert!(claim(&state, "unlock", false).is_err());
        drop(first);
        assert!(claim(&state, "unlock", false).is_ok());
        state.lock().unwrap().starting = true;
        assert!(claim(&state, "Google sign-in", true).is_err());
    }
    #[test]
    fn tray_counts_drive_alerts_without_double_counting_holds() {
        assert_eq!(drive_alerts(&json!({"info": {}, "schedules": []})), 0);
        let held = json!({
            "info": {
                "held": [{"source": "", "dest": "Archive"}],
                "health": "invalid_grant",
                "trashed": 2,
                "deleted": 0,
                "invalid": 2
            },
            "schedules": [
                {"source": "", "dest": "Archive", "error": "Upload of Archive held"},
                {"source": "Work", "dest": "Work", "error": "disk offline"}
            ]
        });
        // 1 held + 1 health + 1 damaged + 1 unrelated failing schedule = 4
        assert_eq!(drive_alerts(&held), 4);
    }

    #[cfg(windows)]
    #[test]
    fn hidden_runner_only_allows_sync() {
        assert_eq!(run_hidden_agent(&[]), 2);
        assert_eq!(run_hidden_agent(&["serve".into()]), 2);
    }

    #[test]
    fn validates_peers_strictly() {
        assert_eq!(
            validate_peer("spark=100.64.0.10:7440", "office").unwrap(),
            "spark"
        );
        assert_eq!(
            validate_peer("mac_pro=[fd7a::1]:7440", "office").unwrap(),
            "mac_pro"
        );
        for bad in [
            "-evil=100.64.0.10:7440",
            "=100.64.0.10:7440",
            "office=100.64.0.10:7440",
            "mac=100.64.0.10:abc",
            "mac=100.64.0.10:0",
            "mac=100.64.0.10:99999",
            "mac=-host:7440",
            "mac=http://host:7440",
            "mac=host:7440=extra",
            "mac=host",
        ] {
            assert!(
                validate_peer(bad, "office").is_err(),
                "expected error for {bad}"
            );
        }
    }

    #[test]
    fn config_check_rejects_duplicate_peers_and_bad_tls_dir() {
        let root = std::env::temp_dir().join(format!("jalantol-cfg-{}", std::process::id()));
        let src = root.join("src");
        let res = root.join("restore");
        let tls = root.join("tls");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&res).unwrap();
        std::fs::create_dir_all(&tls).unwrap();

        let mut cfg = Config {
            source: src.clone(),
            restore: res.clone(),
            device: "office".into(),
            peers: vec![
                "spark=100.64.0.10:7440".into(),
                "spark=100.64.0.11:7440".into(),
            ],
            encrypt: false,
            tls_dir: None,
            individual_keys: false,
        };
        assert!(cfg.check().unwrap_err().contains("Duplicate peer"));

        cfg.peers = vec!["spark=100.64.0.10:7440".into()];
        assert!(cfg.check().is_ok());

        // TLS dir without public.pem/key.pem is rejected.
        cfg.tls_dir = Some(tls.clone());
        assert!(cfg.check().unwrap_err().contains("public.pem"));

        std::fs::write(tls.join("public.pem"), "cert").unwrap();
        std::fs::write(tls.join("key.pem"), "key").unwrap();
        assert!(cfg.check().is_ok());

        // TLS dir and individual_keys require at least one peer.
        cfg.peers.clear();
        assert!(
            cfg.check()
                .unwrap_err()
                .contains("at least one paired agent")
        );
        cfg.tls_dir = None;
        cfg.individual_keys = true;
        assert!(
            cfg.check()
                .unwrap_err()
                .contains("at least one paired agent")
        );
        cfg.individual_keys = false;
        cfg.peers = vec!["spark=100.64.0.10:7440".into()];

        // TLS dir inside source is rejected.
        let bad_tls = src.join("tls");
        std::fs::create_dir_all(&bad_tls).unwrap();
        std::fs::write(bad_tls.join("public.pem"), "cert").unwrap();
        std::fs::write(bad_tls.join("key.pem"), "key").unwrap();
        cfg.tls_dir = Some(bad_tls);
        assert!(
            cfg.check()
                .unwrap_err()
                .contains("outside backup and restore")
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
