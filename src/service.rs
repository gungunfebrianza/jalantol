//! `jalantol service`: a share that starts on its own with a fixed access key,
//! so clients keep working after a restart: a systemd user service on Linux
//! (from boot, also while logged out), a launchd agent on macOS and a Task
//! Scheduler task on Windows (both while you are signed in).

use crate::keystore::fingerprint;
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// What `service install` writes into the unit.
pub struct Unit<'a> {
    pub exe: &'a Path,
    pub folder: &'a Path,
    pub env: &'a Path,
    pub write: bool,
    pub port: u16,
    /// A specific address instead of this machine's Tailscale address.
    pub bind: Option<std::net::Ipv4Addr>,
}

/// A name for the service: `jalantol-NAME.service`.
pub fn check_name(name: &str) -> Result<()> {
    ensure!(
        (1..=32).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !name.starts_with('-'),
        "use a service name of 1–32 lowercase letters, digits and hyphens, such as share or datasets"
    );
    Ok(())
}

/// One word of an `ExecStart=` line: quoted when needed, with `%`, `$`, `\`
/// and `"` escaped as systemd expects.
pub(crate) fn word(text: &str) -> String {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    if escaped.is_empty() || escaped.contains([' ', '\t', '\'', '"', ';']) {
        format!("\"{escaped}\"")
    } else {
        escaped
    }
}

impl Unit<'_> {
    pub fn render(&self) -> String {
        let mut exec = vec![
            word(&self.exe.to_string_lossy()),
            "serve".into(),
            word(&self.folder.to_string_lossy()),
        ];
        match self.bind {
            Some(ip) => exec.extend(["--bind".into(), ip.to_string()]),
            None => exec.push("--tailscale".into()),
        }
        if self.port != 7433 {
            exec.extend(["--port".into(), self.port.to_string()]);
        }
        if self.write {
            exec.push("--write".into());
        }
        format!(
            "# Written by `jalantol service install`. Change it with that command.\n\
             [Unit]\n\
             Description=Jalantol share of {folder}\n\
             After=network-online.target\n\
             \n\
             [Service]\n\
             EnvironmentFile={env}\n\
             ExecStart={exec}\n\
             # Tailscale may still be connecting at boot: try again until it is.\n\
             Restart=on-failure\n\
             RestartSec=10\n\
             {hardening}\
             \n\
             [Install]\n\
             WantedBy=default.target\n",
            folder = self.folder.display().to_string().replace('%', "%%"),
            env = self.env.display().to_string().replace('%', "%%"),
            exec = exec.join(" "),
            hardening = HARDENING,
        )
    }
}

/// Limits that need no user namespaces, so they work in user services on
/// Ubuntu 24.04 (DGX OS), which restricts those: no privilege gain through
/// setuid programs, no setuid files, no realtime scheduling.
pub(crate) const HARDENING: &str = "# Jalantol needs no privileges; refuse to gain any.\n\
     NoNewPrivileges=yes\n\
     RestrictSUIDSGID=yes\n\
     RestrictRealtime=yes\n\
     LockPersonality=yes\n";

/// True when `exe` is in a place people clean up (Downloads, a temporary or
/// unpacked release folder), where a service or timer would lose it.
pub(crate) fn fragile_exe(exe: &Path) -> bool {
    let home = dirs::home_dir().unwrap_or_default();
    let mut lasting = vec![
        PathBuf::from("/usr"),
        PathBuf::from("/opt"),
        PathBuf::from("/Applications"),
        home.join("Applications"),
        home.join(".local/bin"),
        home.join(".cargo/bin"),
        home.join("bin"),
    ];
    if cfg!(windows) {
        lasting.extend(dirs::data_local_dir().map(|d| d.join("Programs")));
        lasting.extend(std::env::var_os("ProgramFiles").map(PathBuf::from));
    }
    // Windows paths ignore case.
    let fold = |p: &Path| match cfg!(windows) {
        true => p.to_string_lossy().to_lowercase(),
        false => p.to_string_lossy().into_owned(),
    };
    let exe = fold(exe);
    !lasting
        .iter()
        .any(|dir| Path::new(&exe).starts_with(fold(dir)))
}

/// The warning for a fragile executable.
pub(crate) fn fragile_warning(exe: &Path, what: &str) -> String {
    let lasting = if cfg!(windows) {
        r"a folder of its own, such as %LOCALAPPDATA%\Programs\Jalantol"
    } else if cfg!(target_os = "macos") {
        "a folder of its own, such as ~/Applications/Jalantol"
    } else {
        "/usr/local/bin (sudo install -m 755 jalantol /usr/local/bin/)"
    };
    format!(
        "Note: {what} runs {}. If that file is moved or deleted, it stops working. \
         Install Jalantol for good first, in {lasting}, then run this command again from there.",
        exe.display()
    )
}

