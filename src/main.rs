mod awake;
mod child;
mod client;
mod devices;
#[cfg(feature = "drive")]
mod drive;
mod files;
mod keystore;
mod prompt;
mod runlog;
mod schedule;
mod server;
mod service;
mod state;
mod trash;
#[cfg(feature = "tray")]
mod tray;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use std::{
    io::{self, IsTerminal},
    net::Ipv4Addr,
    path::PathBuf,
    process::ExitCode,
};

#[derive(Parser)]
#[command(
    version,
    about,
    after_help = "HOST is a Tailscale device name, Tailscale IPv4 or 127.0.0.1, optionally followed by :PORT (default 7433). Clients read JALANTOL_TOKEN, then a key stored with `jalantol key save HOST`, or prompt for the access key."
)]
struct Cli {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Connect Google Drive or run the owner-only backup dashboard.
    #[cfg(feature = "drive")]
    #[command(subcommand)]
    Drive(Box<drive::Action>),
    /// Discover peers by name using the Tailscale CLI.
    Devices {
        /// Print as JSON (for scripts and the desktop app).
        #[arg(long)]
        json: bool,
    },
    /// Store, check or forget the access key for a share on this computer.
    #[command(subcommand)]
    Key(KeyAction),
    /// List the syncs scheduled on this computer with `sync --schedule`.
    Schedules,
    /// List, restore or empty a synced folder's .jalantol-trash.
    #[command(subcommand)]
    Trash(TrashAction),
    /// Run a fixed-key share in the background (systemd, launchd, Task Scheduler).
    #[command(subcommand)]
    Service(ServiceAction),
    /// Check GitHub for a newer Jalantol release and show download info.
    #[cfg(feature = "drive")]
    Update,
    /// Share one folder until Ctrl+C. Local preview by default.
    Serve {
        folder: PathBuf,
        /// Listen on this machine's Tailscale IPv4 address.
        #[arg(long, conflicts_with = "bind")]
        tailscale: bool,
        /// Use a specific Tailscale or loopback IPv4 address.
        #[arg(long)]
        bind: Option<Ipv4Addr>,
        #[arg(long, default_value_t = 7433)]
        port: u16,
        /// Allow authenticated uploads and explicit replacements.
        #[arg(long)]
        write: bool,
        /// Read a fixed access key from FILE instead of making a new one; the
        /// banner shows only its fingerprint. `service install` uses this.
        #[arg(long, value_name = "FILE")]
        key_file: Option<PathBuf>,
        /// Append the output to FILE (cut back past 1 MiB when the share starts).
        #[arg(long, value_name = "FILE")]
        log: Option<PathBuf>,
        /// Add a desktop tray menu for this share.
        #[cfg(feature = "tray")]
        #[arg(long, conflicts_with = "desktop_child")]
        tray: bool,
        /// The desktop app owns a pipe for the lifetime of this share: closing
        /// it stops the share as Ctrl+C would.
        #[arg(long, hide = true)]
        desktop_child: bool,
    },
    /// List a remote folder.
    Ls {
        host: String,
        #[arg(default_value = "")]
        path: String,
        /// Show human-readable file sizes (e.g. 4.6 MB).
        #[arg(short = 'H', long)]
        human: bool,
    },
    /// Download a file to a new local file.
    Get {
        host: String,
        path: String,
        output: Option<PathBuf>,
    },
    /// Upload one file without replacing an existing file.
    Send {
        host: String,
        file: PathBuf,
        remote: Option<String>,
    },
    /// Copy new files from the share into a local folder, recursively.
    Sync {
        host: String,
        folder: PathBuf,
        /// Reverse direction and send local files to the share.
        #[arg(long)]
        push: bool,
        /// Exchange files and sync edits since the last successful comparison.
        #[arg(long,conflicts_with_all=["push","replace"])]
        two_way: bool,
        /// With --two-way: a file deleted on one side since the last sync, and
        /// unchanged on the other, is moved to the other side's .jalantol-trash
        /// folder instead of being copied back.
        #[arg(long, requires = "two_way")]
        delete: bool,
        /// With --two-way: settle conflicts at or below PATH (relative to the
        /// folder; . for all) with this computer's version. Repeatable.
        #[arg(long, value_name = "PATH", requires = "two_way",
              conflicts_with_all = ["every", "schedule", "unschedule", "schedule_status"])]
        keep_local: Vec<String>,
        /// With --two-way: settle conflicts at or below PATH with the share's
        /// version. Repeatable.
        #[arg(long, value_name = "PATH", requires = "two_way",
              conflicts_with_all = ["every", "schedule", "unschedule", "schedule_status"])]
        keep_remote: Vec<String>,
        /// Update changed destination files. Never delete extras.
        #[arg(long)]
        replace: bool,
        /// Print the plan without writing files.
        #[arg(long)]
        dry_run: bool,
        /// Stop before writing anything if a run would overwrite more than
        /// this percent of the files on one side, e.g. 30: what ransomware on
        /// the source would cause. With --replace, --push or --two-way.
        #[arg(long, value_name = "PERCENT", value_parser = clap::value_parser!(u8).range(1..=100))]
        max_change: Option<u8>,
        /// Repeat after TIME (e.g. 30m, 1h, or seconds like 3600), until Ctrl+C.
        #[arg(long, value_name = "TIME", value_parser = runlog::duration, conflicts_with="dry_run")]
        every: Option<std::time::Duration>,
        /// One line per run instead of one per file; skips, conflicts and errors still show.
        #[arg(long)]
        quiet: bool,
        /// Append the output to this file (kept under 1 MiB), with timestamps.
        #[arg(long, value_name = "FILE")]
        log: Option<PathBuf>,
        /// Stop a run that takes longer, e.g. 12h; the next run continues it.
        #[arg(long, value_name = "TIME", value_parser = runlog::duration, conflicts_with = "every")]
        max_time: Option<std::time::Duration>,
        /// Run this sync every TIME (e.g. 1h, 30m), hidden and logged: from Task
        /// Scheduler on Windows, a systemd user timer on Linux, launchd on macOS.
        #[arg(long, value_name = "TIME", value_parser = runlog::duration,
              conflicts_with_all = ["every", "dry_run", "log", "max_time", "unschedule"])]
        schedule: Option<std::time::Duration>,
        /// Remove the scheduled sync for this HOST and FOLDER.
        #[arg(long, conflicts_with_all = ["every", "dry_run", "schedule_status"])]
        unschedule: bool,
        /// Show the scheduled sync's next run and last result.
        #[arg(long, conflicts_with_all = ["every", "dry_run", "schedule"])]
        schedule_status: bool,
    },
}

