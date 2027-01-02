#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod desk;
mod send;
mod words;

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
#[cfg(not(target_os = "macos"))]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
use tauri::{
    Emitter, Manager,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_notification::NotificationExt;
use words::{either, tray, why};
use zeroize::Zeroizing;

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
/// Waits before starting a backup agent that ended again, the last one for
/// good: the network, the keyring or Google may only come back later.
const RESTART_WAITS: [u64; 6] = [0, 10, 30, 60, 120, 300];
/// A backup that has been down for this long is told about once.
const TELL_DOWN: Duration = Duration::from_secs(120);
const KEYRING: &str =
    "This computer's keyring is locked. Unlock it, and the backup starts by itself.";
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

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
struct Config {
    source: PathBuf,
    restore: PathBuf,
    device: String,
    #[serde(default)]
    peers: Vec<String>,
    #[serde(default)]
    encrypt: bool,
    /// Hide file and folder names from Drive; only with `encrypt`.
    #[serde(default)]
    hide_names: bool,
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
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = path.with_extension(format!("json.{}.{seq}.tmp", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let written = opts.open(&temp).and_then(|mut file| {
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
/// Spawns an OS helper (`explorer`, `open`, `xdg-open`, `rundll32`, `scutil`)
/// without passing any inherited `JALANTOL_*` secret environment variables.
fn clean_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("JALANTOL_")
        {
            cmd.env_remove(k);
        }
    }
    cmd
}
/// Runs a short CLI helper with a timeout and returns raw stdout bytes (up to `cap`)
/// without lossy UTF-8 conversion, for binary-safe inspection.
fn run_bounded_bytes(
    mut cmd: Command,
    limit: Duration,
    cap: u64,
) -> Result<(bool, Vec<u8>, String)> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(error)?;
    job::assign(&child);
    let out = child.stdout.take().map(|pipe| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let mut limited = pipe.take(cap);
            let _ = limited.read_to_end(&mut buf);
            let _ = std::io::copy(&mut limited.into_inner(), &mut std::io::sink());
            buf
        })
    });
    let err = child.stderr.take().map(|pipe| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let mut limited = pipe.take(64 * 1024);
            let _ = limited.read_to_end(&mut buf);
            let _ = std::io::copy(&mut limited.into_inner(), &mut std::io::sink());
            String::from_utf8_lossy(&buf).into_owned()
        })
    });
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait().map_err(error)? {
            Some(status) => break status,
            None if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("The operation timed out.".into());
            }
        }
    };
    Ok((
        status.success(),
        out.and_then(|h| h.join().ok()).unwrap_or_default(),
        err.and_then(|h| h.join().ok()).unwrap_or_default(),
    ))
}
/// Runs a short CLI helper with a timeout, Windows Job Object ownership, and
/// bounded concurrent stdout/stderr draining so it can never deadlock or leak.
fn run_bounded(mut cmd: Command, limit: Duration) -> Result<Output> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(error)?;
    job::assign(&child);
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        thread::spawn(move || {
            let Some(pipe) = pipe else {
                return String::new();
            };
            let mut buf = Vec::new();
            let mut limited = pipe.take(1 << 20);
            let _ = limited.read_to_end(&mut buf);
            let _ = std::io::copy(&mut limited.into_inner(), &mut std::io::sink());
            String::from_utf8_lossy(&buf).into_owned()
        })
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait().map_err(error)? {
            Some(status) => break status,
            None if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("The operation timed out.".into());
            }
        }
    };
    Ok(Output {
        ok: status.success(),
        code: status.code(),
        out: out.join().unwrap_or_default(),
        err: err.join().unwrap_or_default(),
    })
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
    use std::process::{Child, Stdio};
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
            let mut c = super::clean_command("caffeinate");
            c.args(["-i", "-w", &pid]);
            c
        } else {
            let mut c = super::clean_command("systemd-inhibit");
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
/// Hides keys, OAuth tokens, and grouped vault recovery codes from diagnostics.
fn redact(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut tok = String::new();
    let flush = |tok: &mut String, out: &mut String| {
        if tok.is_empty() {
            return;
        }
        // Preserve trailing sentence punctuation (e.g. a period after a 64-hex key)
        // while redacting the token itself.
        let core = tok.trim_end_matches(['.', ',', ';', ':']);
        let suffix = &tok[core.len()..];
        let hex_only: usize = core.chars().filter(|c| c.is_ascii_hexdigit()).count();
        let dash_grouped_hex =
            hex_only >= 32 && core.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
        let oauth_prefix =
            core.starts_with("ya29.") || core.starts_with("1//") || core.starts_with("GOCSPX-");
        let jwt_like = core.starts_with("eyJ")
            && core.len() >= 36
            && core.bytes().filter(|&b| b == b'.').count() == 2;
        let long_secret = core.len() >= 32
            && core
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            && core.bytes().any(|b| b.is_ascii_uppercase())
            && core.bytes().any(|b| b.is_ascii_lowercase())
            && core.bytes().any(|b| b.is_ascii_digit());
        if dash_grouped_hex || oauth_prefix || jwt_like || long_secret {
            out.push_str("[redacted]");
            out.push_str(suffix);
        } else if tok.contains('/') {
            // Also catch path-embedded tickets like /g/<48hex>, /stream/<48hex>,
            // or embedded OAuth tokens without mangling standard 32-hex UUID folders.
            let mut prev = "";
            let mut first = true;
            for seg in tok.split('/') {
                if !first {
                    out.push('/');
                }
                first = false;
                let seg_core = seg.trim_end_matches(['.', ',', ';', ':']);
                let seg_suffix = &seg[seg_core.len()..];
                let ticket_ctx = matches!(prev, "g" | "stream");
                let seg_hex = seg_core.chars().filter(|c| c.is_ascii_hexdigit()).count();
                let seg_secret = ((seg_hex >= if ticket_ctx { 32 } else { 40 })
                    && seg_core.chars().all(|c| c.is_ascii_hexdigit() || c == '-'))
                    || seg_core.starts_with("ya29.")
                    || seg_core.starts_with("GOCSPX-")
                    || (seg_core.starts_with("eyJ")
                        && seg_core.len() >= 36
                        && seg_core.bytes().filter(|&b| b == b'.').count() == 2)
                    || (seg_core.len() >= 32
                        && seg_core
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                        && seg_core.bytes().any(|b| b.is_ascii_uppercase())
                        && seg_core.bytes().any(|b| b.is_ascii_lowercase())
                        && seg_core.bytes().any(|b| b.is_ascii_digit()));
                if seg_secret {
                    out.push_str("[redacted]");
                    out.push_str(seg_suffix);
                } else {
                    out.push_str(seg);
                }
                prev = seg_core;
            }
        } else {
            out.push_str(tok);
        }
        tok.clear();
    };
    for c in line.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/') {
            tok.push(c);
        } else {
            flush(&mut tok, &mut out);
            out.push(c);
        }
    }
    flush(&mut tok, &mut out);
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
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
struct ShareOptions {
    folder: PathBuf,
    #[serde(default)]
    write: bool,
    #[serde(default)]
    drop_only: bool,
    #[serde(default)]
    once: bool,
    #[serde(default)]
    auto_stop: Option<String>,
    #[serde(default)]
    tailscale: bool,
    /// Keep the same access key across restarts, for scheduled syncs.
    #[serde(default)]
    keep: bool,
    /// Ask before an unknown device may send files to the inbox.
    #[serde(default)]
    ask: bool,
    /// Share the folder again when the app starts (with a kept key only):
    /// with "Launch at sign-in", the desktop's way to keep a share running.
    #[serde(default)]
    resume: bool,
    /// Optional transfer speed limit in MB/s (None/0 = unlimited).
    #[serde(default)]
    limit_mb_s: Option<u32>,
}
/// The credential-store entry for a folder's kept share key.
fn kept_entry(folder: &Path) -> Result<keyring::Entry> {
    keyring::Entry::new("jalantol-desktop-share", &folder.display().to_string()).map_err(error)
}
/// The folder's kept key, made and stored the first time.
fn kept_key(folder: &Path) -> Result<Zeroizing<String>> {
    let entry = kept_entry(folder)?;
    if let Ok(key) = entry.get_password() {
        return Ok(key.into());
    }
    let mut bytes = Zeroizing::new([0; 24]);
    getrandom::fill(&mut *bytes).map_err(error)?;
    let key = Zeroizing::new(hex::encode(*bytes));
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
fn share_presets_path() -> Result<PathBuf> {
    Ok(base()?.join("share-presets.json"))
}
fn sync_presets_path() -> Result<PathBuf> {
    Ok(base()?.join("sync-presets.json"))
}
const MAX_PRESETS: usize = 8;

fn load_share_presets() -> Vec<ShareOptions> {
    share_presets_path()
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
fn record_share_preset(opt: &ShareOptions) {
    let Ok(path) = share_presets_path() else {
        return;
    };
    let mut list = load_share_presets();
    list.retain(|x| x.folder != opt.folder);
    list.insert(0, opt.clone());
    list.truncate(MAX_PRESETS);
    let _ = save(&path, &serde_json::to_vec(&list).unwrap_or_default());
}
fn load_sync_presets() -> Vec<SyncOptions> {
    sync_presets_path()
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
fn record_sync_preset(opt: &SyncOptions) {
    let Ok(path) = sync_presets_path() else {
        return;
    };
    let mut list = load_sync_presets();
    list.retain(|x| !(x.host == opt.host && x.folder == opt.folder));
    list.insert(0, opt.clone());
    list.truncate(MAX_PRESETS);
    let _ = save(&path, &serde_json::to_vec(&list).unwrap_or_default());
}
fn summary_json(s: &mut Supervisor) -> Value {
    s.reap_share();
    let locked = s.lock_now();
    let share_name = (!locked && !s.key_hidden)
        .then(|| s.share.as_ref().map(Sharing::name))
        .flatten();
    let syncing = s.sync_starting
        || s.sync
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
    json!({
        "locked": locked,
        "sharing": s.share.is_some(),
        "share_name": share_name,
        "syncing": syncing,
        "sync_progress": if locked { "" } else { &s.sync_progress },
        "drive_running": s.running.is_some(),
        "drive_port": if locked { None } else { s.running.as_ref().map(|r| r.port) },
    })
}
fn emit_status(app: &tauri::AppHandle, state: &Shared) {
    let payload = summary_json(&mut state.lock().unwrap());
    let _ = app.emit("jalantol:status", payload);
}

struct Sharing {
    child: Child,
    stdin: Option<ChildStdin>,
    options: ShareOptions,
    url: String,
    key: Zeroizing<String>,
    stopped: bool,
    desk: Arc<Mutex<desk::Desk>>,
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
    /// What the share page shows. A locked desktop hides the address, key, and full local path.
    fn info(&self, locked: bool) -> Value {
        if locked {
            return json!({"folder": self.name()});
        }
        json!({
            "folder": self.options.folder,
            "write": self.options.write,
            "drop_only": self.options.drop_only,
            "once": self.options.once,
            "auto_stop": self.options.auto_stop,
            "limit_mb_s": self.options.limit_mb_s,
            "tailscale": self.options.tailscale,
            "keep": self.options.keep,
            "url": self.url,
            "key": *self.key,
            "ask": self.options.ask,
            "desk": self.desk.lock().unwrap().show(),
        })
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
        let access = if self.options.drop_only {
            tray("drop-only inbox")
        } else if self.options.write {
            tray("read + write")
        } else {
            tray("read only")
        };
        format!("{} {name} ({access})", tray("Stop sharing"))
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
    key: Zeroizing<String>,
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
            self.key = Zeroizing::new(key.trim().into());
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
        Some(key) => cmd.env("JALANTOL_TOKEN", key.as_str()),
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
    if options.drop_only {
        cmd.arg("--drop-only");
        if options.ask {
            cmd.arg("--ask");
        }
    } else if options.write {
        cmd.arg("--write");
    }
    if options.once && !options.drop_only {
        cmd.arg("--once");
    }
    if let Some(dur) = options
        .auto_stop
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        if !matches!(dur, "15m" | "30m" | "1h" | "2h" | "6h" | "24h") {
            return Err("Choose a valid auto-stop timer.".into());
        }
        cmd.args(["--for", dur]);
    }
    if options.tailscale {
        cmd.arg("--tailscale");
    }
    if let Some(mb) = options.limit_mb_s.filter(|&n| (1..=10000).contains(&n)) {
        cmd.args(["--limit", &format!("{mb}M")]);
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
        key: Zeroizing::default(),
        stopped: false,
        desk: Default::default(),
        _awake,
    };
    let detail = Arc::new(Mutex::new(String::new()));
    {
        let (detail, log) = (detail.clone(), log.clone());
        thread::spawn(move || {
            each_line(stderr, |line| {
                if line.starts_with("Error:") {
                    *detail.lock().unwrap() = redact(&line).chars().take(230).collect();
                }
                record(&log, &format!("share: {line}"));
            });
        });
    }
    let (tx, lines) = mpsc::channel::<Zeroizing<String>>();
    let desk = sharing.desk.clone();
    thread::spawn(move || {
        each_line(stdout, |line| {
            if !desk.lock().unwrap().read(&line) {
                let _ = tx.send(line.into());
            }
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
    last_input_wall: Option<std::time::SystemTime>,
    idle_seconds: u64,
    config: Option<Config>,
    healthy_since: Option<Instant>,
    /// When to start the agent again, and since when it has been down.
    retry_at: Option<Instant>,
    down_since: Option<Instant>,
    down_told: bool,
    /// What the Drive dashboard would show as alerts.
    alerts: usize,
    /// Scheduled syncs that need attention: folder and share, and why.
    syncs: std::collections::BTreeMap<(String, String), String>,
    /// Notifications about them that were not shown yet.
    news: Vec<String>,
    /// A sign-in or unlock helper in progress; it blocks other helpers and starts.
    busy: Option<&'static str>,
    helper: Option<Child>,
    /// The system's sign-in question, apart from `busy` and `helper`: a restore
    /// can run for hours, and it is only watched or stopped once unlocked.
    unlocking: bool,
    unlock_child: Option<Child>,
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
    /// What someone should look at, and the page that shows it.
    fn attention(&self) -> Vec<(String, &'static str)> {
        let mut all = vec![];
        let down = |t: Instant| t.elapsed() >= Duration::from_secs(30);
        if self.running.is_none() && self.config.is_some() && self.down_since.is_some_and(down) {
            all.push((tray("Backup is not running").to_owned(), "setup.html"));
        }
        if self.running.is_some() && self.alerts > 0 {
            all.push((tray("Backup needs attention").to_owned(), "index.html"));
        }
        for (folder, _) in self.syncs.keys() {
            all.push((
                if self.locked {
                    tray("A synced folder needs attention").to_owned()
                } else {
                    let name = leaf(folder);
                    either(
                        format!("Sync of {name} failed"),
                        format!("Sinkron {name} gagal"),
                    )
                },
                "sync.html",
            ));
        }
        all
    }
    fn slot(&mut self, slot: Slot) -> &mut Option<Child> {
        match slot {
            Slot::Helper => &mut self.helper,
            Slot::Unlock => &mut self.unlock_child,
        }
    }
    fn touch_input(&mut self) {
        self.last_input = Some(Instant::now());
        self.last_input_wall = Some(std::time::SystemTime::now());
    }
    /// Locks after the dashboard's inactivity limit, then reports the lock.
    /// Checks both monotonic and wall-clock time so OS suspend/sleep cannot
    /// bypass the inactivity lock on macOS/Linux.
    fn lock_now(&mut self) -> bool {
        if self.idle_seconds > 0 {
            let mono_expired = self
                .last_input
                .is_some_and(|t| t.elapsed().as_secs() >= self.idle_seconds);
            let wall_expired = self
                .last_input_wall
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|d| d.as_secs() >= self.idle_seconds);
            if mono_expired || wall_expired {
                self.locked = true;
            }
        }
        self.locked
    }
    /// A started share is input too. Without Drive the dashboard never set a
    /// limit, so the share brings its own: the key must not stay on screen.
    fn share_started(&mut self) {
        self.touch_input();
        if self.idle_seconds == 0 {
            self.idle_seconds = SHARE_IDLE_SECONDS;
        }
    }
    /// Notices a share that stopped on its own, dropping its handle off-mutex.
    fn reap_share(&mut self) {
        let exited = self
            .share
            .as_mut()
            .and_then(|r| r.child.try_wait().ok().flatten());
        if let Some(status) = exited {
            let ended = self.share.take();
            self.share_notice = match ended.as_ref() {
                Some(r) if status.success() && r.options.once => {
                    "Share finished after 1 completed download.".into()
                }
                Some(r) if status.success() && r.options.auto_stop.is_some() => format!(
                    "Share stopped after its {} timer.",
                    r.options.auto_stop.as_deref().unwrap_or("")
                ),
                _ => "The share stopped. See diagnostics, then start it again.".into(),
            };
            if let Some(sharing) = ended {
                // Avoid blocking the Supervisor mutex inside Unix Awake::drop.
                let _ = thread::Builder::new()
                    .name("drop-share".into())
                    .spawn(move || drop(sharing));
            }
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
/// Where a running child is kept, so closing the app can stop it.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Helper,
    Unlock,
}
/// Releases the unlock claim when it ends, however it ends.
struct Unlocking(Shared);
impl Drop for Unlocking {
    fn drop(&mut self) {
        self.0.lock().unwrap().unlocking = false;
    }
}
fn claim_unlock(state: &Shared) -> Result<Unlocking> {
    let mut s = state.lock().unwrap();
    if s.quitting {
        return Err("Jalantol is closing.".into());
    }
    if s.unlocking {
        return Err("Wait for the current unlock to finish.".into());
    }
    s.unlocking = true;
    drop(s);
    Ok(Unlocking(state.clone()))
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
            redact(line)
        }
    }
}
/// Like `run_helper`, but feeds `input` to the command and keeps what it
/// prints (at most 1 MiB of each stream).
fn run_capture(
    state: &Shared,
    cmd: Command,
    input: Option<String>,
    limit: Duration,
) -> Result<Output> {
    run_capture_in(state, cmd, input, limit, Slot::Helper)
}
fn run_capture_in(
    state: &Shared,
    mut cmd: Command,
    input: Option<String>,
    limit: Duration,
    slot: Slot,
) -> Result<Output> {
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(error)?;
    job::assign(&child);
    if let (Some(text), Some(mut pipe)) = (input, child.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes());
        let _ = pipe.write_all(b"\n");
    }
    // Keeps the first MiB of each stream and drains the rest, so a chatty
    // helper never blocks on a full pipe. Uses a bounded post-exit wait so a
    // spawned browser inheriting pipes (e.g. `drive login`) never hangs us.
    let read = |pipe: Option<Box<dyn Read + Send>>, progress: Option<Shared>| {
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let mut kept = Vec::new();
            let Some(pipe) = pipe else {
                let _ = tx.send(String::new());
                return;
            };
            let mut lines = std::io::BufReader::new(pipe);
            let mut line = Vec::new();
            while lines
                .by_ref()
                .take(MAX_LINE as u64)
                .read_until(b'\n', &mut line)
                .is_ok_and(|n| n > 0)
            {
                if let Some(state) = &progress {
                    let text = redact(String::from_utf8_lossy(&line).trim());
                    if !text.is_empty() {
                        state.lock().unwrap().progress = text;
                    }
                }
                if kept.len() < 1 << 20 {
                    kept.extend_from_slice(&line[..line.len().min((1 << 20) - kept.len())]);
                }
                line.clear();
            }
            let _ = tx.send(String::from_utf8_lossy(&kept).into_owned());
        });
        rx
    };
    // Only a helper reports progress: an unlock must not wipe a restore's.
    let progress = (slot == Slot::Helper).then(|| state.clone());
    if let Some(state) = &progress {
        state.lock().unwrap().progress.clear();
    }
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
        progress,
    );
    let status = wait_helper(state, child, limit, slot)?;
    let drain_wait = Duration::from_secs(2);
    Ok(Output {
        ok: status.success(),
        code: status.code(),
        out: out.recv_timeout(drain_wait).unwrap_or_default(),
        err: err.recv_timeout(drain_wait).unwrap_or_default(),
    })
}
fn wait_helper(
    state: &Shared,
    mut child: Child,
    limit: Duration,
    slot: Slot,
) -> Result<ExitStatus> {
    job::assign(&child);
    {
        let mut s = state.lock().unwrap();
        if s.quitting {
            drop(s);
            let _ = child.kill();
            let _ = child.wait();
            return Err("Cancelled because Jalantol is closing.".into());
        }
        *s.slot(slot) = Some(child);
    }
    let deadline = Instant::now() + limit;
    loop {
        {
            let mut s = state.lock().unwrap();
            let Some(child) = s.slot(slot).as_mut() else {
                return Err("Cancelled because Jalantol is closing.".into());
            };
            if let Some(status) = child.try_wait().map_err(error)? {
                *s.slot(slot) = None;
                return Ok(status);
            }
            if Instant::now() >= deadline {
                let expired = s.slot(slot).take();
                drop(s);
                if let Some(mut child) = expired {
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
    match start_on_port(config, log, port) {
        Err(e) if port == "7440" && in_use(&e) => start_on_port(config, log, "0"),
        other => other,
    }
}

fn start_on_port(config: &Config, log: &Log, port: &str) -> Result<Running> {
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
        if config.hide_names {
            cmd.arg("--hide-names");
        }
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
                    *detail.lock().unwrap() = redact(&line).chars().take(230).collect();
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
/// The backup folders of last time, if this computer is signed in to Google.
fn saved_config() -> Option<Config> {
    base().ok()?.join("oauth.bin").is_file().then_some(())?;
    serde_json::from_slice(&std::fs::read(settings().ok()?).ok()?).ok()
}
/// Whether the login keyring waits for its password, as after an automatic
/// login. Asking the agent instead would open its password prompt each time.
fn keyring_locked() -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    let mut cmd = clean_command("busctl");
    cmd.args([
        "--user",
        "get-property",
        "org.freedesktop.secrets",
        "/org/freedesktop/secrets/aliases/default",
        "org.freedesktop.Secret.Collection",
        "Locked",
    ]);
    run_bounded(cmd, Duration::from_secs(5)).is_ok_and(|o| o.ok && o.out.trim() == "b true")
}
/// The last part of a path, for a menu or a notification.
fn leaf(path: &str) -> &str {
    let path = path.trim_end_matches(['/', '\\']);
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Runs scheduled syncs soon after a change and hears how each one went,
/// through `jalantol schedules --watch`, for as long as the app runs.
fn watch_syncs(state: &Shared) {
    loop {
        if state.lock().unwrap().quitting {
            return;
        }
        let began = Instant::now();
        let child = executable().and_then(|mut cmd| {
            cmd.args(["schedules", "--watch", "--desktop-child"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(error)
        });
        if let Ok(mut child) = child {
            job::assign(&child);
            // Held open: the child ends when this closes, however the app ends.
            let _input = child.stdin.take();
            if let Some(out) = child.stdout.take() {
                each_line(out, |line| {
                    let Some(news) = line.strip_prefix("Sync state: ") else {
                        return;
                    };
                    if let Ok(v) = serde_json::from_str::<Value>(news) {
                        // What was wrong before the app started is in the
                        // menu, but not news.
                        let fresh = began.elapsed() > Duration::from_secs(10);
                        sync_state(&mut state.lock().unwrap(), &v, fresh);
                    }
                });
            }
            let _ = child.wait();
        }
        thread::sleep(Duration::from_secs(60));
    }
}
fn sync_state(s: &mut Supervisor, v: &Value, fresh: bool) {
    let text = |key: &str| v[key].as_str().unwrap_or_default().to_owned();
    let (key, problem) = ((text("folder"), text("host")), text("problem"));
    if problem.is_empty() {
        s.syncs.remove(&key);
        return;
    }
    let before = s.syncs.insert(key.clone(), problem.clone());
    if fresh && before.is_none() && !s.locked {
        let (folder, host) = (leaf(&key.0), &key.1);
        let problem: String = problem.chars().take(160).collect();
        s.news.push(either(
            format!("{folder} was not fully synced with {host}: {problem}"),
            format!("{folder} belum tersinkron penuh dengan {host}: {problem}"),
        ));
    }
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
            s.down_since = None;
            s.down_told = false;
            s.config = Some(config.clone());
            // Starting the agent never unlocks: only `unlock`, with this
            // computer's sign-in, does. Always arm the inactivity timer when unlocked
            // (including on auto-restart) so a restarted agent can never disable locking.
            if !s.locked {
                if manual || s.last_input.is_none() {
                    s.touch_input();
                }
                s.idle_seconds = s.idle_seconds.max(900);
            }
            if manual && save(&settings()?, &serde_json::to_vec(&config).map_err(error)?).is_err() {
                s.notice = "Running. Could not save folder preferences.".into();
            }
            Ok(())
        }
        Err(e) => {
            let e = if e.contains("Unlock the OS keyring") {
                KEYRING.to_owned()
            } else {
                e
            };
            s.notice = e.clone();
            // Folders that worked before are tried again without being asked,
            // such as when the network was not there yet at sign-in.
            match saved_config() {
                Some(saved) if saved == config => {
                    s.config = Some(config);
                    s.down_since.get_or_insert_with(Instant::now);
                }
                Some(_) => {}
                // Signed out meanwhile: nothing should run.
                None => {
                    s.config = None;
                    s.down_since = None;
                }
            }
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
    static CACHED: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CACHED
        .get_or_init(|| {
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
                clean_command("/usr/sbin/scutil")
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
        })
        .clone()
}
/// `raw` as a device name the agent accepts: lowercase letters, digits, - and
/// _, at most 32 characters (matching `valid_device_name`).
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
    out.truncate(32);
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        fallback.into()
    } else {
        out.into()
    }
}
#[tauri::command]
fn diagnostics(app: tauri::AppHandle, state: tauri::State<Shared>) -> Result<Value> {
    let mut s = state.lock().unwrap();
    let locked = s.lock_now();
    let configured = settings()?;
    let config = if locked {
        None
    } else {
        std::fs::read(configured)
            .ok()
            .and_then(|v| serde_json::from_slice::<Config>(&v).ok())
    };
    let fallback = default_device();
    let log: Vec<String> = if locked {
        Vec::new()
    } else {
        s.log.lock().unwrap().iter().cloned().collect()
    };
    Ok(
        json!({"config":config,"device":fallback,"signedIn":base()?.join("oauth.bin").is_file(),
        "available":agent().is_ok(),"starting":s.starting,"notice":if locked { "" } else { &s.notice },"restarts":s.restarts,
        "busy":s.busy,"port":if locked { None } else { s.running.as_ref().map(|r|r.port) },"locked":locked,
        "startup":app.autolaunch().is_enabled().unwrap_or(false),"log":log}),
    )
}
#[tauri::command]
fn startup(app: tauri::AppHandle, state: tauri::State<Shared>, enable: bool) -> Result<()> {
    unlocked(state.inner(), "change launch at sign-in")?;
    if enable {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    }
    .map_err(error)
}
#[tauri::command]
async fn pick(
    app: tauri::AppHandle,
    state: tauri::State<'_, Shared>,
    client: bool,
    purpose: Option<String>,
) -> Result<Option<PathBuf>> {
    if state.lock().unwrap().lock_now() {
        return Ok(None);
    }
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
    let Some(p) = (if client {
        dialog
            .add_filter("Google Desktop OAuth", &["json"])
            .blocking_pick_file()
    } else if purpose.as_deref() == Some("kit") {
        dialog
            .add_filter("Jalantol recovery kit", &["jtkit"])
            .blocking_pick_file()
    } else {
        dialog.blocking_pick_folder()
    }) else {
        return Ok(None);
    };
    Ok(p.into_path().ok())
}
#[tauri::command]
async fn connect_google(state: tauri::State<'_, Shared>, path: PathBuf) -> Result<Value> {
    // The first sign-in creates this computer's vault key. Its recovery code is
    // offered right after, because the desktop never shows the agent's output.
    let first = !base()?.join("oauth.bin").is_file();
    let shared = state.inner().clone();
    unlocked(&shared, "connect Google Drive")?;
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
    cmd.arg("login").arg(path);
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_capture(&shared, cmd, None, Duration::from_secs(600))
    })
    .await
    .map_err(error)??;
    if !o.ok {
        return Err(o.failure(
            "Google sign-in failed or timed out. Check the Drive API, test user and operating system keyring.",
        ));
    }
    Ok(json!({"first":first}))
}
/// Asks the running agent, if any, to load the sign-in `drive login` just saved.
fn reload_google(shared: &Shared) -> Result<()> {
    let running = {
        let s = shared.lock().unwrap();
        s.running
            .as_ref()
            .zip(s.config.as_ref())
            .map(|(r, c)| (r.port, r.owner.clone(), c.device.clone()))
    };
    let Some((port, owner, device)) = running else {
        return Ok(());
    };
    // The agent may first ask for this computer's sign-in.
    let timeout = Duration::from_secs(120);
    request(port, &owner, &reconnect_body(&device), timeout).map(drop)
}
fn reconnect_body(device: &str) -> Value {
    json!({"op": "reconnect", "device": device})
}
/// Releases `busy`, then starts the agent again with `config`: a start is
/// refused while any helper holds the claim.
fn relaunch(state: &Shared, busy: Busy, config: Config) -> Result<()> {
    drop(busy);
    let started = launch(state, config, false);
    let mut s = state.lock().unwrap();
    if s.running.is_some() || s.starting {
        // Started here, or by the monitor in the meantime.
        return Ok(());
    }
    if let Err(e) = &started {
        s.notice = e.clone();
    }
    started
}
/// One-click Google Drive reconnection using the already-saved OAuth client
/// inside `oauth.bin` (no need to re-pick the JSON file after 7-day Testing-mode expiry).
#[tauri::command]
async fn reconnect_google(state: tauri::State<'_, Shared>) -> Result<Value> {
    if !base()?.join("oauth.bin").is_file() {
        return Err("Sign in with your Google Desktop OAuth JSON file once first.".into());
    }
    let shared = state.inner().clone();
    unlocked(&shared, "reconnect Google Drive")?;
    let busy = claim(&shared, "Google sign-in", false)?;
    let mut cmd = agent()?;
    cmd.arg("login");
    let task = shared.clone();
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_capture(&task, cmd, None, Duration::from_secs(600))
    })
    .await
    .map_err(error)??;
    if !o.ok {
        return Err(o.failure(
            "Google sign-in failed or timed out. Check your browser and operating system keyring.",
        ));
    }
    // Reload credentials in the running agent if one is active.
    tauri::async_runtime::spawn_blocking(move || reload_google(&shared))
        .await
        .map_err(error)?
        .map_err(|e| format!("Signed in, but the running agent did not reconnect: {e}"))?;
    Ok(json!({"reconnected": true}))
}
/// This computer's vault recovery code, after local sign-in (Windows Hello,
/// Touch ID or polkit). It reopens the catalog and sign-in if the keyring is lost.
#[tauri::command]
async fn recovery_code(state: tauri::State<'_, Shared>) -> Result<String> {
    let shared = state.inner().clone();
    unlocked(&shared, "show the recovery code")?;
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
    unlocked(&shared, "inspect stored keys")?;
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
    unlocked(&shared, "store a key")?;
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
/// Returns an empty list gracefully when locked or when Tailscale is unavailable.
#[tauri::command]
async fn tailscale_devices(state: tauri::State<'_, Shared>) -> Result<Vec<Value>> {
    if state.lock().unwrap().lock_now() {
        return Ok(vec![]);
    }
    Ok(tauri::async_runtime::spawn_blocking(|| {
        let Ok(mut cmd) = executable() else {
            return vec![];
        };
        cmd.args(["devices", "--json", "--scan"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let Ok(mut child) = cmd.spawn() else {
            return vec![];
        };
        job::assign(&child);
        // Drain stdout concurrently on a reader thread so a large peer list
        // never fills the OS pipe buffer and deadlocks `try_wait`.
        let reader = child.stdout.take().map(|mut stdout| {
            thread::spawn(move || {
                let mut out = String::new();
                let _ = stdout.by_ref().take(128 * 1024).read_to_string(&mut out);
                let _ = std::io::copy(&mut stdout, &mut std::io::sink());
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
    .unwrap_or_default())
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
    unlocked(&shared, "remove a key")?;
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
    unlocked(state.inner(), "export a recovery kit")?;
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
    unlocked(state.inner(), "inspect a recovery kit")?;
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
#[allow(clippy::too_many_arguments)]
async fn restore_from_kit(
    state: tauri::State<'_, Shared>,
    kit: PathBuf,
    into: PathBuf,
    snapshot: i64,
    recovery: String,
    backup: String,
    path: Option<String>,
    resume_folder: Option<PathBuf>,
) -> Result<Value> {
    unlocked(state.inner(), "restore from a recovery kit")?;
    if !kit.is_absolute() || !kit.is_file() || !into.is_absolute() || !into.is_dir() {
        return Err("Choose a recovery kit and an existing folder.".into());
    }
    if snapshot <= 0 {
        return Err("Choose a snapshot.".into());
    }
    let clean_path = path
        .map(|p| p.trim().replace('\\', "/"))
        .filter(|p| !p.is_empty());
    if let Some(p) = &clean_path
        && (p.starts_with('/')
            || p.chars().any(char::is_control)
            || p.split('/').any(|s| s.is_empty() || s == "." || s == ".."))
    {
        return Err("Enter a valid relative file path from the backup.".into());
    }
    let (output, resuming) = if let Some(prev) = resume_folder {
        if !prev.is_absolute() || !prev.is_dir() || prev.parent() != Some(into.as_path()) {
            return Err("Could not find the interrupted restore folder to resume.".into());
        }
        (prev, true)
    } else {
        // A new folder each time: restores never write into existing files.
        let out = (1..1000)
            .map(|n| {
                into.join(if n == 1 {
                    format!("Restored snapshot {snapshot}")
                } else {
                    format!("Restored snapshot {snapshot} ({n})")
                })
            })
            .find(|p| !p.exists())
            .ok_or("Too many restored folders here")?;
        (out, false)
    };
    let shared = state.inner().clone();
    let busy = claim(&shared, "restore", false)?;
    shared.lock().unwrap().cancelled = false;
    let mut cmd = agent()?;
    cmd.arg("restore-kit")
        .arg(&kit)
        .arg(&output)
        .arg("--snapshot")
        .arg(snapshot.to_string());
    if let Some(p) = &clean_path {
        cmd.arg(format!("--path={p}"));
    }
    if resuming {
        cmd.arg("--resume");
    }
    with_keys(&mut cmd, &recovery, &backup);
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_capture(&shared, cmd, None, Duration::from_secs(48 * 3600))
    })
    .await
    .map_err(error)??;
    if std::mem::take(&mut state.lock().unwrap().cancelled) {
        sweep_kit_staging(&into);
        if output.exists() {
            sweep_staging(&output);
            reveal(&output);
        }
        return Err(format!(
            "Restore stopped. Files restored so far are in {}.",
            output.display()
        ));
    }
    if !o.ok {
        sweep_kit_staging(&into);
        let msg = o.failure("Restore failed. Check the keys and the Google account.");
        if output.is_dir() {
            sweep_staging(&output);
            return Err(format!("{msg} Partial files are in {}.", output.display()));
        }
        return Err(msg);
    }
    reveal(&output);
    Ok(json!({"folder":output,"summary":o.out.trim()}))
}
/// The last progress line of the running restore, or nothing.
#[tauri::command]
fn restore_progress(state: tauri::State<'_, Shared>) -> String {
    let mut s = state.lock().unwrap();
    if !s.lock_now() && s.busy == Some("restore") {
        s.progress.clone()
    } else {
        String::new()
    }
}
/// Stops the running restore. Files already verified stay where they are.
#[tauri::command]
fn cancel_restore(state: tauri::State<'_, Shared>) -> Result<()> {
    let mut s = state.lock().unwrap();
    if s.lock_now() {
        return Err("Jalantol is locked. Unlock it to stop the restore.".into());
    }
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
    unlocked(&shared, "list Drive recovery kits")?;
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
    unlocked(state.inner(), "download a recovery kit")?;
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
        sweep_staging(&folder);
        return Err(o.failure("Could not download the recovery kit."));
    }
    sweep_staging(&folder);
    // Keep only the newest 2 downloaded kits per device in `base()/kits/`.
    let prefix = format!("jalantol-{device}-from-drive-");
    let mut kits: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if !name.starts_with(&prefix) || !name.ends_with(".jtkit") {
                return None;
            }
            let meta = e.metadata().ok()?;
            meta.is_file()
                .then(|| (meta.modified().unwrap_or(std::time::UNIX_EPOCH), e.path()))
        })
        .collect();
    kits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, old) in kits.into_iter().skip(2) {
        if old != output {
            let _ = std::fs::remove_file(old);
        }
    }
    // Also enforce a global cap (10 newest kits across all devices) so removed
    // or renamed devices never accumulate downloaded kits forever.
    let mut all_kits: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if !name.ends_with(".jtkit") {
                return None;
            }
            let meta = e.metadata().ok()?;
            meta.is_file()
                .then(|| (meta.modified().unwrap_or(std::time::UNIX_EPOCH), e.path()))
        })
        .collect();
    all_kits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, old) in all_kits.into_iter().skip(10) {
        if old != output {
            let _ = std::fs::remove_file(old);
        }
    }
    Ok(output.display().to_string())
}
fn is_kit_stage_name(name: &str) -> bool {
    let base = name
        .strip_suffix("-wal")
        .or_else(|| name.strip_suffix("-shm"))
        .or_else(|| name.strip_suffix("-journal"))
        .unwrap_or(name);
    base.strip_prefix(".jalantol-kit-")
        .is_some_and(|tail| tail.len() == 6 && tail.bytes().all(|b| b.is_ascii_alphanumeric()))
}
/// Removes orphaned `.jalantol-kit-XXXXXX` SQLCipher temp DBs (and WAL/SHM sidecars)
/// left in `into` when a recovery-kit restore is hard-cancelled or fails.
fn sweep_kit_staging(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_file() && entry.file_name().to_str().is_some_and(is_kit_stage_name) {
            let _ = std::fs::remove_file(&path);
        }
    }
}
/// Removes orphaned `.jalantol-XXXXXX` staging files inside `dir` after a hard-cancelled restore.
fn sweep_staging(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            sweep_staging(&path);
        } else if meta.is_file()
            && entry.file_name().to_str().is_some_and(|n| {
                n.strip_prefix(".jalantol-").is_some_and(|tail| {
                    tail.len() == 6 && tail.bytes().all(|b| b.is_ascii_alphanumeric())
                })
            })
        {
            let _ = std::fs::remove_file(&path);
        }
    }
}
/// Reaps a detached launcher child on Unix so `open`/`xdg-open` never leave zombies.
fn reap(child: Child) {
    #[cfg(unix)]
    {
        let mut child = child;
        let _ = thread::Builder::new()
            .name("reap-helper".into())
            .spawn(move || {
                let _ = child.wait();
            });
    }
    #[cfg(not(unix))]
    drop(child);
}
/// Live transfer counters for the currently running share, or null when stopped/locked.
#[tauri::command]
async fn share_stats(state: tauri::State<'_, Shared>) -> Result<Value> {
    let target = {
        let mut s = state.lock().unwrap();
        if s.lock_now() || s.key_hidden {
            None
        } else {
            s.share.as_ref().map(|r| (r.url.clone(), r.key.clone()))
        }
    };
    let Some((url, key)) = target else {
        return Ok(Value::Null);
    };
    tauri::async_runtime::spawn_blocking(move || {
        let stats_url = format!("{}/stats", url.trim_end_matches('/'));
        client()
            .ok()
            .and_then(|c| {
                c.get(&stats_url)
                    .bearer_auth(key.as_str())
                    .timeout(Duration::from_secs(3))
                    .send()
                    .ok()
            })
            .filter(|r| r.status().is_success())
            .and_then(|r| r.json::<Value>().ok())
            .unwrap_or(Value::Null)
    })
    .await
    .map_err(error)
}
/// Validates a dropped path is an existing local directory.
#[tauri::command]
fn check_folder(state: tauri::State<'_, Shared>, path: PathBuf) -> Result<String> {
    if state.lock().unwrap().lock_now() {
        return Err("Unlock Jalantol first.".into());
    }
    if !path.is_absolute() || !path.is_dir() {
        return Err("Drop a folder, not a file.".into());
    }
    Ok(path.to_string_lossy().into_owned())
}
/// Reveals an existing local folder (or highlights a conflicted file inside it) in the OS file manager.
#[tauri::command]
fn reveal_path(state: tauri::State<'_, Shared>, path: PathBuf, rel: Option<String>) -> Result<()> {
    if state.lock().unwrap().lock_now() {
        return Err("Unlock Jalantol first.".into());
    }
    if !path.is_absolute() || !path.exists() {
        return Err("Choose an existing folder or file.".into());
    }
    let target = if let Some(rel) = rel.filter(|r| !r.is_empty()) {
        let base = path.canonicalize().map_err(error)?;
        let candidate = base.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        match candidate.canonicalize() {
            Ok(real) if real.starts_with(&base) => real,
            _ => base,
        }
    } else {
        path
    };
    if target.is_file() {
        reveal_file(&target);
    } else {
        reveal(&target);
    }
    Ok(())
}
/// Strips the Windows `\\?\` verbatim prefix from canonicalized paths so
/// `explorer.exe` and `explorer /select,` resolve the target instead of Documents.
fn plain_path(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}
/// Formats the Windows `explorer.exe` `/select,"<path>"` raw argument so paths
/// with spaces are highlighted instead of falling back to Documents.
#[cfg(any(windows, test))]
fn explorer_select_arg(file: &Path) -> Option<std::ffi::OsString> {
    let clean = plain_path(file);
    if clean.to_string_lossy().contains('"') {
        return None;
    }
    let mut raw = std::ffi::OsString::from("/select,\"");
    raw.push(clean.as_os_str());
    raw.push("\"");
    Some(raw)
}
/// Highlights a file in the OS file manager when supported, or opens its parent folder.
fn reveal_file(file: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let Some(raw) = explorer_select_arg(file) else {
            if let Some(parent) = file.parent() {
                reveal(parent);
            }
            return;
        };
        if let Ok(child) = clean_command("explorer")
            .raw_arg(raw)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            reap(child);
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(child) = clean_command("open")
            .arg("-R")
            .arg(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            reap(child);
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(parent) = file.parent() {
            reveal(parent);
        }
    }
}
/// Opens a folder in the file manager, best effort.
fn reveal(folder: &Path) {
    let target = if cfg!(windows) {
        plain_path(folder)
    } else {
        folder.to_path_buf()
    };
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Ok(child) = clean_command(program)
        .arg(&target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        reap(child);
    }
}
#[tauri::command]
async fn start_drive(
    app: tauri::AppHandle,
    state: tauri::State<'_, Shared>,
    config: Config,
) -> Result<()> {
    let shared = state.inner().clone();
    unlocked(&shared, "start Drive backup")?;
    let res = tauri::async_runtime::spawn_blocking(move || launch(&shared, config, true))
        .await
        .map_err(error)?;
    emit_status(&app, state.inner());
    res
}
#[tauri::command]
async fn drive_request(
    app: tauri::AppHandle,
    state: tauri::State<'_, Shared>,
    body: Value,
) -> Result<Value> {
    let op = body["op"].as_str().ok_or("Invalid request")?.to_owned();
    let (port, owner) = {
        let mut s = state.lock().unwrap();
        if op == "lock" {
            s.locked = true;
            drop(s);
            emit_status(&app, state.inner());
            return Ok(json!({}));
        }
        if s.lock_now() {
            return Err("Desktop locked".into());
        }
        if op == "activity" {
            s.touch_input();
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
async fn unlock(app: tauri::AppHandle, state: tauri::State<'_, Shared>) -> Result<()> {
    let shared = state.inner().clone();
    let claimed = claim_unlock(&shared)?;
    let mut cmd = agent()?;
    cmd.arg("unlock");
    let task = shared.clone();
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _claimed = claimed;
        run_capture_in(&task, cmd, None, Duration::from_secs(300), Slot::Unlock)
    })
    .await
    .map_err(error)??;
    if !o.ok {
        return Err(o.failure(
            "Authenticate locally with Windows Hello or your password, macOS or polkit, and unlock the OS keyring.",
        ));
    }
    {
        let mut s = shared.lock().unwrap();
        s.touch_input();
        s.locked = false;
        s.key_hidden = false;
    }
    emit_status(&app, &shared);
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
        "notice":if locked { "" } else { &s.share_notice },"saved":if locked { None } else { saved },"locked":locked,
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
        let mut cmd = executable()?;
        cmd.args(["service", "list", "--json"]);
        let Ok(out) = run_bounded(cmd, Duration::from_secs(15)) else {
            return Ok(json!([]));
        };
        if !out.ok {
            return Ok(json!([]));
        }
        Ok(serde_json::from_str(&out.out).unwrap_or_else(|_| json!([])))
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
        let mut cmd = executable()?;
        cmd.args(["service", "uninstall", "--name", &name]);
        let out = run_bounded(cmd, Duration::from_secs(30))?;
        if !out.ok {
            return Err(out.failure("Could not remove the background service."));
        }
        Ok(out.out.trim().to_owned())
    })
    .await
    .map_err(error)?
}
#[tauri::command]
fn desktop_summary(state: tauri::State<Shared>) -> Value {
    summary_json(&mut state.lock().unwrap())
}
#[tauri::command]
fn share_presets(state: tauri::State<Shared>) -> Vec<ShareOptions> {
    if state.lock().unwrap().lock_now() {
        return Vec::new();
    }
    load_share_presets()
}
#[tauri::command]
fn delete_share_preset(state: tauri::State<Shared>, folder: PathBuf) -> Result<Vec<ShareOptions>> {
    unlocked(state.inner(), "remove a saved share preset")?;
    let path = share_presets_path()?;
    let mut list = load_share_presets();
    list.retain(|x| x.folder != folder);
    let _ = save(&path, &serde_json::to_vec(&list).unwrap_or_default());
    Ok(list)
}
#[tauri::command]
fn sync_presets(state: tauri::State<Shared>) -> Vec<SyncOptions> {
    if state.lock().unwrap().lock_now() {
        return Vec::new();
    }
    load_sync_presets()
}
#[tauri::command]
fn delete_sync_preset(
    state: tauri::State<Shared>,
    host: String,
    folder: PathBuf,
) -> Result<Vec<SyncOptions>> {
    unlocked(state.inner(), "remove a saved sync preset")?;
    let path = sync_presets_path()?;
    let mut list = load_sync_presets();
    list.retain(|x| !(x.host == host && x.folder == folder));
    let _ = save(&path, &serde_json::to_vec(&list).unwrap_or_default());
    Ok(list)
}
#[tauri::command]
async fn start_share(
    app: tauri::AppHandle,
    state: tauri::State<'_, Shared>,
    options: ShareOptions,
) -> Result<Value> {
    let shared = state.inner().clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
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
            drop(s);
            drop(sharing);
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
        record_share_preset(&options);
        Ok(info)
    })
    .await
    .map_err(error)?;
    emit_status(&app, state.inner());
    res
}
/// Input on the share page keeps the desktop unlocked, as on the dashboard.
#[tauri::command]
fn share_activity(state: tauri::State<Shared>) {
    let mut s = state.lock().unwrap();
    if !s.lock_now() {
        s.touch_input();
    }
}
/// Stopping is always allowed, even while locked: it only takes access away.
#[tauri::command]
async fn stop_share(app: tauri::AppHandle, state: tauri::State<'_, Shared>) -> Result<()> {
    let sharing = state.lock().unwrap().share.take();
    emit_status(&app, state.inner());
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
fn resume_share(app: tauri::AppHandle, shared: Shared) {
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
        let mut unused_share = None;
        {
            let mut s = shared.lock().unwrap();
            s.share_starting = false;
            match result {
                Ok(sharing) if !s.quitting => {
                    s.share = Some(sharing);
                    s.touch_input();
                    if s.idle_seconds == 0 {
                        s.idle_seconds = SHARE_IDLE_SECONDS;
                    }
                    record(&log, &format!("share: shared {folder} again at startup"));
                }
                Ok(sharing) => unused_share = Some(sharing),
                Err(e) => s.share_notice = format!("Could not share {folder} again: {e}"),
            }
        }
        drop(unused_share);
        emit_status(&app, &shared);
    });
}

