mod auth;
mod baper;
mod bridge;
mod catalog;
mod desktop;
mod google;
mod guard;
mod members;
mod operations;
mod peer_tls;
mod queue;
mod reliability;
mod rescue;
mod scan;
mod schema;
mod security;
mod status;
mod storage;
#[cfg(test)]
mod tests;
mod transfer;
mod tuning;
mod web;
#[cfg(windows)]
mod windows_password;

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Subcommand};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

#[derive(Subcommand)]
pub enum KeyAction {
    /// Store a key typed at a hidden prompt (or piped on standard input).
    Set {
        #[arg(value_enum)]
        key: KeyName,
        /// With `pair`: store an individual pairing key for this peer device
        /// (equivalent to JALANTOL_PAIR_KEY_<peer>).
        #[arg(long)]
        peer: Option<String>,
        /// Replace a different stored backup key. Backups made with the old
        /// key then need that key in JALANTOL_BACKUP_KEY to restore.
        #[arg(long)]
        replace: bool,
    },
    /// Remove a stored key from this computer.
    Forget {
        #[arg(value_enum)]
        key: KeyName,
        /// With `pair`: remove an individual pairing key for this peer device.
        #[arg(long)]
        peer: Option<String>,
    },
    /// Show which keys this computer has and where they come from (no secrets).
    Status,
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum KeyName {
    Backup,
    Recovery,
    Pair,
}
impl KeyName {
    fn env(self) -> &'static str {
        match self {
            KeyName::Backup => "JALANTOL_BACKUP_KEY",
            KeyName::Recovery => "JALANTOL_RECOVERY_KEY",
            KeyName::Pair => "JALANTOL_PAIR_KEY",
        }
    }
    fn label(self) -> &'static str {
        match self {
            KeyName::Backup => "Backup key",
            KeyName::Recovery => "Recovery key",
            KeyName::Pair => "Pairing key",
        }
    }
}