#[derive(Subcommand)]
enum KeyAction {
    /// Store a share's access key (typed hidden, or piped) after checking it.
    Save {
        host: String,
        /// Store it even if the share cannot be reached to check it now.
        #[arg(long)]
        offline: bool,
    },
    /// Say whether a key is stored for a share, with its fingerprint.
    Status { host: String },
    /// Remove the stored key for a share.
    Forget { host: String },
    /// List the shares with a stored key, where each is kept, and fingerprints.
    List,
}

#[derive(Subcommand)]
enum TrashAction {
    /// What is in FOLDER's trash, newest day first.
    List { folder: PathBuf },
    /// Put PATH back where it was, from the newest day that has it,
    /// or restore every non-conflicting file from --day YYYY-MM-DD or --all.
    Restore {
        folder: PathBuf,
        #[arg(
            required_unless_present_any = ["day", "all"],
            conflicts_with_all = ["day", "all"]
        )]
        path: Option<String>,
        /// Restore every non-conflicting file deleted on YYYY-MM-DD.
        #[arg(long, value_name = "YYYY-MM-DD", conflicts_with = "all")]
        day: Option<String>,
        /// Restore every non-conflicting file from all days in the trash (newest first).
        #[arg(long)]
        all: bool,
    },
    /// Delete what is in the trash for good. Days older than 30 go on their own.
    Empty {
        folder: PathBuf,
        /// Only days at least this old.
        #[arg(long, value_name = "DAYS")]
        older_than: Option<i64>,
    },
}