fn default_max_change() -> Option<u8> {
    Some(30)
}
fn yes() -> bool {
    true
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
    /// The background sync also runs soon after a change.
    #[serde(default = "yes")]
    watch: bool,
    /// Skip common OS & build junk (Thumbs.db, node_modules/, target/, etc.).
    #[serde(default)]
    exclude_junk: bool,
    /// Optional transfer speed limit in MB/s (None/0 = unlimited).
    #[serde(default)]
    limit_mb_s: Option<u32>,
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
        } else if self.mode == "two-way" && self.delete {
            // Off: without this, deletions keep a limit of their own.
            args.push("--max-change=100".into());
        }
        if self.exclude_junk {
            args.push("--exclude-junk".into());
        }
        if let Some(mb) = self.limit_mb_s.filter(|&n| (1..=10000).contains(&n)) {
            args.push(format!("--limit={mb}M").into());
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
        .filter(|rest| rest.ends_with("both versions kept)"))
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
        "progress": if locked { "" } else { &s.sync_progress },
        "last": if locked { None } else { s.sync_last.clone() }})
}
fn unlocked(shared: &Shared, what: &str) -> Result<()> {
    let mut s = shared.lock().unwrap();
    if s.lock_now() {
        return Err(format!("Jalantol is locked. Unlock it to {what}."));
    }
    s.touch_input();
    if s.idle_seconds == 0 {
        s.idle_seconds = SHARE_IDLE_SECONDS;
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
            while lines
                .by_ref()
                .take(MAX_LINE as u64)
                .read_until(b'\n', &mut line)
                .is_ok_and(|n| n > 0)
            {
                let text = redact(String::from_utf8_lossy(&line).trim());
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
        if s.quitting {
            s.sync_starting = false;
            drop(s);
            let _ = child.kill();
            let _ = child.wait();
            return Err("Sync stopped because Jalantol is closing.".into());
        }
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
fn keep_args(
    mode: &str,
    keep: Option<&str>,
    path: Option<String>,
    paths: Option<Vec<String>>,
) -> Result<Vec<String>> {
    let list: Vec<String> = match paths {
        Some(v) if !v.is_empty() => v,
        _ => path.into_iter().collect(),
    };
    match (keep, list.is_empty()) {
        (None, true) => Ok(Vec::new()),
        (Some(side @ ("local" | "remote")), false)
            if mode == "two-way"
                && list
                    .iter()
                    .all(|p| !p.is_empty() && !p.chars().any(char::is_control)) =>
        {
            let mut out = Vec::with_capacity(list.len());
            for p in list {
                out.push(format!("--keep-{side}={p}"));
            }
            Ok(out)
        }
        _ => Err("Choose a version to keep.".into()),
    }
}
/// Runs one sync, or its plan with `dry`. `keep` ("local" or "remote") with
/// `path` (or `paths` for bulk resolution) settles conflicts with one side's version.
#[tauri::command]
async fn run_sync(
    app: tauri::AppHandle,
    state: tauri::State<'_, Shared>,
    options: SyncOptions,
    dry: bool,
    keep: Option<String>,
    path: Option<String>,
    paths: Option<Vec<String>>,
) -> Result<Value> {
    let shared = state.inner().clone();
    let app_clone = app.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "sync")?;
        let mut cmd = executable()?;
        cmd.args(options.args()?);
        if dry {
            cmd.arg("--dry-run");
        }
        cmd.args(keep_args(&options.mode, keep.as_deref(), path, paths)?);
        if let Ok(path) = sync_settings() {
            let _ = save(&path, &serde_json::to_vec(&options).unwrap_or_default());
        }
        record_sync_preset(&options);
        emit_status(&app_clone, &shared);
        let result = run_tracked_sync(&shared, cmd)?;
        let out_clean = result
            .out
            .lines()
            .map(redact)
            .collect::<Vec<_>>()
            .join("\n");
        let err_clean = result
            .err
            .lines()
            .map(redact)
            .collect::<Vec<_>>()
            .join("\n");
        let value = json!({"ok": result.ok, "code": result.code, "out": out_clean, "err": err_clean,
            "conflicts": conflicts(&out_clean), "dry": dry});
        shared.lock().unwrap().sync_last = Some(value.clone());
        Ok(value)
    })
    .await
    .map_err(error)?;
    emit_status(&app, state.inner());
    res
}
/// Copies a conflicted local file to a non-clobbering sibling `(local copy ...)`
/// so the user can accept the remote version without losing local edits.
#[tauri::command]
async fn keep_both_conflict(
    state: tauri::State<'_, Shared>,
    options: SyncOptions,
    path: String,
) -> Result<String> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "keep both versions of a conflicted file")?;
        if !options.folder.is_absolute() || !options.folder.is_dir() {
            return Err("Choose an existing local folder.".into());
        }
        let rel = path.trim().replace('\\', "/");
        if rel.is_empty()
            || rel.starts_with('/')
            || rel
                .split('/')
                .any(|s| s.is_empty() || s == "." || s == "..")
        {
            return Err("Invalid file path.".into());
        }
        let base = options.folder.canonicalize().map_err(error)?;
        let candidate = base.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        let local_real = candidate
            .canonicalize()
            .map_err(|_| "Local file not found.".to_owned())?;
        if !local_real.starts_with(&base) || !local_real.is_file() {
            return Err("Local file is outside the synced folder.".into());
        }
        let parent = local_real.parent().ok_or("Invalid file parent.")?;
        let fname = local_real
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Invalid file name.")?;
        let (stem, ext) = match fname.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
            _ => (fname, String::new()),
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let mut dest_path = None;
        for n in 0..100u32 {
            let suffix = if n == 0 {
                format!(" (local copy {stamp})")
            } else {
                format!(" (local copy {stamp}-{n})")
            };
            let try_path = parent.join(format!("{stem}{suffix}{ext}"));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&try_path)
            {
                Ok(mut out) => {
                    let mut src = std::fs::File::open(&local_real).map_err(error)?;
                    if let Err(e) = std::io::copy(&mut src, &mut out).and_then(|_| out.sync_all()) {
                        drop(out);
                        let _ = std::fs::remove_file(&try_path);
                        return Err(error(e));
                    }
                    dest_path = Some(try_path);
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(error(e)),
            }
        }
        let saved = dest_path.ok_or("Could not choose a copy name.")?;
        let rel_saved = saved
            .strip_prefix(&base)
            .unwrap_or(&saved)
            .to_string_lossy()
            .replace('\\', "/");
        Ok(rel_saved)
    })
    .await
    .map_err(error)?
}
/// Stops the running sync. Finished files stay; the next sync continues.
#[tauri::command]
async fn cancel_sync(app: tauri::AppHandle, state: tauri::State<'_, Shared>) -> Result<()> {
    let child = {
        let mut s = state.lock().unwrap();
        if s.lock_now() {
            return Ok(());
        }
        s.sync.take()
    };
    if let Some(mut child) = child {
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let _ = child.kill();
            let _ = child.wait();
        })
        .await;
    }
    emit_status(&app, state.inner());
    Ok(())
}
/// Tests latency and throughput to a Jalantol share (`jalantol ping HOST --json`).
#[tauri::command]
async fn test_sync_link(state: tauri::State<'_, Shared>, host: String) -> Result<Value> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "test the share connection")?;
        let options = SyncOptions {
            host,
            folder: PathBuf::new(),
            mode: String::new(),
            delete: false,
            replace: false,
            max_change: default_max_change(),
            interval: default_interval(),
            exclude_junk: false,
            limit_mb_s: None,
            watch: true,
        };
        let host = options.host()?;
        let mut cmd = executable()?;
        cmd.args(["ping", &host, "--json"]);
        let out = run_bounded(cmd, Duration::from_secs(20))?;
        if !out.ok {
            return Err(
                out.failure("Could not reach the share. Check the host address and access key.")
            );
        }
        serde_json::from_str(out.out.trim()).map_err(|_| "Unexpected speed test response.".into())
    })
    .await
    .map_err(error)?
}
/// Compares the local and remote versions of a conflicted file (metadata + up to 32 KiB UTF-8 text).
#[tauri::command]
async fn compare_conflict(
    state: tauri::State<'_, Shared>,
    options: SyncOptions,
    path: String,
) -> Result<Value> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "compare conflicted files")?;
        let host = options.host()?;
        if !options.folder.is_absolute() || !options.folder.is_dir() {
            return Err("Choose an existing local folder.".into());
        }
        let rel = path.trim().replace('\\', "/");
        if rel.is_empty()
            || rel.starts_with('/')
            || rel
                .split('/')
                .any(|s| s.is_empty() || s == "." || s == "..")
        {
            return Err("Invalid file path.".into());
        }
        let base = options.folder.canonicalize().map_err(error)?;
        let candidate = base.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        let local_real = candidate
            .canonicalize()
            .map_err(|_| "Local file not found.".to_owned())?;
        if !local_real.starts_with(&base) || !local_real.is_file() {
            return Err("Local file is outside the synced folder.".into());
        }
        let meta = std::fs::metadata(&local_real).map_err(error)?;
        let local_size = meta.len();
        let local_modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());

        // Inspect remote size and mtime via `jalantol ls --json` before fetching any content.
        let parent_dir = rel.rsplit_once('/').map_or("", |(d, _)| d);
        let mut ls_cmd = executable()?;
        ls_cmd.args(["ls", &host, "--json"]);
        if !parent_dir.is_empty() {
            ls_cmd.arg("--").arg(parent_dir);
        }
        let (ls_ok, ls_bytes, ls_err) =
            run_bounded_bytes(ls_cmd, Duration::from_secs(15), 16 * 1024 * 1024)?;
        if !ls_ok {
            let line = ls_err
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or_default()
                .trim()
                .trim_start_matches("Error: ");
            return Err(if line.is_empty() {
                "Could not inspect the remote file. Check the share address and access key.".into()
            } else {
                redact(line)
            });
        }
        let (remote_size, remote_modified): (Option<u64>, Option<u64>) =
            serde_json::from_slice::<Value>(&ls_bytes)
                .ok()
                .and_then(|v| {
                    v["entries"].as_array().and_then(|list| {
                        list.iter()
                            .find(|e| e["path"].as_str() == Some(rel.as_str()))
                            .map(|e| (e["size"].as_u64(), e["modified"].as_u64()))
                    })
                })
                .unwrap_or((None, None));

        const MAX_PREVIEW: u64 = 256 * 1024;
        const TEXT_CAP: usize = 32 * 1024;
        let to_text = |bytes: &[u8]| -> Option<String> {
            if bytes.contains(&0) {
                return None;
            }
            let s = std::str::from_utf8(bytes).ok()?;
            if s.len() > TEXT_CAP {
                let mut end = TEXT_CAP;
                while end > 0 && !s.is_char_boundary(end) {
                    end -= 1;
                }
                Some(format!("{}\n… (truncated)", &s[..end]))
            } else {
                Some(s.to_owned())
            }
        };

        let local_text = if local_size <= MAX_PREVIEW {
            std::fs::File::open(&local_real).ok().and_then(|f| {
                let mut buf = Vec::new();
                f.take(MAX_PREVIEW + 1).read_to_end(&mut buf).ok()?;
                (buf.len() as u64 <= MAX_PREVIEW)
                    .then(|| to_text(&buf))
                    .flatten()
            })
        } else {
            None
        };
        let remote_text = if local_text.is_some() && remote_size.is_some_and(|s| s <= MAX_PREVIEW) {
            let mut get_cmd = executable()?;
            get_cmd.args(["get", &host, "--", &rel, "-"]);
            let (ok, raw, err_out) =
                run_bounded_bytes(get_cmd, Duration::from_secs(15), MAX_PREVIEW + 1)?;
            if !ok {
                let line = err_out
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or_default()
                    .trim()
                    .trim_start_matches("Error: ");
                return Err(if line.is_empty() {
                    "Could not fetch the remote file for comparison.".into()
                } else {
                    redact(line)
                });
            }
            if raw.len() as u64 <= MAX_PREVIEW {
                to_text(&raw)
            } else {
                None
            }
        } else {
            None
        };
        let text_preview = local_text.is_some() && remote_text.is_some();
        const MAX_IMG: u64 = 512 * 1024;
        let img_mime = match rel
            .rsplit('.')
            .next()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("png") => Some("image/png"),
            Some("jpg" | "jpeg") => Some("image/jpeg"),
            Some("webp") => Some("image/webp"),
            Some("gif") => Some("image/gif"),
            _ => None,
        };
        let to_b64_url = |mime: &str, data: &[u8]| -> String {
            const TBL: &[u8; 64] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut out = String::with_capacity(mime.len() + 14 + data.len().div_ceil(3) * 4);
            out.push_str("data:");
            out.push_str(mime);
            out.push_str(";base64,");
            for chunk in data.chunks(3) {
                let n = ((chunk[0] as u32) << 16)
                    | ((*chunk.get(1).unwrap_or(&0) as u32) << 8)
                    | (*chunk.get(2).unwrap_or(&0) as u32);
                out.push(TBL[((n >> 18) & 63) as usize] as char);
                out.push(TBL[((n >> 12) & 63) as usize] as char);
                out.push(if chunk.len() > 1 {
                    TBL[((n >> 6) & 63) as usize] as char
                } else {
                    '='
                });
                out.push(if chunk.len() > 2 {
                    TBL[(n & 63) as usize] as char
                } else {
                    '='
                });
            }
            out
        };
        let (local_image, remote_image) = if let Some(mime) = img_mime
            && !text_preview
            && local_size <= MAX_IMG
            && remote_size.is_some_and(|s| s <= MAX_IMG)
        {
            let loc = std::fs::File::open(&local_real).ok().and_then(|f| {
                let mut buf = Vec::new();
                f.take(MAX_IMG + 1).read_to_end(&mut buf).ok()?;
                (buf.len() as u64 <= MAX_IMG).then(|| to_b64_url(mime, &buf))
            });
            let rem = if loc.is_some() {
                let mut get_cmd = executable()?;
                get_cmd.args(["get", &host, "--", &rel, "-"]);
                run_bounded_bytes(get_cmd, Duration::from_secs(15), MAX_IMG + 1)
                    .ok()
                    .and_then(|(ok, raw, _)| {
                        (ok && raw.len() as u64 <= MAX_IMG).then(|| to_b64_url(mime, &raw))
                    })
            } else {
                None
            };
            if loc.is_some() && rem.is_some() {
                (loc, rem)
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        let image_preview = local_image.is_some() && remote_image.is_some();
        Ok(json!({
            "path": rel,
            "local_size": local_size,
            "local_modified": local_modified,
            "remote_size": remote_size,
            "remote_modified": remote_modified,
            "text_preview": text_preview,
            "local_text": if text_preview { local_text } else { None },
            "remote_text": if text_preview { remote_text } else { None },
            "image_preview": image_preview,
            "local_image": local_image,
            "remote_image": remote_image,
        }))
    })
    .await
    .map_err(error)?
}
/// Whether this computer has a key for the share, as `jalantol key status`
/// says it (with its fingerprint, never the key).
#[tauri::command]
async fn sync_key_status(state: tauri::State<'_, Shared>, host: String) -> Result<String> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "check a stored key")?;
        let options = SyncOptions {
            host,
            folder: PathBuf::new(),
            mode: String::new(),
            delete: false,
            replace: false,
            max_change: default_max_change(),
            interval: default_interval(),
            exclude_junk: false,
            limit_mb_s: None,
            watch: true,
        };
        let host = options.host()?;
        let mut cmd = executable()?;
        cmd.args(["key", "status", &host]);
        let out = run_bounded(cmd, Duration::from_secs(15))?;
        let text = if out.ok { &out.out } else { &out.err };
        Ok(redact(
            text.lines()
                .next()
                .unwrap_or_default()
                .trim_start_matches("Error: "),
        ))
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
            exclude_junk: false,
            limit_mb_s: None,
            watch: true,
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
            "on" => {
                if options.watch {
                    cmd.arg("--watch");
                }
                cmd.args(["--schedule", options.schedule_interval()?])
            }
            "off" => cmd.arg("--unschedule"),
            "status" => cmd.arg("--schedule-status"),
            _ => return Err("Unknown schedule action.".into()),
        };
        let out = run_bounded(cmd, Duration::from_secs(30))?;
        if !out.ok {
            return Err(out.failure("The schedule could not be changed."));
        }
        if action != "status"
            && let Ok(path) = sync_settings()
        {
            let _ = save(&path, &serde_json::to_vec(&options).unwrap_or_default());
        }
        Ok(out.out.trim().to_owned())
    })
    .await
    .map_err(error)?
}

