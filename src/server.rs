mod limits;
pub(crate) mod web;
use limits::{Count, Place, Went};

use crate::{
    access::{self, Access, Answer, Caller, Event, Offers, Proposal, Refusals, Role},
    devices,
    files::{self, CommitError, DeltaOp, Stamp},
    harden::Secret,
};
use anyhow::{Context, Result};
use axum::response::IntoResponse;
use axum::{
    Extension, Form, Json, Router,
    body::{Body, Bytes},
    extract::{Path as AxumPath, Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::Response,
    routing::{delete, get, post},
};
use base64::Engine;
use http_body_util::BodyExt;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    io::{self, BufRead, Read, Seek, SeekFrom, Write},
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};
use tokio::{
    io::{AsyncSeekExt, AsyncWrite, AsyncWriteExt},
    sync::{OwnedMutexGuard, Semaphore, broadcast},
    task::spawn_blocking,
};

/// A folder as people write it: Windows canonical paths carry a `\\?\`
/// prefix (`\\?\UNC\` for network shares) that only confuses.
pub fn shown(path: &Path) -> String {
    let text = path.display().to_string();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else {
        text.strip_prefix(r"\\?\")
            .map_or(text.clone(), str::to_owned)
    }
}

/// Advertised on every response so newer clients can use optional protocol
/// features while older peers keep working.
pub const FEATURES: &str = "tree,range,resume,delta,small,trash,ping,media,events,guest,stream,batch,keep,offer,\
     files,dirs,rmdir";
/// Scoped single-file media stream ticket limits.
const MEDIA_TICKET_TTL: Duration = Duration::from_secs(15 * 60);
const MEDIA_TICKET_MAX_LIFE: Duration = Duration::from_secs(4 * 3600);
const MEDIA_TICKET_CAP: usize = 256;
/// Scoped single-file guest link limits (read-only download/preview without master key).
const GUEST_TICKET_DEFAULT_SECS: u64 = 3600;
const GUEST_TICKET_MIN_SECS: u64 = 300;
const GUEST_TICKET_MAX_SECS: u64 = 24 * 3600;
const GUEST_TICKET_CAP: usize = 128;

struct MediaTicket {
    /// The key that asked for it; the ticket ends with that key.
    caller: Caller,
    path: String,
    /// Wall-clock times: a computer that sleeps over the weekend must not
    /// come back with the same time left.
    expires_at: SystemTime,
    max_expires_at: SystemTime,
    last_used: Instant,
}

/// Grace window allowing multi-range continuations (`Range: bytes=N-...`, `N > 0`)
/// to finish after a `max_downloads` guest link hits its limit (e.g. Safari/PDF viewers).
const GUEST_CONT_GRACE: Duration = Duration::from_secs(60);

/// How the access log names whoever uses a guest link.
const GUEST: &str = "guest link";

/// The answer to a guest link that cannot be used (any more).
const LINK_GONE: Failure = (
    StatusCode::UNAUTHORIZED,
    "This link was used up, has expired or was turned off",
);
/// A link for a limited number of downloads that is being used right now.
const LINK_IN_USE: Failure = (
    StatusCode::TOO_MANY_REQUESTS,
    "This link is being downloaded right now; try again when that finishes",
);

struct GuestTicket {
    path: String,
    /// Wall clock, so the time a computer sleeps counts too.
    expires_at: SystemTime,
    max_downloads: Option<u32>,
    /// Downloads that reached the end of the file.
    downloads: u32,
    /// Downloads under way, which take a place until they end.
    running: u32,
    /// When the last download started or ended.
    last_download: Option<Instant>,
    /// When the last download reached the end of the file.
    finished_at: Option<Instant>,
    /// The device that started the last download.
    last_ip: Option<IpAddr>,
}

impl GuestTicket {
    fn is_exhausted(&self) -> bool {
        self.max_downloads.is_some_and(|m| self.downloads >= m)
    }

    fn is_alive(&self, now: SystemTime) -> bool {
        self.expires_at > now
            && (!self.is_exhausted()
                || self
                    .last_download
                    .is_some_and(|t| t.elapsed() < GUEST_CONT_GRACE))
    }
}

/// A guest download under way. It counts once it reaches the end of the
/// file; one that stops partway, or never starts, gives its place back.
struct GuestRun {
    share: Shared,
    ticket: String,
    open: bool,
}

impl GuestRun {
    fn finish(&mut self, whole: bool) {
        if !std::mem::take(&mut self.open) {
            return;
        }
        let mut map = self
            .share
            .guest_tickets
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = map.get_mut(&self.ticket) {
            entry.running = entry.running.saturating_sub(1);
            entry.last_download = Some(Instant::now());
            if whole {
                entry.downloads = entry.downloads.saturating_add(1);
                entry.finished_at = Some(Instant::now());
            }
        }
    }
}

impl Drop for GuestRun {
    fn drop(&mut self) {
        self.finish(false);
    }
}

/// Simple token-bucket rate limiter shared across active transfers (bytes/sec).
pub struct RateLimiter {
    bytes_per_sec: f64,
    burst: f64,
    state: std::sync::Mutex<(f64, Instant)>,
}

impl RateLimiter {
    pub fn new(bytes_per_sec: u64) -> Self {
        let rate = bytes_per_sec.max(16 * 1024) as f64;
        let burst = rate.clamp(64.0 * 1024.0, 2.0 * 1024.0 * 1024.0);
        Self {
            bytes_per_sec: rate,
            burst,
            state: std::sync::Mutex::new((burst, Instant::now())),
        }
    }

    fn reserve(&self, bytes: u64) -> Duration {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        let elapsed = now.duration_since(guard.1).as_secs_f64();
        guard.0 = (guard.0 + elapsed * self.bytes_per_sec).min(self.burst);
        guard.1 = now;
        guard.0 = (guard.0 - bytes as f64).max(-self.bytes_per_sec * 5.0);
        if guard.0 < 0.0 {
            Duration::from_secs_f64((-guard.0 / self.bytes_per_sec).min(5.0))
        } else {
            Duration::ZERO
        }
    }

    pub fn throttle_blocking(&self, bytes: u64) {
        let wait = self.reserve(bytes);
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }

    pub async fn throttle(&self, bytes: u64) {
        let wait = self.reserve(bytes);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }
}

/// Parses human bandwidth strings like `10M`, `500K`, `2.5MB`, `10` (MB/s) into bytes/sec.
pub fn parse_rate(raw: &str) -> Result<u64, String> {
    let s = raw.trim().to_ascii_uppercase();
    let s = s.strip_suffix("/S").unwrap_or(&s).trim();
    if s.is_empty() {
        return Err("Enter a rate like 10M, 500K, or 25 (MB/s).".into());
    }
    let (num, mult) = if let Some(n) = s.strip_suffix("GB").or_else(|| s.strip_suffix('G')) {
        (n, 1_000_000_000.0)
    } else if let Some(n) = s.strip_suffix("MB").or_else(|| s.strip_suffix('M')) {
        (n, 1_000_000.0)
    } else if let Some(n) = s.strip_suffix("KB").or_else(|| s.strip_suffix('K')) {
        (n, 1_000.0)
    } else if let Some(n) = s.strip_suffix('B') {
        (n, 1.0)
    } else {
        // Plain number defaults to MB/s for convenience (`--limit 10` = 10 MB/s).
        (s, 1_000_000.0)
    };
    let val: f64 = num
        .trim()
        .parse()
        .map_err(|_| format!("Invalid speed limit {raw:?}. Use e.g. 10M, 500K, or 25."))?;
    if !val.is_finite() || val <= 0.0 {
        return Err("Speed limit must be greater than zero.".into());
    }
    let bytes = (val * mult).round();
    if bytes < 16_384.0 {
        return Err("Speed limit must be at least 16K/s.".into());
    }
    Ok(bytes.min(u64::MAX as f64) as u64)
}
/// Upload slots. A small file takes one; anything else takes `LARGE_SLOTS`, so
/// four large uploads or 32 small ones can run at once.
const UPLOAD_SLOTS: u32 = 32;
const LARGE_SLOTS: u32 = 8;
/// Downloads of files up to this size get a digest even when it is not cached.
/// A larger one is hashed while it is sent: see `pump_limited`.
const HASH_ON_DEMAND: u64 = 1 << 30;
/// Files hashed at once before their download starts.
const HASHING_SLOTS: usize = 2;
/// Downloads streamed at once; the rest wait for a free one.
const PUMP_SLOTS: usize = 96;
const CHUNK_LISTS: usize = 8;

type LockMap = Arc<std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>;

/// Length of the hex SHA-256 that ends a streamed upload.
pub const TRAILER: u64 = 64;
/// Limits of one `/batch` request.
pub const BATCH_FILES: usize = 1000;
pub const BATCH_FILE: u64 = 1 << 20;
/// Files of a batch written at once: their disk flushes overlap.
const BATCH_WRITERS: usize = 96;
/// Space an inbox leaves free, so a sender cannot fill the disk.
const INBOX_RESERVE: u64 = 1 << 30;

/// Where the share's owner sees questions and notices.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Desk {
    /// Nobody is watching: a service.
    #[default]
    None,
    /// A person at this terminal.
    Terminal,
    /// The desktop app, through this process's pipes.
    App,
}

/// How a folder is shared.
pub struct Options {
    pub token: Secret,
    /// A fixed key (JALANTOL_TOKEN, a key file) is not printed, only where it
    /// came from: service logs keep the banner.
    pub fixed: Option<String>,
    /// Allow uploads and replacements, for the share's key and device keys.
    pub write: bool,
    /// Quick-drop inbox: the share's own key can only add files.
    pub drop_only: bool,
    /// Ask the owner before taking files from a device for the first time.
    pub ask: bool,
    pub desk: Desk,
    pub access: Access,
    /// Answers typed in the desktop app: `accept ID`, `always ID`, `decline ID`.
    pub answers: Option<tokio::sync::mpsc::UnboundedReceiver<String>>,
    /// Stop the share automatically after one completed download.
    pub once: bool,
    /// Stop the share automatically after N completed downloads (`--max-downloads`).
    pub max_downloads: Option<u64>,
    /// Print a terminal QR code for the share. It holds the key only at a terminal.
    pub qr: bool,
    /// Unix timestamp (seconds) when `--for` will automatically stop the share.
    pub expires_at: Option<u64>,
    /// Optional transfer speed cap in bytes per second (`--limit`).
    pub rate_limit: Option<u64>,
}

struct Share {
    access: Access,
    log: access::Log,
    refusals: Refusals,
    offers: Offers,
    /// Offers waiting for an answer at this terminal, oldest first.
    asked: std::sync::Mutex<VecDeque<String>>,
    /// Who was logged as having opened the share, and when.
    opened: std::sync::Mutex<HashMap<(IpAddr, String), Instant>>,
    limits: limits::Limits,
    ask: bool,
    desk: Desk,
    paused: Arc<AtomicBool>,
    root: PathBuf,
    // Opens below the share go through this capability, so a path component
    // swapped for a link after validation still cannot escape the folder.
    dir: cap_std::fs::Dir,
    token: Secret,
    write: bool,
    drop_only: bool,
    max_downloads: Option<(u64, Arc<tokio::sync::Notify>)>,
    expires_at: Option<u64>,
    downloads: std::sync::atomic::AtomicU64,
    uploads_done: std::sync::atomic::AtomicU64,
    bytes_sent: std::sync::atomic::AtomicU64,
    bytes_received: std::sync::atomic::AtomicU64,
    host: String,
    scans: Arc<Semaphore>,
    /// Chunk lists of big files have their own slot, so cutting one 50 GB
    /// file never holds up other devices' listings.
    chunking: Arc<Semaphore>,
    /// The largest file hashed before its download starts.
    hash_first: u64,
    /// Whole-file hashes made before a download starts.
    hashing: Arc<Semaphore>,
    /// Threads streaming downloads.
    pumps: Arc<Semaphore>,
    archives: Arc<Semaphore>,
    uploads: Arc<Semaphore>,
    locks: LockMap,
    cache: files::HashCache,
    /// This share's identity on this computer, sent with every listing.
    uid: Option<String>,
    chunks: std::sync::Mutex<VecDeque<(String, Stamp, files::Chunks)>>,
    media_tickets: std::sync::Mutex<HashMap<String, MediaTicket>>,
    guest_tickets: std::sync::Mutex<HashMap<String, GuestTicket>>,
    events: broadcast::Sender<String>,
    sse_slots: Arc<Semaphore>,
    shutdown: Arc<tokio::sync::Notify>,
    limiter: Option<Arc<RateLimiter>>,
    idle: Duration,
}