#[derive(Subcommand)]
enum ServiceAction {
    /// Share FOLDER on this machine's Tailscale address from now on: from boot
    /// on Linux, from sign-in on Windows and macOS.
    Install {
        folder: PathBuf,
        /// Several shares need different names, e.g. datasets.
        #[arg(long, default_value = "share")]
        name: String,
        #[arg(long, default_value_t = 7433)]
        port: u16,
        /// Listen on this Tailscale or loopback address instead of this
        /// machine's Tailscale address.
        #[arg(long)]
        bind: Option<Ipv4Addr>,
        /// Allow authenticated uploads and explicit replacements.
        #[arg(long)]
        write: bool,
        /// Replace the access key; clients need the new one.
        #[arg(long)]
        new_key: bool,
    },
    /// Show whether the service runs, what it shares and its key fingerprint.
    Status {
        #[arg(long, default_value = "share")]
        name: String,
        /// Print the access key itself.
        #[arg(long)]
        show_key: bool,
    },
    /// List all installed share services on this computer.
    List {
        /// Print as JSON (for scripts and the desktop app).
        #[arg(long)]
        json: bool,
    },
    /// Stop the service and remove it (and its key unless --keep-key).
    Uninstall {
        #[arg(long, default_value = "share")]
        name: String,
        #[arg(long)]
        keep_key: bool,
    },
}

fn check_ip(ip: Ipv4Addr) -> Result<()> {
    let [a, b, ..] = ip.octets();
    ensure!(
        ip.is_loopback() || (a == 100 && (64..128).contains(&b)),
        "use a Tailscale address (100.64.0.0/10) or loopback"
    );
    Ok(())
}

/// How long a share started without a terminal (a service at boot) waits
/// for Tailscale to connect before giving up.
const TAILSCALE_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

fn tailscale_ip() -> Result<Ipv4Addr> {
    let ask = || -> Result<Option<Ipv4Addr>> {
        let out = devices::tailscale()
            .args(["ip", "-4"])
            .output()
            .context("install the tailscale CLI or specify --bind YOUR_TAILSCALE_IP")?;
        if !out.status.success() {
            return Ok(None);
        }
        Ok(Some(String::from_utf8(out.stdout)?.trim().parse()?))
    };
    let failed = || {
        anyhow::anyhow!("tailscale ip -4 failed. Check that Tailscale is connected or use --bind")
    };
    if let Some(ip) = ask()? {
        return Ok(ip);
    }
    // In a terminal, say so at once; a service waits for Tailscale instead.
    if io::stderr().is_terminal() {
        return Err(failed());
    }
    eprintln!(
        "Waiting up to {} s for Tailscale to connect…",
        TAILSCALE_WAIT.as_secs()
    );
    let deadline = std::time::Instant::now() + TAILSCALE_WAIT;
    while std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_secs(2));
        if let Some(ip) = ask()? {
            return Ok(ip);
        }
    }
    Err(failed())
}

fn valid_key(key: &str) -> Result<()> {
    ensure!(
        (32..=128).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric()),
        "use an access key of 32–128 ASCII letters and digits"
    );
    Ok(())
}

/// The key a share was started with, and where a fixed one came from (the
/// banner names that instead of printing the key): `--key-file`, then
/// JALANTOL_TOKEN, else a new random key.
fn server_key(file: Option<&std::path::Path>) -> Result<(String, Option<String>)> {
    if let Some(file) = file {
        let key = std::fs::read_to_string(file)
            .with_context(|| format!("read the access key from {}", file.display()))?
            .trim()
            .to_owned();
        valid_key(&key)?;
        return Ok((key, Some(format!("read from {}", file.display()))));
    }
    let (key, fixed) = match std::env::var("JALANTOL_TOKEN") {
        Ok(key) => (key, Some("set by JALANTOL_TOKEN".to_owned())),
        Err(std::env::VarError::NotPresent) => {
            let mut bytes = [0; 24];
            getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
            (hex::encode(bytes), None)
        }
        Err(e) => return Err(e.into()),
    };
    valid_key(&key)?;
    Ok((key, fixed))
}

fn prompt_key() -> Result<String> {
    eprint!("Access key (input hidden): ");
    Ok(prompt::hidden()?.trim().to_owned())
}

/// A client's key for `host`: JALANTOL_TOKEN, then the stored key, then a prompt.
fn key(host: &std::net::SocketAddrV4) -> Result<String> {
    let key = match std::env::var("JALANTOL_TOKEN") {
        Ok(key) => key,
        Err(std::env::VarError::NotPresent) => match keystore::lookup(host) {
            Some(key) => key,
            None => {
                let key = prompt_key()?;
                // A scheduled run has nobody to type a key: say what fixes it.
                ensure!(
                    !key.is_empty() || std::io::IsTerminal::is_terminal(&std::io::stdin()),
                    "no key is stored for {host} and none was typed or piped: run `jalantol key save {host}`, or set JALANTOL_TOKEN"
                );
                key
            }
        },
        Err(e) => return Err(e.into()),
    };
    valid_key(&key)?;
    Ok(key)
}