/// The folders this computer syncs on a schedule, however they were set up.
#[tauri::command]
async fn synced_folders(state: tauri::State<'_, Shared>) -> Result<Value> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "see the synced folders")?;
        let mut cmd = executable()?;
        cmd.args(["schedules", "--json"]);
        let out = run_bounded(cmd, Duration::from_secs(30))?;
        if !out.ok {
            return Err(out.failure("The synced folders could not be read."));
        }
        serde_json::from_str(&out.out).map_err(error)
    })
    .await
    .map_err(error)?
}

/// Ends one of them. The files on both sides stay as they are.
#[tauri::command]
async fn stop_synced(state: tauri::State<'_, Shared>, host: String, folder: String) -> Result<()> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        unlocked(&shared, "change the schedule")?;
        let mut cmd = executable()?;
        cmd.args(["sync", "--unschedule", "--", &host, &folder]);
        let out = run_bounded(cmd, Duration::from_secs(30))?;
        if !out.ok {
            return Err(out.failure("The schedule could not be changed."));
        }
        Ok(())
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
        let out = run_bounded(cmd, Duration::from_secs(15))?;
        let log_path = out
            .out
            .lines()
            .find_map(|l| l.strip_prefix("Log: "))
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .ok_or("No scheduled sync log found for this share and folder.")?;
        let mut f = std::fs::File::open(log_path)
            .map_err(|_| "No sync log entries yet. Wait for the first scheduled run.")?;
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let skip = len.saturating_sub(65_536);
        if skip > 0 {
            use std::io::{Seek, SeekFrom};
            let _ = f.seek(SeekFrom::Start(skip));
        }
        let mut raw = Vec::with_capacity((len - skip).min(65_536) as usize);
        let _ = f.take(65_536).read_to_end(&mut raw);
        let content = String::from_utf8_lossy(&raw);
        let lines: Vec<String> = content.lines().map(redact).collect();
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
        let mut cmd = executable()?;
        cmd.args(["trash", "list"]).arg(&folder);
        let out = run_bounded(cmd, Duration::from_secs(30))?;
        if !out.ok {
            return Err(out.failure("Could not list .jalantol-trash."));
        }
        Ok(out.out.trim().to_owned())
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
            if p.is_empty() || p.chars().any(char::is_control) {
                return Err("Choose a file path to restore.".into());
            }
            cmd.arg("--").arg(p);
        } else {
            return Err("Choose a file path or trash day to restore.".into());
        }
        let out = run_bounded(cmd, Duration::from_secs(60))?;
        if !out.ok {
            return Err(out.failure("Could not restore from .jalantol-trash."));
        }
        Ok(out.out.trim().to_owned())
    })
    .await
    .map_err(error)?
}