fn notify_event(s: &Share, payload: serde_json::Value) {
    let _ = s.events.send(payload.to_string());
}
type Shared = Arc<Share>;
type Failure = (StatusCode, &'static str);
const DENIED: Failure = (StatusCode::UNAUTHORIZED, "Invalid access key");
const INVALID: Failure = (StatusCode::BAD_REQUEST, "Invalid or inaccessible path");
const IO_ERROR: Failure = (StatusCode::INTERNAL_SERVER_ERROR, "File operation failed");
const CONFLICT: Failure = (
    StatusCode::CONFLICT,
    "Destination already exists or has changed",
);
const CHANGED: Failure = (
    StatusCode::UNPROCESSABLE_ENTITY,
    "Source changed during transfer",
);
const MISSING: Failure = (StatusCode::NOT_FOUND, "File unavailable");
const NO_FOLDER: Failure = (StatusCode::NOT_FOUND, "Folder not found");
const BUSY: Failure = (
    StatusCode::TOO_MANY_REQUESTS,
    "Too many uploads in progress; retry shortly",
);
const IN_USE: Failure = (
    StatusCode::LOCKED,
    "Destination is open in another program; retry shortly",
);
const STALLED: Failure = (StatusCode::REQUEST_TIMEOUT, "Upload stalled");
const INTERRUPTED: Failure = (StatusCode::BAD_REQUEST, "Upload interrupted");
const TOO_LARGE: Failure = (
    StatusCode::PAYLOAD_TOO_LARGE,
    "Upload is larger than declared",
);
const NO_SPACE: Failure = (
    StatusCode::INSUFFICIENT_STORAGE,
    "Not enough free space on the host",
);
const SEND_ONLY: Failure = (StatusCode::FORBIDDEN, "This key can only send files");
const READ_KEY: Failure = (StatusCode::FORBIDDEN, "This key can only read");
const OWN_KEY: Failure = (
    StatusCode::FORBIDDEN,
    "Only the share's own key can make or end guest links",
);
const ONE_FILE: Failure = (StatusCode::FORBIDDEN, "This link opens one file");
const ASK_FIRST: Failure = (
    StatusCode::PRECONDITION_REQUIRED,
    "The owner of this inbox has to accept these files first",
);
const READ_ONLY: Failure = (
    StatusCode::FORBIDDEN,
    "Read-only share. Restart with --write to upload",
);
const DROP_ONLY: Failure = (
    StatusCode::FORBIDDEN,
    "Drop-only inbox: uploads are allowed, browsing and downloads are disabled",
);

#[allow(clippy::too_many_arguments)]
pub async fn serve(
    root: PathBuf,
    listener: tokio::net::TcpListener,
    opts: Options,
    paused: Arc<AtomicBool>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let Options {
        token,
        fixed,
        write,
        drop_only,
        ask,
        desk,
        access,
        answers,
        ..
    } = opts;
    let local = listener.local_addr()?;
    let host = if local.port() == 80 {
        local.ip().to_string()
    } else {
        local.to_string()
    };
    let mode = match (drop_only, write) {
        (true, false) => "drop-only inbox",
        (true, true) => "drop-only inbox, read + write for device keys that allow it",
        (false, true) => "read + write",
        (false, false) => "read only",
    };
    let max_dl = opts.max_downloads.or_else(|| opts.once.then_some(1));
    let max_dl_notify = max_dl.map(|n| (n, Arc::new(tokio::sync::Notify::new())));
    let dir = cap_std::fs::Dir::open_ambient_dir(&root, cap_std::ambient_authority())
        .context("open the shared folder")?;
    let idle = std::env::var("JALANTOL_UPLOAD_IDLE_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(60);
    let _running = access.running(&host);
    let state = Arc::new(Share {
        log: access::Log::open(access.log_path()),
        access,
        refusals: Refusals::default(),
        offers: Offers::default(),
        asked: Default::default(),
        opened: Default::default(),
        limits: Default::default(),
        ask,
        desk,
        paused,
        cache: files::HashCache::for_share(&root),
        uid: crate::state::share_uid(&root),
        root,
        dir,
        token,
        write,
        drop_only,
        max_downloads: max_dl_notify.clone(),
        expires_at: opts.expires_at,
        downloads: Default::default(),
        uploads_done: Default::default(),
        bytes_sent: Default::default(),
        bytes_received: Default::default(),
        host,
        scans: Arc::new(Semaphore::new(1)),
        chunking: Arc::new(Semaphore::new(1)),
        hash_first: std::env::var("JALANTOL_HASH_FIRST_MAX")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(HASH_ON_DEMAND),
        hashing: Arc::new(Semaphore::new(HASHING_SLOTS)),
        pumps: Arc::new(Semaphore::new(PUMP_SLOTS)),
        archives: Arc::new(Semaphore::new(2)),
        uploads: Arc::new(Semaphore::new(UPLOAD_SLOTS as usize)),
        locks: LockMap::default(),
        chunks: Default::default(),
        media_tickets: Default::default(),
        guest_tickets: Default::default(),
        events: broadcast::channel(64).0,
        sse_slots: Arc::new(Semaphore::new(32)),
        shutdown: Arc::new(tokio::sync::Notify::new()),
        limiter: opts.rate_limit.map(|bps| Arc::new(RateLimiter::new(bps))),
        idle: Duration::from_secs(idle),
    });
    let key = match fixed {
        Some(source) => format!(
            "{source} (fingerprint {})",
            crate::keystore::fingerprint(&state.token)
        ),
        None => state.token.to_string(),
    };
    let cli_host = state.host.strip_suffix(":7433").unwrap_or(&state.host);
    let local_hint = if local.ip().is_loopback() {
        "\nLocal preview only — add --tailscale to share with other devices."
    } else {
        ""
    };
    let client_hint = if drop_only {
        format!("jalantol send {cli_host} <file>")
    } else {
        format!("jalantol ls {cli_host}  |  jalantol sync {cli_host} <folder>")
    };
    let mut extras = Vec::new();
    if let Some(n) = max_dl {
        if n == 1 {
            extras.push("stops after 1 download".to_owned());
        } else {
            extras.push(format!("stops after {n} downloads"));
        }
    }
    if let Some(exp) = opts.expires_at {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let rem = exp.saturating_sub(now);
        if rem > 0 {
            let label = if rem >= 3600 {
                let h = rem / 3600;
                let m = (rem % 3600).div_ceil(60);
                if m > 0 {
                    format!("{h}h {m}m")
                } else {
                    format!("{h}h")
                }
            } else if rem >= 60 {
                format!("{}m", rem.div_ceil(60))
            } else {
                format!("{rem}s")
            };
            extras.push(format!("stops in {label}"));
        }
    }
    if let Some(bps) = opts.rate_limit {
        extras.push(format!("limit {}/s", crate::client::size(bps)));
    }
    let mode_line = if extras.is_empty() {
        mode.to_owned()
    } else {
        format!("{mode} · {}", extras.join(" · "))
    };
    println!(
        "Jalantol  |  {mode_line}\nFolder: {}\nOpen: http://{}/\nAccess key: {key}\nClient: {client_hint}{local_hint}\nPress Ctrl+C to stop.",
        shown(&state.root),
        state.host,
    );
    if opts.qr {
        // The key only where a person sees it, never in a service's log.
        let share_url = if desk == Desk::Terminal {
            format!("http://{}/#k={}", state.host, &*state.token)
        } else {
            format!("http://{}/", state.host)
        };
        if let Some(code) = crate::qr::terminal(&share_url) {
            print!("\n{code}");
            if desk == Desk::Terminal {
                println!("The code holds the access key: show it only to people you trust.");
            }
            if local.ip().is_loopback() {
                println!(
                    "Note: 127.0.0.1 is local-only — add --tailscale to scan from your phone."
                );
            }
        } else {
            println!("QR code skipped: address is too long for a compact terminal QR.");
        }
    }
    let answering = answers.map(|mut answers| {
        let s = state.clone();
        tokio::spawn(async move {
            while let Some(line) = answers.recv().await {
                if let Some((verdict, id)) = line.trim().split_once(' ') {
                    decide(&s, id, verdict);
                }
            }
        })
    });
    if ask && desk == Desk::Terminal {
        let s = Arc::downgrade(&state);
        // Blocks on the terminal, so it has its own thread; it ends with the process.
        std::thread::spawn(move || {
            for line in io::stdin().lock().lines().map_while(Result::ok) {
                let Some(s) = s.upgrade() else { return };
                let next = |s: &Share| {
                    let mut asked = s.asked.lock().unwrap_or_else(PoisonError::into_inner);
                    asked.pop_front()
                };
                let Some(id) = next(&s) else { continue };
                let verdict = match line.trim().to_ascii_lowercase().as_str() {
                    "y" | "yes" => "accept",
                    "a" | "always" => "always",
                    _ => "decline",
                };
                decide(&s, &id, verdict);
            }
        });
    }
    // Remove staging files abandoned by a crash or a killed process, and
    // resumable uploads nobody came back for, at start and then hourly.
    let sweep = state.clone();
    let sweeper = tokio::spawn(async move {
        loop {
            let s = sweep.clone();
            let removed = spawn_blocking(move || {
                files::sweep_temps(
                    &files::Source::Confined(&s.dir),
                    &s.root,
                    Duration::from_secs(3600),
                    Duration::from_secs(10),
                )
            })
            .await
            .unwrap_or_default();
            if removed > 0 {
                eprintln!("Removed {removed} abandoned temporary files");
            }
            crate::runlog::keep_log_small();
            // What `sync --two-way --delete` moved here a month ago.
            let s = sweep.clone();
            let _ = spawn_blocking(move || {
                let _ = files::empty_trash_confined(&s.dir, files::TRASH_DAYS);
                files::HashCache::sweep_stale_caches(Duration::from_secs(60 * 86_400));
                s.cache.prune_missing(&files::Source::Confined(&s.dir));
                let _ = s.cache.save();
            })
            .await;
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
    let app = Router::new()
        .route(
            "/",
            get(async |h: HeaderMap| {
                web::asset(
                    &h,
                    "text/html; charset=utf-8",
                    include_str!("../web/index.html"),
                )
            }),
        )
        .route(
            "/app.js",
            get(async |h: HeaderMap| {
                web::asset(&h, "text/javascript", include_str!("../web/app.js"))
            }),
        )
        .route(
            "/hash-worker.js",
            get(async |h: HeaderMap| {
                web::asset(&h, "text/javascript", include_str!("../web/hash-worker.js"))
            }),
        )
        .route(
            "/lang.js",
            get(async |h: HeaderMap| {
                web::asset(&h, "text/javascript", include_str!("../web/drive/lang.js"))
            }),
        )
        .route(
            "/qr.js",
            get(async |h: HeaderMap| {
                web::asset(&h, "text/javascript", include_str!("../web/drive/qr.js"))
            }),
        )
        .route(
            "/style.css",
            get(async |h: HeaderMap| web::asset(&h, "text/css", include_str!("../web/style.css"))),
        )
        .route(
            "/tokens.css",
            get(async |h: HeaderMap| {
                web::asset(&h, "text/css", include_str!("../web/drive/tokens.css"))
            }),
        )
        .route(
            "/components.css",
            get(async |h: HeaderMap| {
                web::asset(&h, "text/css", include_str!("../web/drive/components.css"))
            }),
        )
        .route(
            "/favicon.svg",
            get(async |h: HeaderMap| {
                web::asset(&h, "image/svg+xml", include_str!("../web/favicon.svg"))
            }),
        )
        .route("/features", get(features))
        .route("/whoami", get(whoami))
        .route("/offer", get(offer_state).post(offer))
        .route("/batch", post(batch))
        .route("/stats", get(stats))
        .route("/events", get(share_events))
        .route("/ping", get(ping))
        .route("/list", get(list))
        .route("/file", get(download).put(upload).delete(trash))
        .route("/resume", get(resume))
        .route("/chunks", get(chunk_list))
        .route("/delta", post(delta))
        .route("/download", post(browser_download))
        .route("/archive", post(web::archive))
        .route("/media-ticket", post(issue_media_ticket))
        .route("/stream/{ticket}", get(stream_ticket))
        .route("/guest-link", post(issue_guest_link))
        .route("/guest-links", get(list_guest_links))
        .route("/files", post(small_files))
        .route("/guest-link/{ticket}", delete(revoke_guest_link))
        .route("/g/{ticket}", get(guest_download))
        .layer(web::compression())
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state.clone());
    let stop_events = state.shutdown.clone();
    let stop = async move {
        if let Some((limit, notify)) = max_dl_notify {
            tokio::select! {
                () = shutdown => {}
                () = notify.notified() => {
                    if limit == 1 {
                        eprintln!("One download completed (--once); stopping share.");
                    } else {
                        eprintln!("Reached download limit ({limit}); stopping share.");
                    }
                }
            }
        } else {
            shutdown.await;
        }
        stop_events.notify_waiters();
    };
    run(listener, app, stop).await;
    sweeper.abort();
    if let Some(answering) = answering {
        answering.abort();
    }
    let dl = state.downloads.load(Ordering::Relaxed);
    let ul = state.uploads_done.load(Ordering::Relaxed);
    let sent = state.bytes_sent.load(Ordering::Relaxed);
    let recv = state.bytes_received.load(Ordering::Relaxed);
    if dl > 0 || ul > 0 {
        eprintln!(
            "Session summary: {} ({} sent), {} ({} received).",
            crate::client::count(dl as usize, "download", "downloads"),
            crate::client::size(sent),
            crate::client::count(ul as usize, "upload", "uploads"),
            crate::client::size(recv),
        );
    }
    let _ = spawn_blocking(move || state.cache.save()).await;
    Ok(())
}

/// Connections one share keeps open in total and per address. A sync uses up to
/// 32, a browser about 6; without a limit one device could use up the host's
/// memory and threads before it ever shows a key.
const MAX_CONNECTIONS: usize = 512;
const MAX_PER_ADDRESS: usize = 128;

#[derive(Default)]
struct Connections(std::sync::Mutex<HashMap<IpAddr, usize>>);

/// One open connection, counted until it is dropped.
struct Slot(Arc<Connections>, IpAddr);

impl Connections {
    fn admit(open: &Arc<Self>, from: IpAddr) -> Option<Slot> {
        let mut each = open.0.lock().unwrap_or_else(PoisonError::into_inner);
        if each.values().sum::<usize>() >= MAX_CONNECTIONS {
            return None;
        }
        let count = each.entry(from).or_default();
        if *count >= MAX_PER_ADDRESS {
            return None;
        }
        *count += 1;
        Some(Slot(open.clone(), from))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut each = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = each.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                each.remove(&self.1);
            }
        }
    }
}

// Our own accept loop: axum::serve has no header read timeout (slowloris), and
// graceful shutdown must be bounded so a stalled transfer cannot hold it forever.
async fn run(
    listener: tokio::net::TcpListener,
    app: Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    use hyper_util::{
        rt::{TokioIo, TokioTimer},
        server::graceful::GracefulShutdown,
        service::TowerToHyperService,
    };
    let graceful = GracefulShutdown::new();
    let mut shutdown = std::pin::pin!(shutdown);
    let open = Arc::new(Connections::default());
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((tcp, from)) = accepted else {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                };
                // Over the limit: closed at once, before it costs any memory.
                let Some(slot) = Connections::admit(&open, from.ip()) else {
                    continue;
                };
                let _ = tcp.set_nodelay(true);
                let connection = hyper::server::conn::http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(Duration::from_secs(30))
                    .serve_connection(TokioIo::new(tcp), {
                        let app = TowerToHyperService::new(app.clone());
                        let from = From(from.ip());
                        hyper::service::service_fn(move |mut req| {
                            req.extensions_mut().insert(from);
                            hyper::service::Service::call(&app, req)
                        })
                    });
                let connection = graceful.watch(connection);
                tokio::spawn(async move {
                    let _slot = slot;
                    let _ = connection.await;
                });
            }
            () = &mut shutdown => break,
        }
    }
    drop(listener);
    eprintln!("Stopping: finishing open transfers…");
    if tokio::time::timeout(Duration::from_secs(10), graceful.shutdown())
        .await
        .is_err()
    {
        eprintln!("Open transfers did not finish in time and were cancelled");
    }
}

/// The address a request came from.
#[derive(Clone, Copy)]
struct From(IpAddr);

