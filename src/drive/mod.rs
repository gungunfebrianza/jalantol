mod auth;
mod baper;
mod bridge;
mod catalog;
mod desktop;
mod google;
mod operations;
mod peer_tls;
mod queue;
mod reliability;
mod scan;
mod security;
mod storage;
#[cfg(test)]
mod tests;
mod transfer;
mod tuning;
mod web;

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
pub enum Action {
    /// Check the local OS vault without printing Google credentials.
    Unlock,
    /// Generate a fresh mutual TLS identity for this machine's Tailscale IPv4 address.
    Identity {
        directory: PathBuf,
        #[arg(long)]
        ip: std::net::IpAddr,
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
    /// Decrypt a downloaded .jtenc file even if the local catalog was lost.
    Recover {
        #[arg(long)]
        drive_id: String,
        input: PathBuf,
        output: PathBuf,
    },
    /// Unseal a portable recovery catalog to JSON lines. Never overwrites.
    Unpack { input: PathBuf, output: PathBuf },
    /// Restore a snapshot or version directly from a portable recovery kit into a new directory.
    RestoreKit {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, required_unless_present = "version", conflicts_with = "version")]
        snapshot: Option<i64>,
        #[arg(long, required_unless_present = "snapshot")]
        version: Option<i64>,
    },
    /// Make an optional uncompressed archive of an approved small-file tree.
    Bundle {
        source: PathBuf,
        output: PathBuf,
        #[arg(long, default_value_t = 1024)]
        max_kib: u64,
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
    Run(Options),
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
fn data_path() -> Result<PathBuf> {
    let p = dirs::data_local_dir()
        .context("no local app data folder")?
        .join(".jalantol")
        .join("Drive");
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
    google: google::Google,
    account: Mutex<Value>,
    root: PathBuf,
    restore: PathBuf,
    dir: PathBuf,
    device: String,
    vault: [u8; 32],
    backup: Option<[u8; 32]>,
    encrypted: bool,
    peers: BTreeMap<String, String>,
    coordinator: Option<String>,
    runtime: Runtime,
    pair: Option<String>,
    http: reqwest::blocking::Client,
    pace: Mutex<Instant>,
    scanning: Mutex<()>,
    preview: Mutex<Option<scan::Preview>>,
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
    grants: Option<String>,
    readers: (Mutex<usize>, std::sync::Condvar),
    read_only: bool,
    keys: BTreeMap<String, String>,
    congestion: std::sync::atomic::AtomicI64,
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
    fn log(&self, op: &str, detail: &str) {
        let db = self.db();
        let _ = db.execute(
            "INSERT INTO events(at,op,detail) VALUES(?,?,?)",
            params![now(), op, detail],
        );
        let _ = db.execute(
            "DELETE FROM events WHERE id <= (SELECT max(id)-2000 FROM events)",
            [],
        );
        self.changed();
    }
    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap()
    }
    fn identify(&self) -> String {
        self.account.lock().unwrap()["user"]["permissionId"]
            .as_str()
            .unwrap_or("")
            .into()
    }
    fn init(&self) -> Result<()> {
        let db = self.db();
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
      CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY,v TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS jobs(id INTEGER PRIMARY KEY, data TEXT NOT NULL, state TEXT NOT NULL, hold INTEGER DEFAULT 0, next INTEGER DEFAULT 0, error TEXT DEFAULT '', finished INTEGER DEFAULT 0);
      CREATE INDEX IF NOT EXISTS queue ON jobs(state,hold,next);
      CREATE INDEX IF NOT EXISTS files ON jobs(json_extract(data,'$.path'),json_extract(data,'$.dest'),state);
      CREATE INDEX IF NOT EXISTS history ON jobs(finished DESC,id DESC) WHERE state IN ('done','restoring');
      CREATE TABLE IF NOT EXISTS totals(dest TEXT PRIMARY KEY,n INTEGER,bytes INTEGER,older INTEGER);
      CREATE TRIGGER IF NOT EXISTS count_upload AFTER UPDATE OF state ON jobs
      WHEN new.state='done' AND old.state='uploading'
      BEGIN
        INSERT INTO totals VALUES(json_extract(new.data,'$.dest'),1,json_extract(new.data,'$.done'),
          COALESCE((SELECT json_extract(data,'$.done') FROM jobs
          WHERE json_extract(data,'$.dest')=json_extract(new.data,'$.dest')
          AND json_extract(data,'$.path')=json_extract(new.data,'$.path')
          AND state IN ('done','restoring') ORDER BY id DESC LIMIT 1 OFFSET 3),0))
        ON CONFLICT(dest) DO UPDATE SET n=n+1,bytes=bytes+excluded.bytes,older=older+excluded.older;
      END;
      CREATE TABLE IF NOT EXISTS baper_gate(source TEXT PRIMARY KEY, dest TEXT NOT NULL, mode TEXT NOT NULL DEFAULT '', cleanup TEXT NOT NULL DEFAULT '');
      CREATE TABLE IF NOT EXISTS schedules(id INTEGER PRIMARY KEY,source TEXT,dest TEXT,rule TEXT,next INTEGER,error TEXT DEFAULT '', UNIQUE(source,dest));
      CREATE TABLE IF NOT EXISTS usage(day TEXT PRIMARY KEY,sent INTEGER DEFAULT 0);
      CREATE INDEX IF NOT EXISTS remote ON jobs(json_extract(data,'$.remote'));
      CREATE INDEX IF NOT EXISTS content_hash ON jobs(json_extract(data,'$.hash'),state);
      CREATE INDEX IF NOT EXISTS waiting ON jobs((state='uploading') DESC,(state='review') DESC,id)
      WHERE state NOT IN ('done','restoring','cancelled');
      CREATE TABLE IF NOT EXISTS backlog(id INTEGER PRIMARY KEY, n INTEGER, remaining INTEGER);
      INSERT OR IGNORE INTO backlog SELECT 1,count(*),coalesce(sum(max(0,json_extract(data,'$.size')-json_extract(data,'$.done'))),0) FROM jobs WHERE state IN ('queued','review','uploading');
      CREATE TRIGGER IF NOT EXISTS backlog_new AFTER INSERT ON jobs WHEN new.state IN ('queued','review','uploading')
      BEGIN UPDATE backlog SET n=n+1,remaining=remaining+max(0,json_extract(new.data,'$.size')-json_extract(new.data,'$.done')); END;
      CREATE TRIGGER IF NOT EXISTS backlog_update AFTER UPDATE OF state,data ON jobs
      BEGIN UPDATE backlog SET
        n=n+(new.state IN ('queued','review','uploading'))-(old.state IN ('queued','review','uploading')),
        remaining=remaining+(new.state IN ('queued','review','uploading'))*max(0,json_extract(new.data,'$.size')-json_extract(new.data,'$.done'))
          -(old.state IN ('queued','review','uploading'))*max(0,json_extract(old.data,'$.size')-json_extract(old.data,'$.done')); END;
      CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY, at INTEGER,op TEXT,detail TEXT);
      CREATE TABLE IF NOT EXISTS invalid(job INTEGER PRIMARY KEY, reason TEXT);
      CREATE TABLE IF NOT EXISTS archived(job INTEGER PRIMARY KEY,at INTEGER);
      CREATE TABLE IF NOT EXISTS snapshots(id INTEGER PRIMARY KEY,at INTEGER,source TEXT,dest TEXT);
      CREATE TABLE IF NOT EXISTS snap_summary(snap INTEGER PRIMARY KEY,files INTEGER,excluded INTEGER);
      CREATE TABLE IF NOT EXISTS members(snap INTEGER,job INTEGER, PRIMARY KEY(snap,job)) WITHOUT ROWID;
      CREATE TABLE IF NOT EXISTS tickets(id TEXT PRIMARY KEY,agent TEXT,day TEXT,n INTEGER,ack INTEGER,attempt INTEGER,at INTEGER);
      CREATE INDEX IF NOT EXISTS today ON tickets(day);
      CREATE TABLE IF NOT EXISTS outbox(ticket TEXT PRIMARY KEY,ack INTEGER,unused INTEGER,at INTEGER);
      CREATE TABLE IF NOT EXISTS ledger(day TEXT PRIMARY KEY,ack INTEGER,retry INTEGER,pending INTEGER);
      CREATE TRIGGER IF NOT EXISTS ticket_new AFTER INSERT ON tickets
      BEGIN INSERT INTO ledger VALUES(new.day,0,new.n*new.attempt,new.n)
        ON CONFLICT(day) DO UPDATE SET retry=retry+excluded.retry,pending=pending+new.n; END;
      CREATE TRIGGER IF NOT EXISTS ticket_paid AFTER UPDATE OF ack ON tickets WHEN old.ack IS NULL
      BEGIN UPDATE ledger SET ack=ack+new.ack,pending=pending-new.n WHERE day=new.day; END;
      CREATE TRIGGER IF NOT EXISTS ticket_refund AFTER DELETE ON tickets WHEN old.ack IS NULL
      BEGIN UPDATE ledger SET retry=retry-old.n*old.attempt,pending=pending-old.n WHERE day=old.day; END;
      CREATE INDEX IF NOT EXISTS by_job ON members(job);
      CREATE INDEX IF NOT EXISTS by_source ON snapshots(source,dest,id);
      CREATE TABLE IF NOT EXISTS unfinished(snap INTEGER PRIMARY KEY);
      CREATE TABLE IF NOT EXISTS pinned(remote TEXT PRIMARY KEY);
      CREATE TABLE IF NOT EXISTS retired(remote TEXT PRIMARY KEY,data TEXT,at INTEGER);
      CREATE TABLE IF NOT EXISTS repairs(old INTEGER PRIMARY KEY,replacement INTEGER);
      CREATE INDEX IF NOT EXISTS repair_target ON repairs(replacement);
      CREATE TABLE IF NOT EXISTS damage(remote TEXT PRIMARY KEY);
      CREATE TABLE IF NOT EXISTS managed(remote TEXT PRIMARY KEY);
      CREATE TABLE IF NOT EXISTS blocked(snap INTEGER,job INTEGER,PRIMARY KEY(snap,job)) WITHOUT ROWID;
      CREATE INDEX IF NOT EXISTS blocked_job ON blocked(job);
      CREATE VIEW IF NOT EXISTS unverified AS SELECT m.snap,m.job FROM members m LEFT JOIN jobs j ON j.id=m.job
        WHERE j.id IS NULL OR j.state NOT IN ('done','restoring') OR length(coalesce(json_extract(j.data,'$.checksum'),''))!=64
        OR EXISTS(SELECT 1 FROM invalid WHERE job=m.job);
      CREATE TRIGGER IF NOT EXISTS membership_add AFTER INSERT ON members
        BEGIN INSERT OR IGNORE INTO blocked SELECT * FROM unverified WHERE snap=new.snap AND job=new.job; END;
      CREATE TRIGGER IF NOT EXISTS membership_drop AFTER DELETE ON members
        BEGIN DELETE FROM blocked WHERE job=old.job AND snap=old.snap; END;
      CREATE TRIGGER IF NOT EXISTS recheck_member AFTER UPDATE OF state,data ON jobs
        WHEN new.state IN ('done','restoring') OR old.state IN ('done','restoring')
        BEGIN
          DELETE FROM blocked WHERE job=new.id;
          INSERT OR IGNORE INTO blocked SELECT * FROM unverified WHERE job=new.id;
        END;
      CREATE TRIGGER IF NOT EXISTS flag_member AFTER INSERT ON invalid
        BEGIN INSERT OR IGNORE INTO blocked SELECT snap,job FROM members WHERE job=new.job; END;
      CREATE TRIGGER IF NOT EXISTS clear_member AFTER DELETE ON invalid
        BEGIN
          DELETE FROM blocked WHERE job=old.job;
          INSERT OR IGNORE INTO blocked SELECT * FROM unverified WHERE job=old.job;
        END;
      CREATE VIEW IF NOT EXISTS ready_snapshots AS SELECT s.* FROM snapshots s JOIN snap_summary z ON s.id=z.snap
        WHERE z.files>0 AND NOT EXISTS(SELECT 1 FROM unfinished WHERE snap=s.id)
        AND NOT EXISTS(SELECT 1 FROM blocked WHERE snap=s.id);
      CREATE TABLE IF NOT EXISTS quota(day TEXT PRIMARY KEY,used INTEGER);
    ")?;
        let key_id = if self.encrypted {
            self.backup.as_ref().map(transfer::fingerprint)
        } else {
            None
        };
        let identity = serde_json::to_string(&(self.identify(), &self.root, &self.device, key_id))?;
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
        db.execute("UPDATE jobs SET state='queued' WHERE state='uploading'", [])?;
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
        self.budgets(&self.prefs()?)?;
        self.cleanup()?;
        Ok(())
    }
    fn config(&self, k: &str) -> Result<Option<String>> {
        Ok(self
            .db()
            .query_row("SELECT v FROM meta WHERE k=?", [k], |r| r.get(0))
            .optional()?)
    }
    fn set(&self, k: &str, v: &str) -> Result<()> {
        self.db()
            .execute("INSERT OR REPLACE INTO meta VALUES (?,?)", params![k, v])?;
        Ok(())
    }
    fn prefs(&self) -> Result<Prefs> {
        let mut prefs: Prefs = self
            .config("prefs")?
            .map(|s| serde_json::from_str(&s))
            .transpose()?
            .unwrap_or_default();
        if prefs.pause_until > 0 && prefs.pause_until <= now() {
            prefs.paused = false;
            prefs.pause_until = 0;
        }
        Ok(prefs)
    }
    fn usage(&self) -> Result<u64> {
        Ok(self
            .db()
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
    if let Action::Recover {
        drive_id,
        input,
        output,
    } = action
    {
        let key = auth::env_key("JALANTOL_BACKUP_KEY")?.context("set JALANTOL_BACKUP_KEY")?;
        return transfer::recover(&drive_id, &input, &output, &key);
    }
    if matches!(action, Action::Keygen) {
        println!("{}", hex::encode(auth::random::<32>()?));
        return Ok(());
    }
    if let Action::Identity { directory, ip } = &action {
        return peer_tls::generate(directory, *ip);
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
        Action::Unpack { input, output } => {
            return catalog::unpack(
                input,
                output,
                &auth::env_key("JALANTOL_RECOVERY_KEY")?.context("set JALANTOL_RECOVERY_KEY")?,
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
        Action::Unlock => {
            security::verify_user()?;
            let vault = auth::vault(false)?;
            auth::Credentials::load(&base, &vault)?;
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
        Action::RestoreKit {
            input,
            output,
            snapshot,
            version,
        } => {
            let vault = auth::vault(false)?;
            let google = google::Google::new(auth::Credentials::load(&base, &vault)?)?;
            return catalog::restore_kit(
                &input,
                &output,
                &auth::env_key("JALANTOL_RECOVERY_KEY")?.context("set JALANTOL_RECOVERY_KEY")?,
                auth::env_key("JALANTOL_BACKUP_KEY")?.as_ref(),
                &google,
                snapshot,
                version,
            );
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
            fs::remove_file(base.join("oauth.bin"))?;
            println!("Local Google sign-in removed. Stop any running agents.");
            return Ok(());
        }
        Action::Run(opts) => opts,
        _ => unreachable!(),
    };
    validate_device(&opts.device)?;
    if opts.desktop_child {
        std::thread::spawn(|| {
            let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
            std::process::exit(0);
        });
    }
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
    let backup = auth::env_key("JALANTOL_BACKUP_KEY")?;
    ensure!(
        !opts.encrypt || backup.is_some(),
        "--encrypt requires JALANTOL_BACKUP_KEY"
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
        if let Some(k) = auth::env_key(&format!("JALANTOL_PAIR_KEY_{name}"))? {
            runtime.keys.insert(name.clone(), hex::encode(k));
        } else {
            ensure!(!opts.individual_keys, "missing individual key for {name}");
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
        Some(hex::encode(
            auth::env_key("JALANTOL_PAIR_KEY")?
                .context("set JALANTOL_PAIR_KEY on paired machines")?,
        ))
    } else {
        None
    };
    let account = google.account()?;
    ensure!(
        account["user"]["permissionId"].is_string(),
        "Drive account ID unavailable"
    );
    let hub = Arc::new(Hub {
        db: Mutex::new(catalog::open(&dir, &vault)?),
        google,
        account: Mutex::new(account),
        root,
        restore,
        dir,
        device: opts.device,
        vault,
        backup,
        encrypted: opts.encrypt,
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
    let split = (opts.desktop_child || hub.runtime.tls.is_some()) && !hub.peers.is_empty();
    let ip = if opts.tailscale && !split {
        crate::tailscale_ip()?
    } else {
        std::net::Ipv4Addr::LOCALHOST
    };
    crate::check_ip(ip)?;
    let listener = std::net::TcpListener::bind((ip, opts.port))?;
    listener.set_nonblocking(true)?;
    let peer_listener = if split {
        let addr = crate::tailscale_ip()?;
        crate::check_ip(addr)?;
        let l =
            std::net::TcpListener::bind((addr, if opts.desktop_child { 7440 } else { opts.port }))
                .context("Cannot listen for paired agents on Tailscale port 7440")?;
        l.set_nonblocking(true)?;
        Some(l)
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
    let url = format!("http://{}/", listener.local_addr()?);
    if opts.open && hub.coordinator.is_none() {
        open::that(&url)?;
    }
    #[cfg(feature = "tray")]
    if opts.tray && !split {
        return desktop::tray(listener, owner, hub, url);
    }
    tokio::runtime::Runtime::new()?.block_on(async {
        if let Some(peer) = peer_listener {
            tokio::select! {
                result=web::serve_routes(peer,String::new(),hub.clone(),true) => result,
                result=web::serve(listener,owner,hub.clone()) => result,
            }
        } else {
            web::serve(listener, owner, hub).await
        }
    })
}