/// Reads one systemd `ExecStart=` word (quoted or unquoted), unescaping
/// `\`, `"`, `%%`, and `$$`, and returns `(word, remainder)`.
fn next_systemd_word(text: &str) -> Option<(String, &str)> {
    let s = text.trim_start();
    if s.is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut chars = s.chars();
    let quoted = s.starts_with('"');
    if quoted {
        chars.next();
    }
    let mut escaped = false;
    for c in chars.by_ref() {
        if escaped {
            out.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if (quoted && c == '"') || (!quoted && c.is_ascii_whitespace()) {
            break;
        } else {
            out.push(c);
        }
    }
    if escaped {
        out.push('\\');
    }
    Some((out.replace("%%", "%").replace("$$", "$"), chars.as_str()))
}

/// Parses a Linux share unit's `ExecStart=<exe> serve <folder> <flags...>` line.
/// Returns `None` for non-share units (such as scheduled `jalantol sync` units),
/// even if a synced folder path contains `" serve "`.
fn parse_serve_unit(unit: &str) -> Option<(String, Vec<&str>)> {
    let line = unit.lines().find_map(|l| l.strip_prefix("ExecStart="))?;
    let (_, rest) = next_systemd_word(line)?;
    let (cmd, rest) = next_systemd_word(rest)?;
    if cmd != "serve" {
        return None;
    }
    let (folder, tail) = next_systemd_word(rest)?;
    Some((folder, tail.split_whitespace().collect()))
}

/// The folder shared by an installed unit, read back from its `ExecStart=`.
fn shared_folder(unit: &str) -> Option<String> {
    parse_serve_unit(unit).map(|(folder, _)| folder)
}

fn new_key() -> Result<String> {
    let mut bytes = [0; 24];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(hex::encode(bytes))
}

fn read_key(env: &Path) -> Option<String> {
    let text = fs::read_to_string(env).ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix("JALANTOL_TOKEN="))
        .map(|k| k.trim().to_owned())
}

struct Paths {
    unit: PathBuf,
    env: PathBuf,
}
fn paths(name: &str) -> Result<Paths> {
    let config = dirs::config_dir().context("no home folder to keep the service in")?;
    Ok(Paths {
        unit: config
            .join("systemd/user")
            .join(format!("jalantol-{name}.service")),
        env: config.join("jalantol").join(format!("{name}.env")),
    })
}

/// Runs `systemctl --user ARGS` (or another tool) and says what failed.
fn run(program: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("run {program}"))?;
    if !out.status.success() {
        bail!(
            "`{program} {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}
fn query(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
}

/// Writes `text` readable by this account only.
#[cfg(unix)]
pub(crate) fn write_private(path: &Path, text: &str) -> Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt, os::unix::fs::PermissionsExt};
    let mut file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    Ok(())
}
#[cfg(not(unix))]
pub(crate) fn write_private(path: &Path, text: &str) -> Result<()> {
    fs::write(path, text)?;
    #[cfg(windows)]
    restrict_windows_acl(path);
    Ok(())
}

/// Restricts a private key file on Windows so only the current user SID has
/// access (equivalent to Unix `chmod 600`), removing inherited group/user ACLs.
#[cfg(windows)]
pub(crate) fn restrict_windows_acl(path: &Path) {
    let sid = Command::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim()
                .rsplit(',')
                .next()
                .map(|s| s.trim().trim_matches('"').to_owned())
                .filter(|s| s.starts_with("S-1-"))
        });
    let Some(sid) = sid else {
        eprintln!(
            "Warning: could not read current Windows user SID to restrict ACL on {}",
            path.display()
        );
        return;
    };
    let ok = Command::new("icacls")
        .arg(path)
        .args(["/inheritance:r", "/grant:r", &format!("*{sid}:(F)")])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        eprintln!(
            "Warning: could not restrict NTFS permissions on {}; check its folder ACLs",
            path.display()
        );
    }
}

/// Named Win32 event shared between `serve --key-file` and `service uninstall`
/// so stopping a Windows service finishes open transfers gracefully first.
#[cfg(windows)]
fn stop_event_name(key_file: &Path) -> Vec<u16> {
    let canonical = fs::canonicalize(key_file).unwrap_or_else(|_| key_file.to_path_buf());
    let norm = crate::server::shown(&canonical).to_lowercase();
    format!("Local\\JalantolStop-{}\0", fingerprint(&norm))
        .encode_utf16()
        .collect()
}

/// Owns the named Win32 stop event for `serve --key-file`. Held alive until
/// `server::serve` finishes open transfers and closes its listener, so
/// `stop_windows_share` polling `OpenEventW` knows the port is truly free.
#[cfg(windows)]
pub(crate) struct WindowsStopEvent(std::sync::Arc<RawStopEvent>);

#[cfg(windows)]
struct RawStopEvent(usize);

#[cfg(windows)]
impl Drop for RawStopEvent {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        // SAFETY: sole owner of the Win32 event handle once all waiters exit.
        unsafe { CloseHandle(self.0 as HANDLE) };
    }
}