/// Says something to the owner. The desktop app reads these lines; a closed
/// pipe is no reason to stop sharing.
fn tell(line: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// Checks a key and says what it may do from `ip`.
fn authorize(s: &Share, key: &str, ip: IpAddr) -> Result<Caller, Failure> {
    let own = match (s.drop_only, s.write) {
        (true, _) => Role::Drop,
        (false, true) => Role::Write,
        (false, false) => Role::Read,
    };
    let caller = if s.token.is(key) {
        Caller {
            name: String::new(),
            role: own,
            ip,
            path: None,
            left: None,
        }
    } else if let Some(grant) = s.access.find(key, ip) {
        Caller {
            // A share stays read-only until it is started to take files,
            // whatever keys exist.
            role: match grant.role {
                Role::Write if s.write => Role::Write,
                Role::Drop if s.write || s.drop_only => Role::Drop,
                Role::Drop => return Err(READ_ONLY),
                _ => Role::Read,
            },
            left: grant.left(),
            name: grant.name,
            ip,
            path: grant.path,
        }
    } else {
        if s.refusals.count(ip) {
            let desk = s.desk;
            s.note(ip, "", "refused", "", None);
            // Asking Tailscale for the name may take a moment.
            tokio::task::spawn_blocking(move || {
                let text = format!(
                    "{} ({ip}) tried several wrong access keys",
                    devices::name_of(ip)
                );
                if desk == Desk::App {
                    tell(&format!("Alert: {text}"));
                }
                eprintln!("Warning: {text}");
            });
        }
        return Err(DENIED);
    };
    let mut opened = s.opened.lock().unwrap_or_else(PoisonError::into_inner);
    opened.retain(|_, at| at.elapsed() < Duration::from_secs(600));
    if opened
        .insert((ip, caller.name.clone()), Instant::now())
        .is_none()
    {
        s.note(ip, &caller.name, "open", "", None);
    }
    Ok(caller)
}

impl Share {
    fn note(&self, ip: IpAddr, key: &str, what: &str, path: &str, bytes: Option<u64>) {
        self.log.write(
            ip,
            Event {
                at: access::now(),
                what: what.into(),
                key: key.into(),
                path: path.into(),
                bytes,
                ..Event::default()
            },
        );
    }

    /// Tells the owner that somebody downloaded a file through a link.
    fn link_used(&self, caller: &Caller, path: &str) {
        if caller.path.is_none() && caller.name != GUEST {
            return;
        }
        let from = || devices::name_of(caller.ip);
        match self.desk {
            Desk::App => {
                let left = self.access.left(&caller.name);
                let note = serde_json::json!({"from": from(), "path": path, "left": left});
                tell(&format!("Link used: {note}"));
            }
            Desk::Terminal => tell(&format!("{} downloaded {path} with a link", from())),
            Desk::None => {}
        }
    }

    /// Says that a download was counted, and ends a share that reached its limit.
    fn downloaded(&self, downloads: u64, bytes_sent: u64) {
        notify_event(
            self,
            serde_json::json!({
                "kind": "download",
                "downloads": downloads,
                "bytes_sent": bytes_sent,
            }),
        );
        if let Some((limit, notify)) = &self.max_downloads
            && downloads >= *limit
        {
            notify.notify_one();
        }
    }

    fn arrived(&self, caller: &Caller, path: &str, bytes: u64) {
        self.note(caller.ip, &caller.name, "upload", path, Some(bytes));
        let uploads = self.uploads_done.fetch_add(1, Ordering::Relaxed) + 1;
        let received = self.bytes_received.fetch_add(bytes, Ordering::Relaxed) + bytes;
        notify_event(
            self,
            serde_json::json!({
                "kind": "upload",
                "path": path,
                "size": bytes,
                "uploads": uploads,
                "bytes_received": received,
            }),
        );
        if caller.role == Role::Drop {
            files::mark_received(&self.root.join(path));
            if self.desk == Desk::App {
                let (ip, path) = (caller.ip, path.to_owned());
                spawn_blocking(move || {
                    let from = devices::name_of(ip);
                    let note = serde_json::json!({"from": from, "path": path, "bytes": bytes});
                    tell(&format!("Received: {note}"));
                });
            }
        }
    }
}

/// Why a key is refused what it asked for.
fn refusal(caller: &Caller) -> Failure {
    match (caller.role, caller.name.is_empty()) {
        (Role::Drop, true) => DROP_ONLY,
        (Role::Drop, false) => SEND_ONLY,
        (_, true) => READ_ONLY,
        (_, false) => READ_KEY,
    }
}

/// What each kind of key may ask for. Anything not named here is refused, so a
/// new route stays closed to device keys and links until it gets a rule.
fn permitted(caller: &Caller, method: &Method, path: &str) -> Result<(), Failure> {
    let get = matches!(*method, Method::GET | Method::HEAD);
    if get && matches!(path, "/features" | "/whoami" | "/ping") {
        return Ok(());
    }
    if caller.path.is_some() {
        // The file itself is checked where it is opened.
        return if method == Method::GET && path == "/file" {
            Ok(())
        } else {
            Err(ONE_FILE)
        };
    }
    let own = caller.name.is_empty();
    // A guest link works without a key, so it would outlive the device key
    // that made it: only the share's own key may.
    if path.starts_with("/guest-link") {
        return match (caller.role, own) {
            (Role::Drop, _) => Err(refusal(caller)),
            (_, true) => Ok(()),
            (_, false) => Err(OWN_KEY),
        };
    }
    let adds = matches!(path, "/offer" | "/batch" | "/resume")
        || (path == "/file" && method == Method::PUT);
    // Answered without names for keys that only send.
    let watches = get && matches!(path, "/list" | "/stats" | "/events");
    let reads = get && matches!(path, "/file" | "/chunks")
        || method == Method::POST && matches!(path, "/media-ticket" | "/files");
    let changes =
        method == Method::POST && path == "/delta" || method == Method::DELETE && path == "/file";
    let allowed = match caller.role {
        Role::Write => own || adds || watches || reads || changes,
        Role::Read => watches || reads,
        Role::Drop => watches || adds,
    };
    if allowed {
        Ok(())
    } else {
        Err(refusal(caller))
    }
}

async fn guard(State(s): State<Shared>, mut req: Request, next: Next) -> Result<Response, Failure> {
    if s.paused.load(Ordering::Acquire) {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "Sharing paused on the host",
        ));
    }
    let headers = req.headers();
    if headers
        .get(header::HOST)
        .is_none_or(|v| v != s.host.as_str())
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "Use the address printed by Jalantol",
        ));
    }
    if !req.uri().path().starts_with("/stream/")
        && !req.uri().path().starts_with("/g/")
        && !matches!(
            req.uri().path(),
            "/" | "/app.js"
                | "/hash-worker.js"
                | "/lang.js"
                | "/qr.js"
                | "/style.css"
                | "/tokens.css"
                | "/components.css"
                | "/favicon.svg"
                | "/download"
                | "/archive"
        )
    {
        let From(ip) = *req.extensions().get().ok_or(DENIED)?;
        let key = bearer(headers).ok_or(DENIED)?;
        let caller = authorize(&s, key, ip)?;
        permitted(&caller, req.method(), req.uri().path())?;
        // Someone with the key uses the share: on battery, the computer
        // stays awake a while. Loading the page alone does not count.
        crate::awake::touch();
        req.extensions_mut().insert(caller);
    }
    let mut response = next.run(req).await;
    let h = response.headers_mut();
    if let Some((limit, _)) = &s.max_downloads {
        // Lets a program tell the planned end of this share from a failure.
        let used = s.downloads.load(Ordering::Relaxed) + s.limits.running();
        let left = format!("{}/{limit}", limit.saturating_sub(used));
        h.insert("x-jalantol-downloads", left.parse().unwrap());
    }
    // Assets set their own revalidation policy; everything else is private.
    h.entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'self'; img-src 'self' blob:; frame-src 'self' blob:; media-src 'self' blob:; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'self'"
            .parse()
            .unwrap(),
    );
    h.insert("x-jalantol-features", HeaderValue::from_static(FEATURES));
    Ok(response)
}

/// What the key in use may do, so a page or program can show only that.
async fn whoami(
    State(s): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Json<serde_json::Value> {
    let folder = files::Source::Confined(&s.dir).folder_name(&s.root);
    let size = caller
        .path
        .as_ref()
        .and_then(|p| s.dir.symlink_metadata(p).ok())
        .map(|m| m.len());
    Json(serde_json::json!({
        "role": caller.role,
        "folder": folder,
        "ask": s.ask && caller.role == Role::Drop && !s.access.trusts(caller.ip),
        "path": caller.path,
        "size": size,
        "once": caller.left == Some(1),
        "left": caller.left,
    }))
}

#[derive(Serialize)]
struct Offered {
    id: String,
    state: Answer,
}

/// A device says what it wants to send. An inbox that asks shows this to its
/// owner; everyone else is accepted at once.
async fn offer(
    State(s): State<Shared>,
    Extension(caller): Extension<Caller>,
    Json(mut want): Json<Proposal>,
) -> Result<Json<Offered>, Failure> {
    let ip = caller.ip;
    let device = blocking(move || Ok(devices::name_of(ip))).await?;
    let ask = s.ask && caller.role == Role::Drop && !s.access.trusts(ip);
    let id = s.offers.make(ip, &device, &want, !ask).map_err(|_| BUSY)?;
    if ask {
        // Shown to a person: short, and free of control characters.
        want.names.truncate(5);
        for name in &mut want.names {
            *name = name.chars().filter(|c| !c.is_control()).take(80).collect();
        }
        s.note(
            ip,
            &caller.name,
            "offer",
            &want.names.join(", "),
            Some(want.bytes),
        );
        match s.desk {
            Desk::App => tell(&format!(
                "Offer: {}",
                serde_json::json!({"id": id, "from": device, "address": ip,
                    "files": want.files, "bytes": want.bytes, "names": want.names})
            )),
            _ => {
                s.asked
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push_back(id.clone());
                tell(&format!(
                    "{device} wants to send {} file(s), {}: {}\nAccept? [y]es, [a]lways from this device, [N]o",
                    want.files,
                    crate::client::size(want.bytes),
                    want.names.join(", ")
                ));
            }
        }
    }
    let state = s.offers.state(&id, ip);
    Ok(Json(Offered { id, state }))
}

/// Waits up to 20 s for the owner's answer; the sender asks again after that.
async fn offer_state(
    State(s): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(q): Query<Params>,
) -> Json<Offered> {
    let id = q.offer.unwrap_or_default();
    for _ in 0..80 {
        if s.offers.state(&id, caller.ip) != Answer::Waiting {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let state = s.offers.state(&id, caller.ip);
    Json(Offered { id, state })
}

/// Applies the owner's answer to an offer.
fn decide(s: &Share, id: &str, verdict: &str) {
    let Some(device) = s.offers.asker(id) else {
        return;
    };
    let (ip, yes) = (device.address, matches!(verdict, "accept" | "always"));
    // Remembered before the sender hears yes, so its first file is not refused.
    if verdict == "always"
        && let Err(e) = s.access.trust(device)
    {
        eprintln!("Could not remember this device: {e:#}");
    }
    if s.offers.answer(id, yes) {
        s.note(ip, "", if yes { "accepted" } else { "declined" }, "", None);
    }
}

/// An accepted offer's allowance for one file, given back unless it arrives.
struct Paid<'a>(Option<(&'a Offers, String, u64)>);
impl Paid<'_> {
    fn arrived(mut self) {
        self.0.take();
    }
}
impl Drop for Paid<'_> {
    fn drop(&mut self) {
        if let Some((offers, id, bytes)) = self.0.take() {
            offers.refund(&id, bytes);
        }
    }
}

fn toll<'a>(
    s: &'a Share,
    caller: &Caller,
    offer: Option<&str>,
    bytes: u64,
) -> Result<Paid<'a>, Failure> {
    if !s.ask || caller.role != Role::Drop || s.access.trusts(caller.ip) {
        return Ok(Paid(None));
    }
    let id = offer.ok_or(ASK_FIRST)?;
    if !s.offers.spend(id, caller.ip, bytes) {
        return Err(ASK_FIRST);
    }
    Ok(Paid(Some((&s.offers, id.to_owned(), bytes))))
}

fn bearer(h: &HeaderMap) -> Option<&str> {
    h.get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Params {
    path: String,
    recursive: bool,
    tree: bool,
    hash: Option<String>,
    old: Option<String>,
    size: Option<u64>,
    offset: Option<u64>,
    /// Names an upload whose hash is only known once it was sent: the body ends
    /// with it, so neither side reads the file an extra time.
    stream: Option<String>,
    /// Keep both files when the name is taken.
    keep: bool,
    offer: Option<String>,
    /// Browser listings: page size, name filter, order and subfolder search.
    limit: Option<usize>,
    q: String,
    sort: String,
    deep: bool,
    /// Throughput probe payload size for `GET /ping?bytes=N` (capped at 4 MiB).
    bytes: Option<usize>,
    /// Inline preview flag for `GET /g/{ticket}?inline=1` (or `true`).
    inline: Option<String>,
    /// Bypass server HashCache to re-hash files from disk (used by `jalantol verify`).
    fresh: bool,
    /// When `false`, skip computing SHA-256 digests on recursive listings (`jalantol ls -r`).
    hashes: Option<bool>,
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Failure> + Send + 'static,
) -> Result<T, Failure> {
    spawn_blocking(work).await.map_err(|_| IO_ERROR)?
}

#[derive(Serialize)]
struct Features {
    features: Vec<&'static str>,
}

async fn features() -> Json<Features> {
    Json(Features {
        features: FEATURES.split(',').collect(),
    })
}

async fn stats(State(s): State<Shared>) -> Json<serde_json::Value> {
    let dl = s.downloads.load(Ordering::Relaxed);
    Json(serde_json::json!({
        "downloads": dl,
        "uploads": s.uploads_done.load(Ordering::Relaxed),
        "bytes_sent": s.bytes_sent.load(Ordering::Relaxed),
        "bytes_received": s.bytes_received.load(Ordering::Relaxed),
        "expires_at": s.expires_at,
        "once": s.max_downloads.as_ref().is_some_and(|(n, _)| *n == 1),
        "max_downloads": s.max_downloads.as_ref().map(|(n, _)| *n),
        "downloads_remaining": s.max_downloads.as_ref().map(|(n, _)| n.saturating_sub(dl)),
    }))
}

const PING_MAX_BYTES: usize = 4 * 1024 * 1024;
static ZERO_CHUNK: [u8; 65_536] = [0u8; 65_536];

/// Authenticated latency and throughput probe (zero disk I/O, zero heap alloc).
async fn ping(Query(q): Query<Params>) -> Response {
    let total = q.bytes.unwrap_or(0).min(PING_MAX_BYTES);
    if total == 0 {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_LENGTH, 0)
            .body(Body::empty())
            .unwrap();
    }
    let full = total / ZERO_CHUNK.len();
    let rem = total % ZERO_CHUNK.len();
    let stream = tokio_stream::iter(
        (0..full)
            .map(|_| Ok::<Bytes, io::Error>(Bytes::from_static(&ZERO_CHUNK)))
            .chain(
                (rem > 0).then(|| Ok::<Bytes, io::Error>(Bytes::from_static(&ZERO_CHUNK[..rem]))),
            ),
    );
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, total)
        .body(Body::from_stream(stream))
        .unwrap()
}