#[derive(Subcommand)]
pub enum Action {
    /// Check the local OS vault without printing Google credentials.
    Unlock {
        /// After local sign-in (Windows Hello or password, Touch ID or polkit), print this
        /// computer's vault recovery code so it can be written down again.
        #[arg(long)]
        show_recovery_code: bool,
    },
    /// Generate a fresh mutual TLS identity for this machine's Tailscale IPv4 address.
    Identity {
        directory: PathBuf,
        #[arg(long)]
        ip: std::net::IpAddr,
        /// Optional certificate lifetime in days (1–3650). Omit for a long-lived self-signed peer cert.
        #[arg(long)]
        valid_days: Option<u32>,
    },
    /// Report companion compatibility and saved login availability (no secrets).
    Companion,
    /// Authorize a Google Desktop OAuth client on this machine.
    Login {
        client_json: Option<PathBuf>,
        #[arg(long)]
        no_browser: bool,
    },
    /// Generate a random 256-bit secret. Store it in a password manager.
    Keygen,
    /// Keep the backup or recovery key sealed on this computer, so scheduled
    /// and desktop backups run without an environment variable.
    Keys {
        #[command(subcommand)]
        action: KeyAction,
    },
    /// Decrypt a downloaded .jtenc file even if the local catalog was lost.
    Recover {
        #[arg(long)]
        drive_id: String,
        input: PathBuf,
        output: PathBuf,
    },
    /// Unseal a portable recovery catalog to JSON lines. Never overwrites.
    Unpack {
        input: PathBuf,
        #[arg(required_unless_present = "summary")]
        output: Option<PathBuf>,
        /// List the kit's snapshots instead of writing the catalog out.
        #[arg(long, conflicts_with = "output")]
        summary: bool,
        /// With --summary: print JSON instead of a table.
        #[arg(long, requires = "summary")]
        json: bool,
    },
    /// Restore a snapshot, one file or one version directly from a portable recovery kit into a new directory.
    RestoreKit {
        input: PathBuf,
        output: PathBuf,
        /// Snapshot number, as `drive unpack --summary` lists them.
        #[arg(long, required_unless_present_any = ["version", "path"], conflicts_with = "version")]
        snapshot: Option<i64>,
        /// One file by its path in the backup, e.g. Kerja/Laporan-Q3.docx: the
        /// newest version, or the one in --snapshot.
        #[arg(long, conflicts_with = "version")]
        path: Option<String>,
        /// One version by its catalog number.
        #[arg(long)]
        version: Option<i64>,
        /// Continue an interrupted restore into the same output folder, skipping verified files.
        #[arg(long)]
        resume: bool,
    },
    /// Restore the newest copy of every file a device uploaded, straight from
    /// Google Drive, when neither the catalog nor a recovery kit is left.
    RestoreDrive {
        /// The device name the backups were made with.
        #[arg(long)]
        device: String,
        /// Only this destination folder, e.g. Archive.
        #[arg(long)]
        dest: Option<String>,
        /// Only versions uploaded before this day (local midnight) or RFC 3339
        /// time, e.g. 2026-12-20: the files as they were before then.
        #[arg(long)]
        before: Option<String>,
        /// Continue an earlier, interrupted restore into the same folder.
        #[arg(long, conflicts_with = "list")]
        resume: bool,
        /// Show what would be restored without downloading anything.
        #[arg(long)]
        list: bool,
        /// List the backup runs, how many files each changed, and the
        /// --before value that restores the files as they were before it.
        #[arg(long, conflicts_with_all = ["list", "resume", "before", "compare"])]
        timeline: bool,
        /// Say which files in FOLDER differ from the backup (with --before:
        /// from the backup as it was then), writing nothing.
        #[arg(long, value_name = "FOLDER", conflicts_with_all = ["list", "resume"])]
        compare: Option<PathBuf>,
        /// With --compare: names and sizes only, reading and downloading no
        /// contents. Fast on a large encrypted backup, but blind to a change
        /// that keeps the size.
        #[arg(long, requires = "compare")]
        quick: bool,
        /// A new folder to restore into.
        #[arg(required_unless_present_any = ["list", "timeline", "compare"])]
        output: Option<PathBuf>,
    },
    /// Download a device's newest recovery kit from Google Drive, kept there by
    /// "Keep a recovery kit on Drive". Without --device, list the devices.
    FetchKit {
        /// The device name the kit was made on.
        #[arg(long, requires = "output")]
        device: Option<String>,
        /// With no device: print JSON instead of a list.
        #[arg(long, conflicts_with = "device")]
        json: bool,
        /// Where to save the kit: a new file.
        output: Option<PathBuf>,
    },
    /// Make an optional uncompressed archive of an approved small-file tree.
    Bundle {
        source: PathBuf,
        output: PathBuf,
        #[arg(long, default_value_t = 1024)]
        max_kib: u64,
    },
    /// Show what needs attention on a device: held uploads, backups trashed or
    /// deleted outside Jalantol, failed checks. Reads the catalog; no agent needed.
    Status {
        #[arg(long)]
        device: String,
        /// Exit with code 6 when something needs attention, for monitors and cron.
        #[arg(long)]
        check: bool,
        /// Flag the device as needing attention if the newest backup is older than DURATION (e.g. 48h, 7d).
        #[arg(long, value_name = "DURATION", value_parser = crate::runlog::duration)]
        max_age: Option<std::time::Duration>,
        /// Check local and peer mTLS certificate expiry in this identity directory
        /// (defaults to JALANTOL_TLS_DIR when set).
        #[arg(long)]
        tls_dir: Option<PathBuf>,
        /// Print as JSON (for monitors and scripts).
        #[arg(long)]
        json: bool,
    },
    /// List completed snapshots recorded in a device's catalog (no agent needed).
    Snapshots {
        #[arg(long)]
        device: String,
        /// Print as JSON (for monitors and scripts).
        #[arg(long)]
        json: bool,
    },
    /// Preview or apply history pruning on a device catalog (for headless satellites).
    Retention {
        #[arg(long)]
        device: String,
        /// Apply the retention plan (default is dry-run preview). Stop the agent first.
        #[arg(long)]
        apply: bool,
        /// Also inspect (or with --apply, move) retired objects older than 24h to Google Drive Trash.
        #[arg(long)]
        trash: bool,
        /// Print as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Reclaim unused SQLite pages and truncate the WAL file of a stopped device catalog.
    Vacuum {
        #[arg(long)]
        device: String,
    },
    /// List the verified backup copies of a device's catalog, or put one back.
    RestoreCatalog {
        #[arg(long)]
        device: String,
        /// Put this copy back (0 to 2, as listed) instead of the one with the
        /// newest snapshot.
        #[arg(long, value_name = "N", requires = "apply", value_parser = clap::value_parser!(u64).range(0..3))]
        copy: Option<u64>,
        /// Put a copy back. The agent must be stopped; the catalog it replaces is kept.
        #[arg(long)]
        apply: bool,
    },
    /// List uploads the ransomware guard is holding, or let one through once.
    Holds {
        #[arg(long)]
        device: String,
        /// The held upload's destination folder (as listed) to upload anyway,
        /// once, within the next hour. Asks for your sign-in (Windows Hello or
        /// password, Touch ID or polkit) unless nobody is signed in at a screen.
        #[arg(long, value_name = "DEST")]
        allow: Option<String>,
        /// The held upload's source folder, when it is not the entire source.
        #[arg(long, value_name = "FOLDER", default_value = "", requires = "allow")]
        source: String,
        /// Print held uploads as JSON (for monitors and scripts).
        #[arg(long, conflicts_with = "allow")]
        json: bool,
    },
    /// Signal a running local agent to run an existing schedule after training.
    Trigger {
        #[arg(long)]
        device: String,
        #[arg(long)]
        schedule: u64,
    },
    /// Open the dashboard with an approved source folder selected.
    Select {
        source: PathBuf,
        folder: PathBuf,
        #[arg(long, default_value_t = 7440)]
        port: u16,
    },
    /// Forget the local Google sign-in. Does not delete Drive files.
    Logout,
    /// Start a backup agent and dashboard for one approved source tree.
    Run(Box<Options>),
}
#[derive(Args)]
pub struct Options {
    /// Existing root allowed for uploads.
    source: PathBuf,
    /// Stable unique name, e.g. windows, mac, spark.
    #[arg(long)]
    device: String,
    /// Dedicated empty or private directory outside the source for restored files.
    #[arg(long)]
    restore_dir: PathBuf,
    #[arg(long, default_value_t = 7440)]
    port: u16,
    /// Allow dashboard or agent access via this device's Tailscale address.
    #[arg(long)]
    tailscale: bool,
    /// Coordinator only. Repeat NAME=HOST:PORT for other paired agents.
    #[arg(long, conflicts_with = "coordinator")]
    peer: Vec<String>,
    /// Satellite only. Coordinator address, including port. Requires JALANTOL_PAIR_KEY.
    #[arg(long)]
    coordinator: Option<String>,
    /// Always encrypt new uploads on this device with JALANTOL_BACKUP_KEY.
    #[arg(long)]
    encrypt: bool,
    /// Also hide file and folder names in new uploads from Drive. The device
    /// name, sizes and dates stay visible. Needs --encrypt.
    #[arg(long, requires = "encrypt")]
    hide_names: bool,
    /// Allow paired dashboard access to status only.
    #[arg(long)]
    read_only: bool,
    /// Directory with public.pem, key.pem and trusted peer certificates.
    #[arg(long)]
    tls_dir: Option<PathBuf>,
    /// Satellite permission ceiling. Comma-separated browse,upload,restore,admin or status.
    #[arg(long, requires = "coordinator")]
    allow: Option<String>,
    /// Reject legacy shared secrets. Use JALANTOL_PAIR_KEY_<device> on the coordinator.
    #[arg(long)]
    individual_keys: bool,
    /// Show a Drive tray menu (requires the tray feature).
    #[cfg(feature = "tray")]
    #[arg(long)]
    tray: bool,
    /// Open the local dashboard at startup.
    #[arg(long)]
    open: bool,
    /// Run as a local Baper companion with OS-approved dashboard launch.
    #[arg(long,conflicts_with_all=["tailscale","coordinator","peer","read_only","desktop_child"])]
    companion: bool,
    /// The desktop supervisor owns a pipe for the lifetime of this agent.
    #[arg(long, hide = true)]
    desktop_child: bool,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
fn day() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}
/// Beside each device catalog: the fingerprint of its backup key, empty
/// when its backups are not encrypted.
const KEY_ID: &str = "backup-key-id";

/// Devices on this computer whose encrypted backups were made with a key,
/// and that key's fingerprint.
fn device_keys(base: &std::path::Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_owned();
            validate_device(&name).ok()?;
            let id = fs::read_to_string(e.path().join(KEY_ID)).ok()?;
            let id = id.trim();
            (id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| (name, id.to_owned()))
        })
        .collect();
    out.sort();
    out
}

