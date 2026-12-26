pub(crate) mod web;

use crate::files::{self, CommitError, DeltaOp, Stamp};
use anyhow::{Context, Result};
use axum::{
    Form, Json, Router,
    body::{Body, Bytes},
    extract::{Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
};
use base64::Engine;
use http_body_util::BodyExt;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncSeekExt, AsyncWrite, AsyncWriteExt},
    sync::{OwnedMutexGuard, Semaphore},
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
pub const FEATURES: &str = "tree,range,resume,delta,small,trash";
/// Upload slots. A small file takes one; anything else takes `LARGE_SLOTS`, so
/// four large uploads or 32 small ones can run at once.
const UPLOAD_SLOTS: u32 = 32;
const LARGE_SLOTS: u32 = 8;
/// Downloads of files up to this size get a digest even when it is not cached.
const HASH_ON_DEMAND: u64 = 1 << 30;
const CHUNK_LISTS: usize = 8;

type LockMap = Arc<std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>;

struct Share {
    paused: Arc<AtomicBool>,
    root: PathBuf,
    // Opens below the share go through this capability, so a path component
    // swapped for a link after validation still cannot escape the folder.
    dir: cap_std::fs::Dir,
    token: String,
    write: bool,
    host: String,
    scans: Arc<Semaphore>,
    archives: Arc<Semaphore>,
    uploads: Arc<Semaphore>,
    locks: LockMap,
    cache: files::HashCache,
    /// This share's identity on this computer, sent with every listing.
    uid: Option<String>,
    chunks: std::sync::Mutex<VecDeque<(String, Stamp, files::Chunks)>>,
    idle: Duration,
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
const READ_ONLY: Failure = (
    StatusCode::FORBIDDEN,
    "Read-only share. Restart with --write to upload",
);

pub async fn serve(
    root: PathBuf,
    listener: tokio::net::TcpListener,
    token: String,
    // A fixed key (JALANTOL_TOKEN, a key file) is not printed, only where it
    // came from: service logs keep the banner.
    fixed: Option<String>,
    write: bool,
    paused: Arc<AtomicBool>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let local = listener.local_addr()?;
    let host = if local.port() == 80 {
        local.ip().to_string()
    } else {
        local.to_string()
    };
    let mode = if write { "read + write" } else { "read only" };
    let dir = cap_std::fs::Dir::open_ambient_dir(&root, cap_std::ambient_authority())
        .context("open the shared folder")?;
    let idle = std::env::var("JALANTOL_UPLOAD_IDLE_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(60);
    let state = Arc::new(Share {
        paused,
        cache: files::HashCache::for_share(&root),
        uid: crate::state::share_uid(&root),
        root,
        dir,
        token,
        write,
        host,
        scans: Arc::new(Semaphore::new(1)),
        archives: Arc::new(Semaphore::new(2)),
        uploads: Arc::new(Semaphore::new(UPLOAD_SLOTS as usize)),
        locks: LockMap::default(),
        chunks: Default::default(),
        idle: Duration::from_secs(idle),
    });
    let key = match fixed {
        Some(source) => format!(
            "{source} (fingerprint {})",
            crate::keystore::fingerprint(&state.token)
        ),
        None => state.token.clone(),
    };
    let cli_host = state.host.strip_suffix(":7433").unwrap_or(&state.host);
    println!(
        "Jalantol  |  {mode}\nFolder: {}\nOpen: http://{}/\nAccess key: {key}\nClient: jalantol ls {cli_host}  |  jalantol sync {cli_host} <folder>\nPress Ctrl+C to stop.",
        shown(&state.root),
        state.host,
    );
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
            let _ = spawn_blocking(move || files::empty_trash_confined(&s.dir, files::TRASH_DAYS))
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
        .route("/list", get(list))
        .route("/file", get(download).put(upload).delete(trash))
        .route("/resume", get(resume))
        .route("/chunks", get(chunk_list))
        .route("/delta", post(delta))
        .route("/download", post(browser_download))
        .route("/archive", post(web::archive))
        .layer(web::compression())
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state.clone());
    run(listener, app, shutdown).await;
    sweeper.abort();
    let _ = spawn_blocking(move || state.cache.save()).await;
    Ok(())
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
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((tcp, _)) = accepted else {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                };
                let _ = tcp.set_nodelay(true);
                let connection = hyper::server::conn::http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(Duration::from_secs(30))
                    .serve_connection(TokioIo::new(tcp), TowerToHyperService::new(app.clone()));
                let connection = graceful.watch(connection);
                tokio::spawn(async move {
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

async fn guard(State(s): State<Shared>, req: Request, next: Next) -> Result<Response, Failure> {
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
    if !matches!(
        req.uri().path(),
        "/" | "/app.js"
            | "/hash-worker.js"
            | "/style.css"
            | "/tokens.css"
            | "/components.css"
            | "/favicon.svg"
            | "/download"
            | "/archive"
    ) {
        let key = bearer(headers).ok_or(DENIED)?;
        if !bool::from(s.token.as_bytes().ct_eq(key.as_bytes())) {
            return Err(DENIED);
        }
        // Someone with the key uses the share: on battery, the computer
        // stays awake a while. Loading the page alone does not count.
        crate::awake::touch();
    }
    let mut response = next.run(req).await;
    let h = response.headers_mut();
    // Assets set their own revalidation policy; everything else is private.
    h.entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.insert(header::CONTENT_SECURITY_POLICY, "default-src 'self'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'self'".parse().unwrap());
    h.insert("x-jalantol-features", HeaderValue::from_static(FEATURES));
    Ok(response)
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
    /// Browser listings: page size, name filter, order and subfolder search.
    limit: Option<usize>,
    q: String,
    sort: String,
    deep: bool,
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

async fn list(
    State(s): State<Shared>,
    Query(q): Query<Params>,
) -> Result<Json<web::Page>, Failure> {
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
    blocking(move || {
        let _permit = permit;
        if paged {
            return web::page(&s, &q);
        }
        let source = files::Source::Confined(&s.dir);
        let listing = if q.tree {
            files::tree(&source, &s.root, &q.path, s.write, Some(&s.cache))
        } else {
            files::list_from(
                &source,
                &s.root,
                &q.path,
                q.recursive,
                s.write,
                Some(&s.cache),
            )
        };
        if heavy && q.path.is_empty() {
            let _ = s.cache.save();
        }
        listing
            .map(|mut listing| {
                listing.share_uid = s.uid.clone();
                web::Page::all(listing)
            })
            .map_err(|_| INVALID)
    })
    .await
    .map(Json)
}

// A form lets the browser stream directly to disk without putting credentials in URLs.
#[derive(Deserialize)]
struct Download {
    key: String,
    path: String,
}

async fn browser_download(
    State(s): State<Shared>,
    Form(body): Form<Download>,
) -> Result<Response, Failure> {
    if !bool::from(s.token.as_bytes().ct_eq(body.key.as_bytes())) {
        return Err(DENIED);
    }
    crate::awake::touch();
    stream(s, body.path, HeaderMap::new()).await
}

async fn download(
    State(s): State<Shared>,
    Query(q): Query<Params>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    stream(s, q.path, headers).await
}

/// Open a file below the share through the directory capability.
fn open(s: &Share, rel: &str) -> Result<(std::fs::File, Stamp), Failure> {
    files::resolve(&s.root, rel).map_err(|_| INVALID)?;
    let file = s.dir.open(rel).map_err(|_| MISSING)?.into_std();
    let m = file.metadata().map_err(|_| IO_ERROR)?;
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
    if stamp.size > HASH_ON_DEMAND {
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

fn wanted(headers: &HeaderMap, len: u64, etag: Option<&str>) -> Want {
    let Some(range) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) else {
        return Want::Full;
    };
    if let Some(validator) = headers.get(header::IF_RANGE)
        && etag.is_none_or(|e| validator != e)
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

fn matches(headers: &HeaderMap, etag: Option<&str>) -> bool {
    let Some(value) = headers.get(header::IF_MATCH).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    value.trim() == "*"
        || etag.is_some_and(|etag| value.split(',').any(|candidate| candidate.trim() == etag))
}

/// Feed `count` bytes from `start` to `send`. The final buffer is only released
/// after re-checking that the file did not change while it was read, so a torn
/// read ends in an error instead of a complete-looking body.
fn pump(
    mut file: std::fs::File,
    start: u64,
    count: u64,
    stamp: Stamp,
    mut send: impl FnMut(io::Result<Bytes>) -> bool,
) {
    if let Err(e) = file.seek(SeekFrom::Start(start)) {
        send(Err(e));
        return;
    }
    let mut left = count;
    let mut held: Option<Bytes> = None;
    while left > 0 {
        let mut buf = vec![0; left.min(256 * 1024) as usize];
        let n = match file.read(&mut buf) {
            Ok(0) => {
                send(Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "file shrank during download",
                )));
                return;
            }
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                send(Err(e));
                return;
            }
        };
        buf.truncate(n);
        left -= n as u64;
        if let Some(previous) = held.replace(Bytes::from(buf))
            && !send(Ok(previous))
        {
            return;
        }
    }
    if !file.metadata().is_ok_and(|m| Stamp::of(&m) == stamp) {
        send(Err(io::Error::other("file changed during download")));
        return;
    }
    if let Some(last) = held {
        send(Ok(last));
    }
}

async fn stream(s: Shared, path: String, headers: HeaderMap) -> Result<Response, Failure> {
    let (file, stamp, hash, path) = blocking(move || {
        let (mut file, stamp) = open(&s, &path)?;
        let hash = digest(&s, &path, &mut file, &stamp);
        Ok((file, stamp, hash, path))
    })
    .await?;
    let etag = hash.as_ref().map(|h| format!("\"sha256-{h}\""));
    if !matches(&headers, etag.as_deref()) {
        return Err((StatusCode::PRECONDITION_FAILED, "File changed"));
    }
    let len = stamp.size;
    let mut response = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, "application/octet-stream");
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
    let (start, count) = match wanted(&headers, len, etag.as_deref()) {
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
    let name = utf8_percent_encode(path.rsplit('/').next().unwrap(), NON_ALPHANUMERIC);
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    spawn_blocking(move || {
        pump(file, start, count, stamp, |item| {
            tx.blocking_send(item).is_ok()
        })
    });
    Ok(response
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename*=UTF-8''{name}"),
        )
        .header(header::CONTENT_LENGTH, count)
        .body(Body::from_stream(
            tokio_stream::wrappers::ReceiverStream::new(rx),
        ))
        .unwrap())
}

/// Request body reader with an idle timeout per frame.
struct Incoming {
    body: Body,
    idle: Duration,
    rest: Bytes,
}

impl Incoming {
    fn new(body: Body, idle: Duration) -> Self {
        Self {
            body,
            idle,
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
    Hash(String),
    Verified(Stamp),
}

async fn publish(
    s: &Shared,
    rel: String,
    tmp: files::Staged,
    precondition: Precondition,
) -> Result<(), Failure> {
    // Hash the destination outside the lock; only its identity is re-checked
    // while holding it.
    let expected = match precondition {
        Precondition::New => None,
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
        at.commit(tmp, expected.as_ref())
            .map_err(|e| match e.downcast_ref::<CommitError>() {
                Some(CommitError::Busy) => IN_USE,
                _ => CONFLICT,
            })
    })
    .await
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

fn writable(s: &Share) -> Result<(), Failure> {
    if s.write { Ok(()) } else { Err(READ_ONLY) }
}

/// Validate the destination and check free space before accepting a body.
/// Everything after this runs relative to the returned folder handle.
async fn prepare(s: &Shared, q: &Params, incoming: u64) -> Result<files::Anchor, Failure> {
    let (s, rel, replace) = (s.clone(), q.path.clone(), q.old.is_some());
    blocking(move || {
        let dest = files::resolve(&s.root, &rel).map_err(|_| INVALID)?;
        let at = files::Anchor::new(&s.dir, &rel, true).map_err(|_| INVALID)?;
        let exists = at.exists().map_err(|_| IO_ERROR)?;
        if exists != replace {
            return Err(CONFLICT);
        }
        if space_for(&dest) < incoming.saturating_add(1 << 20) {
            return Err(NO_SPACE);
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
    writable(&s)?;
    let hash = q.hash.ok_or(INVALID)?;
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

async fn upload(
    State(s): State<Shared>,
    Query(q): Query<Params>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, Failure> {
    writable(&s)?;
    let size = declared(&headers)?;
    // A resumable part is one piece of a large file, however short it is.
    let slots = if q.offset.is_none() && size < crate::files::SMALL {
        1
    } else {
        LARGE_SLOTS
    };
    let _permit = s
        .uploads
        .clone()
        .try_acquire_many_owned(slots)
        .map_err(|_| BUSY)?;
    let mut incoming = Incoming::new(body, s.idle);
    if let Some(offset) = q.offset {
        let hash = q.hash.clone().ok_or(INVALID)?;
        if q.size != Some(offset.saturating_add(size)) {
            return Err((
                StatusCode::BAD_REQUEST,
                "Resumable uploads need matching size and offset",
            ));
        }
        let at = Arc::new(prepare(&s, &q, size).await?);
        let part = part_name(&q.path, &hash);
        // Two writers appending to one part file would corrupt it.
        let _writing = try_lock_path(&s.locks, &format!("\0{}\0{part}", q.path))
            .ok_or((StatusCode::CONFLICT, "This upload is already in progress"))?;
        // An open part file is never swept, however long the upload runs.
        let _live = files::Live::new(&part);
        let (target, name) = (at.clone(), part.clone());
        let file = blocking(move || {
            let file = target.part(&name).map_err(|_| IO_ERROR)?;
            let have = file.metadata().map_err(|_| IO_ERROR)?.len();
            if have < offset {
                return Err((
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    "Upload offset is ahead of the host",
                ));
            }
            file.set_len(offset).map_err(|_| IO_ERROR)?;
            Ok(file)
        })
        .await?;
        let mut file = tokio::fs::File::from_std(file);
        file.seek(SeekFrom::Start(offset))
            .await
            .map_err(|_| IO_ERROR)?;
        let mut writer = tokio::io::BufWriter::with_capacity(1 << 20, file);
        let received = incoming.copy(size, &mut writer, None).await;
        // Keep what arrived, so the client can continue from here.
        let flushed = writer.flush().await;
        let _ = writer.get_ref().sync_data().await;
        drop(writer);
        received?;
        flushed.map_err(|_| IO_ERROR)?;
        incoming.finish().await?;
        let tmp = blocking(move || {
            let tmp = at.adopt(&part).map_err(|_| IO_ERROR)?;
            if tmp.hash().ok().as_deref() != Some(hash.as_str()) {
                return Err(CHANGED);
            }
            Ok(tmp)
        })
        .await?;
        let precondition = q.old.map_or(Precondition::New, Precondition::Hash);
        publish(&s, q.path, tmp, precondition).await?;
        return Ok(StatusCode::CREATED);
    }
    let at = prepare(&s, &q, size).await?;
    let tmp = blocking(move || {
        let tmp = at.stage().map_err(|_| IO_ERROR)?;
        let _ = fs2::FileExt::allocate(tmp.as_file(), size);
        Ok(tmp)
    })
    .await?;
    let file = tokio::fs::File::from_std(tmp.reopen().map_err(|_| IO_ERROR)?);
    let mut writer = tokio::io::BufWriter::with_capacity(1 << 20, file);
    let mut digest = Sha256::new();
    let mut count = 0;
    while let Some(chunk) = incoming.next().await? {
        count += chunk.len() as u64;
        if count > size {
            return Err(TOO_LARGE);
        }
        if q.hash.is_some() {
            digest.update(&chunk)
        }
        writer.write_all(&chunk).await.map_err(|_| IO_ERROR)?;
    }
    if count != size || q.hash.is_some_and(|h| h != hex::encode(digest.finalize())) {
        return Err(CHANGED);
    }
    writer.flush().await.map_err(|_| IO_ERROR)?;
    drop(writer);
    let precondition = q.old.map_or(Precondition::New, Precondition::Hash);
    publish(&s, q.path, tmp, precondition).await?;
    Ok(StatusCode::CREATED)
}

/// Moves a file into the share's trash folder, for `sync --two-way --delete`,
/// if it still has the content the client last agreed on (`old`): a file
/// edited on the host since then is kept.
async fn trash(State(s): State<Shared>, Query(q): Query<Params>) -> Result<StatusCode, Failure> {
    writable(&s)?;
    let old = q.old.ok_or(INVALID)?;
    let rel = q.path;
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
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn chunk_list(
    State(s): State<Shared>,
    Query(q): Query<Params>,
) -> Result<Json<files::Chunks>, Failure> {
    let permit = s
        .scans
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
    Query(q): Query<Params>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, Failure> {
    writable(&s)?;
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
    let mut incoming = Incoming::new(body, s.idle);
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
    let at = prepare(&s, &q, size).await?;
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
    let file = tokio::fs::File::from_std(tmp.reopen().map_err(|_| IO_ERROR)?);
    let mut writer = tokio::io::BufWriter::with_capacity(1 << 20, file);
    for op in recipe.ops {
        match op {
            DeltaOp::Copy(offset, len) => {
                source
                    .seek(SeekFrom::Start(offset))
                    .await
                    .map_err(|_| IO_ERROR)?;
                let copied = tokio::io::copy(
                    &mut tokio::io::AsyncReadExt::take(&mut source, len),
                    &mut writer,
                )
                .await
                .map_err(|_| IO_ERROR)?;
                if copied != len {
                    return Err(CONFLICT);
                }
            }
            DeltaOp::Data(len) => incoming.copy(len, &mut writer, None).await?,
        }
    }
    incoming.finish().await?;
    writer.flush().await.map_err(|_| IO_ERROR)?;
    drop(writer);
    let source = source.into_std().await;
    let tmp = blocking(move || {
        if !source.metadata().is_ok_and(|m| Stamp::of(&m) == stamp) {
            return Err(CONFLICT);
        }
        if tmp.hash().ok().as_deref() != Some(hash.as_str()) {
            return Err(CHANGED);
        }
        Ok(tmp)
    })
    .await?;
    publish(&s, q.path, tmp, Precondition::Verified(stamp)).await?;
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
        let r = |v: &str| wanted(&headers(&[(header::RANGE, v)]), 10, Some("\"e\""));
        assert_eq!(r("bytes=2-4"), Want::Part(2, 4));
        assert_eq!(r("bytes=2-"), Want::Part(2, 9));
        assert_eq!(r("bytes=-3"), Want::Part(7, 9));
        assert_eq!(r("bytes=5-100"), Want::Part(5, 9));
        assert_eq!(r("bytes=10-"), Want::Unsatisfiable);
        assert_eq!(r("bytes=4-2"), Want::Unsatisfiable);
        assert_eq!(r("bytes=0-1,4-5"), Want::Full);
        assert_eq!(r("items=1-2"), Want::Full);
        let stale = headers(&[(header::RANGE, "bytes=2-"), (header::IF_RANGE, "\"old\"")]);
        assert_eq!(wanted(&stale, 10, Some("\"e\"")), Want::Full);
        let fresh = headers(&[(header::RANGE, "bytes=2-"), (header::IF_RANGE, "\"e\"")]);
        assert_eq!(wanted(&fresh, 10, Some("\"e\"")), Want::Part(2, 9));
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

    /// HTTP framing keeps a body to its Content-Length, so this guard is only
    /// reachable through a body that yields more than was declared.
    #[tokio::test]
    async fn bodies_longer_than_declared_are_refused() {
        let mut incoming = Incoming::new(Body::from("abcdef"), Duration::from_secs(1));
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
            "k".into(),
            None,
            true,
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
        tokio::time::sleep(Duration::from_millis(300)).await;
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