/// Waits for Ctrl+C, or on Unix for SIGTERM (`systemctl stop`, shutdown).
async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[inline(never)]
fn parse_cli() -> Action {
    Cli::parse().action
}

fn main() -> ExitCode {
    let Err(e) = run(parse_cli()) else {
        if runlog::logging() {
            eprintln!("{}", runlog::finished(0, None));
        }
        return ExitCode::SUCCESS;
    };
    let code = if e.is::<runlog::TimedOut>() {
        runlog::exit::TIMED_OUT
    } else if e.is::<client::TooManyChanges>() {
        runlog::exit::TOO_MANY_CHANGES
    } else if e.is::<client::Conflicts>() {
        runlog::exit::CONFLICTS
    } else if e.is::<runlog::NeedsAttention>() {
        runlog::exit::NEEDS_ATTENTION
    } else if client::unauthorized(&e) {
        runlog::exit::UNAUTHORIZED
    } else if client::unreachable_error(&e) {
        runlog::exit::UNREACHABLE
    } else {
        1
    };
    if code == runlog::exit::UNAUTHORIZED {
        // A restarted share has a new key; say what fixes it for good.
        eprintln!(
            "Error: {e:#}. A share makes a new key each time it starts, unless the host gives it a fixed one (`jalantol service install`, or JALANTOL_TOKEN): copy the current key from the host, and store it with `jalantol key save HOST`"
        );
    } else {
        eprintln!("Error: {e:?}");
    }
    if runlog::logging() {
        eprintln!("{}", runlog::finished(code, Some(&format!("{e:#}"))));
    }
    ExitCode::from(code)
}