/// Pauses supervision, compacts & verifies the device catalog offline, and restarts the agent.
#[tauri::command]
async fn compact_catalog(state: tauri::State<'_, Shared>, device: String) -> Result<String> {
    unlocked(state.inner(), "compact the Drive catalog")?;
    let dev = device.trim().to_owned();
    if dev.is_empty() || !valid_device_name(&dev) {
        return Err("Invalid device name.".into());
    }
    let shared = state.inner().clone();
    let busy = claim(&shared, "catalog compaction", false)?;
    let (running, config) = {
        let mut s = shared.lock().unwrap();
        let config = s.config.clone();
        (s.running.take(), config)
    };
    let out = tauri::async_runtime::spawn_blocking(move || {
        let restart = running.is_some().then_some(config).flatten();
        if let Some(mut r) = running {
            r.stop(STOP_GRACE);
        }
        let res = agent().and_then(|mut cmd| {
            cmd.args(["vacuum", "--device", &dev]);
            run_capture(&shared, cmd, None, Duration::from_secs(1800))
        });
        // The agent comes back even if compacting failed; a failed start is
        // in the notice, and the monitor tries again.
        if let Some(config) = restart {
            let _ = relaunch(&shared, busy, config);
        }
        res
    })
    .await
    .map_err(error)??;
    if !out.ok {
        return Err(out.failure("Could not compact the catalog."));
    }
    Ok(out.out.trim().to_owned())
}