/// An event without the name of the file, for keys that only send.
fn nameless(payload: &str) -> String {
    let mut event: serde_json::Value = serde_json::from_str(payload).unwrap_or_default();
    if let Some(path) = event.get_mut("path") {
        *path = "".into();
    }
    event.to_string()
}

/// Authenticated Server-Sent Events stream for live folder & stats updates.
async fn share_events(
    State(s): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Result<Response, Failure> {
    let permit = s.sse_slots.clone().try_acquire_owned().map_err(|_| BUSY)?;
    let mut rx = s.events.subscribe();
    let shutdown = s.shutdown.clone();
    let (tx, stream_rx) = tokio::sync::mpsc::channel::<io::Result<Bytes>>(16);
    tokio::spawn(async move {
        let _permit = permit;
        if tx
            .try_send(Ok(Bytes::from_static(b": connected\n\n")))
            .is_err()
        {
            return;
        }
        let mut ping = tokio::time::interval(Duration::from_secs(25));
        ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ping.tick().await;
        loop {
            tokio::select! {
                () = tx.closed() => break,
                () = shutdown.notified() => break,
                _ = ping.tick() => {
                    if tx.try_send(Ok(Bytes::from_static(b": ping\n\n"))).is_err() {
                        break;
                    }
                }
                msg = rx.recv() => match msg {
                    Ok(payload) => {
                        // A key turned off meanwhile hears nothing more.
                        if !s.access.holds(&caller.name) {
                            break;
                        }
                        let payload = if caller.role == Role::Drop {
                            nameless(&payload)
                        } else {
                            payload
                        };
                        let frame = format!("data: {payload}\n\n");
                        if tx.try_send(Ok(Bytes::from(frame))).is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if tx
                            .try_send(Ok(Bytes::from_static(b"data: {\"kind\":\"refresh\"}\n\n")))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    });
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache, no-store")
        .body(Body::from_stream(
            tokio_stream::wrappers::ReceiverStream::new(stream_rx),
        ))
        .unwrap())
}

/// A folder that is gone answers 404, so the page can fall back to its parent;
/// anything else (outside the share, unreadable, a file) stays 400.
fn listing_failure(e: &anyhow::Error) -> Failure {
    let gone = e.chain().any(|c| {
        c.downcast_ref::<io::Error>()
            .is_some_and(|e| e.kind() == io::ErrorKind::NotFound)
    });
    if gone { NO_FOLDER } else { INVALID }
}

async fn list(
    State(s): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(q): Query<Params>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    if caller.role == Role::Drop {
        let folder = files::Source::Confined(&s.dir).folder_name(&s.root);
        return Ok(Json(web::Page::drop_only_inbox(
            folder,
            s.expires_at,
            s.max_downloads.as_ref().is_some_and(|(n, _)| *n == 1),
        ))
        .into_response());
    }
    let paged = q.limit.is_some() && !q.recursive && !q.tree;
    let heavy = q.recursive || q.tree || (paged && q.deep);
    let permit = if heavy {
        Some(
            s.scans
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| IO_ERROR)?,
        )
    } else {
        None
    };
    let write = caller.role == Role::Write;
    let page = blocking(move || {
        let _permit = permit;
        if paged {
            return web::page(&s, &q, write);
        }
        let source = files::Source::Confined(&s.dir);
        let cache = (!q.fresh).then_some(&s.cache);
        let listing = if q.tree {
            files::tree(&source, &s.root, &q.path, write, cache)
        } else if q.hashes == Some(false) {
            files::list_from_unhashed(&source, &s.root, &q.path, q.recursive, write)
        } else {
            files::list_from(&source, &s.root, &q.path, q.recursive, write, cache)
        };
        if !q.fresh && heavy && q.path.is_empty() && q.hashes != Some(false) {
            let _ = s.cache.save();
        }
        listing
            .map(|mut listing| {
                listing.share_uid = s.uid.clone();
                web::Page::all(listing)
            })
            .map_err(|e| listing_failure(&e))
    })
    .await?;
    if paged {
        let tag = page.etag();
        let fresh = headers
            .get(header::IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.split(',').any(|c| c.trim() == tag));
        if fresh {
            return Ok(Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::ETAG, tag)
                .header(header::CACHE_CONTROL, "private, no-cache")
                .body(Body::empty())
                .unwrap());
        }
        let mut resp = Json(page).into_response();
        if let Ok(hv) = HeaderValue::from_str(&tag) {
            resp.headers_mut().insert(header::ETAG, hv);
        }
        resp.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-cache"),
        );
        return Ok(resp);
    }
    Ok(Json(page).into_response())
}

// A form lets the browser stream directly to disk without putting credentials in URLs.
#[derive(Deserialize)]
struct Download {
    key: String,
    path: String,
}

async fn browser_download(
    State(s): State<Shared>,
    Extension(From(ip)): Extension<From>,
    Form(body): Form<Download>,
) -> Result<Response, Failure> {
    let key = Secret::from(body.key);
    let caller = authorize(&s, &key, ip)?;
    if caller.role == Role::Drop {
        return Err(SEND_ONLY);
    }
    crate::awake::touch();
    // Skip blocking up-to-1 GiB on-demand SHA-256 for browser form downloads
    // (still serves cached digest headers when already known) for instant TTFB.
    stream_inner(
        s,
        caller,
        body.path,
        HeaderMap::new(),
        false,
        None,
        false,
        Count::Download,
        None,
    )
    .await
}

/// Safe inline media MIME type by extension (never returns HTML or JS).
fn media_mime(path: &str) -> &'static str {
    let ext = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "ogg" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "aac" => "audio/aac",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

#[derive(Deserialize)]
struct MediaTicketRequest {
    path: String,
}

/// Issues a short-lived, single-file, path-bound stream ticket for native `<audio>`/`<video>`/`<img>` Range playback.
async fn issue_media_ticket(
    State(s): State<Shared>,
    Extension(caller): Extension<Caller>,
    Json(body): Json<MediaTicketRequest>,
) -> Result<Json<serde_json::Value>, Failure> {
    let share = s.clone();
    let path = body.path;
    let verified_path = blocking(move || {
        open(&share, &path)?;
        Ok(path)
    })
    .await?;
    let mut raw = [0u8; 24];
    getrandom::fill(&mut raw).map_err(|_| IO_ERROR)?;
    let ticket = hex::encode(raw);
    let mime = media_mime(&verified_path);
    let now = SystemTime::now();
    {
        let mut map = s
            .media_tickets
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        map.retain(|_, v| v.expires_at > now);
        if map.len() >= MEDIA_TICKET_CAP
            && let Some(oldest) = map
                .iter()
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone())
        {
            map.remove(&oldest);
        }
        map.insert(
            ticket.clone(),
            MediaTicket {
                caller,
                path: verified_path,
                expires_at: now + MEDIA_TICKET_TTL,
                max_expires_at: now + MEDIA_TICKET_MAX_LIFE,
                last_used: Instant::now(),
            },
        );
    }
    Ok(Json(serde_json::json!({
        "ticket": ticket,
        "mime": mime,
        "ttl_secs": MEDIA_TICKET_TTL.as_secs(),
    })))
}

async fn stream_ticket(
    State(s): State<Shared>,
    AxumPath(ticket): AxumPath<String>,
    method: axum::http::Method,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    if ticket.len() != 48 || !ticket.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(DENIED);
    }
    let (caller, path) = {
        let now = SystemTime::now();
        let mut map = s
            .media_tickets
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match map.get_mut(&ticket) {
            Some(entry) if entry.expires_at > now && entry.max_expires_at > now => {
                entry.last_used = Instant::now();
                entry.expires_at = (now + MEDIA_TICKET_TTL).min(entry.max_expires_at);
                (entry.caller.clone(), entry.path.clone())
            }
            Some(_) => {
                map.remove(&ticket);
                return Err(DENIED);
            }
            None => return Err(DENIED),
        }
    };
    // Checked outside the lock: it may read the access list from disk.
    if !s.access.holds(&caller.name) {
        s.media_tickets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&ticket);
        return Err(DENIED);
    }
    crate::awake::touch();
    let mime = media_mime(&path);
    stream_inner(
        s,
        caller,
        path,
        headers,
        method == axum::http::Method::HEAD,
        Some(mime),
        false,
        Count::Preview,
        None,
    )
    .await
}

#[derive(Deserialize)]
struct GuestLinkRequest {
    path: String,
    ttl_secs: Option<u64>,
    max_downloads: Option<u32>,
}

/// Issues a short-lived, single-file, read-only guest link (`/g/{ticket}`) so a
/// recipient can download one file without receiving the folder's access key.
async fn issue_guest_link(
    State(s): State<Shared>,
    Json(body): Json<GuestLinkRequest>,
) -> Result<Json<serde_json::Value>, Failure> {
    let ttl_secs = body
        .ttl_secs
        .unwrap_or(GUEST_TICKET_DEFAULT_SECS)
        .clamp(GUEST_TICKET_MIN_SECS, GUEST_TICKET_MAX_SECS);
    let max_downloads = body.max_downloads.filter(|&n| n > 0);
    let share = s.clone();
    let path = body.path;
    let verified_path = blocking(move || {
        open(&share, &path)?;
        Ok(path)
    })
    .await?;
    let mut raw = [0u8; 24];
    getrandom::fill(&mut raw).map_err(|_| IO_ERROR)?;
    let ticket = hex::encode(raw);
    let now = SystemTime::now();
    {
        let mut map = s
            .guest_tickets
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        map.retain(|_, v| v.is_alive(now));
        if map.len() >= GUEST_TICKET_CAP
            && let Some(oldest) = map
                .iter()
                .min_by_key(|(_, v)| (usize::from(!v.is_exhausted()), v.expires_at))
                .map(|(k, _)| k.clone())
        {
            map.remove(&oldest);
        }
        map.insert(
            ticket.clone(),
            GuestTicket {
                path: verified_path.clone(),
                expires_at: now + Duration::from_secs(ttl_secs),
                max_downloads,
                downloads: 0,
                running: 0,
                last_download: None,
                finished_at: None,
                last_ip: None,
            },
        );
    }
    Ok(Json(serde_json::json!({
        "ticket": ticket,
        "path": verified_path,
        "ttl_secs": ttl_secs,
        "max_downloads": max_downloads,
        "url": format!("/g/{ticket}"),
    })))
}

async fn list_guest_links(State(s): State<Shared>) -> Json<serde_json::Value> {
    let now = SystemTime::now();
    let mut map = s
        .guest_tickets
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    map.retain(|_, v| v.is_alive(now));
    let items: Vec<serde_json::Value> = map
        .iter()
        .filter(|(_, v)| !v.is_exhausted())
        .map(|(ticket, v)| {
            serde_json::json!({
                "ticket": ticket,
                "path": v.path,
                "expires_in_secs": v.expires_at.duration_since(now).unwrap_or_default().as_secs(),
                "downloads": v.downloads,
                "max_downloads": v.max_downloads,
                "url": format!("/g/{ticket}"),
            })
        })
        .collect();
    Json(serde_json::json!({ "links": items }))
}

async fn revoke_guest_link(
    State(s): State<Shared>,
    AxumPath(ticket): AxumPath<String>,
) -> StatusCode {
    let removed = s
        .guest_tickets
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&ticket)
        .is_some();
    if removed {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

/// Classifies a `Range` header for guest download accounting:
/// `(is_tiny_probe, is_continuation)` where `bytes=0-0` / `bytes=0-1` are
/// Safari/PDF metadata probes and `bytes=N-...` (`N > 0`) are range resumes.
fn classify_guest_range(headers: &HeaderMap) -> (bool, bool) {
    let Some(raw) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) else {
        return (false, false);
    };
    let Some(spec) = raw.trim().strip_prefix("bytes=") else {
        return (false, false);
    };
    if spec.contains(',') {
        return (false, false);
    }
    let Some((start_s, end_s)) = spec.trim().split_once('-') else {
        return (false, false);
    };
    let Ok(start) = start_s.trim().parse::<u64>() else {
        return (false, false);
    };
    if start > 0 {
        return (false, true);
    }
    let tiny = end_s.trim().parse::<u64>().is_ok_and(|end| end <= 1);
    (tiny, false)
}

async fn guest_download(
    State(s): State<Shared>,
    AxumPath(ticket): AxumPath<String>,
    Extension(From(ip)): Extension<From>,
    Query(q): Query<Params>,
    method: axum::http::Method,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    if ticket.len() != 48 || !ticket.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(DENIED);
    }
    let is_head = method == axum::http::Method::HEAD;
    let (is_tiny_probe, is_continuation) = classify_guest_range(&headers);
    let (path, run) = {
        let mut map = s
            .guest_tickets
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(entry) = map.get_mut(&ticket) else {
            return Err(LINK_GONE);
        };
        if entry.expires_at <= SystemTime::now() {
            map.remove(&ticket);
            return Err(LINK_GONE);
        }
        let recent = |t: Option<Instant>| t.is_some_and(|t| t.elapsed() < GUEST_CONT_GRACE);
        let same_device = entry.last_ip == Some(ip);
        // The rest of a download that already counted, such as the pieces
        // a PDF viewer asks for: it never counts again.
        let after_whole = is_continuation && same_device && recent(entry.finished_at);
        if entry.is_exhausted() && !after_whole {
            if !recent(entry.last_download) {
                map.remove(&ticket);
            }
            return Err(LINK_GONE);
        }
        let counts = !is_head && !is_tiny_probe && !after_whole;
        if counts {
            // Somebody else may not start while the last place is taken; the
            // same device may, since a broken download is often still open.
            let taken = entry.downloads.saturating_add(entry.running);
            if entry.max_downloads.is_some_and(|max| taken >= max)
                && !(same_device && recent(entry.last_download))
            {
                return Err(LINK_IN_USE);
            }
            entry.running = entry.running.saturating_add(1);
            entry.last_download = Some(Instant::now());
            entry.last_ip = Some(ip);
        }
        let run = counts.then(|| GuestRun {
            share: s.clone(),
            ticket: ticket.clone(),
            open: true,
        });
        (entry.path.clone(), run)
    };
    crate::awake::touch();
    let inline = q
        .inline
        .as_deref()
        .is_some_and(|v| matches!(v, "1" | "true" | "yes"))
        .then(|| media_mime(&path))
        .filter(|&m| m != "application/octet-stream");
    // Guest link access always counts as a real download (never bypasses --once),
    // except HEAD / tiny probe / the rest of a download that already counted.
    let caller = Caller {
        name: GUEST.into(),
        role: Role::Read,
        ip,
        path: None,
        left: None,
    };
    let count = if run.is_some() {
        Count::Download
    } else {
        Count::Again
    };
    stream_inner(s, caller, path, headers, is_head, inline, false, count, run).await
}