/// A key the command cannot work without: from the environment, or stored on
/// this computer by `drive keys set`.
fn needed(base: &std::path::Path, env: &str) -> Result<zeroize::Zeroizing<[u8; 32]>> {
    let short = if env == "JALANTOL_BACKUP_KEY" {
        "backup"
    } else {
        "recovery"
    };
    auth::key_or_stored(base, env, || auth::vault(false))?
        .with_context(|| format!("set {env} or run jalantol drive keys set {short}"))
}

/// Resolves the vault/env name and display label for a `drive keys` target.
fn resolve_key_target(key: KeyName, peer: Option<&str>) -> Result<(String, String)> {
    match peer {
        Some(p) => {
            ensure!(
                key == KeyName::Pair,
                "--peer can only be used with `pair` keys"
            );
            validate_device(p)?;
            ensure!(!p.starts_with('-'), "peer name must not start with '-'");
            Ok((
                format!("JALANTOL_PAIR_KEY_{p}"),
                format!("Pairing key for {p}"),
            ))
        }
        None => Ok((key.env().to_owned(), key.label().to_owned())),
    }
}

/// `drive keys`: keep backup, recovery and pairing keys sealed on this computer.
fn keys(base: &std::path::Path, action: KeyAction) -> Result<()> {
    match action {
        KeyAction::Status => {
            let show_one = |env: &str, name: &str| -> Result<()> {
                let from = if auth::env_key(env)?.is_some() {
                    format!("from {env} (overrides any stored copy)")
                } else if auth::key_stored(base, env)? {
                    "stored on this computer".to_owned()
                } else {
                    "not set".to_owned()
                };
                // A short fingerprint tells keys apart without revealing them.
                let print = auth::key_or_stored(base, env, || auth::vault(false))
                    .ok()
                    .flatten()
                    .map(|k| format!(" · fingerprint {}", &transfer::fingerprint(&k)[..12]))
                    .unwrap_or_default();
                println!("{name}: {from}{print}");
                Ok(())
            };
            for (env, _) in auth::STORED_KEYS {
                let name = match env {
                    "JALANTOL_BACKUP_KEY" => "Backup key",
                    "JALANTOL_RECOVERY_KEY" => "Recovery key",
                    "JALANTOL_PAIR_KEY" => "Pairing key",
                    _ => env,
                };
                show_one(env, name)?;
                if env == "JALANTOL_BACKUP_KEY" {
                    let current = auth::key_or_stored(base, env, || auth::vault(false))
                        .ok()
                        .flatten()
                        .map(|k| transfer::fingerprint(&k));
                    for (device, id) in device_keys(base) {
                        if current.as_deref() == Some(id.as_str()) {
                            println!("  {device}: backups use this key");
                        } else {
                            println!(
                                "  {device}: backups use another key (fingerprint {})",
                                &id[..12]
                            );
                        }
                    }
                }
            }
            let mut peers: std::collections::BTreeSet<String> =
                auth::list_stored_peer_keys(base).into_iter().collect();
            peers.extend(auth::env_peer_keys());
            for peer in peers {
                show_one(
                    &format!("JALANTOL_PAIR_KEY_{peer}"),
                    &format!("Pairing key ({peer})"),
                )?;
            }
            Ok(())
        }
        KeyAction::Forget { key, peer } => {
            let (env, label) = resolve_key_target(key, peer.as_deref())?;
            security::verify_user(&format!("remove the stored {}", label.to_lowercase()))?;
            if auth::forget_key(base, &env)? {
                println!("{label} removed from this computer.");
            } else {
                println!("No stored {}.", label.to_lowercase());
            }
            Ok(())
        }
        KeyAction::Set { key, peer, replace } => {
            let (env, label) = resolve_key_target(key, peer.as_deref())?;
            let new = auth::read_key(&label, &env)?;
            security::verify_user(&format!("store a {}", label.to_lowercase()))?;
            let vault = auth::vault(true)?;
            if let Some(old) = auth::stored_key(base, &env, &vault).ok().flatten() {
                ensure!(
                    *old == *new || replace || !matches!(key, KeyName::Backup),
                    "a different backup key is already stored. Backups made with it need it to restore. Add --replace to store the new key anyway"
                );
            }
            if matches!(key, KeyName::Backup) && !replace {
                // A mistyped key would make the next encrypted backup fail with
                // a catalog mismatch: say so now, while the right key is at hand.
                let print = transfer::fingerprint(&new);
                let other: Vec<String> = device_keys(base)
                    .into_iter()
                    .filter(|(_, id)| *id != print)
                    .map(|(device, id)| format!("{device} (fingerprint {})", &id[..12]))
                    .collect();
                ensure!(
                    other.is_empty(),
                    "this is not the key the backups of {} were made with (this key: fingerprint {}). Check it in your password manager, or add --replace to store it anyway",
                    other.join(", "),
                    &print[..12]
                );
            }
            auth::store_key(base, &vault, &env, &new)?;
            println!(
                "{label} stored on this computer (fingerprint {}). Keep a copy in your password manager too.",
                &transfer::fingerprint(&new)[..12]
            );
            Ok(())
        }
    }
}

/// The saved Google sign-in and the vault key, for commands that read Drive.
fn signed_in(base: &std::path::Path) -> Result<(google::Google, zeroize::Zeroizing<[u8; 32]>)> {
    let vault = auth::vault(false)?;
    // Debug builds only: the end-to-end tests point commands at a local fake.
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("JALANTOL_TEST_GOOGLE") {
        return Ok((google::Google::fake(url), vault));
    }
    Ok((
        google::Google::new(auth::Credentials::load(base, &vault)?)?,
        vault,
    ))
}