/// Returns free disk space (bytes) on the volume containing `path`, or None if unavailable.
#[tauri::command]
async fn disk_free(state: tauri::State<'_, Shared>, path: PathBuf) -> Result<Option<u64>> {
    unlocked(state.inner(), "check disk space")?;
    if !path.is_absolute() || !path.is_dir() {
        return Ok(None);
    }
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(windows)]
        {
            let mut cmd = clean_command("powershell.exe");
            cmd.env("JT_PATH", &path)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "$r=[IO.Path]::GetPathRoot($env:JT_PATH);if($r){[IO.DriveInfo]::new($r).AvailableFreeSpace}",
                ]);
            run_bounded(cmd, Duration::from_secs(4))
                .ok()
                .filter(|o| o.ok)
                .and_then(|o| o.out.trim().parse::<u64>().ok())
        }
        #[cfg(not(windows))]
        {
            let mut cmd = clean_command("df");
            cmd.args(["-Pk", "--"]).arg(&path);
            run_bounded(cmd, Duration::from_secs(4))
                .ok()
                .filter(|o| o.ok)
                .and_then(|o| {
                    o.out
                        .lines()
                        .nth(1)
                        .and_then(|l| l.split_whitespace().nth(3))
                        .and_then(|kb| kb.parse::<u64>().ok())
                        .map(|kb| kb.saturating_mul(1024))
                })
        }
    })
    .await
    .map_err(error)
}

/// Lists Drive backup runs for a device directly from Google Drive (no recovery kit needed).
#[tauri::command]
async fn drive_timeline(state: tauri::State<'_, Shared>, device: String) -> Result<String> {
    unlocked(state.inner(), "inspect Drive backup timeline")?;
    let dev = device.trim().to_owned();
    if dev.is_empty() || !valid_device_name(&dev) {
        return Err("Enter a valid device name.".into());
    }
    let shared = state.inner().clone();
    let busy = claim(&shared, "Drive timeline", false)?;
    let mut cmd = agent()?;
    cmd.args(["restore-drive", "--device", &dev, "--timeline"]);
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_capture(&shared, cmd, None, Duration::from_secs(600))
    })
    .await
    .map_err(error)??;
    if !o.ok {
        return Err(o.failure("Could not read backup runs from Google Drive."));
    }
    Ok(o.out.trim().to_owned())
}

/// Restores backups directly from Google Drive without a `.jtkit` file.
#[tauri::command]
async fn restore_from_drive(
    state: tauri::State<'_, Shared>,
    device: String,
    into: PathBuf,
    before: Option<String>,
    backup: String,
    resume_folder: Option<PathBuf>,
) -> Result<Value> {
    unlocked(state.inner(), "restore directly from Google Drive")?;
    let dev = device.trim().to_owned();
    if dev.is_empty() || !valid_device_name(&dev) {
        return Err("Enter a valid device name.".into());
    }
    if !into.is_absolute() || !into.is_dir() {
        return Err("Choose an existing destination folder.".into());
    }
    let clean_before = before
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    if let Some(b) = &clean_before
        && (b.starts_with('-') || b.chars().any(char::is_control))
    {
        return Err(
            "Enter a valid timestamp for --before (e.g. 2026-12-28T10:00:00+07:00).".into(),
        );
    }
    let (output, resuming) = if let Some(prev) = resume_folder {
        if !prev.is_absolute() || !prev.is_dir() || prev.parent() != Some(into.as_path()) {
            return Err("Could not find the interrupted restore folder to resume.".into());
        }
        (prev, true)
    } else {
        let out = (1..1000)
            .map(|n| {
                into.join(if n == 1 {
                    format!("Restored from Drive ({dev})")
                } else {
                    format!("Restored from Drive ({dev}) ({n})")
                })
            })
            .find(|p| !p.exists())
            .ok_or("Too many restored folders here")?;
        (out, false)
    };
    let shared = state.inner().clone();
    let busy = claim(&shared, "restore", false)?;
    shared.lock().unwrap().cancelled = false;
    let mut cmd = agent()?;
    cmd.args(["restore-drive", "--device", &dev]).arg(&output);
    if let Some(b) = &clean_before {
        cmd.arg(format!("--before={b}"));
    }
    if resuming {
        cmd.arg("--resume");
    }
    if !backup.trim().is_empty() {
        cmd.env("JALANTOL_BACKUP_KEY", backup.trim());
    }
    let o = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        run_capture(&shared, cmd, None, Duration::from_secs(48 * 3600))
    })
    .await
    .map_err(error)??;
    if std::mem::take(&mut state.lock().unwrap().cancelled) {
        if output.is_dir() {
            sweep_staging(&output);
            reveal(&output);
        }
        return Err(format!(
            "Restore stopped. Files restored so far are in {}.",
            output.display()
        ));
    }
    if !o.ok {
        let msg = o.failure(
            "Direct Drive restore failed. Check the device name, key, and Google sign-in.",
        );
        if output.is_dir() {
            sweep_staging(&output);
            return Err(format!("{msg} Partial files are in {}.", output.display()));
        }
        return Err(msg);
    }
    reveal(&output);
    Ok(json!({"folder": output, "summary": o.out.trim()}))
}

/// Verifies whether a pasted (or stored) backup key matches this computer's encrypted backups.
#[tauri::command]
async fn test_backup_key(state: tauri::State<'_, Shared>, key: String) -> Result<String> {
    unlocked(state.inner(), "verify a backup key")?;
    let clean = key.trim().to_owned();
    let mut cmd = agent()?;
    cmd.args(["keys", "status"]);
    if !clean.is_empty() {
        cmd.env("JALANTOL_BACKUP_KEY", &clean);
    }
    let o = tauri::async_runtime::spawn_blocking(move || run_bounded(cmd, Duration::from_secs(15)))
        .await
        .map_err(error)??;
    if !o.ok {
        return Err(o.failure("Could not verify the backup key."));
    }
    let lines: Vec<&str> = o
        .out
        .lines()
        .filter(|l| l.contains("Backup key") || l.contains("backups use"))
        .collect();
    if lines.is_empty() {
        Ok("No encrypted backups recorded on this computer yet.".into())
    } else {
        Ok(lines.join("\n"))
    }
}