fn run(action: Action) -> Result<()> {
    use client::Peer;
    match action {
        #[cfg(feature = "drive")]
        Action::Drive(action) => drive::run(*action),
        Action::Devices { json } => devices::show(json),
        Action::Key(action) => key_command(action),
        Action::Schedules => list_schedules(),
        Action::Trash(action) => match action {
            TrashAction::List { folder } => trash::list(&folder),
            TrashAction::Restore {
                folder,
                path,
                day,
                all,
            } => {
                if all || day.is_some() {
                    trash::restore_many(&folder, day.as_deref())
                } else {
                    trash::restore(&folder, path.as_deref().unwrap_or_default())
                }
            }
            TrashAction::Empty { folder, older_than } => trash::empty(&folder, older_than),
        },
        Action::Service(action) => match action {
            ServiceAction::Install {
                folder,
                name,
                port,
                bind,
                write,
                new_key,
            } => service::install(&folder, &name, write, port, bind, new_key),
            ServiceAction::Status { name, show_key } => service::status(&name, show_key),
            ServiceAction::List { json } => service::list(json),
            ServiceAction::Uninstall { name, keep_key } => service::uninstall(&name, keep_key),
        },
        #[cfg(feature = "drive")]
        Action::Update => check_update(),
        Action::Serve {
            folder,
            tailscale,
            bind,
            port,
            write,
            key_file,
            log,
            #[cfg(feature = "tray")]
            tray,
            desktop_child,
        } => {
            if let Some(log) = &log {
                runlog::redirect(log)?;
            }
            let ip = if tailscale {
                tailscale_ip()?
            } else {
                bind.unwrap_or(Ipv4Addr::LOCALHOST)
            };
            check_ip(ip)?;
            let root = folder.canonicalize().context("select an existing folder")?;
            ensure!(root.is_dir(), "select a folder");
            let runtime = tokio::runtime::Runtime::new()?;
            let listener = runtime.block_on(tokio::net::TcpListener::bind((ip, port)))?;
            let paused = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (token, fixed) = server_key(key_file.as_deref())?;
            // A sleeping computer drops the share. The desktop app holds its own.
            let _awake = (!desktop_child).then(awake::start);
            #[cfg(feature = "tray")]
            if tray {
                use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering};
                let url = format!("http://{}/", listener.local_addr()?);
                let stop = Arc::new(tokio::sync::Notify::new());
                let quitting = Arc::new(AtomicBool::new(false));
                runtime.spawn({
                    let stop = stop.clone();
                    async move {
                        stop_signal().await;
                        stop.notify_one();
                    }
                });
                let signal = {
                    let stop = stop.clone();
                    async move { stop.notified().await }
                };
                let server =
                    server::serve(root, listener, token, fixed, write, paused.clone(), signal);
                let task = runtime.spawn({
                    let quitting = quitting.clone();
                    async move {
                        let result = server.await;
                        if !quitting.load(Ordering::Acquire) {
                            // Stopped by Ctrl+C or failed: leave the tray too.
                            if let Err(e) = &result {
                                eprintln!("{e:#}");
                            }
                            std::process::exit(i32::from(result.is_err()));
                        }
                        result
                    }
                });
                // Quitting from the tray stops the server gracefully, so open
                // uploads remove their temporary files before the process exits.
                return tray::run(folder, url, paused, move || {
                    quitting.store(true, Ordering::Release);
                    stop.notify_one();
                    if let Ok(Err(e)) = runtime.block_on(task) {
                        eprintln!("{e:#}");
                    }
                    runtime.shutdown_timeout(std::time::Duration::from_secs(5));
                });
            }
            #[cfg(windows)]
            let _stop_event = (!desktop_child)
                .then_some(key_file.as_deref())
                .flatten()
                .and_then(service::WindowsStopEvent::create);
            #[cfg(windows)]
            let event_waiter = _stop_event.as_ref().map(service::WindowsStopEvent::waiter);
            let stop = async move {
                if desktop_child {
                    // Windows cannot send Ctrl+C to a windowless child, so the
                    // desktop app asks for a stop by closing our stdin.
                    let eof = tokio::task::spawn_blocking(|| {
                        let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
                    });
                    tokio::select! {
                        _ = stop_signal() => {}
                        _ = eof => {}
                    }
                } else {
                    #[cfg(windows)]
                    if let Some(ev) = event_waiter {
                        tokio::select! {
                            _ = stop_signal() => {}
                            _ = ev => {}
                        }
                        return;
                    }
                    stop_signal().await;
                }
            };
            let result = runtime.block_on(server::serve(
                root, listener, token, fixed, write, paused, stop,
            ));
            runtime.shutdown_timeout(std::time::Duration::from_secs(5));
            // Drop the named stop event only after `serve` and its listener have stopped.
            #[cfg(windows)]
            drop(_stop_event);
            result
        }
        Action::Ls { host, path, human } => Peer::new(host)?.ls(&path, human),
        Action::Get { host, path, output } => Peer::new(host)?.get(&path, output),
        Action::Send { host, file, remote } => Peer::new(host)?.send(&file, remote),
        Action::Sync {
            host,
            folder,
            push,
            two_way,
            delete,
            keep_local,
            keep_remote,
            replace,
            dry_run,
            max_change,
            every,
            quiet,
            log,
            max_time,
            schedule,
            unschedule,
            schedule_status,
        } => {
            if schedule_status {
                let folder = schedule::without_trailing_slash(&PathBuf::from(server::shown(
                    &std::path::absolute(&folder)?,
                )));
                let name = schedule::existing(&host, &folder);
                println!(
                    "{}\n{}",
                    schedule::shown_name(&name),
                    schedule::describe(&name)?
                );
                let log = schedule::log_path(&name)?;
                match runlog::last_outcome(&log) {
                    Some(last) => println!("Last sync: {last}"),
                    None => println!("Last sync: none yet"),
                }
                println!("Log: {}", log.display());
                return Ok(());
            }
            if schedule.is_some() || unschedule {
                let mut flags: Vec<String> = [
                    ("--push", push),
                    ("--two-way", two_way),
                    ("--delete", delete),
                    ("--replace", replace),
                ]
                .into_iter()
                .filter(|(_, on)| *on)
                .map(|(f, _)| f.to_owned())
                .collect();
                if let Some(limit) = max_change {
                    flags.push(format!("--max-change={limit}"));
                }
                let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
                return schedule_sync(&host, &folder, &flags, schedule);
            }
            if let Some(log) = &log {
                runlog::redirect(log)?;
            }
            runlog::set_quiet(quiet);
            runlog::set_stamped(every.is_some() || log.is_some());
            if let Some(limit) = max_time {
                runlog::limit(limit);
            }
            // One sync at a time per folder, for as long as this process runs.
            let _lock = if dry_run {
                None
            } else {
                Some(client::SyncLock::acquire(&folder, push)?)
            };
            let peer = Peer::new(host)?;
            let options = client::TwoWay {
                delete,
                keep_local: keep_paths(&folder, keep_local)?,
                keep_remote: keep_paths(&folder, keep_remote)?,
            };
            let two_way = two_way.then_some(&options);
            let mut failures = 0u32;
            loop {
                if runlog::stamped() {
                    eprintln!("[{}] Sync started", runlog::now());
                }
                let result = peer.sync(&folder, push, replace, dry_run, two_way, max_change);
                if runlog::stopping() {
                    return Err(runlog::TimedOut.into());
                }
                match result {
                    Ok(()) => failures = 0,
                    Err(e) if every.is_none() => return Err(e),
                    // Retrying with a key the host refuses cannot succeed.
                    Err(e) if client::unauthorized(&e) => return Err(e),
                    Err(e) => {
                        failures = failures.saturating_add(1);
                        eprintln!("[{}] Sync failed: {e:#}", runlog::now());
                    }
                }
                let Some(interval) = every else { return Ok(()) };
                let wait = backoff(interval.as_secs(), failures);
                let next = chrono::Local::now() + chrono::Duration::seconds(wait as i64);
                if failures > 0 {
                    eprintln!("Next attempt in {wait} s, at {}", next.format("%H:%M:%S"));
                } else {
                    eprintln!("Next sync at {}", next.format("%H:%M:%S"));
                }
                std::thread::sleep(std::time::Duration::from_secs(wait));
            }
        }
    }
}