async fn download(
    State(s): State<Shared>,
    Extension(caller): Extension<Caller>,
    method: Method,
    Query(q): Query<Params>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    stream(s, caller, q.path, headers, method == Method::HEAD).await
}

/// Open a file below the share through the directory capability.
fn open(s: &Share, rel: &str) -> Result<(std::fs::File, Stamp), Failure> {
    files::resolve(&s.root, rel).map_err(|_| INVALID)?;
    const FOLDER: Failure = (
        StatusCode::BAD_REQUEST,
        "Path is a folder; use `jalantol sync` to download folders",
    );
    let file = match s.dir.open(rel) {
        Ok(file) => file.into_std(),
        // Windows does not open a folder like a file.
        Err(_) if s.dir.symlink_metadata(rel).is_ok_and(|m| m.is_dir()) => return Err(FOLDER),
        Err(_) => return Err(MISSING),
    };
    let m = file.metadata().map_err(|_| IO_ERROR)?;
    if m.is_dir() {
        return Err(FOLDER);
    }
    if !m.is_file() {
        return Err(INVALID);
    }
    Ok((file, Stamp::of(&m)))
}

/// Hash a file below the share through the capability, reusing the cache.
fn hashed(s: &Share, rel: &str) -> Result<(String, Stamp), Failure> {
    files::resolve(&s.root, rel).map_err(|_| INVALID)?;
    let source = files::Source::Confined(&s.dir);
    let stamp = Stamp::of(&s.dir.symlink_metadata(rel).map_err(|_| CONFLICT)?);
    if let Some(hash) = s.cache.get(rel, &stamp) {
        return Ok((hash, stamp));
    }
    let (hash, stamp) = source.hash_stable(&s.root, rel).map_err(|_| CONFLICT)?;
    s.cache.put(rel, stamp, hash.clone());
    Ok((hash, stamp))
}

fn digest(s: &Share, rel: &str, file: &mut std::fs::File, stamp: &Stamp) -> Option<String> {
    if let Some(hash) = s.cache.get(rel, stamp) {
        return Some(hash);
    }
    if stamp.size > s.hash_first {
        return None;
    }
    let hash = files::hash_file(file).ok()?;
    file.seek(SeekFrom::Start(0)).ok()?;
    let after = Stamp::of(&file.metadata().ok()?);
    (after == *stamp).then(|| {
        s.cache.put(rel, *stamp, hash.clone());
        hash
    })
}

#[derive(Debug, PartialEq)]
enum Want {
    Full,
    Part(u64, u64),
    Unsatisfiable,
}

/// `etag` and `modified` are the validators this response carries; a range
/// is only sent when `If-Range` names one of them.
fn wanted(headers: &HeaderMap, len: u64, etag: Option<&str>, modified: Option<&str>) -> Want {
    let Some(range) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) else {
        return Want::Full;
    };
    if let Some(validator) = headers.get(header::IF_RANGE)
        && etag.is_none_or(|e| validator != e)
        && modified.is_none_or(|m| validator != m)
    {
        return Want::Full;
    }
    let Some((a, b)) = range
        .strip_prefix("bytes=")
        .filter(|r| !r.contains(','))
        .and_then(|r| r.trim().split_once('-'))
    else {
        return Want::Full;
    };
    if len == 0 {
        return Want::Unsatisfiable;
    }
    match (a.trim().parse::<u64>(), b.trim()) {
        (Err(_), suffix) if a.trim().is_empty() => match suffix.parse::<u64>() {
            Ok(0) => Want::Unsatisfiable,
            Ok(n) => Want::Part(len.saturating_sub(n), len - 1),
            Err(_) => Want::Full,
        },
        (Ok(start), "") if start < len => Want::Part(start, len - 1),
        (Ok(start), end) => match end.parse::<u64>() {
            Ok(end) if start < len && start <= end => Want::Part(start, end.min(len - 1)),
            Ok(_) => Want::Unsatisfiable,
            Err(_) if end.is_empty() => Want::Unsatisfiable,
            Err(_) => Want::Full,
        },
        _ => Want::Full,
    }
}

/// The HTTP date of a file's last change, once that is over a second ago.
fn last_modified(stamp: &Stamp) -> Option<String> {
    let secs = stamp.mtime.div_euclid(1_000_000_000);
    let when = chrono::DateTime::from_timestamp(secs, 0)?;
    (stamp.mtime > 0 && chrono::Utc::now().timestamp() > secs + 1)
        .then(|| when.format("%a, %d %b %Y %H:%M:%S GMT").to_string())
}

fn matches(headers: &HeaderMap, etag: Option<&str>) -> bool {
    let Some(value) = headers.get(header::IF_MATCH).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    value.trim() == "*"
        || etag.is_some_and(|etag| value.split(',').any(|candidate| candidate.trim() == etag))
}

/// Feed `count` bytes from `start` to `send`. The final buffer is only released
/// after re-checking that the file did not change while it was read, so a torn
/// read ends in an error instead of a complete-looking body. Returns `(completed, sent_bytes)`.
#[cfg(test)]
fn pump(
    file: std::fs::File,
    start: u64,
    count: u64,
    stamp: Stamp,
    send: impl FnMut(io::Result<Bytes>) -> bool,
) -> (bool, u64) {
    pump_limited(file, start, count, stamp, None, None, send)
}

/// `whole` gets the SHA-256 of a complete file sent this way, before its final
/// buffer goes out: a client that has every byte can then ask for it.
fn pump_limited(
    mut file: std::fs::File,
    start: u64,
    count: u64,
    stamp: Stamp,
    limiter: Option<&RateLimiter>,
    whole: Option<&dyn Fn(String)>,
    mut send: impl FnMut(io::Result<Bytes>) -> bool,
) -> (bool, u64) {
    if let Err(e) = file.seek(SeekFrom::Start(start)) {
        send(Err(e));
        return (false, 0);
    }
    let mut left = count;
    let mut sent = 0u64;
    let mut held: Option<Bytes> = None;
    let mut hash = whole.map(|_| Sha256::new());
    // Read directly into an owned Vec per chunk and transfer ownership into Bytes
    // without zero-filling or an intermediate 512 KiB copy_from_slice memcpy.
    let chunk_cap = if count >= 4 * 1024 * 1024 {
        512 * 1024
    } else {
        256 * 1024
    };
    while left > 0 {
        let want = left.min(chunk_cap) as usize;
        // +32 spare capacity avoids `default_read_to_end` reserving & doubling the
        // 512 KiB Vec right before observing EOF on `Take`.
        let mut chunk = Vec::with_capacity(want + 32);
        match Read::by_ref(&mut file)
            .take(want as u64)
            .read_to_end(&mut chunk)
        {
            Ok(0) => {
                send(Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "file shrank during download",
                )));
                return (false, sent);
            }
            Ok(n) => {
                left -= n as u64;
                if let Some(hash) = &mut hash {
                    hash.update(&chunk);
                }
                if let Some(previous) = held.replace(Bytes::from(chunk)) {
                    let chunk_len = previous.len() as u64;
                    if let Some(lim) = limiter {
                        lim.throttle_blocking(chunk_len);
                    }
                    if !send(Ok(previous)) {
                        return (false, sent);
                    }
                    sent += chunk_len;
                }
            }
            Err(e) => {
                send(Err(e));
                return (false, sent);
            }
        }
    }
    if !file.metadata().is_ok_and(|m| Stamp::of(&m) == stamp) {
        send(Err(io::Error::other("file changed during download")));
        return (false, sent);
    }
    if let (Some(whole), Some(hash)) = (whole, hash) {
        whole(hex::encode(hash.finalize()));
    }
    if let Some(last) = held {
        let chunk_len = last.len() as u64;
        if let Some(lim) = limiter {
            lim.throttle_blocking(chunk_len);
        }
        if !send(Ok(last)) {
            return (false, sent);
        }
        sent += chunk_len;
    }
    (true, sent)
}

async fn stream(
    s: Shared,
    caller: Caller,
    path: String,
    headers: HeaderMap,
    head_only: bool,
) -> Result<Response, Failure> {
    // Skip blocking full-file SHA-256 on uncached plain Range reads that have
    // no hash preconditions, so media/range clients get instant TTFB.
    let hash_on_demand = !(headers.contains_key(header::RANGE)
        && !headers.contains_key(header::IF_MATCH)
        && !headers.contains_key(header::IF_RANGE));
    stream_inner(
        s,
        caller,
        path,
        headers,
        head_only,
        None,
        hash_on_demand,
        Count::Download,
        None,
    )
    .await
}

/// Every download ends here: a key for one file opens only that file.
#[allow(clippy::too_many_arguments)]
async fn stream_inner(
    s: Shared,
    caller: Caller,
    path: String,
    headers: HeaderMap,
    head_only: bool,
    inline_mime: Option<&'static str>,
    hash_on_demand: bool,
    count: Count,
    mut run: Option<GuestRun>,
) -> Result<Response, Failure> {
    if caller.role == Role::Drop {
        return Err(refusal(&caller));
    }
    if caller.path.as_ref().is_some_and(|only| *only != path) {
        return Err(ONE_FILE);
    }
    let stats_share = s.clone();
    let opened = s.clone();
    let (file, stamp, hash, path) = blocking(move || {
        let (file, stamp) = open(&opened, &path)?;
        let hash = opened.cache.get(&path, &stamp);
        Ok((file, stamp, hash, path))
    })
    .await?;
    // Hashing a file nobody hashed yet reads it all before the first byte:
    // only a few at a time, so they cannot use up the threads others need.
    let (file, hash, path) = if hash.is_none() && hash_on_demand && stamp.size <= s.hash_first {
        let permit = s
            .hashing
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| IO_ERROR)?;
        blocking(move || {
            let _permit = permit;
            let mut file = file;
            let hash = digest(&s, &path, &mut file, &stamp);
            Ok((file, hash, path))
        })
        .await?
    } else {
        (file, hash, path)
    };
    let etag = hash.as_ref().map(|h| format!("\"sha256-{h}\""));
    if !matches(&headers, etag.as_deref()) {
        return Err((StatusCode::PRECONDITION_FAILED, "File changed"));
    }
    let len = stamp.size;
    let mut response = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(
            header::CONTENT_TYPE,
            inline_mime.unwrap_or("application/octet-stream"),
        );
    if let (Some(hash), Some(etag)) = (&hash, &etag) {
        let raw = hex::decode(hash).unwrap_or_default();
        response = response
            .header(header::ETAG, etag)
            .header("x-jalantol-sha256", hash)
            .header(
                "repr-digest",
                format!(
                    "sha-256=:{}:",
                    base64::engine::general_purpose::STANDARD.encode(raw)
                ),
            );
    }
    // Without a hash, a browser or player resuming a big file can still ask
    // for "the rest, if it did not change" by its time. Only a time at least
    // a second old is exact enough for that.
    let modified = last_modified(&stamp);
    if let Some(modified) = &modified {
        response = response.header(header::LAST_MODIFIED, modified);
    }
    let (start, length) = match wanted(&headers, len, etag.as_deref(), modified.as_deref()) {
        Want::Full => (0, len),
        Want::Part(a, b) => {
            response = response
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, format!("bytes {a}-{b}/{len}"));
            (a, b - a + 1)
        }
        Want::Unsatisfiable => {
            return Ok(response
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                .body(Body::empty())
                .unwrap());
        }
    };
    let kind = if inline_mime.is_some() {
        "inline"
    } else {
        "attachment"
    };
    let disposition = disposition(kind, path.rsplit('/').next().unwrap());
    let response = response
        .header(header::CONTENT_DISPOSITION, disposition)
        .header(header::CONTENT_LENGTH, length);
    if head_only {
        return Ok(response.body(Body::empty()).unwrap());
    }
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    let to_end = start.saturating_add(length) == len;
    // Each download reads on a thread of its own for as long as it runs: a
    // bounded number of them leaves threads for uploads, listings and sign-ins.
    let pump = stats_share
        .pumps
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| IO_ERROR)?;
    let mut place = Place::take(&stats_share, &caller, &path, (len, length), to_end, count)?;
    let idle = stats_share.idle;
    let handle = tokio::runtime::Handle::current();
    spawn_blocking(move || {
        let _pump = pump;
        // Sent without a hash, such as a file too large to read twice: made on
        // the way, so the client can check what it got and the next download
        // starts with it.
        let keep = |hash| stats_share.cache.put(&path, stamp, hash);
        let unhashed = hash.is_none() && length == len;
        let (completed, delivered) = pump_limited(
            file,
            start,
            length,
            stamp,
            stats_share.limiter.as_deref(),
            unhashed.then_some(&keep as &dyn Fn(String)),
            |item| {
                handle
                    .block_on(tokio::time::timeout(idle, tx.send(item)))
                    .is_ok_and(|r| r.is_ok())
            },
        );
        let bytes_sent = stats_share
            .bytes_sent
            .fetch_add(delivered, Ordering::Relaxed)
            + delivered;
        let note = |what, bytes| {
            stats_share.note(caller.ip, &caller.name, what, &path, Some(bytes));
        };
        if let Some(run) = run.as_mut() {
            run.finish(completed && to_end);
        }
        // Counted before the log is written: the client may have the whole
        // file already and ask again.
        let view = count == Count::Preview;
        match place.finish(completed, to_end, delivered) {
            Went::Whole(downloads) => {
                note(if view { "preview" } else { "download" }, length);
                if !view {
                    stats_share.link_used(&caller, &path);
                }
                if let Some(downloads) = downloads {
                    stats_share.downloaded(downloads, bytes_sent);
                }
            }
            Went::Part(bytes) => note(if view { "preview" } else { "part" }, bytes),
            Went::Quiet => {}
        }
    });
    Ok(response
        .body(Body::from_stream(
            tokio_stream::wrappers::ReceiverStream::new(rx),
        ))
        .unwrap())
}