/// Opens an allowlisted Google Cloud / Google Drive help link in the default browser.
#[tauri::command]
fn open_external(state: tauri::State<'_, Shared>, url: String) -> Result<()> {
    unlocked(state.inner(), "open external links")?;
    let allowed = url == "https://console.cloud.google.com"
        || url.starts_with("https://console.cloud.google.com/")
        || url.starts_with("https://drive.google.com/");
    if !allowed
        || url.len() > 512
        || url
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | ' ' | '^' | '|' | '<' | '>'))
    {
        return Err("Only Google Cloud and Google Drive links can be opened here.".into());
    }
    let mut cmd = if cfg!(windows) {
        let mut c = clean_command("rundll32");
        c.args(["url.dll,FileProtocolHandler", &url]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = clean_command("open");
        c.arg(&url);
        c
    } else {
        let mut c = clean_command("xdg-open");
        c.arg(&url);
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(reap)
        .map_err(error)
}

/// Opens the running share in the default browser. Only that address, never
/// one from the page.
#[tauri::command]
fn open_share(state: tauri::State<Shared>) -> Result<()> {
    let url = {
        let mut s = state.lock().unwrap();
        if s.lock_now() || s.key_hidden {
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
        let mut c = clean_command("rundll32");
        c.args(["url.dll,FileProtocolHandler", &url]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = clean_command("open");
        c.arg(&url);
        c
    } else {
        let mut c = clean_command("xdg-open");
        c.arg(&url);
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(reap)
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
        Some(_) if s.locked => (tray("Sharing a folder (locked)").into(), false),
        Some(r) => (r.label(), true),
        None if s.share_starting => (tray("Starting share…").into(), false),
        None => (tray("Not sharing a folder").into(), false),
    };
    say(item, &text);
    let _ = item.set_enabled(enabled);
}
/// Sets the text of a menu item, if it has another one.
fn say(item: &MenuItem<tauri::Wry>, text: &str) {
    if item.text().ok().as_deref() != Some(text) {
        let _ = item.set_text(text);
    }
}
/// Counts active Drive alerts (held uploads, Drive health/OAuth errors,
/// outside deletions/invalid copies, and failing schedules) from an
/// `op: "status"` payload so the system tray surfaces them even when the
/// dashboard window is closed.
fn drive_alerts(v: &Value) -> usize {
    // Agents that count it themselves use the same reading as
    // `drive status --check`; the rest is for older agents.
    if let Some(n) = v["attention"].as_u64() {
        return usize::try_from(n).unwrap_or(usize::MAX);
    }
    let review = usize::from(v["review"].as_u64().unwrap_or(0) > 0);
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
    held + health + damaged + failing + review
}

struct TrayItems {
    attention: MenuItem<tauri::Wry>,
    open: MenuItem<tauri::Wry>,
    label: MenuItem<tauri::Wry>,
    backup_now: MenuItem<tauri::Wry>,
    pause_drive: MenuItem<tauri::Wry>,
    drain_drive: MenuItem<tauri::Wry>,
    open_restore: MenuItem<tauri::Wry>,
    reconnect_drive: MenuItem<tauri::Wry>,
    share: MenuItem<tauri::Wry>,
    /// Items whose text only depends on the language.
    fixed: Vec<(MenuItem<tauri::Wry>, &'static str)>,
}

fn monitor(
    app: tauri::AppHandle,
    state: Shared,
    icon: Option<tauri::tray::TrayIcon<tauri::Wry>>,
    items: TrayItems,
) {
    let TrayItems {
        attention,
        open,
        label,
        backup_now,
        pause_drive,
        drain_drive,
        open_restore,
        reconnect_drive,
        share,
        fixed,
    } = items;
    let mut probed: Option<Instant> = None;
    let mut idle_backoff = false;
    let mut last_tip = String::from("Jalantol Drive");
    let mut last_summary = Value::Null;
    let mut set_tip = |tip: &str| {
        if last_tip != tip {
            if let Some(t) = &icon {
                let _ = t.set_tooltip(Some(tip));
            }
            last_tip.clear();
            last_tip.push_str(tip);
        }
    };
    loop {
        thread::sleep(POLL);
        let (restart, probe, pushed, has_restore) = {
            let mut s = state.lock().unwrap();
            if s.quitting {
                return;
            }
            s.reap_share();
            share_item(&share, &s);
            for (item, text) in &fixed {
                say(item, tray(text));
            }
            let news = s
                .share
                .as_ref()
                .map(|r| r.desk.lock().unwrap().news())
                .unwrap_or_default();
            for text in news.into_iter().chain(std::mem::take(&mut s.news)) {
                notify(&app, &text);
            }
            if s.running.is_none()
                && !s.down_told
                && s.down_since.is_some_and(|t| t.elapsed() >= TELL_DOWN)
            {
                s.down_told = true;
                let why = why(&s.notice);
                notify(
                    &app,
                    &either(
                        format!("Your Google Drive backup is not running. {why}"),
                        format!("Cadangan Google Drive Anda tidak berjalan. {why}"),
                    ),
                );
            }
            let needs = s.attention();
            say(
                &attention,
                &match needs.as_slice() {
                    [] => tray("Nothing needs attention").to_owned(),
                    [(one, _)] => format!("⚠ {one}"),
                    more => {
                        let n = more.len();
                        either(
                            format!("⚠ {n} things need attention"),
                            format!("⚠ {n} hal perlu perhatian"),
                        )
                    }
                },
            );
            let _ = attention.set_enabled(!needs.is_empty());
            if s.running
                .as_mut()
                .is_some_and(|r| r.child.try_wait().ok().flatten().is_some())
            {
                s.running.take();
                s.healthy_since = None;
                s.down_since.get_or_insert_with(Instant::now);
                s.notice = "The backup agent stopped. Starting it again.".into();
            }
            if s.restarts > 0
                && s.running.is_some()
                && s.healthy_since
                    .is_some_and(|t| t.elapsed() >= HEALTHY_RESET)
            {
                s.restarts = 0;
            }
            let idle = s.running.is_none() && !s.starting && s.busy.is_none();
            let restart = if idle && s.config.is_some() {
                let wait = RESTART_WAITS[usize::from(s.restarts).min(RESTART_WAITS.len() - 1)];
                let at = Instant::now() + Duration::from_secs(wait);
                (*s.retry_at.get_or_insert(at) <= Instant::now())
                    .then(|| s.config.clone())
                    .flatten()
            } else {
                s.retry_at = None;
                None
            };
            let probe = s
                .running
                .as_ref()
                .zip(s.config.as_ref())
                .map(|(r, c)| (r.port, r.owner.clone(), c.device.clone()));
            let has_restore = !s.locked && s.config.as_ref().is_some_and(|c| c.restore.is_dir());
            let summary = summary_json(&mut s);
            let pushed = if summary != last_summary {
                last_summary = summary.clone();
                Some(summary)
            } else {
                None
            };
            (restart, probe, pushed, has_restore)
        };
        let _ = open_restore.set_enabled(has_restore);
        if let Some(payload) = pushed {
            let _ = app.emit("jalantol:status", payload);
            idle_backoff = false;
        }
        if let Some(cfg) = restart {
            if keyring_locked() {
                let mut s = state.lock().unwrap();
                s.notice = KEYRING.into();
                s.down_since.get_or_insert_with(Instant::now);
                s.retry_at = Some(Instant::now() + Duration::from_secs(8));
                drop(s);
                say(&label, tray("Waiting for the keyring"));
                continue;
            }
            {
                let mut s = state.lock().unwrap();
                s.restarts = s.restarts.saturating_add(1);
                s.retry_at = None;
            }
            say(&label, tray("Restarting agent…"));
            let _ = launch(&state, cfg, false);
            continue;
        }
        if let Some((port, key, device)) = probe {
            // Adaptive polling: poll every 4 s when active, 15 s when idle, 30 s when hidden.
            let min_gap = if hidden(&app) {
                HIDDEN_POLL
            } else if idle_backoff {
                Duration::from_secs(15)
            } else {
                Duration::ZERO
            };
            if !min_gap.is_zero() && probed.is_some_and(|t| t.elapsed() < min_gap) {
                continue;
            }
            probed = Some(Instant::now());
            let body = json!({"op":"tray_summary","device":device});
            let res = request(port, &key, &body, Duration::from_secs(5))
                .and_then(|v| {
                    if v.get("error").is_some() {
                        Err("fallback".into())
                    } else {
                        Ok(v)
                    }
                })
                .or_else(|_| {
                    request(
                        port,
                        &key,
                        &json!({"op":"status","device":device}),
                        Duration::from_secs(5),
                    )
                });
            match res {
                Ok(v) => {
                    let alerts = drive_alerts(&v);
                    state.lock().unwrap().alerts = alerts;
                    // Uploads that wait for review will not retry by themselves:
                    // they are an alert, not "pending".
                    let review = v["review"].as_u64().unwrap_or(0);
                    let count = v["count"].as_u64().unwrap_or(0).saturating_sub(review);
                    let uploading = v["uploading"].as_u64().unwrap_or(0);
                    let paused = v["paused"].as_bool().unwrap_or(false);
                    let drain = v["drain"].as_bool().unwrap_or(false);
                    let power = tray(v["power"].as_str().unwrap_or("").trim());
                    let health = v["info"]["health"]
                        .as_str()
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let auth_expired = health.contains("expired")
                        || health.contains("sign in")
                        || health.contains("reconnect")
                        || health.contains("invalid_grant");
                    idle_backoff = count == 0 && uploading == 0 && alerts == 0;
                    let mb = v["info"]["remaining"].as_u64().unwrap_or(0) as f64 / 1e6;
                    let base = if drain {
                        either(
                            format!("Pausing after current file · {count} waiting"),
                            format!("Dijeda setelah file ini · {count} menunggu"),
                        )
                    } else if paused {
                        either(
                            format!("Paused · {count} waiting · port {port}"),
                            format!("Dijeda · {count} menunggu · port {port}"),
                        )
                    } else if !power.is_empty() && count > 0 {
                        either(
                            format!("Paused ({power}) · {count} waiting"),
                            format!("Dijeda ({power}) · {count} menunggu"),
                        )
                    } else if uploading > 0 {
                        either(
                            format!("Uploading {uploading} · {mb:.1} MB left · port {port}"),
                            format!("Mengunggah {uploading} · sisa {mb:.1} MB · port {port}"),
                        )
                    } else {
                        either(
                            format!("{count} pending · {mb:.1} MB left · port {port}"),
                            format!("{count} menunggu · sisa {mb:.1} MB · port {port}"),
                        )
                    };
                    let base = if review > 0 {
                        either(
                            format!("{base} · {review} need review"),
                            format!("{base} · {review} perlu ditinjau"),
                        )
                    } else {
                        base
                    };
                    let noted = either(
                        format!("{alerts} {}", if alerts == 1 { "alert" } else { "alerts" }),
                        format!("{alerts} peringatan"),
                    );
                    if alerts > 0 {
                        say(&label, &format!("{noted} · {base}"));
                        say(&open, &format!("{} ({noted})", tray("Open Jalantol")));
                    } else {
                        say(&label, &base);
                        say(&open, tray("Open Jalantol"));
                    }
                    let tip = if alerts > 0 {
                        format!("Jalantol Drive · {noted}")
                    } else if uploading > 0 {
                        format!(
                            "Jalantol Drive · {}",
                            either(
                                format!("Uploading {uploading} ({mb:.1} MB left)"),
                                format!("Mengunggah {uploading} (sisa {mb:.1} MB)"),
                            )
                        )
                    } else {
                        "Jalantol Drive".into()
                    };
                    set_tip(&tip);
                    let pause_text = if paused {
                        "Resume Drive"
                    } else {
                        "Pause Drive 1 hour"
                    };
                    say(&pause_drive, tray(pause_text));
                    let _ = pause_drive.set_enabled(true);
                    let _ = backup_now.set_enabled(!paused);
                    let _ = drain_drive.set_enabled(!paused && uploading > 0);
                    let _ = reconnect_drive.set_enabled(auth_expired);
                }
                Err(_) => {
                    // Keep the previous alert badge & tooltip across transient timeouts.
                    say(&label, tray("Checking connection…"));
                }
            }
        } else {
            idle_backoff = true;
            say(&label, tray("Open setup to connect"));
            say(&open, tray("Open Jalantol"));
            say(&pause_drive, tray("Pause Drive 1 hour"));
            let _ = pause_drive.set_enabled(false);
            let _ = backup_now.set_enabled(false);
            let _ = drain_drive.set_enabled(false);
            let _ = reconnect_drive.set_enabled(false);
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
            [s.helper.take(), s.unlock_child.take(), s.sync.take()],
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

fn notify(app: &tauri::AppHandle, text: &str) {
    let _ = app
        .notification()
        .builder()
        .title("Jalantol")
        .body(text)
        .show();
}
/// Opens the send window with `paths`, or as it is when there are none.
/// Building a window waits for the event loop, so never from inside it.
fn open_send(app: &tauri::AppHandle, paths: Vec<PathBuf>) {
    let app = app.clone();
    thread::spawn(move || {
        if !paths.is_empty() {
            app.state::<send::Shared>().lock().unwrap().pick(paths);
        }
        if let Some(win) = app.get_webview_window("send") {
            let _ = win.eval("location.reload()");
            let _ = win.show();
            let _ = win.unminimize();
            let _ = win.set_focus();
            return;
        }
        let page = tauri::WebviewUrl::App("send.html".into());
        let _ = tauri::WebviewWindowBuilder::new(&app, "send", page)
            .title("Send with Jalantol")
            .inner_size(620.0, 760.0)
            .min_inner_size(420.0, 480.0)
            .center()
            .build();
    });
}
#[tauri::command]
fn open_send_window(app: tauri::AppHandle, paths: Vec<PathBuf>) {
    open_send(&app, paths);
}
/// Shows a page of the main window, from the send window.
#[tauri::command]
fn open_page(app: tauri::AppHandle, page: String) -> Result<()> {
    let known = ["share.html", "index.html", "setup.html", "sync.html"];
    if !known.contains(&page.split('#').next().unwrap_or_default()) {
        return Err("Unknown page.".into());
    }
    let win = app
        .get_webview_window("main")
        .ok_or("The main window is closed.")?;
    // As a JSON string, so nothing in the address can end the statement.
    win.eval(format!("location.assign({})", json!(page)))
        .map_err(error)?;
    show(&app);
    Ok(())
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
    desk::no_crash_dumps();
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
    let sends = send::Shared::default();
    send::load(&sends);
    let sending = sends.clone();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            let args = args.into_iter().map(Into::into);
            match send::arguments(args, Path::new(&cwd)) {
                Some(paths) => open_send(app, paths),
                None => show(app),
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg("--startup")
                .build(),
        )
        .manage(state)
        .manage(sends.clone())
        .invoke_handler(tauri::generate_handler![
            diagnostics,
            startup,
            pick,
            connect_google,
            reconnect_google,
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
            share_stats,
            check_folder,
            reveal_path,
            cli_services,
            stop_cli_service,
            start_share,
            stop_share,
            desktop_summary,
            share_presets,
            delete_share_preset,
            sync_presets,
            delete_sync_preset,
            open_share,
            open_external,
            compact_catalog,
            disk_free,
            drive_timeline,
            restore_from_drive,
            test_backup_key,
            sync_status,
            run_sync,
            cancel_sync,
            test_sync_link,
            compare_conflict,
            keep_both_conflict,
            sync_key_status,
            save_sync_key,
            sync_schedule,
            sync_log,
            sync_trash_list,
            sync_trash_restore,
            synced_folders,
            stop_synced,
            open_send_window,
            open_page,
            send::send_selection,
            send::send_choose,
            send::send_browse,
            send::send_survey,
            send::send_devices,
            send::send_save_key,
            send::send_start,
            send::send_jobs,
            send::send_pause,
            send::send_retry,
            send::send_remove,
            send::send_clear,
            send::send_again,
            words::language,
            send::send_reveal,
            send::send_hash,
            send::send_schedule,
            send::menu_status,
            send::menu_set,
            desk::answer_offer,
            desk::access_list,
            desk::access_add,
            desk::access_revoke,
            desk::make_link,
            desk::pick_file,
            desk::open_shared_folder,
            desk::copy_secret
        ])
        .setup(move |app| {
            // A login item keeps the path the app had when it was turned on,
            // so after an update moved the app (0.8.4 and earlier ran from
            // the folder, later ones from Jalantol.app) it would keep starting
            // the old copy. Point it at this one. Not for development builds.
            if cfg!(not(debug_assertions)) && app.autolaunch().is_enabled().unwrap_or(false) {
                let _ = app.autolaunch().enable();
            }
            // The backup starts with the app, also if the first try fails.
            {
                let mut s = app.state::<Shared>().inner().lock().unwrap();
                s.config = saved_config();
                // The page starts it at once; this is for when it cannot.
                s.retry_at = Some(Instant::now() + Duration::from_secs(20));
            }
            // "Share this folder again when Jalantol starts".
            resume_share(app.handle().clone(), app.state::<Shared>().inner().clone());
            let show_item = MenuItem::with_id(app, "show", "Open Jalantol", true, None::<&str>)?;
            let attention = MenuItem::with_id(
                app,
                "attention",
                "Nothing needs attention",
                false,
                None::<&str>,
            )?;
            let files = MenuItem::with_id(app, "send", "Send files…", true, None::<&str>)?;
            let progress =
                MenuItem::with_id(app, "progress", "Checking connection…", false, None::<&str>)?;
            let backup_now =
                MenuItem::with_id(app, "backup_now", "Back up now", false, None::<&str>)?;
            let pause_drive = MenuItem::with_id(
                app,
                "pause_drive",
                "Pause Drive 1 hour",
                false,
                None::<&str>,
            )?;
            let drain_drive = MenuItem::with_id(
                app,
                "drain_drive",
                "Pause after current file",
                false,
                None::<&str>,
            )?;
            let open_restore = MenuItem::with_id(
                app,
                "open_restore",
                "Open restore folder",
                false,
                None::<&str>,
            )?;
            let reconnect_drive = MenuItem::with_id(
                app,
                "reconnect_drive",
                "Reconnect Google Drive",
                false,
                None::<&str>,
            )?;
            let sharing =
                MenuItem::with_id(app, "share", "Not sharing a folder", false, None::<&str>)?;
            let lock_item = MenuItem::with_id(app, "lock", "Lock Jalantol", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit and stop agent", true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[
                    &show_item,
                    &attention,
                    &files,
                    &progress,
                    &backup_now,
                    &pause_drive,
                    &drain_drive,
                    &open_restore,
                    &reconnect_drive,
                    &sharing,
                    &lock_item,
                    &quit,
                ],
            )?;
            let builder = TrayIconBuilder::new()
                .icon(tauri::image::Image::from_bytes(include_bytes!(
                    "../icons/icon.png"
                ))?)
                .menu(&menu)
                .tooltip("Jalantol Drive");
            // On Windows/Linux, left-click opens the window and right-click opens the menu;
            // on macOS keep the native left-click menu-bar behavior.
            #[cfg(not(target_os = "macos"))]
            let builder = builder
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show(tray.app_handle());
                    }
                });
            let pause_for_menu = pause_drive.clone();
            let tray = builder
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    "show" => show(app),
                    "send" => open_send(app, vec![]),
                    "attention" => {
                        let needs = app.state::<Shared>().lock().unwrap().attention();
                        if let (Some((_, page)), Some(w)) =
                            (needs.first(), app.get_webview_window("main"))
                        {
                            if let Ok(url) = w.url().map_err(error).and_then(|u| {
                                u.join(page).map_err(error)
                            }) {
                                let _ = w.navigate(url);
                            }
                            show(app);
                        }
                    }
                    "backup_now" => {
                        let state = app.state::<Shared>().inner().clone();
                        thread::spawn(move || {
                            let target = {
                                let mut s = state.lock().unwrap();
                                if s.lock_now() {
                                    return;
                                }
                                s.running.as_ref().map(|r| (r.port, r.owner.clone()))
                            };
                            if let Some((port, key)) = target {
                                let _ = request(
                                    port,
                                    &key,
                                    &json!({"op": "trigger_all"}),
                                    Duration::from_secs(5),
                                );
                            }
                        });
                    }
                    "drain_drive" => {
                        let state = app.state::<Shared>().inner().clone();
                        let pause_item = pause_for_menu.clone();
                        thread::spawn(move || {
                            let target = {
                                let mut s = state.lock().unwrap();
                                if s.lock_now() {
                                    return;
                                }
                                s.running.as_ref().map(|r| (r.port, r.owner.clone()))
                            };
                            if let Some((port, key)) = target
                                && request(
                                    port,
                                    &key,
                                    &json!({"op": "tray_pause", "paused": false, "drain": true, "pause_until": 0}),
                                    Duration::from_secs(5),
                                )
                                .is_ok()
                            {
                                let _ = pause_item.set_text(tray("Resume Drive"));
                            }
                        });
                    }
                    "open_restore" => {
                        let state = app.state::<Shared>().inner();
                        let dir = {
                            let mut s = state.lock().unwrap();
                            if s.lock_now() {
                                None
                            } else {
                                s.config.as_ref().map(|c| c.restore.clone())
                            }
                        };
                        if let Some(dir) = dir
                            && dir.is_dir()
                        {
                            reveal(&dir);
                        }
                    }
                    "reconnect_drive" => {
                        let state = app.state::<Shared>().inner().clone();
                        let app_handle = app.clone();
                        thread::spawn(move || {
                            if state.lock().unwrap().lock_now() {
                                show(&app_handle);
                                return;
                            }
                            let Ok(busy) = claim(&state, "Google sign-in", false) else {
                                return;
                            };
                            let Ok(mut cmd) = agent() else {
                                return;
                            };
                            cmd.arg("login");
                            let _busy = busy;
                            let signed_in =
                                run_capture(&state, cmd, None, Duration::from_secs(300))
                                    .is_ok_and(|o| o.ok);
                            let notice = if !signed_in {
                                "Google sign-in failed or timed out.".to_owned()
                            } else if let Err(e) = reload_google(&state) {
                                format!("Signed in, but the running agent did not reconnect: {e}")
                            } else {
                                return;
                            };
                            state.lock().unwrap().notice = notice;
                            show(&app_handle);
                        });
                    }
                    "pause_drive" => {
                        let state = app.state::<Shared>().inner().clone();
                        let pause_item = pause_for_menu.clone();
                        thread::spawn(move || {
                            let target = {
                                let mut s = state.lock().unwrap();
                                if s.lock_now() {
                                    return;
                                }
                                s.running.as_ref().map(|r| (r.port, r.owner.clone()))
                            };
                            let Some((port, key)) = target else {
                                return;
                            };
                            let currently_paused = pause_item
                                .text()
                                .ok()
                                .is_some_and(|t| t != "Pause Drive 1 hour" && t != "Jeda Drive 1 jam");
                            let now_s = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map_or(0, |d| d.as_secs());
                            let body = if currently_paused {
                                json!({"op": "tray_pause", "paused": false, "pause_until": 0, "drain": false})
                            } else {
                                json!({"op": "tray_pause", "paused": true, "pause_until": now_s + 3600, "drain": false})
                            };
                            if request(port, &key, &body, Duration::from_secs(5)).is_ok() {
                                let _ = pause_item.set_text(tray(if currently_paused {
                                    "Pause Drive 1 hour"
                                } else {
                                    "Resume Drive"
                                }));
                            }
                        });
                    }
                    "share" => {
                        let state = app.state::<Shared>().inner().clone();
                        let app = app.clone();
                        // The question and the wait for open transfers both
                        // block, so not on the UI thread.
                        thread::spawn(move || {
                            let asked = state
                                .lock()
                                .unwrap()
                                .share
                                .as_ref()
                                .map(|r| (r.child.id(), r.name(), r.options.keep));
                            let Some((id, name, keep)) = asked else {
                                return;
                            };
                            let detail = if keep {
                                either(
                                    format!("Stop sharing {name}? Everyone using it loses access. Your saved key will be kept for next time."),
                                    format!("Berhenti berbagi {name}? Semua yang memakainya kehilangan akses. Kunci Anda disimpan untuk lain kali."),
                                )
                            } else {
                                either(
                                    format!("Stop sharing {name}? Everyone using it loses access, and the next share gets a new key."),
                                    format!("Berhenti berbagi {name}? Semua yang memakainya kehilangan akses, dan berbagi berikutnya mendapat kunci baru."),
                                )
                            };
                            let stop = app
                                .dialog()
                                .message(detail)
                                .title(tray("Stop sharing"))
                                .kind(MessageDialogKind::Warning)
                                .buttons(MessageDialogButtons::OkCancelCustom(
                                    tray("Stop sharing").into(),
                                    tray("Keep sharing").into(),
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
                    "lock" => {
                        let state = app.state::<Shared>().inner();
                        {
                            let mut s = state.lock().unwrap();
                            s.locked = true;
                        }
                        emit_status(app, state);
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app);
            let tray_icon = tray.ok();
            let launched_at_startup = std::env::args().any(|a| a == "--startup");
            if tray_icon.is_some()
                && let Some(w) = app.get_webview_window("main")
            {
                if launched_at_startup {
                    let _ = w.hide();
                }
                let win = w.clone();
                w.on_window_event(move |e| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                        api.prevent_close();
                        let _ = win.hide();
                    }
                });
            }
            let handle = app.handle().clone();
            let teller = handle.clone();
            thread::spawn(move || {
                loop {
                    if let Some(note) = send::tick(&sending) {
                        notify(&teller, &note);
                    }
                    thread::sleep(POLL);
                }
            });
            // Started from the right-click menu: only the small window.
            let cwd = std::env::current_dir().unwrap_or_default();
            if let Some(paths) = send::arguments(std::env::args_os(), &cwd) {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
                open_send(&handle, paths);
            }
            let watching = shared.clone();
            thread::spawn(move || watch_syncs(&watching));
            let items = TrayItems {
                attention,
                open: show_item,
                label: progress,
                fixed: vec![
                    (files, "Send files…"),
                    (backup_now.clone(), "Back up now"),
                    (drain_drive.clone(), "Pause after current file"),
                    (open_restore.clone(), "Open restore folder"),
                    (reconnect_drive.clone(), "Reconnect Google Drive"),
                    (lock_item, "Lock Jalantol"),
                    (quit, "Quit and stop agent"),
                ],
                backup_now,
                pause_drive: pause_drive.clone(),
                drain_drive,
                open_restore,
                reconnect_drive,
                share: sharing,
            };
            thread::spawn(move || monitor(handle, shared, tray_icon, items));
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Jalantol could not open");
    app.run(|app, event| {
        if let tauri::RunEvent::Exit = event {
            send::shutdown(app.state::<send::Shared>().inner());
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
        assert_eq!(device_name(&"a".repeat(80), "mac").len(), 32);
    }
    #[test]
    fn rejects_nested_folders_and_bad_device_names() {
        let base = std::env::current_dir().unwrap();
        let mut cfg = Config {
            source: base.join("src"),
            restore: base.clone(),
            device: "windows".into(),
            encrypt: false,
            hide_names: false,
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
    fn a_failed_sync_needs_attention_and_is_told_once() {
        let mut s = Supervisor::default();
        assert!(s.attention().is_empty());
        let state =
            |problem: &str| json!({"host":"spark","folder":"/home/me/Work","problem":problem});
        // Already wrong when the app started: shown, but not news.
        sync_state(&mut s, &state("Invalid access key"), false);
        assert_eq!(s.attention(), [("Sync of Work failed".into(), "sync.html")]);
        assert!(s.news.is_empty());
        sync_state(&mut s, &state(""), true);
        assert!(s.attention().is_empty());
        sync_state(&mut s, &state("Invalid access key"), true);
        sync_state(&mut s, &state("Invalid access key"), true);
        assert_eq!(
            s.news,
            ["Work was not fully synced with spark: Invalid access key"]
        );
        s.locked = true;
        assert_eq!(s.attention()[0].0, "A synced folder needs attention");
    }
    #[test]
    fn a_backup_that_stays_down_needs_attention() {
        let mut s = Supervisor {
            config: Some(Config {
                source: "/a".into(),
                restore: "/b".into(),
                device: "x".into(),
                peers: vec![],
                encrypt: false,
                hide_names: false,
                tls_dir: None,
                individual_keys: false,
            }),
            ..Supervisor::default()
        };
        assert!(s.attention().is_empty());
        s.down_since = Instant::now().checked_sub(Duration::from_secs(40));
        assert_eq!(
            s.attention(),
            [("Backup is not running".into(), "setup.html")]
        );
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
            exclude_junk: false,
            limit_mb_s: None,
            watch: true,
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
        // Off means off for deletions too.
        assert_eq!(
            words(SyncOptions {
                max_change: None,
                ..options("studio", "two-way", true, false)
            })
            .last()
            .unwrap(),
            "--max-change=100"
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
        let out = "[2026-12-25 10:00:00] Sync started\nGET  a.txt\nCONFLICT  notes/plan  (2).md  (both versions kept)\nCONFLICT  report.txt  (local: 42 B, 2026-12-27 14:00 · remote: 50 B, 2026-12-27 15:00; both versions kept)\nCONFLICT  Foto.jpg  (name differs only by case or Unicode form)\nSync: 0 sent, 1 received, 3 conflicts\n";
        assert_eq!(conflicts(out), ["notes/plan  (2).md", "report.txt"]);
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
            key: Zeroizing::new("kept".into()),
            ..Banner::default()
        };
        kept.read("Open: http://100.64.0.10:7433/");
        kept.read("Access key: set by JALANTOL_TOKEN (fingerprint 0a1b2c3d4e5f)");
        assert!(kept.read("Press Ctrl+C to stop."));
        assert_eq!(*kept.key, "kept");
    }
    #[test]
    fn shares_only_ordinary_folders() {
        let base = std::env::current_dir().unwrap();
        let share = |folder: PathBuf| ShareOptions {
            folder,
            ..ShareOptions::default()
        };
        assert!(share(base.join("src")).check().is_ok());
        assert!(share(PathBuf::from("src")).check().is_err(), "relative");
        assert!(share(base.join("missing")).check().is_err());
        let root = base.ancestors().last().unwrap().to_path_buf();
        assert!(share(root).check().is_err(), "an entire drive");
        let saved: ShareOptions = serde_json::from_str(r#"{"folder":"/x"}"#).unwrap();
        assert!(!saved.write && !saved.tailscale);
    }
    /// The built agent, or nothing when there is none to test with. CI sets
    /// `JALANTOL_REQUIRE_AGENT`, so there a missing one fails instead.
    fn agent_or_skip() -> Option<PathBuf> {
        let agent = built_agent();
        if agent.is_none() {
            assert!(
                std::env::var_os("JALANTOL_REQUIRE_AGENT").is_none(),
                "no jalantol in target/release or target/debug to test with"
            );
            eprintln!("skipped: build jalantol first");
        }
        agent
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
    /// Tests run in parallel, and each of these tries the one usual port: they
    /// take turns. Keep the guard first, so it outlives the share and the port.
    fn share_port_turn() -> std::sync::MutexGuard<'static, ()> {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        // A failed test must not fail the others as well.
        TURN.lock().unwrap_or_else(|e| e.into_inner())
    }
    #[test]
    fn a_kept_share_does_not_move_off_its_port() {
        let _turn = share_port_turn();
        let scratch =
            Scratch(std::env::temp_dir().join(format!("jalantol-keep-{}", std::process::id())));
        std::fs::create_dir_all(&scratch.0).unwrap();
        // Holding the port (or another program holding it) makes the probe fail
        // before the share touches the key store or starts a process.
        let _held = TcpListener::bind(("0.0.0.0", SHARE_PORT));
        let options = ShareOptions {
            folder: scratch.0.clone(),
            keep: true,
            ..ShareOptions::default()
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
        let _turn = share_port_turn();
        let Some(agent) = agent_or_skip() else {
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
            ..ShareOptions::default()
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
            .bearer_auth(sharing.key.as_str())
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
    /// The whole way: a sender asks, the desktop shows it, a locked desktop
    /// cannot accept, an unlocked one can, and the file arrives.
    #[test]
    fn an_inbox_takes_files_only_after_the_owner_accepts() {
        let _turn = share_port_turn();
        let Some(agent) = agent_or_skip() else {
            return;
        };
        let scratch =
            Scratch(std::env::temp_dir().join(format!("jalantol-inbox-{}", std::process::id())));
        let folder = scratch.0.join("inbox");
        std::fs::create_dir_all(&folder).unwrap();
        let file = scratch.0.join("a photo.txt");
        std::fs::write(&file, "hello").unwrap();
        let base = || {
            let mut cmd = Command::new(&agent);
            cmd.env("JALANTOL_STATE_DIR", scratch.0.join("state"));
            cmd
        };
        let options = ShareOptions {
            folder: folder.clone(),
            drop_only: true,
            ask: true,
            ..ShareOptions::default()
        };
        let sharing = start_sharing_with(|| Ok(base()), options, &Log::default()).unwrap();
        let host = sharing.url.replace("http://", "").replace('/', "");
        let key = sharing.key.to_string();
        let mut s = Supervisor {
            share: Some(sharing),
            ..Default::default()
        };
        let mut sender = base()
            .args(["send", &host])
            .arg(&file)
            .env("JALANTOL_TOKEN", key)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let shown = |s: &mut Supervisor| share_state(s)["running"]["desk"].clone();
        let until = Instant::now() + Duration::from_secs(20);
        while shown(&mut s)["offers"][0]["id"].is_null() && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
        let offer = shown(&mut s)["offers"][0].clone();
        assert_eq!(offer["names"][0], "a photo.txt");
        let id = offer["id"].as_str().unwrap();
        s.locked = true;
        assert!(shown(&mut s).is_null(), "a locked desktop shows no offer");
        assert!(desk::reply(&mut s, id, "accept").is_err());
        assert!(!folder.join("a photo.txt").exists());
        s.locked = false;
        assert!(desk::reply(&mut s, id, "accept\nalways 1").is_err());
        desk::reply(&mut s, id, "accept").unwrap();
        assert!(sender.wait().unwrap().success());
        assert_eq!(
            std::fs::read_to_string(folder.join("a photo.txt")).unwrap(),
            "hello"
        );
        while shown(&mut s)["received"][0].is_null() && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(shown(&mut s)["received"][0]["path"], "a photo.txt");
        assert!(desk::reply(&mut s, id, "accept").is_err(), "answered once");
    }
    #[test]
    fn a_share_without_drive_still_locks() {
        let mut s = Supervisor::default();
        s.share_started();
        assert_eq!(s.idle_seconds, SHARE_IDLE_SECONDS);
        assert!(!s.lock_now());
        s.last_input = Some(Instant::now() - Duration::from_secs(SHARE_IDLE_SECONDS));
        assert!(s.lock_now());
        // Wall-clock elapsed time also triggers lock across OS suspend/sleep.
        let mut slept = Supervisor {
            last_input: Some(Instant::now()),
            last_input_wall: Some(
                std::time::SystemTime::now() - Duration::from_secs(SHARE_IDLE_SECONDS + 5),
            ),
            idle_seconds: SHARE_IDLE_SECONDS,
            ..Default::default()
        };
        assert!(slept.lock_now());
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
    /// A command that prints `line` to stderr and then keeps running.
    fn long_command(line: &str) -> Command {
        #[cfg(windows)]
        let (shell, flag, text) = (
            "cmd",
            "/C",
            format!("echo {line} 1>&2 & ping -n 60 127.0.0.1 >nul"),
        );
        #[cfg(not(windows))]
        let (shell, flag, text) = ("sh", "-c", format!("echo {line} >&2; exec sleep 60"));
        let mut cmd = Command::new(shell);
        cmd.arg(flag).arg(text);
        cmd
    }
    fn until(what: &str, mut ready: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ready() {
            assert!(Instant::now() < end, "timed out: {what}");
            thread::sleep(Duration::from_millis(20));
        }
    }
    #[test]
    fn unlocking_works_during_a_restore_and_leaves_it_running() {
        let state = Shared::default();
        let busy = claim(&state, "restore", false).unwrap();
        let task = state.clone();
        let restore = thread::spawn(move || {
            let _busy = busy;
            let cmd = long_command("restored-3-of-11");
            run_capture(&task, cmd, None, Duration::from_secs(60))
        });
        until("restore progress", || {
            state.lock().unwrap().progress.contains("restored-3-of-11")
        });
        state.lock().unwrap().locked = true;
        // Other helpers still wait for the restore; the sign-in does not.
        assert!(claim(&state, "kit search", false).is_err());
        let first = claim_unlock(&state).unwrap();
        assert!(claim_unlock(&state).is_err(), "one question at a time");
        let mut quick = Command::new(if cfg!(windows) { "cmd" } else { "sh" });
        quick.args(if cfg!(windows) {
            ["/C", "echo asked 1>&2"]
        } else {
            ["-c", "echo asked >&2"]
        });
        let o = run_capture_in(&state, quick, None, Duration::from_secs(20), Slot::Unlock).unwrap();
        assert!(o.ok && o.err.contains("asked"));
        drop(first);
        drop(claim_unlock(&state).unwrap());
        {
            let mut s = state.lock().unwrap();
            assert_eq!(s.busy, Some("restore"));
            assert!(s.progress.contains("restored-3-of-11"), "{}", s.progress);
            // Unlocked again, the restore can be stopped.
            s.helper.as_mut().unwrap().kill().unwrap();
        }
        assert!(!restore.join().unwrap().unwrap().ok);
        assert!(state.lock().unwrap().busy.is_none());
    }
    #[test]
    fn closing_the_app_stops_an_open_unlock_question() {
        let state = Shared::default();
        let task = state.clone();
        let asked = thread::spawn(move || {
            let _claimed = claim_unlock(&task).unwrap();
            let cmd = long_command("waiting");
            run_capture_in(&task, cmd, None, Duration::from_secs(60), Slot::Unlock)
        });
        until("the question", || {
            state.lock().unwrap().unlock_child.is_some()
        });
        shutdown(&state);
        assert!(asked.join().unwrap().is_err());
        assert!(claim_unlock(&state).is_err());
    }
    #[test]
    fn claims_reject_concurrent_helpers() {
        let state = Shared::default();
        let first = claim(&state, "Google sign-in", true).unwrap();
        assert!(claim(&state, "kit search", false).is_err());
        drop(first);
        assert!(claim(&state, "kit search", false).is_ok());
        state.lock().unwrap().starting = true;
        assert!(claim(&state, "Google sign-in", true).is_err());
    }
    #[test]
    fn the_agent_restarts_only_after_the_claim_is_released() {
        let state = Shared::default();
        let busy = claim(&state, "catalog compaction", false).unwrap();
        // A relative source is refused by `start` itself, before any process
        // is made: getting that far shows the claim no longer blocks it.
        let config: Config = serde_json::from_value(
            json!({"source": "relative", "restore": "other", "device": "studio"}),
        )
        .unwrap();
        let refused = launch(&state, config.clone(), false).unwrap_err();
        assert!(refused.contains("catalog compaction"), "{refused}");
        let tried = relaunch(&state, busy, config).unwrap_err();
        assert!(!tried.contains("catalog compaction"), "{tried}");
        let s = state.lock().unwrap();
        assert!(s.busy.is_none() && !s.starting);
        assert_eq!(s.notice, tried);
    }
    #[test]
    fn reconnecting_names_the_device_the_agent_needs() {
        assert_eq!(
            reconnect_body("studio"),
            json!({"op": "reconnect", "device": "studio"})
        );
        // Nothing to reload without a running agent.
        assert!(reload_google(&Shared::default()).is_ok());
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
        // Uploads waiting for review are an alert, not something "pending".
        let review = json!({"info": {}, "schedules": [], "review": 3});
        assert_eq!(drive_alerts(&review), 1);
        // An agent's own count wins: it is what `drive status --check` says.
        assert_eq!(drive_alerts(&json!({"attention": 2, "info": {}})), 2);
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
            hide_names: false,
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

    #[test]
    fn redact_hides_keys_oauth_and_recovery_codes_without_mangling_paths() {
        let hex64 = "a1b2c3d4".repeat(8);
        assert_eq!(
            redact(&format!("Access key: {hex64}")),
            "Access key: [redacted]"
        );
        let grouped = "0000aaaa-1111bbbb-2222cccc-3333dddd-4444eeee-5555ffff-66667777-88889999";
        assert_eq!(redact(&format!("Code: {grouped}")), "Code: [redacted]");
        let oauth_access = format!("token={}a0ExampleSyntheticValue", "ya29.");
        assert_eq!(redact(&oauth_access), "token=[redacted]");
        let oauth_refresh = format!("refresh={}0gExampleSyntheticRefresh", "1//");
        assert_eq!(redact(&oauth_refresh), "refresh=[redacted]");
        let oauth_secret = format!("secret={}ExampleSyntheticSecret123", "GOCSPX-");
        assert_eq!(redact(&oauth_secret), "secret=[redacted]");
        assert_eq!(
            redact("bearer AbCdEfGhIjKlMnOpQrStUvWxYz0123456789"),
            "bearer [redacted]"
        );
        // Normal filesystem paths, UUID folder names, and lowercase folder names stay readable,
        // while embedded /g/ and /stream/ 48-hex tickets are redacted.
        let path = r"C:\Users\user\backup-2026-12-26-my-long-folder-name\notes.txt";
        assert_eq!(redact(path), path);
        let uuid_path = "/home/user/550e8400-e29b-41d4-a716-446655440000/report.pdf";
        assert_eq!(redact(uuid_path), uuid_path);
        let ticket = "a1b2c3d4".repeat(6);
        assert_eq!(
            redact(&format!("http://127.0.0.1:7433/g/{ticket}")),
            "http://127.0.0.1:7433/g/[redacted]"
        );
        assert_eq!(
            redact(&format!("GET /stream/{ticket} HTTP/1.1")),
            "GET /stream/[redacted] HTTP/1.1"
        );
        let unix = "/home/user/projects/2026-release-notes-v2/report.pdf";
        assert_eq!(redact(unix), unix);
    }

    #[test]
    fn keep_args_supports_single_and_bulk_conflicts() {
        assert_eq!(
            keep_args("two-way", None, None, None).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            keep_args("two-way", Some("local"), Some("notes.md".into()), None).unwrap(),
            vec!["--keep-local=notes.md"]
        );
        assert_eq!(
            keep_args(
                "two-way",
                Some("remote"),
                None,
                Some(vec!["a.txt".into(), "dir/b.txt".into()]),
            )
            .unwrap(),
            vec!["--keep-remote=a.txt", "--keep-remote=dir/b.txt"]
        );
        assert_eq!(
            keep_args(
                "two-way",
                Some("local"),
                Some("-drafts/note.txt".into()),
                None
            )
            .unwrap(),
            vec!["--keep-local=-drafts/note.txt"]
        );
        assert!(keep_args("two-way", Some("local"), Some("".into()), None).is_err());
        assert!(keep_args("two-way", Some("local"), Some("bad\npath".into()), None).is_err());
        assert!(keep_args("pull", Some("local"), Some("a.txt".into()), None).is_err());
    }

    #[test]
    fn plain_path_strips_windows_verbatim_prefix() {
        assert_eq!(
            plain_path(Path::new(r"\\?\D:\Projects\notes.md")),
            PathBuf::from(r"D:\Projects\notes.md")
        );
        assert_eq!(
            plain_path(Path::new(r"\\?\UNC\nas\share\a.txt")),
            PathBuf::from(r"\\nas\share\a.txt")
        );
        assert_eq!(
            plain_path(Path::new("/home/user/notes.md")),
            PathBuf::from("/home/user/notes.md")
        );
        assert_eq!(
            explorer_select_arg(Path::new(r"\\?\D:\Day One\notes.md")).unwrap(),
            std::ffi::OsString::from(r#"/select,"D:\Day One\notes.md""#)
        );
        assert!(explorer_select_arg(Path::new(r#"D:\bad"quote\a.txt"#)).is_none());
    }

    #[test]
    fn sweep_kit_staging_removes_temp_db_and_sidecars_only() {
        let dir =
            std::env::temp_dir().join(format!("jalantol-desktop-kit-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stage = dir.join(".jalantol-kit-Ab12Cd");
        let wal = dir.join(".jalantol-kit-Ab12Cd-wal");
        let shm = dir.join(".jalantol-kit-Ab12Cd-shm");
        let journal = dir.join(".jalantol-kit-Ab12Cd-journal");
        let keep_user = dir.join("important.jtkit");
        let keep_other = dir.join(".jalantol-kit-toolong99");
        for p in [&stage, &wal, &shm, &journal, &keep_user, &keep_other] {
            std::fs::write(p, "x").unwrap();
        }
        sweep_kit_staging(&dir);
        assert!(!stage.exists());
        assert!(!wal.exists());
        assert!(!shm.exists());
        assert!(!journal.exists());
        assert!(keep_user.exists());
        assert!(keep_other.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unlocked_arms_inactivity_timer_for_sync_and_keys() {
        let shared = Shared::default();
        assert_eq!(shared.lock().unwrap().idle_seconds, 0);
        unlocked(&shared, "sync").unwrap();
        let mut s = shared.lock().unwrap();
        assert_eq!(s.idle_seconds, SHARE_IDLE_SECONDS);
        assert!(s.last_input.is_some());
        assert!(s.last_input_wall.is_some());
        // Simulate wall-clock sleep past SHARE_IDLE_SECONDS.
        s.last_input_wall =
            Some(std::time::SystemTime::now() - Duration::from_secs(SHARE_IDLE_SECONDS + 5));
        assert!(s.lock_now());
    }
}