/// `--keep-local` and `--keep-remote` paths as the sync compares them:
/// relative to the folder, with `/`, and "" for the whole folder (`.`). A
/// path is read inside the folder first; one that is not there but names a
/// place inside the folder from here (as Tab completion types it, such as
/// `Proyek/notes.md`, or `~/Proyek/notes.md` after the shell expands it)
/// works too.
fn keep_paths(folder: &std::path::Path, paths: Vec<String>) -> Result<Vec<String>> {
    let root = std::path::absolute(folder)?;
    let root = root.canonicalize().unwrap_or(root);
    let inside = |at: &std::path::Path| -> Option<String> {
        let at = std::path::absolute(at).ok()?;
        // A conflicted file exists on at least one side; a folder may only
        // exist on the share, so its parent decides.
        let at = at
            .canonicalize()
            .ok()
            .or_else(|| Some(at.parent()?.canonicalize().ok()?.join(at.file_name()?)))?;
        Some(at.strip_prefix(&root).ok()?.to_string_lossy().into_owned())
    };
    paths
        .into_iter()
        .map(|path| {
            let given = std::path::Path::new(&path);
            let rel = if given.is_absolute() {
                inside(given)
                    .with_context(|| format!("{path} is not inside {}", folder.display()))?
            } else if root.join(given).symlink_metadata().is_err()
                && let Some(rel) = inside(given)
            {
                rel
            } else {
                path.clone()
            };
            let rel = rel.replace('\\', "/");
            let rel = rel.trim_start_matches("./").trim_end_matches('/');
            Ok(if rel.is_empty() || rel == "." {
                String::new()
            } else {
                rel.to_owned()
            })
        })
        .collect()
}

/// `jalantol schedules`: every scheduled sync, with its next and last run.
fn list_schedules() -> Result<()> {
    let all = schedule::list();
    if all.is_empty() {
        println!(
            "No syncs are scheduled on this computer. Add one with: jalantol sync HOST FOLDER --schedule 1h"
        );
        return Ok(());
    }
    for (i, job) in all.iter().enumerate() {
        if i > 0 {
            println!();
        }
        println!("{}", schedule::shown_name(&job.name));
        println!(
            "  {} -> {}, every {} min",
            job.host,
            job.folder.display(),
            job.every / 60
        );
        match schedule::describe(&job.name) {
            Ok(state) => {
                for line in state.lines() {
                    println!("  {line}");
                }
            }
            Err(_) => println!("  Missing from the scheduler: set it up again with --schedule"),
        }
        match runlog::last_outcome(&job.log) {
            Some(last) => println!("  Last sync: {last}"),
            None => println!("  Last sync: none yet"),
        }
        println!("  Log: {}", job.log.display());
    }
    Ok(())
}