/// `Content-Disposition` naming `name`: a plain ASCII `filename` first for
/// tools that only read that one (`curl -OJ`), then the exact UTF-8 name.
fn disposition(kind: &str, name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|c| match c {
            ' '..='~' if c != '"' && c != '\\' && c != '%' => c,
            _ => '_',
        })
        .collect();
    let exact = utf8_percent_encode(name, NON_ALPHANUMERIC);
    format!("{kind}; filename=\"{plain}\"; filename*=UTF-8''{exact}")
}

/// Request body reader with an idle timeout per frame and optional speed cap.
struct Incoming {
    body: Body,
    idle: Duration,
    limiter: Option<Arc<RateLimiter>>,
    rest: Bytes,
}

impl Incoming {
    fn new(body: Body, idle: Duration, limiter: Option<Arc<RateLimiter>>) -> Self {
        Self {
            body,
            idle,
            limiter,
            rest: Bytes::new(),
        }
    }

    async fn next(&mut self) -> Result<Option<Bytes>, Failure> {
        if !self.rest.is_empty() {
            return Ok(Some(std::mem::take(&mut self.rest)));
        }
        loop {
            match tokio::time::timeout(self.idle, self.body.frame()).await {
                Err(_) => return Err(STALLED),
                Ok(None) => return Ok(None),
                Ok(Some(Err(_))) => return Err(INTERRUPTED),
                Ok(Some(Ok(frame))) => {
                    if let Ok(data) = frame.into_data()
                        && !data.is_empty()
                    {
                        if let Some(lim) = &self.limiter {
                            lim.throttle(data.len() as u64).await;
                        }
                        return Ok(Some(data));
                    }
                }
            }
        }
    }

    async fn take(&mut self, n: usize) -> Result<Vec<u8>, Failure> {
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let mut chunk = self.next().await?.ok_or(INTERRUPTED)?;
            if chunk.len() > n - out.len() {
                self.rest = chunk.split_off(n - out.len());
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }

    /// Copy exactly `n` bytes into `w`, hashing them when `digest` is given.
    async fn copy(
        &mut self,
        mut n: u64,
        w: &mut (impl AsyncWrite + Unpin),
        mut digest: Option<&mut Sha256>,
    ) -> Result<(), Failure> {
        while n > 0 {
            let mut chunk = self.next().await?.ok_or(INTERRUPTED)?;
            if chunk.len() as u64 > n {
                self.rest = chunk.split_off(n as usize);
            }
            n -= chunk.len() as u64;
            if let Some(d) = digest.as_deref_mut() {
                d.update(&chunk);
            }
            w.write_all(&chunk).await.map_err(|_| IO_ERROR)?;
        }
        Ok(())
    }

    async fn finish(&mut self) -> Result<(), Failure> {
        match self.next().await? {
            None => Ok(()),
            Some(_) => Err(TOO_LARGE),
        }
    }
}

struct PathGuard {
    map: LockMap,
    key: String,
    guard: Option<OwnedMutexGuard<()>>,
}

impl Drop for PathGuard {
    fn drop(&mut self) {
        let mut map = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        self.guard.take();
        if map
            .get(&self.key)
            .is_some_and(|m| Arc::strong_count(m) == 1)
        {
            map.remove(&self.key);
        }
    }
}

/// Serialize commits per destination (case- and normalization-folded), instead
/// of one global lock for the whole share.
async fn lock_path(map: &LockMap, rel: &str) -> PathGuard {
    let (key, mutex) = lock_entry(map, rel);
    let guard = mutex.lock_owned().await;
    PathGuard {
        map: map.clone(),
        key,
        guard: Some(guard),
    }
}

/// Like [`lock_path`], but gives up at once if the lock is taken.
fn try_lock_path(map: &LockMap, rel: &str) -> Option<PathGuard> {
    let (key, mutex) = lock_entry(map, rel);
    let guard = mutex.try_lock_owned().ok()?;
    Some(PathGuard {
        map: map.clone(),
        key,
        guard: Some(guard),
    })
}

fn lock_entry(map: &LockMap, rel: &str) -> (String, Arc<tokio::sync::Mutex<()>>) {
    let key = files::fold(rel);
    let mut locks = map.lock().unwrap_or_else(PoisonError::into_inner);
    if locks.len() > 64 {
        // Entries abandoned by cancelled requests.
        locks.retain(|_, m| Arc::strong_count(m) > 1);
    }
    let mutex = locks.entry(key.clone()).or_default().clone();
    (key, mutex)
}

enum Precondition {
    New,
    /// Keep both when the name is taken; the hash spots a file sent twice.
    Beside(Option<String>),
    Hash(String),
    Verified(Stamp),
}

async fn publish(
    s: &Shared,
    rel: String,
    tmp: files::Staged,
    precondition: Precondition,
) -> Result<String, Failure> {
    // Hash the destination outside the lock; only its identity is re-checked
    // while holding it.
    let mut beside = None;
    let expected = match precondition {
        Precondition::New => None,
        Precondition::Beside(hash) => {
            beside = Some(hash);
            None
        }
        Precondition::Verified(stamp) => Some(stamp),
        Precondition::Hash(old) => {
            let (s, rel) = (s.clone(), rel.clone());
            Some(
                blocking(move || match hashed(&s, &rel)? {
                    (hash, stamp) if hash == old => Ok(stamp),
                    _ => Err(CONFLICT),
                })
                .await?,
            )
        }
    };
    let guard = lock_path(&s.locks, &rel).await;
    let s = s.clone();
    blocking(move || {
        let _guard = guard;
        files::resolve(&s.root, &rel).map_err(|_| INVALID)?;
        let at = files::Anchor::new(&s.dir, &rel, false).map_err(|_| INVALID)?;
        if let Some(hash) = beside {
            let name = at
                .commit_beside(tmp, hash.as_deref())
                .map_err(not_published)?;
            return Ok(in_folder_of(&rel, name));
        }
        at.commit(tmp, expected.as_ref()).map_err(not_published)?;
        Ok(rel)
    })
    .await
}

fn not_published(e: anyhow::Error) -> Failure {
    match e.downcast_ref::<CommitError>() {
        Some(CommitError::Busy) => IN_USE,
        _ => CONFLICT,
    }
}

/// `name` in the folder that holds `rel`.
fn in_folder_of(rel: &str, name: String) -> String {
    match rel.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{name}"),
        None => name,
    }
}

fn declared(headers: &HeaderMap) -> Result<u64, Failure> {
    headers
        .get(header::CONTENT_LENGTH)
        .and_then(|h| h.to_str().ok()?.parse().ok())
        .ok_or((StatusCode::LENGTH_REQUIRED, "Missing file size"))
}

fn space_for(dest: &Path) -> u64 {
    let mut dir = dest.parent();
    while let Some(d) = dir {
        if let Ok(space) = fs2::available_space(d) {
            return space;
        }
        dir = d.parent();
    }
    u64::MAX
}

/// Name of the resumable part file, beside the destination.
fn part_name(rel: &str, hash: &str) -> String {
    let key = hex::encode(Sha256::digest(format!("{}\0{hash}", files::fold(rel))));
    format!(".jalantol-up-{}.part", &key[..16])
}

/// Validate the destination and check free space before accepting a body.
/// Everything after this runs relative to the returned folder handle.
async fn prepare(
    s: &Shared,
    caller: &Caller,
    q: &Params,
    incoming: u64,
) -> Result<files::Anchor, Failure> {
    let (s, rel, replace, keep) = (s.clone(), q.path.clone(), q.old.is_some(), q.keep);
    let reserve = if caller.role == Role::Drop {
        INBOX_RESERVE
    } else {
        1 << 20
    };
    blocking(move || {
        let dest = files::resolve(&s.root, &rel).map_err(|_| INVALID)?;
        if space_for(&dest) < incoming.saturating_add(reserve) {
            return Err(NO_SPACE);
        }
        // For replacements, do not create missing parent directories only to return CONFLICT.
        if replace {
            let at = files::Anchor::new(&s.dir, &rel, false).map_err(|_| CONFLICT)?;
            if !at.exists().map_err(|_| IO_ERROR)? {
                return Err(CONFLICT);
            }
            return Ok(at);
        }
        let at = files::Anchor::new(&s.dir, &rel, true).map_err(|_| INVALID)?;
        if !keep && at.exists().map_err(|_| IO_ERROR)? {
            return Err(CONFLICT);
        }
        Ok(at)
    })
    .await
}

#[derive(Serialize)]
struct Offset {
    offset: u64,
}

async fn resume(State(s): State<Shared>, Query(q): Query<Params>) -> Result<Json<Offset>, Failure> {
    let hash = q.stream.or(q.hash).ok_or(INVALID)?;
    blocking(move || {
        files::resolve(&s.root, &q.path).map_err(|_| INVALID)?;
        let part = part_name(&q.path, &hash);
        let offset = files::Anchor::new(&s.dir, &q.path, false)
            .ok()
            .and_then(|at| at.metadata(&part).ok())
            .map_or(0, |m| m.len());
        Ok(Offset { offset })
    })
    .await
    .map(Json)
}

/// The answer to a finished upload. Someone who can only add files is not told
/// the name theirs got: that would say which names are taken.
fn saved(caller: &Caller, path: &str) -> Response {
    let mut response = Response::builder().status(StatusCode::CREATED);
    if caller.role == Role::Write {
        response = response.header(
            "x-jalantol-saved",
            utf8_percent_encode(path, NON_ALPHANUMERIC).to_string(),
        );
    }
    response.body(Body::empty()).unwrap()
}