#[cfg(windows)]
impl WindowsStopEvent {
    pub(crate) fn create(key_file: &Path) -> Option<Self> {
        use windows_sys::Win32::System::Threading::CreateEventW;
        let wide = stop_event_name(key_file);
        // SAFETY: wide is NUL-terminated UTF-16; returned handle is checked.
        let handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, wide.as_ptr()) };
        (!handle.is_null()).then(|| Self(std::sync::Arc::new(RawStopEvent(handle as usize))))
    }

    pub(crate) fn waiter(&self) -> impl std::future::Future<Output = ()> + 'static {
        let ev = self.0.clone();
        async move {
            let _ = tokio::task::spawn_blocking(move || {
                use windows_sys::Win32::{
                    Foundation::HANDLE,
                    System::Threading::{INFINITE, WaitForSingleObject},
                };
                // SAFETY: `ev` keeps the handle open for the entire wait.
                unsafe { WaitForSingleObject(ev.0 as HANDLE, INFINITE) };
            })
            .await;
        }
    }
}

#[cfg(windows)]
impl Drop for WindowsStopEvent {
    fn drop(&mut self) {
        use windows_sys::Win32::{Foundation::HANDLE, System::Threading::SetEvent};
        // Wake any waiter blocked in `WaitForSingleObject` (e.g. if stopped by
        // Ctrl+C) so its Arc drops and closes the kernel event cleanly.
        // SAFETY: `self.0` holds a valid Win32 event handle.
        unsafe { SetEvent(self.0.0 as HANDLE) };
    }
}

fn tailscale_ipv4() -> Option<std::net::Ipv4Addr> {
    let out = crate::devices::tailscale()
        .args(["ip", "-4"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8(out.stdout).ok()?.trim().parse().ok())
        .flatten()
}

/// Probes whether the share is actually accepting TCP connections right now.
/// Returns `None` when the share uses `--tailscale` and no Tailscale IPv4 is available.
fn probe_listening(bind: Option<std::net::Ipv4Addr>, port: u16) -> Option<(String, bool)> {
    let ip = bind.or_else(tailscale_ipv4)?;
    probe_addr(ip, port)
}

fn probe_addr(ip: std::net::Ipv4Addr, port: u16) -> Option<(String, bool)> {
    let addr = std::net::SocketAddrV4::new(ip, port);
    let ok = std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::V4(addr),
        std::time::Duration::from_millis(400),
    )
    .is_ok();
    Some((format!("http://{addr}/"), ok))
}

/// Last error line recorded in a service log, if any.
fn last_log_error(log: &Path) -> Option<String> {
    let text = fs::read_to_string(log).ok()?;
    text.lines()
        .rev()
        .map(str::trim)
        .find(|l| l.starts_with("Error:") || l.contains("failed"))
        .map(|l| l.chars().take(200).collect())
}

/// Parses `--port` and `--bind` from a Linux systemd share unit's `ExecStart=` flags.
fn flags_endpoint(words: &[&str]) -> (Option<std::net::Ipv4Addr>, u16) {
    let bind = words
        .windows(2)
        .find_map(|w| (w[0] == "--bind").then(|| w[1].parse().ok()).flatten());
    let port = words
        .windows(2)
        .find_map(|w| (w[0] == "--port").then(|| w[1].parse().ok()).flatten())
        .unwrap_or(7433);
    (bind, port)
}

/// Parses `--port` and `--bind` from a Linux systemd unit's `ExecStart=` line,
/// skipping past the (possibly quoted) shared folder path first.
fn unit_endpoint(unit: &str) -> (Option<std::net::Ipv4Addr>, u16) {
    match parse_serve_unit(unit) {
        Some((_, words)) => flags_endpoint(&words),
        None => (None, 7433),
    }
}

#[derive(serde::Serialize)]
struct ServiceEntry {
    name: String,
    folder: String,
    port: u16,
    write: bool,
    listening: bool,
}