fn data_path() -> Result<PathBuf> {
    // Debug builds only, so tests never touch the real data folder.
    #[cfg(debug_assertions)]
    let test = std::env::var_os("JALANTOL_TEST_DATA").map(PathBuf::from);
    #[cfg(not(debug_assertions))]
    let test: Option<PathBuf> = None;
    let p = match test {
        Some(p) => p,
        None => dirs::data_local_dir()
            .context("no local app data folder")?
            .join(".jalantol")
            .join("Drive"),
    };
    fs::create_dir_all(&p)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o700))?;
    }
    Ok(p.canonicalize()?)
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Prefs {
    workers: usize,
    readers: usize,
    hashers: usize,
    pause_until: i64,
    drain: bool,
    awake: bool,
    gpu: u8,
    settle: u64,
    excludes: Vec<String>,
    budget: u64,
    speed: u64,
    paused: bool,
    battery: bool,
    quiet: bool,
    metered: bool,
    monthly: bool,
    /// Export a recovery kit after new snapshots and keep a copy on Drive.
    autokit: bool,
    notify: bool,
    dedup: bool,
    archive_days: u64,
    keep_models: usize,
    adaptive: bool,
    scrub_files: usize,
    heal: bool,
    temp_mb: u64,
    metadata_mb: u64,
    catalog_mb: u64,
    log_mb: u64,
    stale_hours: u64,
    keep_daily: usize,
    keep_weekly: usize,
    keep_monthly: usize,
    keep_versions: usize,
    idle_minutes: i64,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            workers: 2,
            readers: 2,
            hashers: 2,
            pause_until: 0,
            drain: false,
            awake: false,
            gpu: 0,
            settle: 0,
            excludes: vec![],
            budget: 600,
            speed: 40,
            paused: false,
            battery: true,
            quiet: false,
            metered: true,
            monthly: false,
            autokit: false,
            notify: true,
            dedup: false,
            archive_days: 90,
            keep_models: 3,
            adaptive: true,
            scrub_files: 0,
            heal: false,
            temp_mb: 2048,
            metadata_mb: 256,
            catalog_mb: 8192,
            log_mb: 100,
            stale_hours: 24,
            keep_daily: 30,
            keep_weekly: 12,
            keep_monthly: 12,
            keep_versions: 3,
            idle_minutes: 15,
        }
    }
}

struct Hub {
    db: Mutex<Connection>,
    readers: catalog::Readers,
    google: google::Google,
    account: Mutex<Value>,
    root: PathBuf,
    restore: PathBuf,
    dir: PathBuf,
    device: String,
    vault: zeroize::Zeroizing<[u8; 32]>,
    backup: Option<zeroize::Zeroizing<[u8; 32]>>,
    encrypted: bool,
    hide_names: bool,
    peers: BTreeMap<String, String>,
    coordinator: Option<String>,
    runtime: Runtime,
    pair: Option<zeroize::Zeroizing<String>>,
    http: reqwest::blocking::Client,
    pace: Mutex<Instant>,
    scanning: Mutex<()>,
    preview: Mutex<Option<scan::Preview>>,
}

struct RestoreRequest {
    id: i64,
    job: transfer::Job,
    verify: bool,
    canary: bool,
}