async fn upload(
    State(s): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(mut q): Query<Params>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, Failure> {
    if caller.role == Role::Drop {
        if q.old.is_some() {
            return Err(SEND_ONLY);
        }
        q.keep = true;
    }
    let mut size = declared(&headers)?;
    // A resumable part is one piece of a large file, however short it is.
    let slots = if q.offset.is_none() && size < files::SMALL {
        1
    } else {
        LARGE_SLOTS
    };
    let _permit = s
        .uploads
        .clone()
        .try_acquire_many_owned(slots)
        .map_err(|_| BUSY)?;
    let streamed = q.stream.is_some();
    if streamed {
        size = size
            .checked_sub(TRAILER)
            .ok_or((StatusCode::BAD_REQUEST, "Missing checksum"))?;
    }
    let total = q.size.unwrap_or(size);
    // A reconnecting sender waits for its own earlier request to let go of
    // the part before paying, or that request would still hold the allowance.
    let writing = match q.offset {
        Some(_) => Some(part_lock(&s, &q).await?),
        None => None,
    };
    let paid = toll(&s, &caller, q.offer.as_deref(), total)?;
    let mut incoming = Incoming::new(body, s.idle, s.limiter.clone());
    let (tmp, hash) = if let Some(writing) = writing {
        receive_part(&s, &caller, &q, &mut incoming, size, writing).await?
    } else {
        receive_whole(&s, &caller, &q, &mut incoming, size).await?
    };
    let precondition = match q.old {
        Some(old) => Precondition::Hash(old),
        None if q.keep => Precondition::Beside(hash),
        None => Precondition::New,
    };
    let path = publish(&s, q.path, tmp, precondition).await?;
    paid.arrived();
    s.arrived(&caller, &path, total);
    Ok(saved(&caller, &path))
}

/// Reads the checksum that ends a streamed upload and compares it with what arrived.
async fn trailer(incoming: &mut Incoming, digest: Sha256) -> Result<String, Failure> {
    let sent = incoming.take(TRAILER as usize).await?;
    let hash = hex::encode(digest.finalize());
    // A sender whose file changed while it was read sends a checksum that
    // cannot match.
    if sent != hash.as_bytes() {
        return Err(CHANGED);
    }
    Ok(hash)
}

/// The lock on the part file of a resumable upload. Two writers appending to
/// one part file would corrupt it. The sender of a broken connection often
/// returns before the host noticed the break, so wait for it a moment, then
/// ask to retry.
async fn part_lock(s: &Shared, q: &Params) -> Result<PathGuard, Failure> {
    let token = q.stream.as_ref().or(q.hash.as_ref()).ok_or(INVALID)?;
    let lock = format!("\0{}\0{}", q.path, part_name(&q.path, token));
    let since = Instant::now();
    loop {
        if let Some(held) = try_lock_path(&s.locks, &lock) {
            return Ok(held);
        }
        if since.elapsed() > Duration::from_secs(3) {
            return Err((StatusCode::LOCKED, "This upload is already in progress"));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Continues a resumable upload in its part file and returns it once complete.
async fn receive_part(
    s: &Shared,
    caller: &Caller,
    q: &Params,
    incoming: &mut Incoming,
    size: u64,
    _writing: PathGuard,
) -> Result<(files::Staged, Option<String>), Failure> {
    let offset = q.offset.unwrap_or(0);
    let token = q.stream.clone().or(q.hash.clone()).ok_or(INVALID)?;
    if q.size != Some(offset.saturating_add(size)) {
        return Err((
            StatusCode::BAD_REQUEST,
            "Resumable uploads need matching size and offset",
        ));
    }
    let at = Arc::new(prepare(s, caller, q, size).await?);
    let part = part_name(&q.path, &token);
    // An open part file is never swept, however long the upload runs.
    let _live = files::Live::new(&part);
    let (target, name) = (at.clone(), part.clone());
    let streamed = q.stream.is_some();
    let (file, mut digest) = blocking(move || {
        let ahead = (
            StatusCode::RANGE_NOT_SATISFIABLE,
            "Upload offset is ahead of the host",
        );
        // Do not create an empty part only to find that the client expected one.
        if offset > 0 && target.metadata(&name).map_or(0, |m| m.len()) < offset {
            return Err(ahead);
        }
        let mut file = target.part(&name).map_err(|_| IO_ERROR)?;
        if file.metadata().map_err(|_| IO_ERROR)?.len() < offset {
            return Err(ahead);
        }
        file.set_len(offset).map_err(|_| IO_ERROR)?;
        // Hashed as it arrives, after what is here already. Only a continued
        // upload with a hash given up front is read once more at the end.
        let digest = if streamed || offset == 0 {
            Some(files::digest_of(&mut file).map_err(|_| IO_ERROR)?)
        } else {
            None
        };
        file.seek(SeekFrom::Start(offset)).map_err(|_| IO_ERROR)?;
        Ok((file, digest))
    })
    .await?;
    let cap = (size.min(1 << 20) as usize).max(4096);
    let mut writer = tokio::io::BufWriter::with_capacity(cap, tokio::fs::File::from_std(file));
    let received = incoming.copy(size, &mut writer, digest.as_mut()).await;
    // Keep what arrived, so the client can continue from here.
    let flushed = writer.flush().await;
    let _ = writer.get_ref().sync_data().await;
    drop(writer);
    if received.is_err() && offset == 0 {
        let (target, name) = (at.clone(), part.clone());
        let _ = blocking(move || {
            if target.metadata(&name).is_ok_and(|m| m.len() == 0) {
                let _ = target.remove(&name);
            }
            Ok(())
        })
        .await;
    }
    received?;
    flushed.map_err(|_| IO_ERROR)?;
    let hash = match digest {
        Some(digest) if streamed => match trailer(incoming, digest).await {
            Ok(hash) => Some(hash),
            Err(e) => {
                // These bytes can never become the file: start over next time.
                if e == CHANGED {
                    let _ = at.adopt(&part);
                }
                return Err(e);
            }
        },
        digest => digest.map(|d| hex::encode(d.finalize())),
    };
    incoming.finish().await?;
    blocking(move || {
        let mut tmp = at.adopt(&part).map_err(|_| IO_ERROR)?;
        let hash = match hash {
            Some(hash) => hash,
            None => tmp.hash().map_err(|_| IO_ERROR)?,
        };
        if !streamed && hash != token {
            return Err(CHANGED);
        }
        // All of it is here and checked: if the destination is in use or
        // changed, the retry finds the whole part and only commits it.
        tmp.keep_unpublished();
        Ok((tmp, Some(hash)))
    })
    .await
}

async fn receive_whole(
    s: &Shared,
    caller: &Caller,
    q: &Params,
    incoming: &mut Incoming,
    size: u64,
) -> Result<(files::Staged, Option<String>), Failure> {
    let at = prepare(s, caller, q, size).await?;
    let tmp = blocking(move || {
        let tmp = at.stage().map_err(|_| IO_ERROR)?;
        if size >= crate::files::SMALL {
            let _ = fs2::FileExt::allocate(tmp.as_file(), size);
        }
        Ok(tmp)
    })
    .await?;
    let file = tokio::fs::File::from_std(tmp.as_file().try_clone().map_err(|_| IO_ERROR)?);
    let cap = (size.min(1 << 20) as usize).max(4096);
    let mut writer = tokio::io::BufWriter::with_capacity(cap, file);
    let mut digest = Sha256::new();
    let hashing = q.stream.is_some() || q.hash.is_some() || q.keep;
    incoming
        .copy(size, &mut writer, hashing.then_some(&mut digest))
        .await?;
    let hash = if q.stream.is_some() {
        Some(trailer(incoming, digest).await?)
    } else {
        let hash = hashing.then(|| hex::encode(digest.finalize()));
        if q.hash.is_some() && q.hash != hash {
            return Err(CHANGED);
        }
        hash
    };
    incoming.finish().await?;
    writer.flush().await.map_err(|_| IO_ERROR)?;
    Ok((tmp, hash))
}

/// One file of a [`batch`], ahead of its bytes.
#[derive(Serialize, Deserialize)]
pub struct Item {
    pub path: String,
    pub size: u64,
    pub hash: String,
    /// An empty folder, for hosts with the `dirs` feature.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dir: bool,
}

/// What became of one file of a batch: empty when it arrived.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Outcome {
    pub status: u16,
    pub error: String,
    /// Where the file is, when its name was taken. Someone who can only add
    /// files is not told: that would say which names are taken.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
}

/// What `POST /files` says about one file, before its bytes. An empty `error`
/// means that `size` bytes follow.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Sent {
    pub size: u64,
    pub error: String,
}

/// Many small files in one answer, so a folder of them does not wait for a
/// round trip each. Asked for with a JSON list of paths. The answer holds, per
/// path and in that order: 4-byte big-endian length, JSON [`Sent`], the bytes.
async fn small_files(
    State(s): State<Shared>,
    Extension(caller): Extension<Caller>,
    Json(paths): Json<Vec<String>>,
) -> Result<Response, Failure> {
    if paths.is_empty() || paths.len() > BATCH_FILES {
        return Err((StatusCode::BAD_REQUEST, "Invalid batch"));
    }
    if s.max_downloads.is_some() {
        // Each file needs its own place under the limit.
        return Err((StatusCode::CONFLICT, "Ask for one file at a time"));
    }
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    let handle = tokio::runtime::Handle::current();
    spawn_blocking(move || {
        let put = |bytes: Vec<u8>| {
            handle
                .block_on(tokio::time::timeout(
                    s.idle,
                    tx.send(io::Result::Ok(Bytes::from(bytes))),
                ))
                .is_ok_and(|r| r.is_ok())
        };
        let read = |path: &str| -> Result<Vec<u8>, Failure> {
            let (file, stamp) = open(&s, path)?;
            if stamp.size > BATCH_FILE {
                return Err(TOO_LARGE);
            }
            let mut data = Vec::with_capacity(stamp.size as usize);
            (&file)
                .take(BATCH_FILE + 1)
                .read_to_end(&mut data)
                .map_err(|_| IO_ERROR)?;
            let after = Stamp::of(&file.metadata().map_err(|_| IO_ERROR)?);
            if after != stamp || data.len() as u64 != stamp.size {
                return Err(CHANGED);
            }
            Ok(data)
        };
        // Sent in pieces of a useful size rather than one per file.
        let mut out = Vec::new();
        let mut ready = vec![];
        let mut last = paths.len();
        for path in paths {
            last -= 1;
            // A key turned off meanwhile gets no further files.
            if !s.access.holds(&caller.name) {
                return;
            }
            let (head, data) = match read(&path) {
                Ok(data) => (
                    Sent {
                        size: data.len() as u64,
                        ..Sent::default()
                    },
                    data,
                ),
                Err((_, why)) => (
                    Sent {
                        error: why.into(),
                        ..Sent::default()
                    },
                    vec![],
                ),
            };
            let good = head.error.is_empty();
            let head = serde_json::to_vec(&head).unwrap_or_default();
            out.extend((head.len() as u32).to_be_bytes());
            out.extend(head);
            out.extend(&data);
            if good {
                ready.push((path, data.len() as u64));
            }
            if out.len() < 256 << 10 && last > 0 {
                continue;
            }
            if let Some(limiter) = &s.limiter {
                limiter.throttle_blocking(out.len() as u64);
            }
            if !put(std::mem::take(&mut out)) {
                return;
            }
            for (path, bytes) in ready.drain(..) {
                s.bytes_sent.fetch_add(bytes, Ordering::Relaxed);
                let downloads = s.downloads.fetch_add(1, Ordering::Relaxed) + 1;
                s.note(caller.ip, &caller.name, "download", &path, Some(bytes));
                s.downloaded(downloads, s.bytes_sent.load(Ordering::Relaxed));
            }
        }
    });
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from_stream(
            tokio_stream::wrappers::ReceiverStream::new(rx),
        ))
        .unwrap())
}

/// Many small files in one request, so a folder of them does not wait for a
/// round trip and a disk flush each. Body, per file: 4-byte big-endian length,
/// JSON [`Item`], the bytes. Each file succeeds or fails on its own.
async fn batch(
    State(s): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(q): Query<Params>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Vec<Outcome>>, Failure> {
    let bad = (StatusCode::BAD_REQUEST, "Invalid batch");
    let _permit = s
        .uploads
        .clone()
        .try_acquire_many_owned(LARGE_SLOTS)
        .map_err(|_| BUSY)?;
    let mut left = declared(&headers)?;
    let reserve = if caller.role == Role::Drop {
        INBOX_RESERVE
    } else {
        1 << 20
    };
    let folders = Arc::new(Folders {
        need: left.saturating_add(reserve),
        open: std::sync::Mutex::default(),
    });
    let mut incoming = Incoming::new(body, s.idle, s.limiter.clone());
    let keep = q.keep || caller.role == Role::Drop;
    let writers = Arc::new(Semaphore::new(BATCH_WRITERS));
    let mut tasks = vec![];
    while left > 0 {
        if tasks.len() >= BATCH_FILES {
            return Err(bad);
        }
        let head = incoming.take(4).await?;
        let n = u32::from_be_bytes(head.try_into().unwrap()) as usize;
        if n > 64 << 10 {
            return Err(bad);
        }
        let item: Item = serde_json::from_slice(&incoming.take(n).await?).map_err(|_| bad)?;
        if item.size > BATCH_FILE {
            return Err(bad);
        }
        left = left.checked_sub(4 + n as u64 + item.size).ok_or(bad)?;
        // Waits here while the disk is behind, so memory stays bounded: a file
        // of 1 MiB counts as three.
        let writing = writers
            .clone()
            .acquire_many_owned(1 + (item.size >> 19) as u32)
            .await
            .map_err(|_| IO_ERROR)?;
        let data = incoming.take(item.size as usize).await?;
        let (s, caller, offer) = (s.clone(), caller.clone(), q.offer.clone());
        let folders = folders.clone();
        tasks.push(tokio::spawn(async move {
            let _writing = writing;
            take_item(&s, &caller, offer.as_deref(), item, data, keep, folders).await
        }));
    }
    incoming.finish().await?;
    let mut done = Vec::with_capacity(tasks.len());
    for task in tasks {
        done.push(match task.await.map_err(|_| IO_ERROR)? {
            Ok(path) => Outcome {
                path: if caller.role == Role::Write {
                    path.unwrap_or_default()
                } else {
                    String::new()
                },
                ..Outcome::default()
            },
            Err((status, error)) => Outcome {
                status: status.as_u16(),
                error: error.into(),
                ..Outcome::default()
            },
        });
    }
    // Nobody is told that a file arrived before its name is on the disk.
    blocking(move || {
        folders.flush();
        Ok(())
    })
    .await?;
    Ok(Json(done))
}

/// The folders one [`batch`] writes to. Each is checked and opened once, and
/// flushed once at the end, instead of for every file.
struct Folders {
    /// Bytes that must be free, for the whole batch.
    need: u64,
    open: std::sync::Mutex<HashMap<String, files::Anchor>>,
}

impl Folders {
    fn anchor(&self, s: &Share, rel: &str) -> Result<files::Anchor, Failure> {
        files::validate(rel).map_err(|_| INVALID)?;
        let (folder, name) = rel.rsplit_once('/').unwrap_or(("", rel));
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = open.get(folder) {
            return Ok(at.sibling(name));
        }
        let dest = files::resolve(&s.root, rel).map_err(|_| INVALID)?;
        if space_for(&dest) < self.need {
            return Err(NO_SPACE);
        }
        let at = files::Anchor::new(&s.dir, rel, true).map_err(|_| INVALID)?;
        open.insert(folder.to_owned(), at.sibling(name));
        Ok(at)
    }

    fn flush(&self) {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let all: Vec<&files::Anchor> = open.values().collect();
        std::thread::scope(|scope| {
            for some in all.chunks(all.len().div_ceil(8).max(1)) {
                scope.spawn(|| some.iter().for_each(|at| at.flush()));
            }
        });
    }
}

async fn take_item(
    s: &Shared,
    caller: &Caller,
    offer: Option<&str>,
    item: Item,
    data: Vec<u8>,
    keep: bool,
    folders: Arc<Folders>,
) -> Result<Option<String>, Failure> {
    if item.dir {
        let paid = toll(s, caller, offer, 0)?;
        make_folder(s, item.path).await?;
        paid.arrived();
        return Ok(None);
    }
    let Item {
        path: asked,
        size,
        hash,
        ..
    } = item;
    let paid = toll(s, caller, offer, size)?;
    let guard = lock_path(&s.locks, &asked).await;
    let (share, rel) = (s.clone(), asked.clone());
    let path = blocking(move || {
        let _guard = guard;
        if hex::encode(Sha256::digest(&data)) != hash {
            return Err(CHANGED);
        }
        let at = folders.anchor(&share, &rel)?;
        let tmp = at.stage().map_err(|_| IO_ERROR)?;
        tmp.as_file().write_all(&data).map_err(|_| IO_ERROR)?;
        if !keep {
            at.publish(tmp, None).map_err(not_published)?;
            return Ok(rel);
        }
        let name = at.publish_beside(tmp, Some(&hash)).map_err(not_published)?;
        Ok(in_folder_of(&rel, name))
    })
    .await?;
    paid.arrived();
    s.arrived(caller, &path, size);
    Ok((path != asked).then_some(path))
}

/// Adds an empty folder that was sent; one that is there already is fine.
async fn make_folder(s: &Shared, path: String) -> Result<(), Failure> {
    let s = s.clone();
    blocking(move || {
        files::validate(&path).map_err(|_| INVALID)?;
        files::resolve(&s.root, &path).map_err(|_| INVALID)?;
        s.dir.create_dir_all(&path).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists | io::ErrorKind::NotADirectory => CONFLICT,
            _ => IO_ERROR,
        })?;
        match s.dir.symlink_metadata(&path) {
            Ok(m) if m.is_dir() => Ok(()),
            _ => Err(CONFLICT),
        }
    })
    .await
}