/// Lists all share services installed on this computer.
pub fn list(json_out: bool) -> Result<()> {
    supported()?;
    let mut entries = Vec::new();
    // Resolve local Tailscale IPv4 at most once across all installed services.
    let mut cached_ts: Option<Option<std::net::Ipv4Addr>> = None;
    let mut is_listening = |bind: Option<std::net::Ipv4Addr>, port: u16| -> bool {
        let ip = match bind {
            Some(ip) => Some(ip),
            None => *cached_ts.get_or_insert_with(tailscale_ipv4),
        };
        ip.and_then(|ip| probe_addr(ip, port))
            .is_some_and(|(_, ok)| ok)
    };
    if cfg!(target_os = "linux") {
        if let Some(dir) = dirs::config_dir().map(|d| d.join("systemd/user"))
            && let Ok(read) = fs::read_dir(dir)
        {
            for entry in read.flatten() {
                let fname = entry.file_name().to_string_lossy().into_owned();
                let Some(name) = fname
                    .strip_prefix("jalantol-")
                    .and_then(|s| s.strip_suffix(".service"))
                else {
                    continue;
                };
                let Ok(unit) = fs::read_to_string(entry.path()) else {
                    continue;
                };
                let Some((folder, words)) = parse_serve_unit(&unit) else {
                    continue;
                };
                let (bind, port) = flags_endpoint(&words);
                let write = words.contains(&"--write");
                let listening = is_listening(bind, port);
                entries.push(ServiceEntry {
                    name: name.to_owned(),
                    folder,
                    port,
                    write,
                    listening,
                });
            }
        }
    } else if let Some(dir) = crate::state::base().map(|b| b.join("services"))
        && let Ok(read) = fs::read_dir(dir)
    {
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let Ok(about) = serde_json::from_slice::<About>(&bytes) else {
                continue;
            };
            let listening = is_listening(about.bind, about.port);
            entries.push(ServiceEntry {
                name: name.to_owned(),
                folder: about.folder.display().to_string(),
                port: about.port,
                write: about.write,
                listening,
            });
        }
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    if json_out {
        println!("{}", serde_json::to_string(&entries)?);
        return Ok(());
    }
    if entries.is_empty() {
        println!(
            "No share services are installed on this computer. Add one with: jalantol service install FOLDER"
        );
        return Ok(());
    }
    for e in entries {
        let mode = if e.write { "read + write" } else { "read only" };
        let state = if e.listening {
            "listening"
        } else {
            "not listening"
        };
        println!("{}  port {}  {mode}  {state}  {}", e.name, e.port, e.folder);
    }
    Ok(())
}

fn linux_install(
    folder: &Path,
    name: &str,
    write: bool,
    port: u16,
    bind: Option<std::net::Ipv4Addr>,
    rotate: bool,
    exe: &Path,
) -> Result<()> {
    let p = paths(name)?;
    fs::create_dir_all(p.env.parent().unwrap())?;
    fs::create_dir_all(p.unit.parent().unwrap())?;
    let (key, fresh) = match read_key(&p.env) {
        Some(key) if !rotate => (key, false),
        _ => (new_key()?, true),
    };
    write_private(&p.env, &format!("JALANTOL_TOKEN={key}\n"))?;
    let unit = Unit {
        exe,
        folder,
        env: &p.env,
        write,
        port,
        bind,
    };
    fs::write(&p.unit, unit.render())?;
    let service = format!("jalantol-{name}");
    run("systemctl", &["--user", "daemon-reload"])?;
    run("systemctl", &["--user", "enable", &service])?;
    run("systemctl", &["--user", "restart", &service])?;
    let user = std::env::var("USER").unwrap_or_default();
    let linger = run("loginctl", &["enable-linger", &user]);
    println!("Sharing {} as {service}.service", folder.display());
    println!("It starts at boot and restarts after errors. Logs: journalctl --user -u {service}");
    if fragile_exe(exe) {
        eprintln!("{}", fragile_warning(exe, "the service"));
    }
    if let Err(e) = linger {
        eprintln!(
            "Could not keep it running after you log out ({e:#}). Run: sudo loginctl enable-linger {user}"
        );
    }
    print_key(&key, fresh, name);
    Ok(())
}

/// The key after `service install`: in full once, when it is new.
fn print_key(key: &str, fresh: bool, name: &str) {
    if fresh {
        println!("Access key: {key}");
        println!(
            "Give it to the computers that sync from here once; on each, `jalantol key save HOST` stores it."
        );
    } else {
        println!(
            "Access key unchanged (fingerprint {}). Show it with `jalantol service status --name {name} --show-key`; add --new-key to replace it.",
            fingerprint(key)
        );
    }
}

fn linux_status(name: &str, show_key: bool) -> Result<()> {
    let p = paths(name)?;
    let service = format!("jalantol-{name}");
    let Ok(unit) = fs::read_to_string(&p.unit) else {
        bail!(
            "no service named {name}. Set one up with `jalantol service install FOLDER --name {name}`"
        );
    };
    let user = std::env::var("USER").unwrap_or_default();
    println!("Service: {service}.service");
    if let Some(folder) = shared_folder(&unit) {
        println!("Folder: {folder}");
    }
    println!(
        "State: {} ({})",
        query("systemctl", &["--user", "is-active", &service]),
        query("systemctl", &["--user", "is-enabled", &service])
    );
    let linger = query("loginctl", &["show-user", &user, "-p", "Linger", "--value"]);
    println!(
        "Runs while logged out: {}",
        if linger == "yes" {
            "yes"
        } else {
            "no (run: loginctl enable-linger)"
        }
    );
    let (bind, port) = unit_endpoint(&unit);
    match probe_listening(bind, port) {
        Some((url, true)) => println!("Listening: yes ({url})"),
        Some((url, false)) => println!("Listening: no ({url})"),
        None => println!("Listening: no (Tailscale IPv4 unavailable)"),
    }
    match read_key(&p.env) {
        Some(key) if show_key => println!("Access key: {key}"),
        Some(key) => println!("Access key fingerprint: {}", fingerprint(&key)),
        None => println!("Access key: missing from {}", p.env.display()),
    }
    Ok(())
}