#[derive(Default)]
struct Runtime {
    companion: bool,
    bridge: bridge::Bridge,
    idle: std::sync::atomic::AtomicI64,
    dirty: Mutex<BTreeMap<(String, String), tuning::Changes>>,
    tuning: Mutex<tuning::Tuning>,
    gc: Mutex<Option<reliability::Review>>,
    maintenance: Mutex<()>,
    frame_lock: Mutex<()>,
    auth_prompt: Mutex<()>,
    tls: Option<peer_tls::Identity>,
    peer_status: Mutex<Option<String>>,
    grants: Option<String>,
    readers: (Mutex<usize>, std::sync::Condvar),
    read_only: bool,
    keys: BTreeMap<String, zeroize::Zeroizing<String>>,
    congestion: std::sync::atomic::AtomicI64,
    /// Until when (Unix seconds) no worker claims a job, after the sign-in
    /// expired or Drive was full: one try per hold, not a whole queue to review.
    account_hold: std::sync::atomic::AtomicI64,
    /// The hold is for a full Drive: a working sign-in does not lift it.
    held_for_space: std::sync::atomic::AtomicBool,
    /// Parsed `prefs` row; cleared whenever it is written.
    prefs: Mutex<Option<Prefs>>,
    /// Cached size of temporary files in the data directory and when it was measured.
    temp: Mutex<Option<(Instant, u64)>>,
    /// Upload workers wait here instead of polling the queue.
    work: (Mutex<u64>, std::sync::Condvar),
    /// Event rows waiting for the next batched write.
    pending_log: Mutex<Vec<(i64, String, String)>>,
    /// Background maintenance that must never overlap with itself.
    housekeeping_active: std::sync::atomic::AtomicBool,
    retention_active: std::sync::atomic::AtomicBool,
    /// An automatic recovery kit is being exported or copied to Drive.
    kit_active: std::sync::atomic::AtomicBool,
    /// A full catalog check is running: one at a time, never twice in a row.
    full_check: std::sync::atomic::AtomicBool,
    /// In-flight guards for dashboard-triggered background threads.
    scrub_active: std::sync::atomic::AtomicBool,
    audit_active: std::sync::atomic::AtomicBool,
    reconnect_active: std::sync::atomic::AtomicBool,
    recover_active: std::sync::atomic::AtomicBool,
    /// Set on shutdown: workers stop claiming jobs.
    stopping: std::sync::atomic::AtomicBool,
    /// When an upload last verified, in Unix seconds: proof the Drive link works.
    last_ok: std::sync::atomic::AtomicI64,
    /// Restore and verification requests, bounded so queued requests never grow unboundedly.
    restores: Mutex<Option<std::sync::mpsc::SyncSender<RestoreRequest>>>,
    /// Responses of mutating dashboard requests, by idempotency key.
    replies: Mutex<BTreeMap<String, (Instant, Option<Value>)>>,
    /// Shared additive-increase/multiplicative-decrease request width.
    aimd: Mutex<tuning::Aimd>,
    recheck: Mutex<()>,
    audit: Mutex<()>,
    restore: std::sync::RwLock<()>,
    archive: Mutex<Option<(i64, String, Instant)>>,
    scan_count: std::sync::atomic::AtomicU64,
    change: std::sync::OnceLock<tokio::sync::watch::Sender<u64>>,
}
impl Hub {
    fn changed(&self) {
        self.runtime
            .change
            .get_or_init(|| tokio::sync::watch::channel(0).0)
            .send_modify(|n| *n = n.wrapping_add(1))
    }
    /// Wakes idle upload workers after the queue or the policy changed.
    fn wake_workers(&self) {
        let (lock, cv) = &self.runtime.work;
        *lock.lock().unwrap() += 1;
        cv.notify_all();
    }
    // Events are written in batches: one commit for many lines instead of two per line.
    fn log(&self, op: &str, detail: &str) {
        let full = {
            let mut pending = self.runtime.pending_log.lock().unwrap();
            pending.push((now(), op.to_owned(), detail.to_owned()));
            pending.len() >= 64
        };
        if full {
            self.flush_log();
        }
        self.changed();
    }
    fn flush_log(&self) {
        let rows = std::mem::take(&mut *self.runtime.pending_log.lock().unwrap());
        if rows.is_empty() {
            return;
        }
        let mut db = self.db();
        Self::write_log_rows(&mut db, &rows);
    }
    /// Non-blocking log flush for read-only callers like `insights()`: returns
    /// `true` if pending logs were empty or flushed without waiting on a writer.
    fn try_flush_log(&self) -> bool {
        if self.runtime.pending_log.lock().unwrap().is_empty() {
            return true;
        }
        let Ok(mut db) = self.db.try_lock() else {
            return false;
        };
        let rows = std::mem::take(&mut *self.runtime.pending_log.lock().unwrap());
        if !rows.is_empty() {
            Self::write_log_rows(&mut db, &rows);
        }
        true
    }
    fn write_log_rows(db: &mut Connection, rows: &[(i64, String, String)]) {
        let Ok(tx) = db.transaction() else { return };
        for (at, op, detail) in rows {
            let _ = tx
                .prepare_cached("INSERT INTO events(at,op,detail) VALUES(?,?,?)")
                .and_then(|mut q| q.execute(params![at, op, detail]));
        }
        let _ = tx.execute(
            "DELETE FROM events WHERE id <= (SELECT max(id)-2000 FROM events)",
            [],
        );
        let _ = tx.commit();
    }
    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap()
    }
    /// A pooled read-only connection. Long reads use it so they never hold the writer.
    fn reader(&self) -> Result<catalog::Reader<'_>> {
        self.readers.get()
    }
    fn identify(&self) -> String {
        self.account.lock().unwrap()["user"]["permissionId"]
            .as_str()
            .unwrap_or("")
            .into()
    }
    fn init(&self) -> Result<()> {
        let db = self.db();
        // Set `auto_vacuum=INCREMENTAL` BEFORE `journal_mode=WAL` writes page 1 on a
        // new database, otherwise SQLite silently ignores incremental vacuum until VACUUM.
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version == 0 {
            db.execute_batch("PRAGMA auto_vacuum=INCREMENTAL;")?;
        }
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")?;
        schema::migrate(&db)?;
        let key_id = if self.encrypted {
            self.backup.as_deref().map(transfer::fingerprint)
        } else {
            None
        };
        let identity =
            serde_json::to_string(&(self.identify(), &self.root, &self.device, &key_id))?;
        db.execute(
            "INSERT OR IGNORE INTO meta VALUES ('identity',?)",
            [&identity],
        )?;
        let saved: String =
            db.query_row("SELECT v FROM meta WHERE k='identity'", [], |r| r.get(0))?;
        ensure!(
            identity == saved,
            "catalog mismatch. Keep the same account, source, encryption mode and backup key or choose a new device name"
        );
        // Not secret: lets `drive keys` say whether a key is the one this
        // device's backups were made with, without opening the catalog.
        let _ = fs::write(self.dir.join(KEY_ID), key_id.as_deref().unwrap_or_default());
        db.execute(
            "UPDATE jobs SET state='queued',gen=gen+1 WHERE state='uploading'",
            [],
        )?;
        db.execute("UPDATE jobs SET state='done',error='Restore interrupted. Run restore again.' WHERE state='restoring'",[])?;
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE k='publication_v1')",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            db.execute_batch("BEGIN IMMEDIATE;
                INSERT OR IGNORE INTO blocked SELECT * FROM unverified;
                INSERT OR IGNORE INTO unfinished SELECT snap FROM snap_summary s WHERE files!=(SELECT count(*) FROM members WHERE snap=s.snap);
                INSERT INTO meta VALUES('publication_v1','1');
                COMMIT;")?;
        }
        drop(db);
        self.finish_archiving()?;
        self.budgets(&self.prefs()?)?;
        self.cleanup()?;
        Ok(())
    }
    fn config(&self, k: &str) -> Result<Option<String>> {
        let db = self.reader()?;
        Ok(db
            .prepare_cached("SELECT v FROM meta WHERE k=?")?
            .query_row([k], |r| r.get(0))
            .optional()?)
    }
    fn set(&self, k: &str, v: &str) -> Result<()> {
        self.db()
            .execute("INSERT OR REPLACE INTO meta VALUES (?,?)", params![k, v])?;
        if k == "prefs" {
            *self.runtime.prefs.lock().unwrap() = None;
            self.db().execute(
                "INSERT INTO meta VALUES('prefs_rev','1') ON CONFLICT(k) DO UPDATE SET v=CAST(v AS INTEGER)+1",
                [],
            )?;
            self.wake_workers();
        }
        Ok(())
    }
    fn prefs_rev(&self) -> Result<i64> {
        Ok(self
            .config("prefs_rev")?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0))
    }
    fn prefs(&self) -> Result<Prefs> {
        // The cache stays locked while the row is read: otherwise a `set` between
        // the read and the store would be overwritten by the stale value. `set`
        // never holds the database lock while it takes this one.
        let mut cache = self.runtime.prefs.lock().unwrap();
        let mut prefs = match &*cache {
            Some(p) => p.clone(),
            None => {
                let p: Prefs = self
                    .config("prefs")?
                    .map(|s| serde_json::from_str(&s))
                    .transpose()?
                    .unwrap_or_default();
                *cache = Some(p.clone());
                p
            }
        };
        drop(cache);
        if prefs.pause_until > 0 && prefs.pause_until <= now() {
            prefs.paused = false;
            prefs.pause_until = 0;
        }
        Ok(prefs)
    }
    fn usage(&self) -> Result<u64> {
        Ok(self
            .reader()?
            .query_row("SELECT sent FROM usage WHERE day=?", [day()], |r| r.get(0))
            .optional()?
            .unwrap_or(0))
    }
    fn sample_quota(&self) -> Result<()> {
        if let Some(u) = self.account.lock().unwrap()["storageQuota"]["usage"].as_str() {
            self.db().execute(
                "INSERT OR REPLACE INTO quota VALUES (?,?)",
                params![day(), u.parse::<u64>()?],
            )?;
        }
        Ok(())
    }
}

fn validate_device(s: &str) -> Result<()> {
    ensure!(
        !s.is_empty()
            && s.len() <= 50
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
        "use letters, numbers, - or _ for device names"
    );
    crate::files::validate(s)
}
fn resolve_peer(host: &str) -> Result<String> {
    ensure!(
        host.contains(':'),
        "include the Drive port, e.g. spark:7440"
    );
    Ok(format!("http://{}", crate::devices::resolve(host)?))
}