/// Moves a file into the share's trash folder, for `sync --two-way --delete`,
/// if it still has the content the client last agreed on (`old`): a file
/// edited on the host since then is kept.
async fn trash(State(s): State<Shared>, Query(q): Query<Params>) -> Result<StatusCode, Failure> {
    let old = q.old.ok_or(INVALID)?;
    let rel = q.path;
    if old == crate::client::FOLDER {
        // Removes the folder only if nothing at all is left in it.
        return blocking(move || {
            files::resolve(&s.root, &rel).map_err(|_| INVALID)?;
            match s.dir.symlink_metadata(&rel) {
                Ok(m) if m.is_dir() => s.dir.remove_dir(&rel).map_err(|_| CONFLICT)?,
                Ok(_) => return Err(CONFLICT),
                Err(_) => return Err(MISSING),
            }
            Ok(StatusCode::NO_CONTENT)
        })
        .await;
    }
    let (share, path) = (s.clone(), rel.clone());
    let stamp = blocking(move || match hashed(&share, &path)? {
        (hash, stamp) if hash == old => Ok(stamp),
        _ => Err(CONFLICT),
    })
    .await?;
    let guard = lock_path(&s.locks, &rel).await;
    blocking(move || {
        let _guard = guard;
        files::resolve(&s.root, &rel).map_err(|_| INVALID)?;
        let at = files::Anchor::new(&s.dir, &rel, false).map_err(|_| INVALID)?;
        at.trash(&s.dir, &rel, &stamp)
            .map_err(|e| match e.downcast_ref::<CommitError>() {
                Some(CommitError::Busy) => IN_USE,
                Some(_) => CONFLICT,
                None => IO_ERROR,
            })?;
        notify_event(&s, serde_json::json!({"kind": "trash", "path": rel}));
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn chunk_list(
    State(s): State<Shared>,
    Query(q): Query<Params>,
) -> Result<Json<files::Chunks>, Failure> {
    let permit = s
        .chunking
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| IO_ERROR)?;
    blocking(move || {
        let _permit = permit;
        let (file, stamp) = open(&s, &q.path)?;
        let lists = || s.chunks.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, _, c)) = lists()
            .iter()
            .find(|(p, st, _)| *p == q.path && *st == stamp)
        {
            return Ok(c.clone());
        }
        let mut reader = io::BufReader::with_capacity(1 << 20, file);
        let chunks = files::chunks_of(&mut reader).map_err(|_| IO_ERROR)?;
        let file = reader.into_inner();
        if !file.metadata().is_ok_and(|m| Stamp::of(&m) == stamp) || chunks.size != stamp.size {
            return Err(CHANGED);
        }
        s.cache.put(&q.path, stamp, chunks.hash.clone());
        let mut lists = lists();
        if lists.len() >= CHUNK_LISTS {
            lists.pop_front();
        }
        lists.push_back((q.path, stamp, chunks.clone()));
        Ok(chunks)
    })
    .await
    .map(Json)
}

/// Assemble a new version from ranges of the old one plus uploaded bytes.
/// Body: 4-byte big-endian length, JSON `{"ops":[...]}` of [`DeltaOp`], then the
/// bytes of every `data` op in order.
#[derive(Deserialize, Serialize)]
pub struct Recipe {
    pub ops: Vec<DeltaOp>,
}

async fn delta(
    State(s): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(q): Query<Params>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, Failure> {
    let _permit = s
        .uploads
        .clone()
        .try_acquire_many_owned(LARGE_SLOTS)
        .map_err(|_| BUSY)?;
    let bad = (StatusCode::BAD_REQUEST, "Invalid delta");
    let (Some(hash), Some(old), Some(size)) = (q.hash.clone(), q.old.clone(), q.size) else {
        return Err(bad);
    };
    let length = declared(&headers)?;
    let mut incoming = Incoming::new(body, s.idle, s.limiter.clone());
    let head = incoming.take(4).await?;
    let n = u32::from_be_bytes(head.try_into().unwrap()) as usize;
    if n > 16 << 20 {
        return Err(bad);
    }
    let recipe: Recipe = serde_json::from_slice(&incoming.take(n).await?).map_err(|_| bad)?;
    let (mut total, mut data) = (0u64, 0u64);
    for op in &recipe.ops {
        let len = match *op {
            DeltaOp::Copy(_, len) => len,
            DeltaOp::Data(len) => {
                data = data.saturating_add(len);
                len
            }
        };
        total = total.saturating_add(len);
    }
    if total != size || data.saturating_add(4 + n as u64) != length {
        return Err(bad);
    }
    let at = prepare(&s, &caller, &q, size).await?;
    let (s2, rel) = (s.clone(), q.path.clone());
    let (old_file, stamp, tmp) = blocking(move || {
        let (file, stamp) = open(&s2, &rel)?;
        match hashed(&s2, &rel) {
            Ok((h, st)) if h == old && st == stamp => {}
            _ => return Err(CONFLICT),
        }
        let tmp = at.stage().map_err(|_| IO_ERROR)?;
        let _ = fs2::FileExt::allocate(tmp.as_file(), size);
        Ok((file, stamp, tmp))
    })
    .await?;
    if recipe.ops.iter().any(|op| match *op {
        DeltaOp::Copy(offset, len) => offset.checked_add(len).is_none_or(|end| end > stamp.size),
        DeltaOp::Data(_) => false,
    }) {
        return Err(bad);
    }
    let mut source = tokio::fs::File::from_std(old_file);
    let file = tokio::fs::File::from_std(tmp.as_file().try_clone().map_err(|_| IO_ERROR)?);
    let cap = (size.min(1 << 20) as usize).max(4096);
    let mut writer = tokio::io::BufWriter::with_capacity(cap, file);
    let mut digest = Sha256::new();
    let mut copy_buf = vec![0u8; 256 * 1024];
    for op in recipe.ops {
        match op {
            DeltaOp::Copy(offset, mut len) => {
                source
                    .seek(SeekFrom::Start(offset))
                    .await
                    .map_err(|_| IO_ERROR)?;
                while len > 0 {
                    let want = (len as usize).min(copy_buf.len());
                    let n = tokio::io::AsyncReadExt::read(&mut source, &mut copy_buf[..want])
                        .await
                        .map_err(|_| IO_ERROR)?;
                    if n == 0 {
                        return Err(CONFLICT);
                    }
                    digest.update(&copy_buf[..n]);
                    writer
                        .write_all(&copy_buf[..n])
                        .await
                        .map_err(|_| IO_ERROR)?;
                    len -= n as u64;
                }
            }
            DeltaOp::Data(len) => incoming.copy(len, &mut writer, Some(&mut digest)).await?,
        }
    }
    incoming.finish().await?;
    writer.flush().await.map_err(|_| IO_ERROR)?;
    drop(writer);
    let computed = hex::encode(digest.finalize());
    let source = source.into_std().await;
    let tmp = blocking(move || {
        if !source.metadata().is_ok_and(|m| Stamp::of(&m) == stamp) {
            return Err(CONFLICT);
        }
        if computed != hash {
            return Err(CHANGED);
        }
        Ok(tmp)
    })
    .await?;
    let path = publish(&s, q.path, tmp, Precondition::Verified(stamp)).await?;
    s.arrived(&caller, &path, size);
    Ok(StatusCode::CREATED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_shown_without_the_verbatim_prefix() {
        assert_eq!(shown(Path::new(r"\\?\D:\Berbagi")), r"D:\Berbagi");
        assert_eq!(shown(Path::new(r"\\?\UNC\nas\share")), r"\\nas\share");
        assert_eq!(
            shown(Path::new("/home/nama/hasil-training")),
            "/home/nama/hasil-training"
        );
    }

    fn headers(pairs: &[(header::HeaderName, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(k.clone(), v.parse().unwrap());
        }
        h
    }

    #[test]
    fn ranges() {
        let r = |v: &str| wanted(&headers(&[(header::RANGE, v)]), 10, Some("\"e\""), None);
        assert_eq!(r("bytes=2-4"), Want::Part(2, 4));
        assert_eq!(r("bytes=2-"), Want::Part(2, 9));
        assert_eq!(r("bytes=-3"), Want::Part(7, 9));
        assert_eq!(r("bytes=5-100"), Want::Part(5, 9));
        assert_eq!(r("bytes=10-"), Want::Unsatisfiable);
        assert_eq!(r("bytes=4-2"), Want::Unsatisfiable);
        assert_eq!(r("bytes=0-1,4-5"), Want::Full);
        assert_eq!(r("items=1-2"), Want::Full);
        let stale = headers(&[(header::RANGE, "bytes=2-"), (header::IF_RANGE, "\"old\"")]);
        assert_eq!(wanted(&stale, 10, Some("\"e\""), None), Want::Full);
        let fresh = headers(&[(header::RANGE, "bytes=2-"), (header::IF_RANGE, "\"e\"")]);
        assert_eq!(wanted(&fresh, 10, Some("\"e\""), None), Want::Part(2, 9));
        // A file without a known hash resumes by its time.
        let date = "Tue, 01 Dec 2026 10:00:00 GMT";
        let dated = headers(&[(header::RANGE, "bytes=2-"), (header::IF_RANGE, date)]);
        assert_eq!(wanted(&dated, 10, None, Some(date)), Want::Part(2, 9));
        assert_eq!(wanted(&dated, 10, None, None), Want::Full);
        let older = headers(&[
            (header::RANGE, "bytes=2-"),
            (header::IF_RANGE, "Mon, 30 Nov 2026 10:00:00 GMT"),
        ]);
        assert_eq!(wanted(&older, 10, None, Some(date)), Want::Full);
        let stamp = Stamp {
            size: 1,
            mtime: 1_764_583_200_000_000_000,
            id: 0,
            change: 0,
        };
        assert_eq!(
            last_modified(&stamp).as_deref(),
            Some("Mon, 01 Dec 2025 10:00:00 GMT")
        );
    }

    #[test]
    fn downloads_name_the_file_for_every_tool() {
        assert_eq!(
            disposition("attachment", "Laporan \"Q4\" é.pdf"),
            "attachment; filename=\"Laporan _Q4_ _.pdf\"; filename*=UTF-8''Laporan%20%22Q4%22%20%C3%A9%2Epdf"
        );
        assert!(matches(
            &headers(&[(header::IF_MATCH, "\"a\", \"e\"")]),
            Some("\"e\"")
        ));
        assert!(!matches(
            &headers(&[(header::IF_MATCH, "\"a\"")]),
            Some("\"e\"")
        ));
        assert!(!matches(&headers(&[(header::IF_MATCH, "\"a\"")]), None));
        assert!(matches(&HeaderMap::new(), None));
    }

    #[test]
    fn torn_reads_never_complete() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("f");
        std::fs::write(&path, vec![1; 600_000]).unwrap();
        let open = || {
            let file = std::fs::File::open(&path).unwrap();
            let stamp = Stamp::of(&file.metadata().unwrap());
            (file, stamp)
        };
        let (file, stamp) = open();
        let mut got = 0;
        let mut failed = false;
        pump(file, 0, 600_000, stamp, |item| {
            match item {
                Ok(b) => got += b.len(),
                Err(_) => failed = true,
            }
            true
        });
        assert_eq!((got, failed), (600_000, false));
        let (file, stamp) = open();
        let (mut got, mut failed, mut first) = (0, false, true);
        pump(file, 0, 600_000, stamp, |item| {
            if first {
                first = false;
                std::fs::OpenOptions::new()
                    .append(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(5))
                    .unwrap();
            }
            match item {
                Ok(b) => got += b.len(),
                Err(_) => failed = true,
            }
            true
        });
        assert!(failed && got < 600_000, "{got}");
    }

    #[test]
    fn rate_limit_parser_handles_units() {
        assert_eq!(parse_rate("10M").unwrap(), 10_000_000);
        assert_eq!(parse_rate("10MB/s").unwrap(), 10_000_000);
        assert_eq!(parse_rate("2.5m").unwrap(), 2_500_000);
        assert_eq!(parse_rate("500K").unwrap(), 500_000);
        assert_eq!(parse_rate("15").unwrap(), 15_000_000);
        assert!(parse_rate("0").is_err());
        assert!(parse_rate("-5M").is_err());
        assert!(parse_rate("1K").is_err());
        assert!(parse_rate("fast").is_err());
    }

    /// HTTP framing keeps a body to its Content-Length, so this guard is only
    /// reachable through a body that yields more than was declared.
    #[tokio::test]
    async fn bodies_longer_than_declared_are_refused() {
        let mut incoming = Incoming::new(Body::from("abcdef"), Duration::from_secs(1), None);
        let mut out = Vec::new();
        incoming.copy(3, &mut out, None).await.unwrap();
        assert_eq!(out, b"abc");
        assert_eq!(incoming.finish().await, Err(TOO_LARGE));
    }

    /// Stopping refuses new connections, lets an open upload finish and publish,
    /// then returns.
    #[tokio::test(flavor = "multi_thread")]
    async fn shutdown_finishes_open_uploads_then_stops() {
        use tokio::io::AsyncReadExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(serve(
            root.clone(),
            listener,
            Options {
                token: "k".into(),
                fixed: None,
                write: true,
                drop_only: false,
                ask: false,
                desk: Desk::None,
                access: Access::none(),
                answers: None,
                once: false,
                max_downloads: None,
                qr: false,
                expires_at: None,
                rate_limit: None,
            },
            Arc::new(AtomicBool::new(false)),
            async {
                let _ = stopped.await;
            },
        ));
        let mut socket = tokio::net::TcpStream::connect(addr).await.unwrap();
        socket
            .write_all(
                format!(
                    "PUT /file?path=a HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer k\r\nContent-Length: 10\r\nConnection: close\r\n\r\nhello"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        // The upload is under way once its staging file is there. A fixed wait
        // was too short on a busy computer.
        let staged = || {
            std::fs::read_dir(&root)
                .unwrap()
                .flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with(".jalantol-"))
        };
        for _ in 0..1000 {
            if staged() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(staged(), "the upload never started");
        stop.send(()).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!server.is_finished(), "stopped before the upload finished");
        socket.write_all(b"world").await.unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).await.unwrap();
        assert!(response.starts_with("HTTP/1.1 201"), "{response}");
        tokio::time::timeout(Duration::from_secs(12), server)
            .await
            .expect("server stops")
            .unwrap()
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("a")).unwrap(),
            "helloworld"
        );
        assert!(tokio::net::TcpStream::connect(addr).await.is_err());
    }

    #[test]
    fn connections_are_limited_per_address_and_in_total() {
        let open = Arc::new(Connections::default());
        let ip = |n: u8| IpAddr::from([100, 64, 0, n]);
        let mut held: Vec<Slot> = (0..MAX_PER_ADDRESS)
            .map(|_| Connections::admit(&open, ip(1)).unwrap())
            .collect();
        assert!(Connections::admit(&open, ip(1)).is_none());
        // Another device still gets in, until the share is full.
        for n in 2..=4 {
            held.extend((0..MAX_PER_ADDRESS).map(|_| Connections::admit(&open, ip(n)).unwrap()));
        }
        assert_eq!(held.len(), MAX_CONNECTIONS);
        assert!(Connections::admit(&open, ip(5)).is_none());
        held.pop();
        assert!(Connections::admit(&open, ip(5)).is_some());
        drop(held);
        assert!(open.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn path_locks_are_released() {
        let map = LockMap::default();
        let a = lock_path(&map, "Dir/File.txt").await;
        let pending = tokio::spawn({
            let map = map.clone();
            async move { lock_path(&map, "dir/file.TXT").await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!pending.is_finished());
        let other = lock_path(&map, "elsewhere").await;
        assert!(try_lock_path(&map, "ELSEWHERE").is_none());
        drop(a);
        let b = pending.await.unwrap();
        drop((b, other));
        assert!(map.lock().unwrap().is_empty());
    }
}