fn linux_uninstall(name: &str, keep_key: bool) -> Result<()> {
    let p = paths(name)?;
    let service = format!("jalantol-{name}");
    ensure!(p.unit.exists(), "no service named {name}");
    let _ = run("systemctl", &["--user", "disable", "--now", &service]);
    fs::remove_file(&p.unit)?;
    run("systemctl", &["--user", "daemon-reload"])?;
    if !keep_key {
        let _ = fs::remove_file(&p.env);
    }
    println!("Removed {service}.service. The shared folder was not touched.");
    Ok(())
}

/// Shares a folder from now on: from boot on Linux, from sign-in on Windows
/// and macOS, always with the same key.
pub fn install(
    folder: &Path,
    name: &str,
    write: bool,
    port: u16,
    bind: Option<std::net::Ipv4Addr>,
    rotate: bool,
) -> Result<()> {
    supported()?;
    if let Some(ip) = bind {
        crate::check_ip(ip)?;
    }
    check_name(name)?;
    let folder = folder.canonicalize().context("select an existing folder")?;
    ensure!(folder.is_dir(), "select a folder");
    let exe = std::env::current_exe()?.canonicalize()?;
    if cfg!(target_os = "linux") {
        return linux_install(&folder, name, write, port, bind, rotate, &exe);
    }
    // Without Windows' \\?\ prefix, which Task Scheduler and people read badly.
    let exe = PathBuf::from(crate::server::shown(&exe));
    let folder = PathBuf::from(crate::server::shown(&folder));
    let f = files(name)?;
    fs::create_dir_all(f.key.parent().unwrap())?;
    let (key, fresh) = match read_key_file(&f.key) {
        Some(key) if !rotate => (key, false),
        _ => (new_key()?, true),
    };
    write_private(&f.key, &format!("{key}\n"))?;
    let about = About {
        folder: folder.clone(),
        write,
        port,
        bind,
    };
    fs::write(&f.about, serde_json::to_vec_pretty(&about)?)?;
    let args = serve_args(&about, &f.key, &f.log);
    let shown = if cfg!(windows) {
        windows_install(name, &exe, &args, &folder)?
    } else {
        mac_install(name, &exe, &args)?
    };
    println!("Sharing {} as {shown}", folder.display());
    if cfg!(windows) {
        println!(
            "It starts when you sign in, and again within 5 minutes if it stopped. The PC stays awake while it is plugged in, and on battery while the share is in use."
        );
    } else {
        println!(
            "It starts when you log in, and again after errors. The Mac stays awake while it is plugged in, and on battery while the share is in use."
        );
    }
    println!("Log: {}", f.log.display());
    if fragile_exe(&exe) {
        eprintln!("{}", fragile_warning(&exe, "the service"));
    }
    print_key(&key, fresh, name);
    Ok(())
}

pub fn status(name: &str, show_key: bool) -> Result<()> {
    supported()?;
    check_name(name)?;
    if cfg!(target_os = "linux") {
        return linux_status(name, show_key);
    }
    let f = files(name)?;
    let about: About = fs::read(&f.about)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .with_context(|| {
            format!(
                "no service named {name}. Set one up with `jalantol service install FOLDER --name {name}`"
            )
        })?;
    if cfg!(windows) {
        let task = task_name(name);
        println!("Service: {task} (Task Scheduler)");
        println!("Folder: {}", about.folder.display());
        let text =
            crate::schedule::schtasks(&["/Query", "/TN", &task, "/FO", "LIST"]).unwrap_or_default();
        let state = text
            .lines()
            .find_map(|l| l.trim().strip_prefix("Status:"))
            .map_or("missing from Task Scheduler (install it again)", str::trim);
        println!("State: {state}");
    } else {
        let label = label(name);
        println!("Service: {label} (launchd)");
        println!("Folder: {}", about.folder.display());
        let target = format!("{}/{label}", crate::schedule::unix::domain());
        let state = match crate::schedule::unix::run("launchctl", &["print", &target]) {
            Ok(text) => text
                .lines()
                .map(str::trim)
                .find_map(|l| l.strip_prefix("state = "))
                .unwrap_or("loaded")
                .to_owned(),
            Err(_) => "not loaded (log in at the Mac, or install it again)".into(),
        };
        println!("State: {state}");
    }
    println!("Runs while logged out: no, only while you are signed in");
    let listening = match probe_listening(about.bind, about.port) {
        Some((url, true)) => {
            println!("Listening: yes ({url})");
            true
        }
        Some((url, false)) => {
            println!("Listening: no ({url})");
            false
        }
        None => {
            println!("Listening: no (Tailscale IPv4 unavailable)");
            false
        }
    };
    if !listening && let Some(err) = last_log_error(&f.log) {
        println!("Last log error: {err}");
    }
    match read_key_file(&f.key) {
        Some(key) if show_key => println!("Access key: {key}"),
        Some(key) => println!("Access key fingerprint: {}", fingerprint(&key)),
        None => println!("Access key: missing from {}", f.key.display()),
    }
    println!("Log: {}", f.log.display());
    Ok(())
}