pub fn run(action: Action) -> Result<()> {
    // Take every key out of the environment before any thread or child process
    // starts, so helpers, notifications and browsers never inherit them.
    auth::capture_env();
    if let Action::Recover {
        drive_id,
        input,
        output,
    } = action
    {
        let key = needed(&data_path()?, "JALANTOL_BACKUP_KEY")?;
        return transfer::recover(&drive_id, &input, &output, &key);
    }
    if matches!(action, Action::Keygen) {
        println!("{}", hex::encode(auth::random::<32>()?));
        return Ok(());
    }
    if let Action::Identity {
        directory,
        ip,
        valid_days,
    } = &action
    {
        return peer_tls::generate(directory, *ip, *valid_days);
    }
    match &action {
        Action::Select {
            source,
            folder,
            port,
        } => {
            let folder = folder.canonicalize()?;
            ensure!(folder.is_dir(), "select a folder");
            let rel = folder
                .strip_prefix(source.canonicalize()?)
                .context("outside approved source")?
                .to_str()
                .context("unsupported path")?
                .replace('\\', "/");
            if !rel.is_empty() {
                crate::files::validate(&rel)?;
            }
            let encoded =
                percent_encoding::utf8_percent_encode(&rel, percent_encoding::NON_ALPHANUMERIC);
            open::that(format!("http://127.0.0.1:{port}/#source={encoded}"))?;
            return Ok(());
        }
        Action::Unpack {
            input,
            output,
            summary,
            json,
        } => {
            let key = needed(&data_path()?, "JALANTOL_RECOVERY_KEY")?;
            if *summary {
                let summary = catalog::kit_summary(input, &key)?;
                if *json {
                    println!("{summary}");
                } else {
                    print!("{}", catalog::summary_table(&summary));
                }
                return Ok(());
            }
            return catalog::unpack(
                input,
                output.as_deref().context("choose an output file")?,
                &key,
            );
        }
        Action::Bundle {
            source,
            output,
            max_kib,
        } => return catalog::bundle(source, output, *max_kib),
        _ => {}
    }
    let base = data_path()?;
    let opts = match action {
        Action::Unlock { show_recovery_code } => {
            security::verify_user(if show_recovery_code {
                "show the recovery code"
            } else {
                "unlock Jalantol Drive"
            })?;
            if show_recovery_code {
                // The code is the vault key itself, grouped for writing down,
                // so it can be shown again after local sign-in.
                let vault = auth::vault(false)?;
                println!("{}", auth::recovery_code(&vault).as_str());
                return Ok(());
            }
            // Without Drive set up there is no keyring item to open: the
            // desktop app also locks a folder share, and the sign-in is enough.
            if base.join("oauth.bin").is_file() {
                let vault = auth::vault(false)?;
                auth::Credentials::load(&base, &vault)?;
            }
            return Ok(());
        }
        Action::Companion => {
            let saved = base.join("oauth.bin").is_file();
            println!(
                "{}",
                json!({"bridge":2, "release":env!("CARGO_PKG_VERSION"), "managed":auth::managed(), "saved":saved,
                "locked":saved && auth::vault(false).and_then(|key| auth::Credentials::load(&base,&key)).is_err()})
            );
            return Ok(());
        }
        Action::Login {
            client_json,
            no_browser,
        } => return auth::login(&base, client_json.as_deref(), no_browser),
        Action::Keys { action } => return keys(&base, action),
        Action::RestoreKit {
            input,
            output,
            snapshot,
            path,
            version,
            resume,
        } => {
            let (google, vault) = signed_in(&base)?;
            let open = || Ok(vault.clone());
            return catalog::restore_kit_resumable(
                &input,
                &output,
                &*auth::key_or_stored(&base, "JALANTOL_RECOVERY_KEY", open)?
                    .context("set JALANTOL_RECOVERY_KEY or run jalantol drive keys set recovery")?,
                auth::key_or_stored(&base, "JALANTOL_BACKUP_KEY", open)?.as_deref(),
                &google,
                catalog::Selection {
                    snapshot,
                    path,
                    version,
                },
                resume,
            );
        }
        Action::RestoreDrive {
            device,
            dest,
            before,
            resume,
            list,
            timeline,
            compare,
            quick,
            output,
        } => {
            validate_device(&device)?;
            let (google, vault) = signed_in(&base)?;
            let backup = auth::key_or_stored(&base, "JALANTOL_BACKUP_KEY", || Ok(vault.clone()))?;
            let pick = rescue::Pick {
                device: &device,
                dest: dest.as_deref(),
                before: before.as_deref().map(rescue::parse_before).transpose()?,
                key: backup.as_deref(),
            };
            if timeline {
                println!("{}", rescue::timeline(&google, &pick)?);
                return Ok(());
            }
            if let Some(folder) = compare {
                ensure!(
                    output.is_none(),
                    "give --compare FOLDER or an output folder, not both"
                );
                // Sizes need no key.
                let backup = backup.as_ref().filter(|_| !quick);
                println!(
                    "{}",
                    rescue::compare(&google, &pick, &folder, backup.map(|k| &**k), quick)?
                );
                return Ok(());
            }
            let Some(output) = output.filter(|_| !list) else {
                println!("{}", rescue::list(&google, &pick)?);
                return Ok(());
            };
            let report = rescue::restore_drive(&google, &pick, &output, resume, backup.as_deref())?;
            println!("{report}");
            return Ok(());
        }
        Action::FetchKit {
            device,
            json,
            output,
        } => {
            let (google, _) = signed_in(&base)?;
            match (device, output) {
                (Some(device), Some(output)) => {
                    println!("{}", rescue::fetch_kit(&google, &device, &output)?)
                }
                (None, _) => {
                    let kits = rescue::kits(&google)?;
                    if json {
                        println!("{}", Value::from(kits));
                    } else if kits.is_empty() {
                        println!("No recovery kits on Drive yet.");
                    } else {
                        for k in kits {
                            println!(
                                "{}: {} ({})",
                                k["device"].as_str().unwrap_or_default(),
                                k["name"].as_str().unwrap_or_default(),
                                k["at"].as_str().unwrap_or_default()
                            );
                        }
                    }
                }
                (Some(_), None) => bail!("give a file name for the kit"),
            }
            return Ok(());
        }
        Action::Status {
            device,
            check,
            max_age,
            tls_dir,
            json,
        } => {
            validate_device(&device)?;
            let vault = auth::vault(false)?;
            let tls_dir =
                tls_dir.or_else(|| std::env::var_os("JALANTOL_TLS_DIR").map(PathBuf::from));
            let (text, todo) = status::status_with(
                &base.join(&device),
                &vault,
                &device,
                max_age,
                tls_dir.as_deref(),
                json,
            )?;
            println!("{text}");
            if check && todo > 0 {
                return Err(crate::runlog::NeedsAttention(format!(
                    "{todo} {} on {device}",
                    if todo == 1 {
                        "thing needs attention"
                    } else {
                        "things need attention"
                    }
                ))
                .into());
            }
            return Ok(());
        }
        Action::Snapshots { device, json } => {
            validate_device(&device)?;
            let vault = auth::vault(false)?;
            println!(
                "{}",
                status::snapshots_cli(&base.join(&device), &vault, &device, json)?
            );
            return Ok(());
        }
        Action::Retention {
            device,
            apply,
            trash,
            json,
        } => {
            validate_device(&device)?;
            let (google, vault) = if trash {
                let (g, v) = signed_in(&base)?;
                (Some(g), v)
            } else {
                (None, auth::vault(false)?)
            };
            println!(
                "{}",
                reliability::retention_cli(
                    &base.join(&device),
                    &vault,
                    &device,
                    apply,
                    trash,
                    google.as_ref(),
                    json,
                )?
            );
            return Ok(());
        }
        Action::Vacuum { device } => {
            validate_device(&device)?;
            let vault = auth::vault(false)?;
            println!(
                "{}",
                reliability::vacuum_cli(&base.join(&device), &vault, &device)?
            );
            return Ok(());
        }
        Action::RestoreCatalog {
            device,
            copy,
            apply,
        } => {
            validate_device(&device)?;
            let vault = auth::vault(false)?;
            println!(
                "{}",
                reliability::restore_catalog_cli(
                    &base.join(&device),
                    &vault,
                    &device,
                    copy,
                    apply
                )?
            );
            return Ok(());
        }
        Action::Holds {
            device,
            allow,
            source,
            json,
        } => {
            validate_device(&device)?;
            let vault = auth::vault(false)?;
            println!(
                "{}",
                status::holds_command_with(
                    &base.join(&device),
                    &vault,
                    &device,
                    allow.as_deref(),
                    &source,
                    json
                )?
            );
            return Ok(());
        }
        Action::Trigger { device, schedule } => {
            validate_device(&device)?;
            ensure!(schedule > 0, "schedule ID must be positive");
            let dir = base.join(device);
            ensure!(dir.join("catalog.jtdb").is_file(), "unknown device");
            let f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(dir.join(format!("trigger-{schedule}")))?;
            f.sync_all()?;
            println!("Requested schedule {schedule} on the local agent");
            return Ok(());
        }
        Action::Logout => {
            // Revoke at Google first so a copied oauth.bin stops working too.
            match auth::vault(false).and_then(|v| auth::Credentials::load(&base, &v)) {
                Ok(creds) => match creds.revoke() {
                    Ok(()) => println!("Google access revoked."),
                    Err(e) => eprintln!(
                        "Could not revoke the Google token ({e}). Remove Jalantol at myaccount.google.com/permissions."
                    ),
                },
                Err(e) => eprintln!("Saved sign-in unreadable ({e}). Removing it locally only."),
            }
            fs::remove_file(base.join("oauth.bin"))?;
            println!("Local Google sign-in removed. Stop any running agents.");
            return Ok(());
        }
        Action::Run(opts) => *opts,
        _ => unreachable!(),
    };
    validate_device(&opts.device)?;
    let desktop_child = opts.desktop_child;
    let root = opts.source.canonicalize()?;
    ensure!(root.is_dir(), "choose an existing folder");
    fs::create_dir_all(&opts.restore_dir)?;
    let restore = opts.restore_dir.canonicalize()?;
    for (a, b) in [(&root, &base), (&root, &restore), (&restore, &base)] {
        ensure!(
            !a.starts_with(b) && !b.starts_with(a),
            "keep source, restore and app data folders separate"
        );
    }
    let dir = base.join(&opts.device);
    fs::create_dir_all(&dir)?;
    let lock = fs::File::create(dir.join("agent.lock"))?;
    lock.try_lock()
        .context("this device already has an agent")?;
    let vault = auth::vault(false)?;
    let backup = auth::key_or_stored(&base, "JALANTOL_BACKUP_KEY", || Ok(vault.clone()))?;
    ensure!(
        !opts.encrypt || backup.is_some(),
        "--encrypt requires JALANTOL_BACKUP_KEY (or run jalantol drive keys set backup)"
    );
    let google = google::Google::new(auth::Credentials::load(&base, &vault)?)?;
    let mut peers = BTreeMap::new();
    for p in &opts.peer {
        let (name, host) = p.split_once('=').context("use --peer name=host:port")?;
        validate_device(name)?;
        ensure!(
            name != opts.device && peers.insert(name.to_owned(), resolve_peer(host)?).is_none(),
            "duplicate device"
        );
    }
    let coordinator = opts.coordinator.map(|s| resolve_peer(&s)).transpose()?;
    let tls_dir = opts
        .tls_dir
        .or_else(|| std::env::var_os("JALANTOL_TLS_DIR").map(PathBuf::from));
    if let Some(path) = &tls_dir {
        let path = path.canonicalize()?;
        ensure!(
            !path.starts_with(&root) && !root.starts_with(&path) && !path.starts_with(&restore),
            "Keep TLS identities outside backup and restore roots"
        );
        ensure!(
            opts.tailscale || opts.desktop_child,
            "Use --tailscale with peer TLS"
        );
    }
    if let Some(allow) = &opts.allow {
        security::validate(allow)?;
    }
    let mut runtime = Runtime {
        companion: opts.companion,
        grants: opts.allow,
        read_only: opts.read_only,
        ..Default::default()
    };
    for name in peers.keys() {
        if let Some(k) = auth::key_or_stored(&base, &format!("JALANTOL_PAIR_KEY_{name}"), || {
            Ok(vault.clone())
        })? {
            runtime
                .keys
                .insert(name.clone(), zeroize::Zeroizing::new(hex::encode(*k)));
        } else {
            ensure!(
                !opts.individual_keys,
                "missing individual key for {name} (set JALANTOL_PAIR_KEY_{name} or run jalantol drive keys set pair --peer {name})"
            );
        }
    }
    if let Some(path) = &tls_dir {
        let names = if coordinator.is_some() {
            vec!["coordinator".into()]
        } else {
            peers.keys().cloned().collect()
        };
        ensure!(
            !names.is_empty(),
            "Configure a coordinator or peers for mutual TLS"
        );
        runtime.tls = Some(peer_tls::Identity::load(path, &names)?);
    }
    let pair = if peers.len() > runtime.keys.len() || coordinator.is_some() {
        Some(zeroize::Zeroizing::new(hex::encode(
            *auth::key_or_stored(&base, "JALANTOL_PAIR_KEY", || Ok(vault.clone()))?.context(
                "set JALANTOL_PAIR_KEY or run jalantol drive keys set pair on paired machines",
            )?,
        )))
    } else {
        None
    };
    // The desktop app starts its agent again by itself; here nobody would.
    let account = if desktop_child {
        google.account()?
    } else {
        wait_for_account(&google, Duration::from_secs(5))?
    };
    ensure!(
        account["user"]["permissionId"].is_string(),
        "Drive account ID unavailable"
    );
    let hub = Arc::new(Hub {
        db: Mutex::new(catalog::open(&dir, &vault).map_err(|e| status::point_to_copies(e, &dir))?),
        readers: catalog::Readers::new(&dir, &vault),
        google,
        account: Mutex::new(account),
        root,
        restore,
        dir,
        device: opts.device,
        vault,
        backup,
        encrypted: opts.encrypt,
        hide_names: opts.hide_names,
        peers,
        coordinator,
        pair,
        runtime,
        http: auth::http()?,
        pace: Mutex::new(Instant::now()),
        scanning: Mutex::new(()),
        preview: Mutex::new(None),
    });
    hub.init()?;
    hub.sample_quota()?;
    if desktop_child {
        // The supervisor closes our stdin to ask for a stop. Let the current
        // chunk settle and flush the catalog before exiting.
        let h = hub.clone();
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
            h.shutdown();
            std::process::exit(0);
        });
    }
    let split = (opts.desktop_child || hub.runtime.tls.is_some()) && !hub.peers.is_empty();
    let ip = if opts.tailscale && !split {
        crate::tailscale_ip()?
    } else {
        std::net::Ipv4Addr::LOCALHOST
    };
    crate::check_ip(ip)?;
    let listener = std::net::TcpListener::bind((ip, opts.port))?;
    listener.set_nonblocking(true)?;
    let peer_port = if opts.desktop_child { 7440 } else { opts.port };
    fn bind_peer(port: u16) -> Result<std::net::TcpListener> {
        let addr = crate::tailscale_ip()?;
        crate::check_ip(addr)?;
        let l = std::net::TcpListener::bind((addr, port))
            .with_context(|| format!("Cannot listen for paired agents on Tailscale port {port}"))?;
        l.set_nonblocking(true)?;
        Ok(l)
    }
    let mut deferred_peer = false;
    let peer_listener = if split {
        match bind_peer(peer_port) {
            Ok(l) => Some(l),
            Err(e) if opts.desktop_child => {
                // At OS sign-in Tailscale can still be connecting: keep local backups
                // and the dashboard running, and retry binding the peer port in the background.
                let msg = format!("Waiting for Tailscale on port {peer_port}: {e}");
                eprintln!("Peer listener deferred: {msg}");
                *hub.runtime.peer_status.lock().unwrap() = Some(msg.clone());
                hub.log("peer", &msg);
                deferred_peer = true;
                None
            }
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    let owner = hex::encode(auth::random::<32>()?);
    println!(
        "Drive agent: {} · {}",
        hub.device,
        hub.account.lock().unwrap()["user"]["emailAddress"]
    );
    if hub.coordinator.is_none() {
        println!(
            "Dashboard: http://{}/\nOwner key: {owner}",
            listener.local_addr()?
        )
    } else {
        println!("Paired agent: {}", listener.local_addr()?)
    }
    hub.start();
    // Never leave a stale bridge capability behind, however the agent stops.
    let _bridge_file = bridge::Published(hub.dir.join("baper-agent.json"));
    let url = format!("http://{}/", listener.local_addr()?);
    if opts.open && hub.coordinator.is_none() {
        open::that(&url)?;
    }
    #[cfg(feature = "tray")]
    if opts.tray && !split {
        return desktop::tray(listener, owner, hub, url);
    }
    let stopper = hub.clone();
    tokio::runtime::Runtime::new()?.block_on(async {
        let serve = async {
            if let Some(peer) = peer_listener {
                tokio::select! {
                    result=web::serve_routes(peer,String::new(),hub.clone(),true) => result,
                    result=web::serve(listener,owner,hub.clone()) => result,
                }
            } else if deferred_peer {
                let peer_hub = hub.clone();
                let peer_task = async move {
                    let mut wait = Duration::from_secs(2);
                    loop {
                        tokio::time::sleep(wait).await;
                        let attempt =
                            tokio::task::spawn_blocking(move || bind_peer(peer_port)).await;
                        match attempt {
                            Ok(Ok(l)) => {
                                let addr = l
                                    .local_addr()
                                    .map(|a| a.to_string())
                                    .unwrap_or_else(|_| format!("port {peer_port}"));
                                *peer_hub.runtime.peer_status.lock().unwrap() = None;
                                peer_hub
                                    .log("peer", &format!("Paired agent listener ready on {addr}"));
                                peer_hub.changed();
                                return web::serve_routes(l, String::new(), peer_hub, true).await;
                            }
                            Ok(Err(e)) => {
                                *peer_hub.runtime.peer_status.lock().unwrap() =
                                    Some(format!("Waiting for Tailscale on port {peer_port}: {e}"));
                                wait = (wait * 2).min(Duration::from_secs(30));
                            }
                            Err(_) => wait = Duration::from_secs(30),
                        }
                    }
                };
                tokio::select! {
                    result = peer_task => result,
                    result = web::serve(listener, owner, hub.clone()) => result,
                }
            } else {
                web::serve(listener, owner, hub).await
            }
        };
        tokio::select! {
            result = serve => result,
            // Ctrl+C / SIGTERM lets running uploads reach a checkpoint and flushes the catalog.
            _ = crate::stop_signal() => {
                eprintln!("Stopping: letting uploads reach a checkpoint…");
                let _ = tokio::task::spawn_blocking(move || stopper.shutdown()).await;
                Ok(())
            }
        }
    })
}

/// The Google account, once Drive can be reached: at sign-in the network is
/// often not there yet. Nothing is backed up before the account is known, and
/// an expired sign-in still ends the start at once.
fn wait_for_account(google: &google::Google, first: Duration) -> Result<Value> {
    let mut wait = first;
    loop {
        match google.account() {
            Err(e) if google::fault(&e.to_string()) == google::Fault::Transient => {
                eprintln!(
                    "Waiting for Google Drive ({e}). Trying again in {} seconds.",
                    wait.as_secs()
                );
                std::thread::sleep(wait);
                wait = (wait * 2).min(Duration::from_secs(300));
            }
            done => return done,
        }
    }
}