fn key_command(action: KeyAction) -> Result<()> {
    let (host, addr) = match &action {
        KeyAction::List => {
            let all = keystore::list();
            if all.is_empty() {
                println!(
                    "No keys are stored on this computer. Add one with: jalantol key save HOST"
                );
            }
            for (addr, stored) in all {
                println!(
                    "{addr}  fingerprint {}  in {}",
                    keystore::fingerprint(&stored.key),
                    stored.place
                );
            }
            return Ok(());
        }
        KeyAction::Save { host, .. } | KeyAction::Status { host } | KeyAction::Forget { host } => {
            (host.clone(), devices::resolve(host)?)
        }
    };
    match action {
        KeyAction::Save { offline, .. } => {
            let key = prompt_key()?;
            valid_key(&key)?;
            if !offline {
                match client::Peer::with_key(&host, key.clone())?.check() {
                    Ok(()) => {}
                    Err(e) if client::unauthorized(&e) => {
                        return Err(e.context(format!(
                            "{addr} refused this key; copy the current one from the host"
                        )));
                    }
                    Err(e) => anyhow::bail!(
                        "could not check the key ({e:#}). Add --offline to store it without checking"
                    ),
                }
            }
            let place = keystore::save(&addr, &key)?;
            println!(
                "Stored the key for {addr} in {place} (fingerprint {}).",
                keystore::fingerprint(&key)
            );
            println!("ls, get, send and sync use it when JALANTOL_TOKEN is not set.");
        }
        KeyAction::Status { .. } => match keystore::find(&addr) {
            Some(stored) => println!(
                "A key for {addr} is stored in {} (fingerprint {}).",
                stored.place,
                keystore::fingerprint(&stored.key)
            ),
            None => println!("No key is stored for {addr}."),
        },
        KeyAction::List => unreachable!("handled above"),
        KeyAction::Forget { .. } => {
            if keystore::forget(&addr)? {
                println!("Removed the stored key for {addr}.");
            } else {
                println!("No key was stored for {addr}.");
            }
        }
    }
    Ok(())
}

/// Registers or removes the scheduled job that runs this sync.
fn schedule_sync(
    host: &str,
    folder: &std::path::Path,
    flags: &[&str],
    every: Option<std::time::Duration>,
) -> Result<()> {
    let folder = std::path::absolute(folder)?;
    let shown = schedule::without_trailing_slash(&PathBuf::from(server::shown(&folder)));
    let name = schedule::name(host, &shown);
    let Some(every) = every else {
        let name = schedule::existing(host, &shown);
        schedule::unregister(&name)?;
        println!(
            "Removed the scheduled sync {}. Synced files were not touched.",
            schedule::shown_name(&name)
        );
        return Ok(());
    };
    ensure!(
        every.as_secs() >= 60,
        "schedule a sync at most once a minute, e.g. --schedule 30m"
    );
    let addr = devices::resolve(host)?;
    let Some(key) = keystore::lookup(&addr) else {
        anyhow::bail!(
            "store the key for {addr} first, so the scheduled sync can use it: jalantol key save {host}"
        );
    };
    // A desktop keyring is locked while you are logged out; the timer is not.
    #[cfg(target_os = "linux")]
    if let Some(place) = keystore::save_file(&addr, &key)? {
        println!(
            "Also stored the key in {place}, so the timer can read it while you are logged out."
        );
    }
    #[cfg(not(target_os = "linux"))]
    let _ = key;
    let exe = PathBuf::from(server::shown(&std::env::current_exe()?.canonicalize()?));
    let log = schedule::log_path(&name)?;
    let start = (chrono::Local::now() + chrono::Duration::minutes(1))
        .format("%Y-%m-%dT%H:%M:00")
        .to_string();
    let task = schedule::Task {
        exe: &exe,
        host,
        folder: &shown,
        flags,
        every,
        log: &log,
        start: &start,
    };
    let first = schedule::register(&name, &task)?;
    // A task from a 0.8.3 build of main has the name without the path's hash.
    let legacy = schedule::legacy_name(host, &shown);
    if cfg!(windows)
        && schedule::existing(host, &shown) == name
        && schedule::describe(&legacy).is_ok()
    {
        schedule::unregister(&legacy)?;
        println!("Replaced the older task for this sync: {legacy}");
    }
    println!(
        "Scheduled {}: every {} min, {first}.",
        schedule::shown_name(&name),
        every.as_secs() / 60,
    );
    println!("{}", schedule::how_it_runs());
    if !cfg!(windows) && service::fragile_exe(&exe) {
        eprintln!("{}", service::fragile_warning(&exe, "the scheduled sync"));
    }
    println!("Log: {}", log.display());
    println!(
        "Check it: jalantol sync {host} {} --schedule-status",
        schedule::quote(&shown.to_string_lossy())
    );
    Ok(())
}