pub fn uninstall(name: &str, keep_key: bool) -> Result<()> {
    supported()?;
    check_name(name)?;
    if cfg!(target_os = "linux") {
        return linux_uninstall(name, keep_key);
    }
    let f = files(name)?;
    ensure!(f.about.exists(), "no service named {name}");
    let shown = if cfg!(windows) {
        let task = task_name(name);
        let _ = crate::schedule::schtasks(&["/End", "/TN", &task]);
        stop_windows_share(&f.key);
        let _ = crate::schedule::schtasks(&["/Delete", "/TN", &task, "/F"]);
        crate::schedule::remove_empty_folder();
        task
    } else {
        let label = label(name);
        let target = format!("{}/{label}", crate::schedule::unix::domain());
        let _ = crate::schedule::unix::run("launchctl", &["bootout", &target]);
        let _ = fs::remove_file(crate::schedule::unix::plist_path(&label)?);
        label
    };
    let _ = fs::remove_file(&f.about);
    if !keep_key {
        let _ = fs::remove_file(&f.key);
    }
    println!("Removed {shown}. The shared folder was not touched.");
    Ok(())
}

fn supported() -> Result<()> {
    ensure!(
        cfg!(any(target_os = "linux", target_os = "macos", windows)),
        "`jalantol service` runs on Linux, macOS and Windows"
    );
    Ok(())
}

/// What a service shares, kept beside its key on Windows and macOS for
/// `service status` (on Linux the unit says it).
#[derive(serde::Serialize, serde::Deserialize)]
struct About {
    folder: PathBuf,
    write: bool,
    port: u16,
    bind: Option<std::net::Ipv4Addr>,
}

/// A service's files on Windows and macOS, in Jalantol's data folder.
struct Files {
    key: PathBuf,
    about: PathBuf,
    log: PathBuf,
}
fn files(name: &str) -> Result<Files> {
    let base = crate::state::base().context("no local app data folder to keep the service in")?;
    let dir = base.join("services");
    Ok(Files {
        key: dir.join(format!("{name}.key")),
        about: dir.join(format!("{name}.json")),
        log: base.join("logs").join(format!("share-{name}.log")),
    })
}

fn read_key_file(path: &Path) -> Option<String> {
    let key = fs::read_to_string(path).ok()?.trim().to_owned();
    (!key.is_empty()).then_some(key)
}

/// The words after the program: `serve FOLDER --tailscale … --key-file KEY --log LOG`.
fn serve_args(about: &About, key: &Path, log: &Path) -> Vec<String> {
    let mut args = vec!["serve".into(), about.folder.to_string_lossy().into_owned()];
    match about.bind {
        Some(ip) => args.extend(["--bind".into(), ip.to_string()]),
        None => args.push("--tailscale".into()),
    }
    if about.port != 7433 {
        args.extend(["--port".into(), about.port.to_string()]);
    }
    if about.write {
        args.push("--write".into());
    }
    args.extend([
        "--key-file".into(),
        key.to_string_lossy().into_owned(),
        "--log".into(),
        log.to_string_lossy().into_owned(),
    ]);
    args
}

/// The launchd label of a share: `org.jalantol.share-NAME`.
fn label(name: &str) -> String {
    format!("org.jalantol.share-{name}")
}

/// A launchd agent that starts the share at login and again whenever it
/// stops (Tailscale may still be connecting), at most every 10 seconds.
fn launch_agent(label: &str, exe: &Path, args: &[String]) -> String {
    let xml = crate::schedule::xml;
    let words: String = std::iter::once(exe.to_string_lossy().into_owned())
        .chain(args.iter().cloned())
        .map(|w| format!("    <string>{}</string>\n", xml(&w)))
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- Written by `jalantol service install`. Change it with that command. -->
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
{words}  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ThrottleInterval</key>
  <integer>10</integer>
</dict>
</plist>
"#,
        label = xml(label),
    )
}

