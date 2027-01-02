mod access;
mod awake;
mod child;
mod client;
mod devices;
#[cfg(feature = "drive")]
mod drive;
mod files;
mod harden;
mod keystore;
mod menu;
mod photo;
mod prompt;
mod qr;
mod runlog;
mod schedule;
mod send;
mod sensitive;
mod server;
mod service;
mod state;
mod trash;
#[cfg(feature = "tray")]
mod tray;
mod watch;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use harden::Secret;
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
    after_help = "HOST is a Tailscale device name, Tailscale IPv4 or 127.0.0.1, optionally followed by :PORT (default 7433). Clients read JALANTOL_TOKEN, then a key stored with `jalantol key save HOST`, or prompt for the access key.\n\nExamples:\n  jalantol serve ./Projects --tailscale --write      Share a folder over Tailscale\n  jalantol ls spark --human --search report          Search remote files instantly\n  jalantol get spark report.pdf                      Download a file from a peer\n  jalantol sync spark ./Projects --two-way           Sync both directions safely"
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
        /// Probe port 7433 on online peers to highlight active Jalantol shares.
        #[arg(long)]
        scan: bool,
    },
    /// Add "Send to Jalantol" to the right-click menu of files and folders.
    #[command(subcommand)]
    Menu(MenuAction),
    /// Print the SHA-256 of files.
    Hash { files: Vec<PathBuf> },
    /// Run a quick health check: Tailscale, port 7433, stored keys, services and schedules.
    Doctor {
        /// Print as JSON (for monitors and scripts).
        #[arg(long)]
        json: bool,
        /// Exit with code 6 (needs attention) if warnings, stopped services, or failing schedules exist.
        #[arg(long)]
        check: bool,
    },
    /// Measure latency and throughput to a Jalantol share (detects slow Tailscale relays).
    Ping {
        host: String,
        /// Print as JSON (for scripts and the desktop app).
        #[arg(long)]
        json: bool,
    },
    /// Store, check or forget the access key for a share on this computer.
    #[command(subcommand)]
    Key(KeyAction),
    /// List the syncs scheduled on this computer with `sync --schedule`.
    Schedules {
        /// Print as JSON (for monitors and scripts).
        #[arg(long)]
        json: bool,
        /// Keep running: start every sync scheduled with --watch soon after a
        /// change, and print a line when one needs attention. The desktop app
        /// does this by itself.
        #[arg(long, conflicts_with = "json")]
        watch: bool,
        #[arg(long, hide = true, requires = "watch")]
        desktop_child: bool,
    },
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
        /// Quick-drop inbox: the share's key can add files, but not list, read
        /// or replace any. A taken name keeps both files.
        #[arg(long, visible_alias = "inbox")]
        drop_only: bool,
        /// Ask before taking files from a new device, here or in the desktop app.
        #[arg(long, requires = "drop_only")]
        ask: bool,
        /// Automatically stop the share after DURATION (e.g. 30m, 2h).
        #[arg(long = "for", value_name = "DURATION", value_parser = runlog::duration)]
        auto_stop: Option<std::time::Duration>,
        /// Automatically stop the share after one completed download.
        #[arg(long, conflicts_with_all = ["drop_only", "max_downloads"])]
        once: bool,
        /// Automatically stop the share after N completed downloads.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u64).range(1..), conflicts_with_all = ["drop_only", "once"])]
        max_downloads: Option<u64>,
        /// Print a QR code that opens the share. At a terminal it holds the
        /// access key; elsewhere only the address.
        #[arg(long)]
        qr: bool,
        /// Cap transfer speed (e.g. 10M, 500K, or 25 for 25 MB/s) so video calls stay smooth.
        #[arg(long, value_name = "RATE", value_parser = server::parse_rate)]
        limit: Option<u64>,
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
    /// Give each device its own key for a shared folder, and see who used it.
    #[command(subcommand)]
    Access(AccessAction),
    /// Make a link to one file in a running share, for devices on your tailnet.
    Link {
        /// The shared folder.
        folder: PathBuf,
        /// The file, inside that folder.
        file: PathBuf,
        /// The link stops working after this long.
        #[arg(long, value_name = "TIME", value_parser = runlog::duration, default_value = "1d")]
        expires: std::time::Duration,
        /// The link stops working after one complete download.
        #[arg(long, conflicts_with = "downloads")]
        once: bool,
        /// The link stops working after N complete downloads.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=10_000))]
        downloads: Option<u32>,
        /// Only this Tailscale device can use the link.
        #[arg(long)]
        device: Option<String>,
        /// Show the link as a QR code too.
        #[arg(long)]
        qr: bool,
    },
    /// List a remote folder.
    Ls {
        host: String,
        #[arg(default_value = "")]
        path: String,
        /// Show human-readable file sizes (e.g. 4.6 MB) and folder totals.
        #[arg(short = 'H', long)]
        human: bool,
        /// List subfolders recursively.
        #[arg(short = 'r', long)]
        recursive: bool,
        /// Sort order: name, size, or modified.
        #[arg(long, default_value = "name", value_parser = ["name", "size", "modified"])]
        sort: String,
        /// Search filenames recursively on the host without hashing files.
        #[arg(short = 's', long, value_name = "QUERY")]
        search: Option<String>,
        /// Print as JSON (for scripts).
        #[arg(long)]
        json: bool,
    },
    /// Download a file, or a folder with everything in it (use `-` to stream a file to stdout).
    Get {
        host: String,
        path: String,
        output: Option<PathBuf>,
        /// Replace an existing local file atomically (uses FastCDC delta for >= 8 MiB files).
        #[arg(long)]
        replace: bool,
        /// Cap transfer speed (e.g. 10M, 500K, or 25 for 25 MB/s).
        #[arg(long, value_name = "RATE", value_parser = server::parse_rate)]
        limit: Option<u64>,
    },
    /// Send files or folders without replacing anything (use `-` to read from stdin).
    Send {
        host: String,
        /// A file, or a folder with everything in it.
        #[arg(required_unless_present = "paths_from")]
        file: Option<PathBuf>,
        /// Another name or folder for it in the share.
        #[arg(conflicts_with = "paths_from")]
        remote: Option<String>,
        /// Send this too. Repeat for more.
        #[arg(long, value_name = "PATH")]
        add: Vec<PathBuf>,
        #[command(flatten)]
        how: SendHow,
        /// If the device cannot be reached now, keep the files in the outbox
        /// and send them when it is back.
        #[arg(long)]
        later: bool,
        /// Replace an existing remote file atomically (uses FastCDC delta for >= 8 MiB files). One file.
        #[arg(long, conflicts_with_all = ["add", "later", "keep_both", "strip_location", "paths_from"])]
        replace: bool,
        /// Cap transfer speed (e.g. 10M, 500K, or 25 for 25 MB/s).
        #[arg(long, value_name = "RATE", value_parser = server::parse_rate)]
        limit: Option<u64>,
    },
    /// Create, list, or revoke single-file expiring guest download links on a share.
    #[command(subcommand)]
    Guest(GuestAction),
    /// Cryptographically verify a local folder against a remote share (read-only, bypasses hash cache).
    Verify {
        host: String,
        folder: PathBuf,
        /// Skip files or folders matching PATTERN (repeatable).
        #[arg(long, value_name = "PATTERN")]
        exclude: Vec<String>,
        /// Skip common OS & build junk.
        #[arg(long)]
        exclude_junk: bool,
        /// Print as JSON (for monitors and scripts).
        #[arg(long)]
        json: bool,
    },
    /// Files waiting for a device that was offline or a transfer that stopped.
    #[command(subcommand)]
    Outbox(OutboxAction),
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
        /// Emit the plan or sync summary as JSON on stdout (for scripts and the desktop app).
        #[arg(
            long,
            conflicts_with_all = ["every", "schedule", "unschedule", "schedule_status"]
        )]
        json: bool,
        /// Skip files or folders matching PATTERN (e.g. `node_modules/`, `*.tmp`). Repeatable.
        /// `.jalantolignore` inside the folder is always respected automatically.
        #[arg(long, value_name = "PATTERN")]
        exclude: Vec<String>,
        /// Skip common OS & build junk (Thumbs.db, desktop.ini, node_modules/, target/, __pycache__/, *.tmp).
        #[arg(long)]
        exclude_junk: bool,
        /// Cap transfer speed (e.g. 10M, 500K, or 25 for 25 MB/s).
        #[arg(long, value_name = "RATE", value_parser = server::parse_rate)]
        limit: Option<u64>,
        /// Stop before writing anything if a run would overwrite more than
        /// this percent of the files on one side, e.g. 30: what ransomware on
        /// the source would cause. With --replace, --push or --two-way.
        #[arg(long, value_name = "PERCENT", value_parser = clap::value_parser!(u8).range(1..=100))]
        max_change: Option<u8>,
        /// Repeat after TIME (e.g. 30m, 1h, or seconds like 3600), until Ctrl+C.
        #[arg(long, value_name = "TIME", value_parser = runlog::duration, conflicts_with="dry_run")]
        every: Option<std::time::Duration>,
        /// Keep running and sync soon after a change on either side; --every
        /// (default 1h) still counts. With --schedule: do that while the
        /// desktop app or `jalantol schedules --watch` runs.
        #[arg(long, conflicts_with_all = ["dry_run", "json", "keep_local", "keep_remote"])]
        watch: bool,
        /// One line per run instead of one per file; skips, conflicts and errors still show.
        #[arg(long)]
        quiet: bool,
        /// Append the output to this file (kept under 1 MiB), with timestamps.
        #[arg(long, value_name = "FILE")]
        log: Option<PathBuf>,
        /// Stop a run that takes longer, e.g. 12h; the next run continues it.
        #[arg(long, value_name = "TIME", value_parser = runlog::duration,
              conflicts_with_all = ["every", "watch"])]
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
enum GuestAction {
    /// Mint an expiring single-file download link (folder key stays private).
    Create {
        host: String,
        path: String,
        /// Link lifetime (e.g. 15m, 1h, 24h).
        #[arg(long, default_value = "1h", value_parser = runlog::duration)]
        ttl: std::time::Duration,
        /// Optional maximum download count (e.g. 1 for a one-time link).
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
        max_downloads: Option<u32>,
        /// Print a terminal QR code for the guest link.
        #[arg(long)]
        qr: bool,
        /// Print as JSON.
        #[arg(long)]
        json: bool,
    },
    /// List active guest links on a share.
    List {
        host: String,
        /// Print as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Revoke a guest link immediately by ticket or URL.
    Revoke { host: String, ticket: String },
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
    Status {
        host: String,
        /// Verify the stored key against the live share.
        #[arg(long)]
        check: bool,
    },
    /// Remove the stored key for a share.
    Forget { host: String },
    /// List the shares with a stored key, where each is kept, and fingerprints.
    List {
        /// Print as JSON (for scripts).
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum TrashAction {
    /// What is in FOLDER's trash, newest day first.
    List {
        folder: PathBuf,
        /// Print as JSON (for scripts).
        #[arg(long)]
        json: bool,
    },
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
        /// Skip the interactive confirmation prompt.
        #[arg(short = 'y', long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum MenuAction {
    /// Add the entry for this account. It opens the desktop app.
    Install,
    /// Take the entry out again.
    Remove,
    /// Say whether the entry is installed and opens this copy of Jalantol.
    Status,
}

#[derive(clap::Args, Clone)]
struct SendHow {
    /// Read the paths from this file, or from standard input with `-`,
    /// separated by NUL characters.
    #[arg(long, value_name = "FILE", conflicts_with = "file")]
    paths_from: Option<PathBuf>,
    /// When a name is taken, keep both files: `report (2).pdf`.
    #[arg(long)]
    keep_both: bool,
    /// Remove location and camera data from JPEG, PNG and WebP photos. The
    /// originals stay as they are.
    #[arg(long)]
    strip_location: bool,
    /// Send files that look like private keys or passwords without asking.
    #[arg(long)]
    allow_secrets: bool,
}

#[derive(Subcommand)]
enum OutboxAction {
    /// Show what waits, for which device.
    List {
        #[arg(long)]
        json: bool,
        /// Also check which devices answer now.
        #[arg(long, hide = true)]
        probe: bool,
    },
    /// Try to send what waits: everything, or one job.
    Run {
        id: Option<String>,
        /// One JSON object per line, for the desktop app.
        #[arg(long, hide = true)]
        json: bool,
    },
    /// Forget a job. Files that arrived stay there; yours are not touched.
    Remove { id: String },
    /// Make a job without sending it.
    #[command(hide = true)]
    Add {
        host: String,
        file: Option<PathBuf>,
        #[command(flatten)]
        how: SendHow,
    },
    /// Say what a selection holds: its size, likely secrets and photos.
    #[command(hide = true)]
    Survey {
        file: Option<PathBuf>,
        #[command(flatten)]
        how: SendHow,
    },
}

#[derive(Subcommand)]
enum AccessAction {
    /// Make a key for one device. It is shown once.
    Add {
        folder: PathBuf,
        /// A name for the key, such as the device it is for.
        name: String,
        /// What it may do: send files only, read, or read and write.
        #[arg(long, value_enum, default_value = "read")]
        role: access::Role,
        /// Only this Tailscale device can use the key.
        #[arg(long)]
        device: Option<String>,
        /// The key stops working after this long, e.g. 30d.
        #[arg(long, value_name = "TIME", value_parser = runlog::duration)]
        expires: Option<std::time::Duration>,
    },
    /// List the keys, links and trusted devices of a folder.
    List {
        folder: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Turn off a key, a link or a trusted device at once.
    Revoke { folder: PathBuf, name: String },
    /// Show who opened, downloaded or sent what.
    Log {
        folder: PathBuf,
        /// How many of the newest entries to show.
        #[arg(long, default_value_t = 50)]
        last: usize,
        #[arg(long)]
        json: bool,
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
        /// Receive files only: the key can add files, but not read any.
        #[arg(long, visible_alias = "inbox")]
        drop_only: bool,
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
        /// Print as JSON (for monitors and scripts).
        #[arg(long)]
        json: bool,
    },
    /// List all installed share services on this computer.
    List {
        /// Print as JSON (for scripts and the desktop app).
        #[arg(long)]
        json: bool,
    },
    /// Show the newest log lines of a share service.
    Logs {
        #[arg(long, default_value = "share")]
        name: String,
        /// Number of recent lines to display.
        #[arg(short = 'n', long, default_value_t = 50)]
        lines: usize,
    },
    /// Restart an installed share service without changing its settings or key.
    Restart {
        #[arg(long, default_value = "share")]
        name: String,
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
fn server_key(file: Option<&std::path::Path>) -> Result<(Secret, Option<String>)> {
    if let Some(file) = file {
        let text = std::fs::read_to_string(file)
            .with_context(|| format!("read the access key from {}", file.display()))?;
        let key = Secret::from(text.trim());
        valid_key(&key)?;
        return Ok((key, Some(format!("read from {}", file.display()))));
    }
    let (key, fixed) = match std::env::var("JALANTOL_TOKEN") {
        Ok(key) => (
            Secret::from(key.trim()),
            Some("set by JALANTOL_TOKEN".to_owned()),
        ),
        Err(std::env::VarError::NotPresent) => {
            let mut bytes = [0; 24];
            getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
            (Secret::from(hex::encode(bytes)), None)
        }
        Err(e) => return Err(e.into()),
    };
    valid_key(&key)?;
    Ok((key, fixed))
}

/// Strips accidental `"Access key:"` labels, quotes, and surrounding whitespace
/// from a pasted share key.
fn sanitize_key(raw: &str) -> Secret {
    let mut s = raw.trim();
    for prefix in [
        "Access key:",
        "access key:",
        "JALANTOL_TOKEN=",
        "jalantol_token=",
        "Bearer ",
        "bearer ",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim();
        }
    }
    s.trim_matches(|c| c == '"' || c == '\'').trim().into()
}

fn prompt_key() -> Result<Secret> {
    eprint!("Access key (input hidden): ");
    Ok(sanitize_key(&Secret::from(prompt::hidden()?)))
}

/// The key a client has for `host` without asking anyone: JALANTOL_TOKEN or
/// the stored key.
pub(crate) fn stored_key(host: &std::net::SocketAddrV4) -> Option<Secret> {
    match std::env::var("JALANTOL_TOKEN") {
        Ok(key) => Some(Secret::from(key.trim())),
        Err(_) => keystore::lookup(host),
    }
    .filter(|key| valid_key(key).is_ok())
}

/// A client's key for `host`: JALANTOL_TOKEN, then the stored key, then a prompt.
fn key(host: &std::net::SocketAddrV4) -> Result<Secret> {
    let key = match std::env::var("JALANTOL_TOKEN") {
        Ok(key) => Secret::from(key.trim()),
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
pub(crate) async fn stop_signal() {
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
    harden::no_crash_dumps();
    let Err(e) = run(parse_cli()) else {
        if runlog::logging() {
            eprintln!("{}", runlog::finished(0, runlog::remarked().as_deref()));
        }
        return ExitCode::SUCCESS;
    };
    let code = if e.is::<runlog::TimedOut>() {
        runlog::exit::TIMED_OUT
    } else if e.is::<client::TooManyChanges>() {
        runlog::exit::TOO_MANY_CHANGES
    } else if e.is::<client::Conflicts>() {
        runlog::exit::CONFLICTS
    } else if e.is::<client::Running>() {
        runlog::exit::BUSY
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
    } else if std::env::var_os("JALANTOL_DEBUG").is_some() {
        eprintln!("Error: {e:?}");
    } else {
        eprintln!("Error: {e:#}");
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
        Action::Devices { json, scan } => devices::show(json, scan),
        Action::Menu(MenuAction::Install) => menu::install(),
        Action::Menu(MenuAction::Remove) => menu::remove(),
        Action::Menu(MenuAction::Status) => {
            println!("{}", menu::status()?);
            Ok(())
        }
        Action::Hash { files } => {
            for file in files {
                let (hash, _) = files::hash_stable(&file)
                    .with_context(|| format!("read {}", file.display()))?;
                println!("{hash}  {}", file.display());
            }
            Ok(())
        }
        Action::Doctor { json, check } => doctor(json, check),
        Action::Ping { host, json } => Peer::new(host)?.ping(json),
        Action::Key(action) => key_command(action),
        Action::Schedules {
            watch: true,
            desktop_child,
            ..
        } => watch::schedules(desktop_child),
        Action::Schedules { json, .. } => list_schedules(json),
        Action::Trash(action) => match action {
            TrashAction::List { folder, json } => trash::list(&folder, json),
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
            TrashAction::Empty {
                folder,
                older_than,
                yes,
            } => trash::empty(&folder, older_than, yes),
        },
        Action::Service(action) => match action {
            ServiceAction::Install {
                folder,
                name,
                port,
                bind,
                write,
                drop_only,
                new_key,
            } => service::install(
                &folder,
                &name,
                service::Mode { write, drop_only },
                port,
                bind,
                new_key,
            ),
            ServiceAction::Status {
                name,
                show_key,
                json,
            } => service::status(&name, show_key, json),
            ServiceAction::List { json } => service::list(json),
            ServiceAction::Logs { name, lines } => service::logs(&name, lines),
            ServiceAction::Restart { name } => service::restart(&name),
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
            drop_only,
            ask,
            auto_stop,
            once,
            max_downloads,
            qr,
            limit,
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
            if drop_only {
                access::check_inbox(&root)?;
            }
            state::check_share(&root)?;
            let runtime = tokio::runtime::Runtime::new()?;
            let listener = runtime
                .block_on(tokio::net::TcpListener::bind((ip, port)))
                .map_err(|e| {
                    if e.kind() == io::ErrorKind::AddrInUse {
                        let next = if port == 0 {
                            7434
                        } else {
                            port.saturating_add(1)
                        };
                        anyhow::anyhow!(
                            "port {port} on {ip} is already in use (another Jalantol share may be running). Stop it or pass --port {next}"
                        )
                    } else {
                        anyhow::Error::new(e).context(format!("bind {ip}:{port}"))
                    }
                })?;
            let paused = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (token, fixed) = server_key(key_file.as_deref())?;
            let terminal = io::stdin().is_terminal() && io::stdout().is_terminal();
            let desk = match (desktop_child, terminal) {
                (true, _) => server::Desk::App,
                (false, true) => server::Desk::Terminal,
                (false, false) => server::Desk::None,
            };
            ensure!(
                !ask || desk != server::Desk::None,
                "--ask needs someone to answer: run it in a terminal or use the desktop app"
            );
            let expires_at = auto_stop.map(|dur| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
                    .saturating_add(dur.as_secs())
            });
            let (answer, answers) = tokio::sync::mpsc::unbounded_channel();
            let options = server::Options {
                token,
                fixed,
                write,
                drop_only,
                ask,
                desk,
                access: access::Access::of(&root).unwrap_or_else(|e| {
                    eprintln!("Device keys and the access log are off: {e:#}");
                    access::Access::none()
                }),
                answers: desktop_child.then_some(answers),
                once,
                max_downloads,
                qr,
                expires_at,
                rate_limit: limit,
            };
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
                        if let Some(dur) = auto_stop {
                            tokio::select! {
                                () = stop_signal() => {}
                                () = tokio::time::sleep(dur) => {
                                    eprintln!("Share time limit reached (--for); stopping.");
                                }
                            }
                        } else {
                            stop_signal().await;
                        }
                        stop.notify_one();
                    }
                });
                let signal = {
                    let stop = stop.clone();
                    async move { stop.notified().await }
                };
                let server = server::serve(root, listener, options, paused.clone(), signal);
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
                let timer = async {
                    match auto_stop {
                        Some(dur) => {
                            tokio::time::sleep(dur).await;
                            eprintln!("Share time limit reached (--for); stopping.");
                        }
                        None => std::future::pending::<()>().await,
                    }
                };
                if desktop_child {
                    // Windows cannot send Ctrl+C to a windowless child, so the
                    // desktop app asks for a stop by closing our stdin. Until
                    // then, it writes its owner's answers there.
                    let eof = tokio::task::spawn_blocking(move || {
                        for line in io::stdin().lines().map_while(Result::ok) {
                            let _ = answer.send(line);
                        }
                    });
                    tokio::select! {
                        _ = stop_signal() => {}
                        _ = eof => {}
                        _ = timer => {}
                    }
                } else {
                    #[cfg(windows)]
                    if let Some(ev) = event_waiter {
                        tokio::select! {
                            _ = stop_signal() => {}
                            _ = ev => {}
                            _ = timer => {}
                        }
                        return;
                    }
                    tokio::select! {
                        _ = stop_signal() => {}
                        _ = timer => {}
                    }
                }
            };
            let result = runtime.block_on(server::serve(root, listener, options, paused, stop));
            // Drop the named stop event BEFORE runtime shutdown so the blocking
            // `WaitForSingleObject` waiter wakes immediately instead of hanging 5 s.
            #[cfg(windows)]
            drop(_stop_event);
            runtime.shutdown_timeout(std::time::Duration::from_secs(5));
            result
        }
        Action::Access(action) => access_command(action),
        Action::Link {
            folder,
            file,
            expires,
            once,
            downloads,
            device,
            qr,
        } => make_link(
            &folder,
            &file,
            expires,
            downloads.or(once.then_some(1)),
            device,
            qr,
        ),
        Action::Ls {
            host,
            path,
            human,
            recursive,
            sort,
            search,
            json,
        } => Peer::new(host)?.ls(&path, human, recursive, &sort, search.as_deref(), json),
        Action::Get {
            host,
            path,
            output,
            replace,
            limit,
        } => {
            let mut peer = Peer::new(host)?;
            peer.set_limit(limit);
            peer.get(&path, output, replace)
        }
        Action::Send {
            host,
            file,
            remote,
            add,
            how,
            later,
            replace,
            limit,
        } => send_command(host, file, remote, add, how, later, replace, limit),
        Action::Outbox(action) => outbox_command(action),
        Action::Guest(action) => match action {
            GuestAction::Create {
                host,
                path,
                ttl,
                max_downloads,
                qr,
                json,
            } => Peer::new(host)?.guest_create(&path, ttl, max_downloads, qr, json),
            GuestAction::List { host, json } => Peer::new(host)?.guest_list(json),
            GuestAction::Revoke { host, ticket } => Peer::new(host)?.guest_revoke(&ticket),
        },
        Action::Verify {
            host,
            folder,
            exclude,
            exclude_junk,
            json,
        } => Peer::new(host)?.verify(&folder, &exclude, exclude_junk, json),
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
            json,
            exclude,
            exclude_junk,
            limit,
            max_change,
            every,
            watch,
            quiet,
            log,
            max_time,
            schedule,
            unschedule,
            schedule_status,
        } => {
            for pat in &exclude {
                ensure!(
                    !pat.trim().is_empty()
                        && pat.len() <= 256
                        && !pat.chars().any(char::is_control),
                    "invalid --exclude pattern: use a non-empty pattern without control characters"
                );
            }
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
                    ("--exclude-junk", exclude_junk),
                ]
                .into_iter()
                .filter(|(_, on)| *on)
                .map(|(f, _)| f.to_owned())
                .collect();
                for pat in &exclude {
                    flags.push(format!("--exclude={pat}"));
                }
                if let Some(bps) = limit {
                    flags.push(format!("--limit={bps}B"));
                }
                if let Some(limit) = max_change {
                    flags.push(format!("--max-change={limit}"));
                }
                let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
                return schedule_sync(&host, &folder, &flags, schedule, watch);
            }
            if let Some(log) = &log {
                runlog::redirect(log)?;
            }
            runlog::set_quiet(quiet);
            let every = every.or(watch.then_some(std::time::Duration::from_secs(3600)));
            if let (true, Some(every)) = (watch, every) {
                watch::check(every)?;
            }
            runlog::set_stamped(every.is_some() || log.is_some());
            if let Some(limit) = max_time {
                runlog::limit(limit);
            }
            // One sync at a time per folder, for as long as this process runs.
            let _lock = if dry_run {
                None
            } else if log.is_some() {
                let most = std::time::Duration::from_secs(600);
                Some(client::SyncLock::wait(&folder, push, most)?)
            } else {
                Some(client::SyncLock::acquire(&folder, push)?)
            };
            let options = client::TwoWay {
                delete,
                keep_local: keep_paths(&folder, keep_local)?,
                keep_remote: keep_paths(&folder, keep_remote)?,
            };
            let two_way = two_way.then_some(&options);
            let mut failures = 0u32;
            // Made in the loop: when this starts with the computer, Tailscale
            // may not be up yet, and a repeated sync waits for it.
            let mut peer: Option<Peer> = None;
            let mut changes: Option<watch::Changes> = None;
            loop {
                runlog::keep_log_small();
                if runlog::stamped() {
                    eprintln!("[{}] Sync started", runlog::now());
                }
                if json {
                    runlog::set_quiet(true);
                }
                let mut unmade = None;
                if peer.is_none() {
                    match Peer::new(host.clone()) {
                        Ok(mut made) => {
                            made.set_limit(limit);
                            peer = Some(made);
                        }
                        Err(e) if every.is_none() || !client::unreachable_error(&e) => {
                            return Err(e);
                        }
                        Err(e) => unmade = Some(e),
                    }
                }
                if let (true, None, Some(peer)) = (watch, &changes, &peer) {
                    // The share's events are read with the key the sync uses,
                    // so it is never asked for a second time.
                    let listen = (!push).then(|| {
                        let (host, key) = (host.clone(), peer.key());
                        Box::new(move || Peer::with_key(&host, key.clone())) as watch::Listener
                    });
                    let root = folder.canonicalize().unwrap_or_else(|_| folder.clone());
                    let rules = files::IgnoreRules::load(&root, &exclude, exclude_junk);
                    changes = Some(watch::Changes::new(
                        &folder,
                        push || two_way.is_some(),
                        listen,
                        rules,
                    ));
                }
                let result = match &peer {
                    Some(peer) => peer.sync(
                        &folder,
                        push,
                        replace,
                        dry_run,
                        two_way,
                        max_change,
                        &exclude,
                        exclude_junk,
                        json,
                    ),
                    None => Err(unmade.unwrap_or_else(|| anyhow::anyhow!("cannot reach {host}"))),
                };
                if runlog::stopping() {
                    return Err(runlog::TimedOut.into());
                }
                match result {
                    Ok(()) => failures = 0,
                    Err(e) if every.is_none() => return Err(e),
                    // Retrying with a key the host refuses cannot succeed.
                    Err(e) if client::unauthorized(&e) => return Err(e),
                    // Someone has to look, and trying sooner does not help.
                    Err(e) if e.is::<client::Conflicts>() || e.is::<client::TooManyChanges>() => {
                        failures = 0;
                        eprintln!("[{}] Sync needs attention: {e:#}", runlog::now());
                    }
                    Err(e) => {
                        failures = failures.saturating_add(1);
                        eprintln!("[{}] Sync failed: {e:#}", runlog::now());
                    }
                }
                if let (Some(changes), Some(peer)) = (&changes, &peer) {
                    changes.settle(&peer.take_wrote());
                }
                let Some(interval) = every else { return Ok(()) };
                let wait = backoff(interval.as_secs(), failures);
                let next = chrono::Local::now() + chrono::Duration::seconds(wait as i64);
                if failures > 0 {
                    eprintln!("Next attempt in {wait} s, at {}", next.format("%H:%M:%S"));
                } else if watch {
                    eprintln!(
                        "Next sync after a change, or at {}",
                        next.format("%H:%M:%S")
                    );
                } else {
                    eprintln!("Next sync at {}", next.format("%H:%M:%S"));
                }
                let wait = std::time::Duration::from_secs(wait);
                match &changes {
                    Some(changes) => {
                        // After a failure, not at once with the next change.
                        if failures > 0 {
                            std::thread::sleep(std::time::Duration::from_secs(5));
                        }
                        changes.wait(wait);
                    }
                    None => std::thread::sleep(wait),
                }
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

/// Human-friendly sync schedule interval (e.g. "1 day", "6 hours", "15 min").
fn friendly_interval(seconds: u64) -> String {
    if seconds.is_multiple_of(86_400) && seconds >= 86_400 {
        let d = seconds / 86_400;
        format!("{d} {}", if d == 1 { "day" } else { "days" })
    } else if seconds.is_multiple_of(3600) && seconds >= 3600 {
        let h = seconds / 3600;
        format!("{h} {}", if h == 1 { "hour" } else { "hours" })
    } else {
        format!("{} min", seconds / 60)
    }
}

/// `jalantol schedules`: every scheduled sync, with its next and last run.
fn list_schedules(json: bool) -> Result<()> {
    let all = schedule::list();
    if json {
        let items: Vec<serde_json::Value> = all
            .iter()
            .map(|job| {
                let state = schedule::describe(&job.name).ok();
                let last = runlog::last_outcome(&job.log);
                serde_json::json!({
                    "name": schedule::shown_name(&job.name),
                    "host": job.host,
                    "folder": server::shown(&job.folder),
                    "every_seconds": job.every,
                    "interval": friendly_interval(job.every),
                    "state": state,
                    "last_sync": last,
                    "watch": job.watch,
                    "log": server::shown(&job.log),
                })
            })
            .collect();
        println!("{}", serde_json::to_string(&items)?);
        return Ok(());
    }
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
            "  {} -> {}, every {}{}",
            job.host,
            job.folder.display(),
            friendly_interval(job.every),
            if job.watch { " and after a change" } else { "" }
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

/// The state of a shared folder, named as the share names it.
fn access_of(folder: &std::path::Path) -> Result<access::Access> {
    let root = folder.canonicalize().context("select an existing folder")?;
    ensure!(root.is_dir(), "select a folder");
    access::Access::of(&root)
}

fn device_address(name: Option<&str>) -> Result<Option<Ipv4Addr>> {
    name.map(|n| devices::resolve(n).map(|a| *a.ip()))
        .transpose()
}

fn when(at: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(at, 0)
        .single()
        .map_or_else(String::new, |t| t.format("%Y-%m-%d %H:%M").to_string())
}

fn access_command(action: AccessAction) -> Result<()> {
    match action {
        AccessAction::Add {
            folder,
            name,
            role,
            device,
            expires,
        } => {
            let address = device_address(device.as_deref())?;
            let key = access_of(&folder)?.add(access::NewGrant {
                name: name.clone(),
                role,
                address,
                lasts: expires,
                path: None,
                downloads: None,
            })?;
            println!("Key for {name} ({}): {}", role.says(), &*key);
            println!(
                "It is not shown again. Turn it off with: jalantol access revoke {} {}",
                schedule::quote(&folder.to_string_lossy()),
                schedule::quote(&name)
            );
            match role {
                access::Role::Write => {
                    println!("It can write only while the folder is shared with --write.");
                }
                access::Role::Drop => {
                    println!(
                        "It works only while the folder is shared with --drop-only or --write."
                    );
                }
                access::Role::Read => {}
            }
        }
        AccessAction::List { folder, json } => {
            let access = access_of(&folder)?;
            let book = access.book();
            if json {
                // The hash of a key stays in the file.
                let grants: Vec<_> = book
                    .grants
                    .iter()
                    .map(|g| {
                        serde_json::json!({"name": g.name, "role": g.role, "address": g.address,
                            "expires": g.expires, "expired": g.expired(), "path": g.path,
                            "once": g.left() == Some(1), "left": g.left()})
                    })
                    .collect();
                println!(
                    "{}",
                    serde_json::json!({"keys": grants, "trusted": book.trusted})
                );
                return Ok(());
            }
            if book.grants.is_empty() && book.trusted.is_empty() {
                println!("No device keys. The key the share prints is the only one.");
            }
            for g in &book.grants {
                let mut line = format!("{}  {}", g.name.escape_debug(), g.role.says());
                if let Some(path) = &g.path {
                    line = format!("{}  link to {}", g.name.escape_debug(), path.escape_debug());
                }
                if let Some(a) = g.address {
                    line += &format!(", only from {a}");
                }
                match g.left() {
                    Some(1) => line += ", once",
                    Some(n) => line += &format!(", {n} downloads left"),
                    None => {}
                }
                match g.expires {
                    Some(_) if g.expired() => line += ", expired",
                    Some(t) => line += &format!(", until {}", when(t)),
                    None => {}
                }
                println!("{line}");
            }
            for t in &book.trusted {
                println!(
                    "{} ({})  files accepted without asking",
                    t.name.escape_debug(),
                    t.address
                );
            }
        }
        AccessAction::Revoke { folder, name } => {
            let access = access_of(&folder)?;
            // Both kinds, so one command is enough to shut a name out.
            let (key, trust) = (access.revoke(&name)?, access.distrust(&name)?);
            ensure!(
                key || trust,
                "nothing is named {name:?}; see `jalantol access list`"
            );
            println!("{name} no longer has access.");
        }
        AccessAction::Log { folder, last, json } => {
            let events = access_of(&folder)?
                .log_path()
                .map(|p| access::read_log(&p, last))
                .unwrap_or_default();
            if json {
                println!("{}", serde_json::to_string(&events)?);
                return Ok(());
            }
            if events.is_empty() {
                println!("Nobody has used this share yet.");
            }
            for e in events {
                let key = match e.key.as_str() {
                    "" => String::new(),
                    key => format!(" [{}]", key.escape_debug()),
                };
                let bytes = e
                    .bytes
                    .map_or_else(String::new, |b| format!("  ({})", client::size(b)));
                println!(
                    "{}  {}{key}  {}  {}{bytes}",
                    when(e.at),
                    e.device.escape_debug(),
                    e.what,
                    e.path.escape_debug()
                );
            }
        }
    }
    Ok(())
}

fn make_link(
    folder: &std::path::Path,
    file: &std::path::Path,
    expires: std::time::Duration,
    downloads: Option<u32>,
    device: Option<String>,
    qr: bool,
) -> Result<()> {
    let root = folder.canonicalize().context("select an existing folder")?;
    let full = if file.is_absolute() {
        file.to_path_buf()
    } else {
        root.join(file)
    };
    let full = full.canonicalize().context("select an existing file")?;
    ensure!(full.is_file(), "select a file");
    let rel = full
        .strip_prefix(&root)
        .context("the file is outside the shared folder")?
        .to_str()
        .context("unsupported file name")?
        .replace('\\', "/");
    files::validate(&rel)?;
    let access = access::Access::of(&root)?;
    let host = access
        .host()
        .context("this folder is not shared right now; start it with `jalantol serve`")?;
    let mut tag = [0; 3];
    getrandom::fill(&mut tag).map_err(|e| anyhow::anyhow!("{e}"))?;
    let name = format!("link-{}", hex::encode(tag));
    let key = access.add(access::NewGrant {
        name: name.clone(),
        role: access::Role::Read,
        address: device_address(device.as_deref())?,
        lasts: Some(expires),
        path: Some(rel),
        downloads,
    })?;
    // After the #, a browser keeps the key to itself: it is in no request line.
    let url = Secret::from(format!("http://{host}/#k={}", &*key));
    println!("{}", &*url);
    if qr {
        let code = qr::terminal(&url).context("the address is too long for a QR code")?;
        println!("{code}");
    }
    eprintln!(
        "Works on your tailnet while the folder is shared, until {}{}. Turn it off with: jalantol access revoke {} {name}",
        when(access::now() + expires.as_secs() as i64),
        match downloads {
            Some(1) => " or after one download".to_owned(),
            Some(n) => format!(" or after {n} downloads"),
            None => String::new(),
        },
        schedule::quote(&folder.to_string_lossy()),
    );
    Ok(())
}

impl SendHow {
    fn paths(&self, first: Option<PathBuf>) -> Result<Vec<PathBuf>> {
        let Some(list) = &self.paths_from else {
            return Ok(first.into_iter().collect());
        };
        let mut raw = vec![];
        if list.as_os_str() == "-" {
            io::Read::read_to_end(&mut io::stdin().lock(), &mut raw)?;
        } else {
            raw = std::fs::read(list).with_context(|| format!("read {}", list.display()))?;
        }
        raw.split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| {
                #[cfg(unix)]
                {
                    use std::os::unix::ffi::OsStrExt;
                    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(p)))
                }
                #[cfg(not(unix))]
                Ok(PathBuf::from(std::str::from_utf8(p)?))
            })
            .collect()
    }

    fn job(&self, host: String, pieces: Vec<send::Piece>, picked: &[PathBuf]) -> send::Job {
        send::Job {
            host,
            created: access::now(),
            keep: self.keep_both,
            clean: self.strip_location,
            limit: None,
            pieces,
            picked: (picked.iter().filter_map(|p| std::path::absolute(p).ok())).collect(),
        }
    }
}

/// Transfers reported as lines for a person.
struct Lines;
impl send::Report for Lines {
    fn waiting(&self) {
        eprintln!("Waiting for someone on the other device to accept…");
    }
    fn arrived(&self, _: usize, piece: &send::Piece, at: &str) {
        if at == piece.path {
            runlog::item!("Sent {}", piece.path);
        } else {
            runlog::item!("Sent {}  (saved as {at})", piece.path);
        }
    }
    fn failed(&self, piece: &send::Piece, why: &str) {
        eprintln!("FAILED  {}  ({why})", piece.path);
    }
}

/// One JSON object per line, for the desktop app. A closed pipe means nobody
/// listens any more: the transfer ends and continues on the next run.
struct Json;
impl Json {
    fn say(&self, value: serde_json::Value) {
        use io::Write;
        let mut out = io::stdout().lock();
        if writeln!(out, "{value}").and_then(|()| out.flush()).is_err() {
            std::process::exit(1);
        }
    }
}
impl send::Report for Json {
    fn waiting(&self) {
        self.say(serde_json::json!({"event": "waiting"}));
    }
    fn arrived(&self, _: usize, piece: &send::Piece, at: &str) {
        self.say(serde_json::json!({"event": "arrived", "path": piece.path, "at": at}));
    }
    fn failed(&self, piece: &send::Piece, why: &str) {
        self.say(serde_json::json!({"event": "failed", "path": piece.path, "error": why}));
    }
    fn progress(&self, done: u64, moved: u64) {
        self.say(serde_json::json!({"event": "progress", "done": done, "moved": moved}));
    }
}

#[allow(clippy::too_many_arguments)]
fn send_command(
    host: String,
    file: Option<PathBuf>,
    remote: Option<String>,
    add: Vec<PathBuf>,
    how: SendHow,
    later: bool,
    replace: bool,
    limit: Option<u64>,
) -> Result<()> {
    let from_stdin = file.as_deref() == Some(std::path::Path::new("-"));
    if from_stdin {
        ensure!(
            add.is_empty() && !later && !how.strip_location && how.paths_from.is_none(),
            "`-` sends one file as it is; it does not combine with these options"
        );
        let mut peer = client::Peer::new(host)?;
        peer.set_limit(limit);
        return peer.send(std::path::Path::new("-"), remote, replace);
    }
    let single = file.clone();
    let mut paths = how.paths(file)?;
    paths.extend(add);
    let (pieces, survey) = send::gather(&paths, remote.as_deref())?;
    ensure!(!pieces.is_empty(), "there are no files to send");
    if survey.skipped > 0 {
        eprintln!(
            "Not sent: {} hidden or unsupported file(s) and links",
            survey.skipped
        );
    }
    for path in &survey.unreadable {
        eprintln!("Not sent, unreadable: {path}");
    }
    if !survey.secrets.is_empty() && !how.allow_secrets {
        eprintln!("These look like secrets:");
        for (path, why) in survey.secrets.iter().take(10) {
            eprintln!("  {path}  ({why})");
        }
        if survey.secrets.len() > 10 {
            eprintln!("  and {} more", survey.secrets.len() - 10);
        }
        ensure!(
            io::stdin().is_terminal(),
            "nothing was sent. Leave these files out, or add --allow-secrets"
        );
        eprint!("Send them anyway? [y/N] ");
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        ensure!(
            matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes"),
            "nothing was sent"
        );
    }
    if how.strip_location && !survey.uncleanable.is_empty() {
        let shown: Vec<_> = survey.uncleanable.iter().take(5).cloned().collect();
        anyhow::bail!(
            "Jalantol cannot remove location data from {} of these files, such as {}. Nothing was sent. Convert them to JPEG, leave them out, or send without --strip-location",
            survey.uncleanable.len(),
            shown.join(", ")
        );
    }
    if replace {
        let file = single.context("choose the file to send")?;
        let mut peer = client::Peer::new(host)?;
        peer.set_limit(limit);
        return peer.send(&file, remote, true);
    }
    let mut job = how.job(host.clone(), pieces, &paths);
    job.limit = limit;
    let count = job.pieces.len();
    let failed = if later {
        // A job from the start, so it knows what arrived if the device goes away.
        let outbox = send::Outbox::open()?;
        let id = outbox.add(&job)?;
        match outbox.run(&id, &Lines) {
            Err(e) if client::unreachable_error(&e) => {
                println!(
                    "{host} cannot be reached. Kept in the outbox as {id}: the desktop app sends it when {host} is back, or run `jalantol outbox run`."
                );
                return Ok(());
            }
            Err(e) => {
                outbox.remove(&id)?;
                return Err(e);
            }
            Ok(0) => 0,
            Ok(failed) => {
                outbox.remove(&id)?;
                failed
            }
        }
    } else {
        send::deliver(&job.peer()?, &job, &Default::default(), &Lines)?
    };
    ensure!(failed == 0, "{failed} of {count} files were not sent");
    Ok(())
}

fn outbox_command(action: OutboxAction) -> Result<()> {
    let outbox = send::Outbox::open()?;
    match action {
        OutboxAction::List { json, probe } => {
            let mut all = outbox.list()?;
            if probe {
                send::probe(&mut all);
            }
            if json {
                println!("{}", serde_json::to_string(&all)?);
                return Ok(());
            }
            if all.is_empty() {
                println!("The outbox is empty.");
            }
            for job in all {
                if job.missing > 0 {
                    println!(
                        "{}: {} no longer on this computer. To give up on this: jalantol outbox remove {}",
                        job.id,
                        client::count(job.missing, "file is", "files are"),
                        job.id
                    );
                }
                println!(
                    "{}  {}  to {}  {} of {} files sent, {}  {}",
                    job.id,
                    when(job.created),
                    job.host,
                    job.done,
                    job.files,
                    client::size(job.bytes),
                    job.names.join(", ")
                );
            }
            Ok(())
        }
        OutboxAction::Remove { id } => {
            outbox.remove(&id)?;
            println!("Removed {id}.");
            Ok(())
        }
        OutboxAction::Add { host, file, how } => {
            let paths = how.paths(file)?;
            let (pieces, survey) = send::gather(&paths, None)?;
            ensure!(!pieces.is_empty(), "there are no files to send");
            ensure!(
                survey.secrets.is_empty() || how.allow_secrets,
                "some of these files look like secrets; confirm that they should be sent"
            );
            ensure!(
                !how.strip_location || survey.uncleanable.is_empty(),
                "location data cannot be removed from some of these files; leave them out or send them unchanged"
            );
            println!("{}", outbox.add(&how.job(host, pieces, &paths))?);
            Ok(())
        }
        OutboxAction::Survey { file, how } => {
            let (_, survey) = send::gather(&how.paths(file)?, None)?;
            println!("{}", serde_json::to_string(&survey)?);
            Ok(())
        }
        OutboxAction::Run { id: Some(id), json } => {
            let failed = if json {
                // The desktop app decides from this whether to try again later.
                match outbox.run(&id, &Json) {
                    Ok(failed) => {
                        Json.say(serde_json::json!({"event": "end", "failed": failed}));
                        failed
                    }
                    Err(e) => {
                        let kind = if client::unreachable_error(&e) {
                            "unreachable"
                        } else if e.is::<send::Declined>() {
                            "declined"
                        } else {
                            "error"
                        };
                        Json.say(serde_json::json!({"event": "error", "kind": kind, "error": format!("{e:#}")}));
                        return Err(e);
                    }
                }
            } else {
                outbox.run(&id, &Lines)?
            };
            ensure!(failed == 0, "{failed} files were not sent");
            Ok(())
        }
        OutboxAction::Run { id: None, .. } => {
            let mut trouble = 0;
            for job in outbox.list()? {
                match outbox.run(&job.id, &Lines) {
                    Ok(0) => println!("{} is complete.", job.id),
                    Ok(failed) => {
                        trouble += 1;
                        eprintln!("{}: {failed} files were not sent", job.id);
                    }
                    Err(e) => {
                        trouble += 1;
                        eprintln!("{} still waits for {}: {e:#}", job.id, job.host);
                    }
                }
            }
            ensure!(trouble == 0, "{trouble} job(s) are still in the outbox");
            Ok(())
        }
    }
}

fn key_command(action: KeyAction) -> Result<()> {
    let (host, addr) = match &action {
        KeyAction::List { json } => {
            let all = keystore::list();
            if *json {
                let items: Vec<serde_json::Value> = all
                    .into_iter()
                    .map(|(addr, stored)| {
                        serde_json::json!({
                            "host": addr.to_string(),
                            "fingerprint": keystore::fingerprint(&stored.key),
                            "place": stored.place,
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string(&items)?);
                return Ok(());
            }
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
        KeyAction::Save { host, .. }
        | KeyAction::Status { host, .. }
        | KeyAction::Forget { host } => (host.clone(), devices::resolve(host)?),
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
        KeyAction::Status { check, .. } => match keystore::find(&addr) {
            Some(stored) => {
                println!(
                    "A key for {addr} is stored in {} (fingerprint {}).",
                    stored.place,
                    keystore::fingerprint(&stored.key)
                );
                if check {
                    match client::Peer::with_key(&host, stored.key.clone())?.check() {
                        Ok(()) => println!("Verified: {addr} accepted this key."),
                        Err(e) if client::unauthorized(&e) => {
                            return Err(e.context(format!(
                                "{addr} refused the stored key; update it with `jalantol key save {host}`"
                            )));
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
            None => println!("No key is stored for {addr}."),
        },
        KeyAction::List { .. } => unreachable!("handled above"),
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
    watch: bool,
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
    let first = schedule::register(&name, &task, watch)?;
    // A task from a 0.8.3 build of main has the name without the path's hash.
    let legacy = schedule::legacy_name(host, &shown);
    if cfg!(windows) && schedule::existing(host, &shown) == name && schedule::exists(&legacy) {
        schedule::unregister(&legacy)?;
        println!("Replaced the older task for this sync: {legacy}");
    }
    println!(
        "Scheduled {}: every {}, {first}.",
        schedule::shown_name(&name),
        friendly_interval(every.as_secs()),
    );
    println!("{}", schedule::how_it_runs());
    if watch {
        println!(
            "It also runs soon after a change, while the Jalantol desktop app or `jalantol schedules --watch` is running."
        );
    }
    if service::fragile_exe(&exe) {
        eprintln!("{}", service::fragile_warning(&exe, "the scheduled sync"));
    }
    println!("Log: {}", log.display());
    println!(
        "Check it: jalantol sync {host} {} --schedule-status",
        schedule::quote(&shown.to_string_lossy())
    );
    Ok(())
}

/// One-shot health check for beginners: binary location, Tailscale, port 7433,
/// stored keys, services and scheduled syncs.
fn doctor(json: bool, check: bool) -> Result<()> {
    let exe = std::env::current_exe().and_then(|p| p.canonicalize()).ok();
    let exe_shown = exe.as_deref().map(server::shown);
    let exe_fragile = exe.as_deref().is_some_and(service::fragile_exe);
    let ts_out = devices::tailscale().args(["ip", "-4"]).output();
    let ts_ip: Option<Ipv4Addr> = ts_out
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok());
    let online_peers = ts_ip.and_then(|_| devices::online_count());
    let on_path = std::env::var_os("PATH").is_some_and(|p| {
        let bin = if cfg!(windows) {
            "jalantol.exe"
        } else {
            "jalantol"
        };
        std::env::split_paths(&p).any(|d| d.join(bin).is_file())
    });
    let port_ip = ts_ip.unwrap_or(Ipv4Addr::LOCALHOST);
    let port_7433_in_use = std::net::TcpListener::bind((port_ip, 7433)).is_err();
    let keys = keystore::list();
    let services = service::installed();
    let tasks = schedule::list();
    let mut ports = std::collections::HashSet::new();
    let mut duplicate_port = None;
    for s in &services {
        if !ports.insert(s.port) {
            duplicate_port = Some(s.port);
            break;
        }
    }
    let stopped_services: Vec<&str> = services
        .iter()
        .filter(|s| !s.listening)
        .map(|s| s.name.as_str())
        .collect();
    let failing_schedules: Vec<serde_json::Value> = tasks
        .iter()
        .filter_map(|job| {
            let mut problems = Vec::new();
            if !job.folder.is_dir() {
                problems.push(format!("folder missing ({})", job.folder.display()));
            }
            if devices::resolve(&job.host)
                .ok()
                .is_some_and(|addr| keystore::lookup(&addr).is_none())
            {
                problems.push(format!(
                    "no stored key (run `jalantol key save {}`)",
                    job.host
                ));
            }
            if let Some(last) = runlog::last_outcome(&job.log)
                && !last.starts_with("ok")
            {
                problems.push(last);
            }
            (!problems.is_empty()).then(|| {
                serde_json::json!({
                    "name": schedule::shown_name(&job.name),
                    "host": job.host,
                    "last_sync": problems.join("; "),
                })
            })
        })
        .collect();
    let mut issues = Vec::new();
    if exe_fragile {
        issues.push("binary is in a temporary or Downloads folder".to_owned());
    }
    if ts_ip.is_none() {
        issues.push("Tailscale is not connected".to_owned());
    }
    if let Some(p) = duplicate_port {
        issues.push(format!("multiple share services use port {p}"));
    }
    if !stopped_services.is_empty() {
        issues.push(format!(
            "stopped share service(s): {}",
            stopped_services.join(", ")
        ));
    }
    if !failing_schedules.is_empty() {
        issues.push(format!(
            "{} scheduled sync(s) need attention",
            failing_schedules.len()
        ));
    }
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": issues.is_empty(),
                "version": env!("CARGO_PKG_VERSION"),
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "binary": exe_shown,
                "binary_fragile": exe_fragile,
                "on_path": on_path,
                "tailscale_ip": ts_ip.map(|ip| ip.to_string()),
                "online_peers": online_peers,
                "port_7433_bind": port_ip.to_string(),
                "port_7433_in_use": port_7433_in_use,
                "saved_keys": keys.len(),
                "services": services.iter().map(|s| serde_json::json!({
                    "name": s.name,
                    "port": s.port,
                    "listening": s.listening,
                })).collect::<Vec<_>>(),
                "duplicate_service_port": duplicate_port,
                "scheduled_syncs": tasks.len(),
                "failing_schedules": failing_schedules,
                "issues": issues,
            })
        );
        if check && !issues.is_empty() {
            return Err(runlog::NeedsAttention(issues.join("; ")).into());
        }
        return Ok(());
    }
    println!(
        "Jalantol {} ({}/{})",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    if let Some(shown) = &exe_shown {
        if exe_fragile {
            println!(
                "  Binary:    {shown}  [WARN: temporary/Downloads folder — move to a permanent folder]"
            );
        } else {
            println!("  Binary:    {shown}  [ok]");
        }
    }
    match ts_ip {
        Some(ip) => {
            let peers = online_peers
                .map(|n| format!(" · {n} online peer{}", if n == 1 { "" } else { "s" }))
                .unwrap_or_default();
            println!("  Tailscale: connected ({ip}{peers})  [ok]");
        }
        None => println!(
            "  Tailscale: not connected or CLI not installed  [hint: install & sign in at tailscale.com to share across devices]"
        ),
    }
    println!(
        "  PATH:      {}",
        if on_path {
            "jalantol is on PATH  [ok]"
        } else {
            "not on PATH  [hint: run with ./jalantol or install into a PATH folder]"
        }
    );
    let svc_7433 = services.iter().find(|s| s.port == 7433 && s.listening);
    if let Some(ip) = ts_ip {
        if let Some(svc) = svc_7433 {
            println!(
                "  Port 7433: in use on {ip} by service '{}'  [ok]",
                svc.name
            );
        } else if port_7433_in_use {
            println!("  Port 7433: in use on {ip} (a Jalantol share may already be running)");
        } else {
            println!("  Port 7433: available on {ip}  [ok]");
        }
    } else if let Some(svc) = svc_7433 {
        println!(
            "  Port 7433: in use on 127.0.0.1 by service '{}'  [ok]",
            svc.name
        );
    } else if port_7433_in_use {
        println!(
            "  Port 7433: in use on 127.0.0.1 (a local Jalantol share may already be running)"
        );
    } else {
        println!("  Port 7433: available on 127.0.0.1  [ok]");
    }
    println!("  Saved keys: {} host(s)", keys.len());
    if services.is_empty() {
        println!("  Share services: 0");
    } else {
        let summary: Vec<String> = services
            .iter()
            .map(|s| {
                format!(
                    "{} (:{}, {})",
                    s.name,
                    s.port,
                    if s.listening { "listening" } else { "stopped" }
                )
            })
            .collect();
        println!(
            "  Share services: {} ({})",
            services.len(),
            summary.join(", ")
        );
        if let Some(port) = duplicate_port {
            println!(
                "  [WARN] Multiple share services are configured on port {port} — give each a distinct --port."
            );
        }
    }
    println!("  Scheduled syncs: {}", tasks.len());
    for job in &tasks {
        if let Some(last) = runlog::last_outcome(&job.log)
            && !last.starts_with("ok")
        {
            println!(
                "    [WARN] {} ({}): Last sync: {last}",
                schedule::shown_name(&job.name),
                job.host
            );
        }
    }
    if cfg!(target_os = "linux") {
        println!(
            "  Firewall hint (Linux): if peers time out, run `sudo ufw allow in on tailscale0 to any port 7433 proto tcp`"
        );
    } else if cfg!(windows) {
        println!(
            "  Firewall hint (Windows): if peers time out, allow Jalantol on Private networks in Windows Defender Firewall"
        );
    }
    if check && !issues.is_empty() {
        return Err(runlog::NeedsAttention(issues.join("; ")).into());
    }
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
        .get("https://api.github.com/repos/bantunetizen-enterprise/jalantol/releases/latest")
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
    println!(
        "Release notes: https://github.com/bantunetizen-enterprise/jalantol/releases/tag/{tag}"
    );
    println!(
        "Download:      https://github.com/bantunetizen-enterprise/jalantol/releases/download/{tag}/{asset}"
    );
    println!(
        "Checksum:      https://github.com/bantunetizen-enterprise/jalantol/releases/download/{tag}/{asset}.sha256"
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

    #[test]
    fn sanitize_key_and_friendly_interval_work() {
        assert_eq!(&*super::sanitize_key("  Access key: abc123\r\n"), "abc123");
        assert_eq!(&*super::sanitize_key("\"abc123\""), "abc123");
        assert_eq!(super::friendly_interval(900), "15 min");
        assert_eq!(super::friendly_interval(3600), "1 hour");
        assert_eq!(super::friendly_interval(21600), "6 hours");
        assert_eq!(super::friendly_interval(86400), "1 day");
    }
}