/// The normal interval after success. After a failure, try again after 30 s,
/// doubling with each consecutive failure up to 15 minutes, or up to the
/// interval itself if that is longer: an hourly sync notices a host that
/// rebooted within minutes, not an hour later.
fn backoff(every: u64, failures: u32) -> u64 {
    if failures == 0 {
        return every;
    }
    30u64
        .saturating_mul(1 << (failures - 1).min(20))
        .min(every.max(900))
}

/// True when `latest` (e.g. "v0.9.0" or "0.9.0") is a newer semver than `current`.
#[cfg(any(feature = "drive", test))]
fn is_newer_version(current: &str, latest: &str) -> bool {
    let parse = |s: &str| -> Option<(u64, u64, u64)> {
        let mut parts = s.trim().trim_start_matches('v').split('.');
        Some((
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.split('-').next()?.parse().ok()?,
        ))
    };
    matches!((parse(current), parse(latest)), (Some(c), Some(l)) if l > c)
}

#[cfg(feature = "drive")]
fn check_update() -> Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    let client = reqwest::blocking::Client::builder()
        .user_agent(format!("jalantol/{current}"))
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(20))
        .build()?;
    let release: serde_json::Value = client
        .get("https://api.github.com/repos/gungunfebrianza/jalantol/releases/latest")
        .send()
        .context("reach GitHub Releases")?
        .error_for_status()
        .context("read latest release from GitHub")?
        .json()?;
    let tag = release["tag_name"]
        .as_str()
        .context("missing tag_name in GitHub release")?;
    let latest = tag.trim_start_matches('v');
    if !is_newer_version(current, latest) {
        println!("Jalantol {current} is up to date (latest release: {tag}).");
        return Ok(());
    }
    let asset = if cfg!(windows) {
        format!("Jalantol-{latest}-windows-x64.zip")
    } else if cfg!(target_os = "macos") {
        format!("Jalantol-{latest}-macos-universal.tar.gz")
    } else if cfg!(target_arch = "aarch64") {
        format!("Jalantol-{latest}-linux-arm64.tar.gz")
    } else {
        format!("Jalantol-{latest}-linux-x64.tar.gz")
    };
    println!("Update available: {current} -> {latest}");
    println!("Release notes: https://github.com/gungunfebrianza/jalantol/releases/tag/{tag}");
    println!(
        "Download:      https://github.com/gungunfebrianza/jalantol/releases/download/{tag}/{asset}"
    );
    println!(
        "Checksum:      https://github.com/gungunfebrianza/jalantol/releases/download/{tag}/{asset}.sha256"
    );
    println!(
        "Before replacing the executable, export a Drive recovery kit (if using Drive) and verify the SHA-256 checksum."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn semver_comparison_handles_multi_digit_parts() {
        assert!(super::is_newer_version("0.8.6", "0.8.7"));
        assert!(super::is_newer_version("0.8.6", "v0.10.0"));
        assert!(super::is_newer_version("0.8.6", "1.0.0"));
        assert!(!super::is_newer_version("0.8.6", "0.8.6"));
        assert!(!super::is_newer_version("0.8.6", "v0.8.5"));
    }

    #[test]
    fn backoff_is_capped() {
        assert_eq!(super::backoff(30, 0), 30);
        assert_eq!(super::backoff(30, 1), 30);
        assert_eq!(super::backoff(30, 3), 120);
        assert_eq!(super::backoff(30, 40), 900);
        assert_eq!(super::backoff(3600, 0), 3600);
        // An hourly sync retries a rebooting host within minutes.
        assert_eq!(super::backoff(3600, 1), 30);
        assert_eq!(super::backoff(3600, 4), 240);
        assert_eq!(super::backoff(3600, 40), 3600);
    }
}