fn mac_install(name: &str, exe: &Path, args: &[String]) -> Result<String> {
    use crate::schedule::unix;
    unix::check_gui()?;
    let label = label(name);
    let path = unix::plist_path(&label)?;
    fs::create_dir_all(path.parent().unwrap())?;
    let target = format!("{}/{label}", unix::domain());
    // Replacing a running share: stop the old one first.
    let _ = unix::run("launchctl", &["bootout", &target]);
    fs::write(&path, launch_agent(&label, exe, args))?;
    // launchd may still be removing the old one for a moment.
    let mut tries = 0;
    loop {
        match unix::run(
            "launchctl",
            &["bootstrap", &unix::domain(), &path.to_string_lossy()],
        ) {
            Ok(_) => break,
            Err(_) if tries < 10 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(label)
}

/// The task of a share in Task Scheduler, beside the scheduled syncs.
fn task_name(name: &str) -> String {
    format!("Jalantol\\Share {name}")
}

/// A task that starts the share when `user` signs in and, should it stop,
/// again within 5 minutes; a running share makes those starts no-ops.
fn logon_task(exe: &Path, args: &[String], user: &str, folder: &Path) -> String {
    use crate::schedule::{quote, xml};
    let mut words = vec!["--headless".to_owned(), quote(&exe.to_string_lossy())];
    words.extend(args.iter().map(|a| quote(a)));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>{description}</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
      <Repetition>
        <Interval>PT5M</Interval>
        <StopAtDurationEnd>false</StopAtDurationEnd>
      </Repetition>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <StartWhenAvailable>true</StartWhenAvailable>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>conhost.exe</Command>
      <Arguments>{arguments}</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        description = xml(&format!(
            "Jalantol share of {}. Change it with `jalantol service install`.",
            folder.display()
        )),
        user = xml(user),
        arguments = xml(&words.join(" ")),
    )
}

/// Stops the `jalantol serve` a share's task started. First signals its named
/// Win32 stop event so open transfers finish cleanly (as Ctrl+C/SIGTERM does),
/// then waits briefly before falling back to `Stop-Process -Force` for shares
/// started by older versions or stuck transfers.
fn stop_windows_share(key: &Path) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::CloseHandle,
            System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent},
        };
        let wide = stop_event_name(key);
        // SAFETY: wide is NUL-terminated UTF-16; handle is checked before use.
        let signaled = unsafe {
            let handle = OpenEventW(EVENT_MODIFY_STATE, 0, wide.as_ptr());
            if !handle.is_null() {
                let ok = SetEvent(handle) != 0;
                CloseHandle(handle);
                ok
            } else {
                false
            }
        };
        if signaled {
            // Once the server finishes open transfers and exits, Windows closes
            // its event handle and OpenEventW returns NULL with zero subprocesses.
            for _ in 0..35 {
                std::thread::sleep(std::time::Duration::from_millis(150));
                // SAFETY: wide is NUL-terminated UTF-16; handle is closed if non-null.
                let still_open = unsafe {
                    let handle = OpenEventW(EVENT_MODIFY_STATE, 0, wide.as_ptr());
                    if !handle.is_null() {
                        CloseHandle(handle);
                        true
                    } else {
                        false
                    }
                };
                if !still_open {
                    return;
                }
            }
        }
    }
    // Fallback for older versions without the stop event or stuck transfers.
    let key = key.to_string_lossy().replace('\'', "''");
    let script = format!(
        "Get-CimInstance Win32_Process -Filter \"Name='jalantol.exe'\" | \
         Where-Object {{ $_.CommandLine -and $_.CommandLine.Contains('{key}') }} | \
         ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}"
    );
    let _ = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

fn windows_install(name: &str, exe: &Path, args: &[String], folder: &Path) -> Result<String> {
    let task = task_name(name);
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(domain), Ok(user)) => format!("{domain}\\{user}"),
        (_, Ok(user)) => user,
        _ => bail!("cannot tell which Windows account to run the share for"),
    };
    // Replacing a running share: stop the old one first.
    let _ = crate::schedule::schtasks(&["/End", "/TN", &task]);
    stop_windows_share(&files(name)?.key);
    crate::schedule::create_task(&task, &logon_task(exe, args, &user, folder))?;
    crate::schedule::schtasks(&["/Run", "/TN", &task])
        .with_context(|| format!("start the task {task}"))?;
    Ok(format!("{task} in Task Scheduler"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_quote_and_escape_what_systemd_would_expand() {
        let unit = Unit {
            exe: Path::new("/usr/local/bin/jalantol"),
            folder: Path::new("/home/nama/hasil training/100%"),
            env: Path::new("/home/nama/.config/jalantol/share.env"),
            write: true,
            port: 7434,
            bind: None,
        }
        .render();
        assert!(unit.contains(
            "ExecStart=/usr/local/bin/jalantol serve \"/home/nama/hasil training/100%%\" --tailscale --port 7434 --write\n"
        ), "{unit}");
        assert!(unit.contains("EnvironmentFile=/home/nama/.config/jalantol/share.env\n"));
        assert!(unit.contains("Restart=on-failure\n"));
        assert!(unit.contains("NoNewPrivileges=yes\n"), "{unit}");
        assert!(unit.contains("\n\n[Install]\n"), "{unit}");
        assert_eq!(
            shared_folder(&unit).as_deref(),
            Some("/home/nama/hasil training/100%")
        );
        let plain = Unit {
            exe: Path::new("/opt/jt/jalantol"),
            folder: Path::new("/srv/data$1"),
            env: Path::new("/e"),
            write: false,
            port: 7433,
            bind: Some(std::net::Ipv4Addr::LOCALHOST),
        }
        .render();
        assert!(
            plain.contains("ExecStart=/opt/jt/jalantol serve /srv/data$$1 --bind 127.0.0.1\n"),
            "{plain}"
        );
        assert_eq!(shared_folder(&plain).as_deref(), Some("/srv/data$1"));
    }

    #[test]
    fn mac_and_windows_services_run_serve_with_a_key_file() {
        let about = About {
            folder: PathBuf::from("/Users/nama/Proyek & Co"),
            write: true,
            port: 7434,
            bind: None,
        };
        let args = serve_args(
            &about,
            Path::new("/k/share.key"),
            Path::new("/l/share-share.log"),
        );
        assert_eq!(
            args,
            [
                "serve",
                "/Users/nama/Proyek & Co",
                "--tailscale",
                "--port",
                "7434",
                "--write",
                "--key-file",
                "/k/share.key",
                "--log",
                "/l/share-share.log"
            ]
        );
        let plist = launch_agent(&label("share"), Path::new("/Apps/jalantol"), &args);
        assert!(
            plist.contains("<string>org.jalantol.share-share</string>"),
            "{plist}"
        );
        assert!(
            plist.contains("    <string>/Apps/jalantol</string>\n    <string>serve</string>\n")
        );
        assert!(
            plist.contains("<string>/Users/nama/Proyek &amp; Co</string>"),
            "{plist}"
        );
        assert!(plist.contains("<key>KeepAlive</key>\n  <true/>"), "{plist}");
        assert!(!plist.contains("JALANTOL_TOKEN"));
        let task = logon_task(
            Path::new(r"C:\Users\nama\AppData\Local\Programs\Jalantol\jalantol.exe"),
            &args,
            r"PC\nama",
            Path::new(r"D:\Proyek"),
        );
        assert!(task.contains("<UserId>PC\\nama</UserId>"), "{task}");
        assert!(task.contains("<Interval>PT5M</Interval>"));
        assert!(task.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(task.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
        assert!(task.contains(
            r"<Arguments>--headless C:\Users\nama\AppData\Local\Programs\Jalantol\jalantol.exe serve &quot;/Users/nama/Proyek &amp; Co&quot; --tailscale"
        ), "{task}");
        assert_eq!(task_name("share"), r"Jalantol\Share share");
    }

    #[test]
    fn executables_in_downloads_are_flagged() {
        assert!(!fragile_exe(Path::new("/usr/local/bin/jalantol")));
        assert!(!fragile_exe(Path::new("/opt/jalantol/jalantol")));
        let home = dirs::home_dir().unwrap();
        assert!(!fragile_exe(&home.join(".local/bin/jalantol")));
        assert!(fragile_exe(&home.join("Downloads/Jalantol-0.8.4/jalantol")));
        assert!(fragile_exe(Path::new("/tmp/jalantol")));
    }

    #[test]
    fn service_names_are_plain() {
        for ok in ["share", "datasets", "spark-2"] {
            assert!(check_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "Share", "a b", "../x", "-x", &"x".repeat(33)] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn keys_are_read_back_from_the_environment_file() {
        let dir = tempfile::tempdir().unwrap();
        let env = dir.path().join("share.env");
        write_private(&env, "JALANTOL_TOKEN=abc123\n").unwrap();
        assert_eq!(read_key(&env).as_deref(), Some("abc123"));
        assert_eq!(new_key().unwrap().len(), 48);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&env).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        #[cfg(windows)]
        {
            let out = Command::new("icacls").arg(&env).output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(
                !text.contains("BUILTIN\\Users"),
                "ACL leaked to Users:\n{text}"
            );
            assert!(
                !text.contains("Everyone"),
                "ACL leaked to Everyone:\n{text}"
            );
        }
        assert_eq!(
            unit_endpoint(
                "ExecStart=/usr/local/bin/jalantol serve \"/home/nama/dir --port 9999\" --bind 100.64.0.10 --port 7434"
            ),
            (Some(std::net::Ipv4Addr::new(100, 64, 0, 10)), 7434)
        );
        assert_eq!(
            unit_endpoint("ExecStart=/usr/local/bin/jalantol serve /a --tailscale"),
            (None, 7433)
        );
        // A scheduled sync unit whose folder contains " serve " is NOT a share service.
        assert!(
            parse_serve_unit(
                "ExecStart=/usr/local/bin/jalantol sync spark \"/home/me/my serve folder\" --quiet"
            )
            .is_none()
        );
        // Escaped quotes inside a quoted share folder path survive intact.
        let (folder, flags) = parse_serve_unit(
            "ExecStart=\"/opt/my tools/jalantol\" serve \"/home/me/a \\\"quoted\\\" dir\" --port 7435 --write",
        )
        .unwrap();
        assert_eq!(folder, "/home/me/a \"quoted\" dir");
        assert_eq!(flags, ["--port", "7435", "--write"]);
    }
}
