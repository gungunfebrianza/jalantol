use crate::{
    files::{self, Chunks, CommitError, DeltaOp, HashCache, Listing, Stamp},
    runlog::item,
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::{
    StatusCode,
    blocking::{Body, Client, RequestBuilder, Response},
    header,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fmt,
    fs::{self, File},
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

/// Parallel transfers per sync.
const WORKERS: usize = 4;
/// Small downloads spend their time waiting for the disk to flush, and flushes
/// that overlap are committed together, so more of them run at once.
const SMALL_WORKERS: usize = 32;
/// Files at least this large are uploaded and downloaded resumably.
const RESUME_MIN: u64 = 4 << 20;
/// A transfer fails when no bytes arrive for this long.
const IDLE: Duration = Duration::from_secs(120);
const CACHE_FILE: &str = ".jalantol-hashes.json";
const LOCK_FILE: &str = ".jalantol-sync.lock";
/// Progress is printed only for transfers at least this large, this often.
const PROGRESS_MIN: u64 = 64 << 20;
const PROGRESS_EVERY: Duration = Duration::from_secs(5);

/// File bytes sent or received over the network by this process, for progress
/// and the transfer summary. Delta transfers count only what travelled.
static MOVED: AtomicU64 = AtomicU64::new(0);

/// Counts what a request body yields towards `MOVED`.
struct Counted<R>(R);
impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        MOVED.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// Bytes for people: `2.5 MB`, `419.4 MB`, `1.2 GB`.
/// Bytes as people write them: 19.6 MB.
pub fn size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.1} kB", b / 1e3)
    } else {
        format!("{bytes} B")
    }
}

/// The access key was refused: retrying cannot help.
pub fn unauthorized(e: &anyhow::Error) -> bool {
    status(e) == Some(StatusCode::UNAUTHORIZED)
}

/// The host could not be reached at all (as opposed to refusing a request).
#[derive(Debug)]
struct Unreachable(String);
impl fmt::Display for Unreachable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Unreachable {}

/// A sync that `--max-change` stopped before it wrote anything.
#[derive(Debug)]
pub struct TooManyChanges(String);
impl fmt::Display for TooManyChanges {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for TooManyChanges {}

/// A two-way sync that left conflicts for someone to resolve: its own exit
/// code, so a scheduled run says so instead of looking like any failure.
#[derive(Debug)]
pub struct Conflicts(String);
impl fmt::Display for Conflicts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Conflicts {}

/// How a two-way sync treats deletions and conflicts.
#[derive(Default)]
pub struct TwoWay {
    /// A file deleted on one side since the last sync, and unchanged on the
    /// other, is moved into the other side's trash folder.
    pub delete: bool,
    /// Conflicts at or below these paths ("" for all) take this computer's version.
    pub keep_local: Vec<String>,
    /// Conflicts at or below these paths ("" for all) take the share's version.
    pub keep_remote: Vec<String>,
}

/// True when `path` is `prefix` or inside it; "" covers everything.
fn under(prefix: &str, path: &str) -> bool {
    prefix.is_empty()
        || path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// `1 conflict`, `2 conflicts`.
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Stops a run before it changes more than `limit` percent of the files on
/// one side: a source that changed that much at once may be damaged, and a
/// sync would spread the damage.
fn check_change(limit: Option<u8>, side: &str, changes: usize, total: usize) -> Result<()> {
    let Some(limit) = limit else { return Ok(()) };
    let total = total.max(1);
    // One edited file alone is not a sign of damage.
    if changes >= 2 && changes * 100 > usize::from(limit) * total {
        return Err(TooManyChanges(format!(
            "stopped before writing anything: this run would overwrite or delete {changes} of the {total} files {side} ({}%), more than --max-change {limit}%. A folder that changed this much at once may be damaged, as by ransomware. See which files with --dry-run and open a few of them; if the change is expected, run once without --max-change",
            changes * 100 / total
        ))
        .into());
    }
    Ok(())
}

/// An error that means "cannot reach the host now", e.g. Tailscale is down.
pub fn unreachable_because(message: String) -> anyhow::Error {
    anyhow::Error::new(Unreachable(message))
}

/// True when the host was asleep, restarting or offline: worth trying later.
pub fn unreachable_error(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<Unreachable>())
}

/// A request that never got an answer, said plainly: either nothing listens
/// at that address and port, or the host cannot be reached at all.
fn unreachable(e: reqwest::Error) -> anyhow::Error {
    let at = e
        .url()
        .and_then(|u| Some(format!("{}:{}", u.host_str()?, u.port_or_known_default()?)))
        .unwrap_or_else(|| "the host".into());
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(&e);
    let mut refused = false;
    while let Some(err) = source {
        if let Some(io) = err.downcast_ref::<io::Error>() {
            refused |= io.kind() == io::ErrorKind::ConnectionRefused;
        }
        source = err.source();
    }
    if refused {
        anyhow::Error::new(Unreachable(format!(
            "nothing is listening at {at}. Check that `jalantol serve` is running there and that the port is right"
        )))
    } else if e.is_timeout() || e.is_connect() {
        anyhow::Error::new(Unreachable(format!(
            "could not reach {at}. Check that the host is awake and Tailscale is connected on both machines (try `tailscale ping`)"
        )))
    } else {
        anyhow!("could not reach Jalantol at {at}: {e}")
    }
}

#[derive(Clone, Copy, Default, Debug)]
struct Features {
    tree: bool,
    range: bool,
    resume: bool,
    delta: bool,
    /// The host takes many small uploads at once.
    small: bool,
    /// The host moves files into its trash for `sync --two-way --delete`.
    trash: bool,
}

impl Features {
    fn parse(value: &str) -> Self {
        let has = |name| value.split(',').any(|f| f.trim() == name);
        Self {
            tree: has("tree"),
            range: has("range"),
            resume: has("resume"),
            delta: has("delta"),
            small: has("small"),
            trash: has("trash"),
        }
    }
}

pub struct Peer {
    client: Client,
    // Uploads cannot use that timeout: it would also cover sending the whole
    // body. The host drops stalled uploads instead, and TCP keepalive detects
    // a vanished peer.
    uploader: Client,
    url: String,
    token: String,
    features: Mutex<Option<Features>>,
}

/// An HTTP error status from the peer.
#[derive(Debug)]
struct HttpError {
    status: StatusCode,
    message: String,
}
impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.status, self.message)
    }
}
impl std::error::Error for HttpError {}

fn status(e: &anyhow::Error) -> Option<StatusCode> {
    e.downcast_ref::<HttpError>().map(|h| h.status)
}

/// Busy, paused or stalled: worth trying again shortly.
fn retryable(e: &anyhow::Error) -> bool {
    status(e).is_some_and(|s| {
        matches!(
            s,
            StatusCode::REQUEST_TIMEOUT
                | StatusCode::LOCKED
                | StatusCode::TOO_MANY_REQUESTS
                | StatusCode::SERVICE_UNAVAILABLE
        )
    })
}

/// A broken connection or a temporary refusal, as opposed to a definite "no".
fn transient(e: &anyhow::Error) -> bool {
    status(e).is_none() || retryable(e) || status(e) == Some(StatusCode::RANGE_NOT_SATISFIABLE)
}

fn failed(response: Response) -> anyhow::Error {
    let status = response.status();
    let message = response.text().unwrap_or_default();
    HttpError { status, message }.into()
}

fn checked(req: RequestBuilder) -> Result<Response> {
    let response = req.send().map_err(unreachable)?;
    if !response.status().is_success() {
        return Err(failed(response));
    }
    Ok(response)
}

/// Send, retrying a few times with backoff while the host is busy.
fn retrying(mut make: impl FnMut() -> Result<RequestBuilder>) -> Result<Response> {
    let mut delay = Duration::from_millis(500);
    let mut attempt = 0;
    loop {
        match checked(make()?) {
            Err(e) if attempt < 4 && retryable(&e) => {
                attempt += 1;
                std::thread::sleep(delay);
                delay *= 2;
            }
            result => return result,
        }
    }
}

fn header_str<'a>(r: &'a Response, name: &str) -> Option<&'a str> {
    r.headers().get(name)?.to_str().ok()
}

fn sha256(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn etag(hash: &str) -> String {
    format!("\"sha256-{hash}\"")
}

/// The hash a download claims to have, which must match what we expect.
fn check_claim(r: &Response, expected: &str) -> Result<()> {
    if let Some(claim) = header_str(r, "x-jalantol-sha256") {
        ensure!(claim == expected, "source changed during transfer");
    }
    Ok(())
}

fn verify_old(cache: &HashCache, rel: &str, dest: &Path, old: &str) -> Result<Stamp> {
    match cache.hash_stamped(rel, dest) {
        Ok((hash, stamp)) if hash == old => Ok(stamp),
        _ => bail!(CommitError::Changed),
    }
}

/// Publish a verified download, replacing `old` only if it is still there.
fn finish(
    tmp: tempfile::NamedTempFile,
    dest: &Path,
    old: Option<&str>,
    rel: &str,
    cache: &HashCache,
) -> Result<()> {
    match old {
        Some(old) => files::commit_over(tmp, dest, &verify_old(cache, rel, dest, old)?),
        None => files::commit_new(tmp, dest),
    }
}

fn eta_text(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

fn receive_with_progress(
    response: &mut Response,
    out: &mut impl Write,
    digest: &mut Sha256,
    total: Option<u64>,
    offset: u64,
    show: bool,
) -> Result<u64> {
    let mut buf = vec![0; 256 * 1024];
    let mut count = 0u64;
    let started = Instant::now();
    let mut last_print: Option<Instant> = None;
    let mut printed = false;
    loop {
        let n = match response.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                if printed {
                    eprintln!();
                }
                return Err(anyhow!(e).context("transfer interrupted"));
            }
        };
        digest.update(&buf[..n]);
        out.write_all(&buf[..n])?;
        count += n as u64;
        MOVED.fetch_add(n as u64, Ordering::Relaxed);
        if show && last_print.is_none_or(|t| t.elapsed() >= Duration::from_millis(200)) {
            let done = offset + count;
            let elapsed = started.elapsed().as_secs_f64();
            let rate = if elapsed >= 0.25 {
                count as f64 / elapsed
            } else {
                0.0
            };
            let line = match total.filter(|&t| t > 0) {
                Some(t) => {
                    let pct = (done.min(t) * 100) / t;
                    let eta = if rate > 1.0 && t > done {
                        format!(
                            " · {} left",
                            eta_text(((t - done) as f64 / rate).ceil() as u64)
                        )
                    } else {
                        String::new()
                    };
                    let speed = if rate > 0.0 {
                        format!(" · {}/s", size(rate as u64))
                    } else {
                        String::new()
                    };
                    format!("  {pct:>3}%  {} / {}{speed}{eta}", size(done), size(t))
                }
                None => format!("  {}", size(done)),
            };
            eprint!("\r\x1b[2K{line}");
            let _ = io::stderr().flush();
            last_print = Some(Instant::now());
            printed = true;
        }
    }
    if printed {
        eprint!("\r\x1b[2K");
        let _ = io::stderr().flush();
    }
    Ok(count)
}

#[derive(Deserialize)]
struct Offset {
    offset: u64,
}

/// Request body of a delta upload: the recipe, then the new bytes it refers to.
struct DeltaBody {
    prefix: io::Cursor<Vec<u8>>,
    file: File,
    ranges: VecDeque<(u64, u64)>,
    left: u64,
}

impl Read for DeltaBody {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.prefix.read(buf)?;
        if n > 0 {
            return Ok(n);
        }
        while self.left == 0 {
            let Some((offset, len)) = self.ranges.pop_front() else {
                return Ok(0);
            };
            self.file.seek(SeekFrom::Start(offset))?;
            self.left = len;
        }
        let want = buf.len().min(self.left.try_into().unwrap_or(usize::MAX));
        let n = self.file.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// The hash cache of a local folder, kept with its state outside it. A real
/// run moves the one versions up to 0.8.4 kept in the folder; a dry run, which
/// writes nothing, reads it where it is.
fn folder_cache(root: &Path, dry_run: bool) -> Result<HashCache> {
    let legacy = root.join(CACHE_FILE);
    let path = if dry_run {
        let path = crate::state::folder(root).join("hashes.json");
        if path.exists() || !legacy.exists() {
            path
        } else {
            legacy
        }
    } else {
        let path = crate::state::create(root)?.join("hashes.json");
        crate::state::adopt(&legacy, &path);
        path
    };
    Ok(HashCache::open(path))
}

/// An exclusive lock on a sync folder, held for the life of the process so two
/// `sync --every` loops cannot interleave writes or state updates. It lives
/// with the folder's state, outside the folder. Versions up to 0.8.4 lock
/// `.jalantol-sync.lock` inside the folder instead, so that one is held too
/// while this runs, and removed when it ends: an older version started on
/// the same folder meanwhile stops with "already running".
pub struct SyncLock {
    _file: File,
    legacy: Option<(File, PathBuf)>,
}

impl SyncLock {
    pub fn acquire(folder: &Path, push: bool) -> Result<Self> {
        if !folder.try_exists()? {
            ensure!(!push, "local source does not exist");
            fs::create_dir_all(folder)?;
        }
        let root = folder.canonicalize()?;
        let open = |path: &Path| {
            File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)
        };
        let running = || {
            anyhow!(
                "another Jalantol sync is already running for {}",
                folder.display()
            )
        };
        let file = open(&crate::state::create(&root)?.join("sync.lock"))?;
        fs2::FileExt::try_lock_exclusive(&file).map_err(|_| running())?;
        let path = root.join(LOCK_FILE);
        let legacy = open(&path)?;
        fs2::FileExt::try_lock_exclusive(&legacy).map_err(|_| running())?;
        Ok(Self {
            _file: file,
            legacy: Some((legacy, path)),
        })
    }
}

impl Drop for SyncLock {
    fn drop(&mut self) {
        // Removed while still locked, so no older version can take it between.
        if let Some((file, path)) = self.legacy.take() {
            let _ = fs::remove_file(&path);
            drop(file);
        }
    }
}

struct Job {
    path: String,
    push: bool,
    hash: String,
    old: Option<String>,
    size: u64,
}

/// Original spellings of path prefixes that differ only by case or Unicode
/// normalization from another prefix in `paths`.
fn colliding<'a>(paths: impl IntoIterator<Item = &'a str>) -> HashSet<String> {
    let mut groups: HashMap<String, HashSet<&str>> = HashMap::new();
    for path in paths {
        let ends = path.match_indices('/').map(|(i, _)| i).chain([path.len()]);
        for end in ends {
            let prefix = &path[..end];
            groups
                .entry(files::fold(prefix))
                .or_default()
                .insert(prefix);
        }
    }
    groups
        .into_values()
        .filter(|g| g.len() > 1)
        .flatten()
        .map(str::to_owned)
        .collect()
}

fn collides(path: &str, colliding: &HashSet<String>) -> bool {
    !colliding.is_empty()
        && path
            .match_indices('/')
            .map(|(i, _)| i)
            .chain([path.len()])
            .any(|end| colliding.contains(&path[..end]))
}

impl Peer {
    pub fn new(host: String) -> Result<Self> {
        let addr = crate::devices::resolve(&host)?;
        let key = crate::key(&addr)?;
        Self::at(addr, key)
    }

    /// A peer that uses `key`, whatever JALANTOL_TOKEN or the key store say.
    pub fn with_key(host: &str, key: String) -> Result<Self> {
        Self::at(crate::devices::resolve(host)?, key)
    }

    /// Lists the share's top folder: proves the host answers and takes the key.
    pub fn check(&self) -> Result<()> {
        self.list("", false).map(drop)
    }

    fn at(addr: std::net::SocketAddrV4, key: String) -> Result<Self> {
        let build = |idle: Option<Duration>| {
            // The blocking client applies its timeout to waiting for the
            // response head and then to each body read separately, which makes
            // it an idle watchdog for downloads that may take hours in total.
            Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .tcp_keepalive(Duration::from_secs(30))
                // Below the host's 30 s idle limit, so pooled connections are
                // not reused just as the host closes them.
                .pool_idle_timeout(Duration::from_secs(20))
                .timeout(idle)
                .build()
        };
        Ok(Self {
            client: build(Some(IDLE))?,
            uploader: build(None)?,
            url: format!("http://{addr}"),
            token: key,
            features: Mutex::new(None),
        })
    }

    /// Remember the host's features from a response that reached a handler
    /// (an older Jalantol sends no feature header).
    fn learn(&self, r: &Response) -> Features {
        // Debugging aid: pretend the host only has these features ("" = legacy).
        let forced = std::env::var("JALANTOL_FEATURES").ok();
        let features = forced
            .as_deref()
            .or(header_str(r, "x-jalantol-features"))
            .map_or_else(Features::default, Features::parse);
        *self.features.lock().unwrap_or_else(PoisonError::into_inner) = Some(features);
        features
    }

    /// Optional protocol features of the host; none for an older Jalantol.
    fn features(&self) -> Features {
        if let Some(f) = *self.features.lock().unwrap_or_else(PoisonError::into_inner) {
            return f;
        }
        if let Ok(forced) = std::env::var("JALANTOL_FEATURES") {
            return Features::parse(&forced);
        }
        match self
            .client
            .get(format!("{}/features", self.url))
            .bearer_auth(&self.token)
            .send()
        {
            Ok(r) if r.status().is_success() || r.status() == StatusCode::NOT_FOUND => {
                self.learn(&r)
            }
            // Paused, unauthorized or unreachable: ask again next time.
            _ => Features::default(),
        }
    }

    fn get_file(&self, path: &str) -> RequestBuilder {
        self.client
            .get(format!("{}/file", self.url))
            .bearer_auth(&self.token)
            .query(&[("path", path)])
    }

    fn list_with(&self, path: &str, flag: (&str, bool)) -> Result<Listing> {
        let req = self
            .client
            .get(format!("{}/list", self.url))
            .bearer_auth(&self.token)
            .query(&[("path", path)])
            .query(&[flag]);
        let response = checked(req)?;
        self.learn(&response);
        Ok(response.json()?)
    }

    fn list(&self, path: &str, recursive: bool) -> Result<Listing> {
        self.list_with(path, ("recursive", recursive))
    }

    /// One level with Merkle folder hashes (hosts with the `tree` feature).
    fn list_tree(&self, path: &str) -> Result<Listing> {
        self.list_with(path, ("tree", true))
    }

    fn chunks(&self, path: &str) -> Result<Chunks> {
        let req = self
            .client
            .get(format!("{}/chunks", self.url))
            .bearer_auth(&self.token)
            .query(&[("path", path)]);
        Ok(checked(req)?.json()?)
    }

    /// Fetch only the subtrees whose Merkle hash differs from the local tree;
    /// identical subtrees are filled in from the local listing.
    fn descend(&self, first: Listing, local: &Listing) -> Result<Listing> {
        let files: BTreeMap<&str, &files::Entry> = local
            .entries
            .iter()
            .filter(|e| !e.dir && e.hash.is_some())
            .map(|e| (e.path.as_str(), e))
            .collect();
        let mine = files::merkle(
            files
                .iter()
                .map(|(p, e)| (*p, e.hash.as_deref().unwrap_or_default())),
            "",
        );
        let same_below = |dir: &str, out: &mut Vec<files::Entry>| {
            if dir.is_empty() {
                out.extend(files.values().map(|e| (*e).clone()));
                return;
            }
            let prefix = format!("{dir}/");
            for (path, entry) in files.range(prefix.as_str()..) {
                if !path.starts_with(&prefix) {
                    break;
                }
                out.push((*entry).clone());
            }
        };
        let mut out = Listing {
            share_id: first.share_id.clone(),
            share_uid: first.share_uid.clone(),
            folder: first.folder.clone(),
            write: first.write,
            ..Listing::default()
        };
        let mut pending = vec![(String::new(), first)];
        let mut requests = 1;
        while let Some((dir, listing)) = pending.pop() {
            out.skipped += listing.skipped;
            out.unreadable.extend(listing.unreadable);
            if listing.tree.is_some() && listing.tree.as_ref() == mine.get(&dir) {
                same_below(&dir, &mut out.entries);
                continue;
            }
            for entry in listing.entries {
                files::validate(&entry.path)?;
                ensure!(
                    entry.path.rsplit_once('/').map_or("", |(p, _)| p) == dir,
                    "unexpected entry {:?} in tree listing",
                    entry.path
                );
                if !entry.dir {
                    out.entries.push(entry);
                } else if entry.hash.is_some() && entry.hash.as_ref() == mine.get(&entry.path) {
                    same_below(&entry.path, &mut out.entries);
                } else {
                    let child = self.list_tree(&entry.path)?;
                    requests += 1;
                    pending.push((entry.path, child));
                }
            }
        }
        if std::env::var_os("JALANTOL_DEBUG").is_some() {
            eprintln!("Merkle comparison: {requests} listing requests");
        }
        Ok(out)
    }

    pub fn ls(&self, path: &str, human: bool) -> Result<()> {
        let list = self.list(path, false)?;
        for e in list.entries {
            if e.dir {
                println!("{:>12}  {}/", "<DIR>", e.path)
            } else if human {
                println!("{:>12}  {}", size(e.size), e.path)
            } else {
                println!("{:>12}  {}", e.size, e.path)
            }
        }
        if list.skipped > 0 {
            eprintln!("Skipped {} hidden or unsupported entries", list.skipped)
        }
        if !list.unreadable.is_empty() {
            eprintln!("{} entries could not be read", list.unreadable.len())
        }
        Ok(())
    }

    pub fn get(&self, path: &str, output: Option<PathBuf>) -> Result<()> {
        use std::io::IsTerminal;
        files::validate(path)?;
        let leaf = path.rsplit('/').next().unwrap();
        let dest = match output {
            Some(out) if out.is_dir() => out.join(leaf),
            Some(out) if out.to_string_lossy().ends_with(['/', '\\']) => {
                fs::create_dir_all(&out)?;
                out.join(leaf)
            }
            Some(out) => out,
            None => PathBuf::from(leaf),
        };
        ensure!(!dest.try_exists()?, "destination already exists");
        let show_progress = io::stderr().is_terminal();
        let (hash, size) = if self.features().range {
            if show_progress {
                eprint!("\r\x1b[2KChecking {path}…");
                let _ = io::stderr().flush();
            }
            let head_res = checked(
                self.client
                    .head(format!("{}/file", self.url))
                    .bearer_auth(&self.token)
                    .query(&[("path", path)]),
            );
            if show_progress {
                eprint!("\r\x1b[2K");
                let _ = io::stderr().flush();
            }
            let head = head_res?;
            (
                header_str(&head, "x-jalantol-sha256").map(str::to_owned),
                // content_length() reports the (empty) body of a HEAD response.
                header_str(&head, "content-length").and_then(|v| v.parse().ok()),
            )
        } else {
            (None, None)
        };
        let cache = HashCache::memory();
        let rel = dest.to_string_lossy().into_owned();
        self.download_with_progress(
            path,
            &dest,
            hash.as_deref(),
            size,
            None,
            &rel,
            &cache,
            show_progress,
        )?;
        println!("Saved {}", dest.display());
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn download(
        &self,
        path: &str,
        dest: &Path,
        expected: Option<&str>,
        size: Option<u64>,
        old: Option<&str>,
        rel: &str,
        cache: &HashCache,
    ) -> Result<()> {
        self.download_with_progress(path, dest, expected, size, old, rel, cache, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn download_with_progress(
        &self,
        path: &str,
        dest: &Path,
        expected: Option<&str>,
        size: Option<u64>,
        old: Option<&str>,
        rel: &str,
        cache: &HashCache,
        progress: bool,
    ) -> Result<()> {
        ensure!(
            old.is_some() || !dest.try_exists()?,
            "destination already exists"
        );
        let features = self.features();
        let Some(hash) = expected else {
            return self.download_plain(path, dest, None, old, rel, cache, progress);
        };
        if let Some(old) = old
            && features.delta
            && features.range
            && dest.metadata().is_ok_and(|m| m.len() >= files::DELTA_MIN)
            && size.is_none_or(|s| s >= files::DELTA_MIN)
        {
            match self.download_delta(path, dest, hash, old) {
                Ok(()) => return Ok(()),
                Err(e) if e.downcast_ref::<CommitError>().is_some() => return Err(e),
                Err(e) => eprintln!("Delta download of {path} failed ({e:#}); fetching it whole"),
            }
        }
        if features.range && size.is_none_or(|s| s >= RESUME_MIN) {
            self.download_resumable(path, dest, hash, old, rel, cache, progress)
        } else {
            self.download_plain(path, dest, Some(hash), old, rel, cache, progress)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn download_plain(
        &self,
        path: &str,
        dest: &Path,
        expected: Option<&str>,
        old: Option<&str>,
        rel: &str,
        cache: &HashCache,
        progress: bool,
    ) -> Result<()> {
        let mut response = retrying(|| Ok(self.get_file(path)))?;
        let size = response.content_length().context("missing file size")?;
        let claimed = header_str(&response, "x-jalantol-sha256").map(str::to_owned);
        if let Some(hash) = expected {
            check_claim(&response, hash)?;
        }
        let mut tmp = files::stage_content(dest)?;
        let mut digest = Sha256::new();
        let count = {
            let mut out = BufWriter::with_capacity(1 << 20, tmp.as_file_mut());
            let count = receive_with_progress(
                &mut response,
                &mut out,
                &mut digest,
                Some(size),
                0,
                progress,
            )?;
            out.flush()?;
            count
        };
        ensure!(count == size, "incomplete transfer");
        if let Some(hash) = expected.or(claimed.as_deref()) {
            ensure!(
                hex::encode(digest.finalize()) == hash,
                "source changed during transfer"
            );
        }
        finish(tmp, dest, old, rel, cache)
    }

    /// Download into `.jalantol-<hash16>.part` beside the target, continuing a
    /// previous attempt with a `Range` request guarded by the content ETag.
    #[allow(clippy::too_many_arguments)]
    fn download_resumable(
        &self,
        path: &str,
        dest: &Path,
        hash: &str,
        old: Option<&str>,
        rel: &str,
        cache: &HashCache,
        progress: bool,
    ) -> Result<()> {
        ensure!(hash.len() == 64, "invalid hash");
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        // Workers (in this process or another) fetching two identical files must
        // not share one part file: the part is locked while in use, and a second
        // download of the same content uses a part of its own.
        let open = |part: &Path| -> Result<Option<File>> {
            let file = File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(part)?;
            match file.try_lock() {
                Ok(()) => Ok(Some(file)),
                Err(fs::TryLockError::WouldBlock) => Ok(None),
                Err(fs::TryLockError::Error(e)) => Err(e.into()),
            }
        };
        let shared = dest.with_file_name(format!(".jalantol-{}.part", &hash[..16]));
        let (part, mut file) = match open(&shared)? {
            Some(file) => (shared, file),
            None => {
                let key = hex::encode(Sha256::digest(format!("{}\0{hash}", files::fold(rel))));
                let own = dest.with_file_name(format!(".jalantol-{}.part", &key[..16]));
                let file = open(&own)?.context("this file is already being downloaded")?;
                (own, file)
            }
        };
        let mut have = file.metadata()?.len();
        let mut digest = Sha256::new();
        if have > 0 {
            file.seek(SeekFrom::Start(0))?;
            have = io::copy(&mut (&file).take(have), &mut digest)?;
        }
        let mut req = self.get_file(path).header(header::IF_RANGE, etag(hash));
        if have > 0 {
            req = req.header(header::RANGE, format!("bytes={have}-"));
        }
        let mut response = req.send().map_err(unreachable)?;
        let total = match response.status() {
            StatusCode::RANGE_NOT_SATISFIABLE if have > 0 => {
                // Already complete, or longer than the file: verify below.
                let total = header_str(&response, "content-range")
                    .and_then(|r| r.strip_prefix("bytes */")?.parse().ok());
                if total != Some(have) {
                    // Longer than the file: start over (without a part file
                    // there is no range request, so this cannot repeat).
                    drop(file);
                    fs::remove_file(&part)?;
                    return self.download_resumable(path, dest, hash, old, rel, cache, progress);
                }
                have
            }
            StatusCode::PARTIAL_CONTENT => {
                let range = header_str(&response, "content-range").unwrap_or_default();
                let (span, total) = range
                    .strip_prefix("bytes ")
                    .and_then(|r| r.split_once('/'))
                    .context("invalid range response")?;
                ensure!(
                    span.split_once('-').map(|(a, _)| a) == Some(have.to_string().as_str()),
                    "invalid range response"
                );
                let total = total.parse()?;
                item!("RESUME  {path}  ({have} of {total} bytes kept)");
                total
            }
            StatusCode::OK => {
                have = 0;
                digest = Sha256::new();
                file.set_len(0)?;
                response.content_length().context("missing file size")?
            }
            _ => return Err(failed(response)),
        };
        if let Err(e) = check_claim(&response, hash) {
            drop(file);
            let _ = fs::remove_file(&part);
            return Err(e);
        }
        file.seek(SeekFrom::Start(have))?;
        let received = {
            let mut out = BufWriter::with_capacity(1 << 20, &mut file);
            let received = receive_with_progress(
                &mut response,
                &mut out,
                &mut digest,
                Some(total),
                have,
                progress,
            );
            // Keep whatever arrived for the next attempt.
            out.flush()?;
            received?
        };
        ensure!(
            have + received == total,
            "incomplete transfer; it will resume"
        );
        if hex::encode(digest.finalize()) != hash {
            drop(file);
            fs::remove_file(&part)?;
            bail!("source changed during transfer");
        }
        drop(file);
        finish(files::adopt(part)?, dest, old, rel, cache)
    }

    /// Rebuild a changed file from chunks of the local copy, fetching only the
    /// missing ranges.
    fn download_delta(&self, path: &str, dest: &Path, hash: &str, old: &str) -> Result<()> {
        let remote = self.chunks(path)?;
        ensure!(remote.hash == hash, "source changed during transfer");
        let (local, stamp) = files::chunks(dest)?;
        ensure!(local.hash == old, CommitError::Changed);
        let have: HashMap<&str, &files::Chunk> =
            local.chunks.iter().map(|c| (c.hash.as_str(), c)).collect();
        let reusable = |c: &files::Chunk| have.get(c.hash.as_str()).filter(|l| l.len == c.len);
        let mut tmp = files::stage_content(dest)?;
        let mut whole = Sha256::new();
        let mut reused = 0;
        {
            let mut out = BufWriter::with_capacity(1 << 20, tmp.as_file_mut());
            let mut source = File::open(dest)?;
            let mut i = 0;
            while i < remote.chunks.len() {
                let chunk = &remote.chunks[i];
                if let Some(mine) = reusable(chunk) {
                    let data = files::read_at(&mut source, mine.offset, mine.len)?;
                    ensure!(sha256(&data) == chunk.hash, CommitError::Changed);
                    whole.update(&data);
                    out.write_all(&data)?;
                    reused += chunk.len;
                    i += 1;
                    continue;
                }
                let mut j = i;
                let mut bytes = 0;
                while j < remote.chunks.len()
                    && reusable(&remote.chunks[j]).is_none()
                    && bytes < 64 << 20
                {
                    bytes += remote.chunks[j].len;
                    j += 1;
                }
                let start = chunk.offset;
                let mut response = checked(
                    self.get_file(path)
                        .header(
                            header::RANGE,
                            format!("bytes={start}-{}", start + bytes - 1),
                        )
                        .header(header::IF_MATCH, etag(hash)),
                )?;
                ensure!(
                    response.status() == StatusCode::PARTIAL_CONTENT,
                    "host ignored the range request"
                );
                for missing in &remote.chunks[i..j] {
                    let mut data = vec![0; usize::try_from(missing.len)?];
                    response.read_exact(&mut data)?;
                    MOVED.fetch_add(missing.len, Ordering::Relaxed);
                    ensure!(
                        sha256(&data) == missing.hash,
                        "source changed during transfer"
                    );
                    whole.update(&data);
                    out.write_all(&data)?;
                }
                i = j;
            }
            out.flush()?;
        }
        ensure!(
            hex::encode(whole.finalize()) == hash,
            "source changed during transfer"
        );
        ensure!(Stamp::of_path(dest)? == stamp, CommitError::Changed);
        files::commit_over(tmp, dest, &stamp)?;
        item!("DELTA  {path}  ({reused} of {} bytes reused)", remote.size);
        Ok(())
    }

    pub fn send(&self, file: &Path, remote: Option<String>) -> Result<()> {
        ensure!(file.is_file(), "select a file");
        let name = file
            .file_name()
            .and_then(|n| n.to_str())
            .context("invalid filename")?;
        let path = remote.as_deref().unwrap_or(name);
        files::validate(path)?;
        self.upload(file, path, &files::hash(file)?, None)?;
        println!("Sent {path}");
        Ok(())
    }

    fn upload(&self, file: &Path, path: &str, hash: &str, old: Option<&str>) -> Result<()> {
        let size = file.metadata()?.len();
        let features = self.features();
        if let Some(old) = old
            && features.delta
            && size >= files::DELTA_MIN
        {
            match self.upload_delta(file, path, hash, old) {
                Ok(()) => return Ok(()),
                Err(e)
                    if e.downcast_ref::<CommitError>().is_some()
                        || matches!(
                            status(&e),
                            Some(StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY)
                        ) =>
                {
                    return Err(e);
                }
                Err(e) => eprintln!("Delta upload of {path} failed ({e:#}); sending it whole"),
            }
        }
        if features.resume && size >= RESUME_MIN {
            return self.upload_resumable(file, path, hash, old, size);
        }
        retrying(|| {
            let mut req = self
                .uploader
                .put(format!("{}/file", self.url))
                .bearer_auth(&self.token)
                .query(&[("path", path), ("hash", hash)]);
            if let Some(old) = old {
                req = req.query(&[("old", old)])
            }
            let input = File::open(file)?;
            let len = input.metadata()?.len();
            Ok(req
                .header("content-length", len)
                .body(Body::sized(Counted(input), len)))
        })?;
        Ok(())
    }

    fn upload_resumable(
        &self,
        file: &Path,
        path: &str,
        hash: &str,
        old: Option<&str>,
        size: u64,
    ) -> Result<()> {
        let mut attempt = 0;
        loop {
            let offset = checked(
                self.client
                    .get(format!("{}/resume", self.url))
                    .bearer_auth(&self.token)
                    .query(&[("path", path), ("hash", hash)]),
            )?
            .json::<Offset>()?
            .offset;
            let offset = if offset > size { 0 } else { offset };
            if offset > 0 && attempt == 0 {
                item!("RESUME  {path}  ({offset} of {size} bytes kept)");
            }
            let mut input = File::open(file)?;
            input.seek(SeekFrom::Start(offset))?;
            let len = size - offset;
            let mut req = self
                .uploader
                .put(format!("{}/file", self.url))
                .bearer_auth(&self.token)
                .query(&[("path", path), ("hash", hash)])
                .query(&[("size", size), ("offset", offset)]);
            if let Some(old) = old {
                req = req.query(&[("old", old)])
            }
            let req = req
                .header("content-length", len)
                .body(Body::sized(Counted(input.take(len)), len));
            match checked(req) {
                Ok(_) => return Ok(()),
                Err(e) if attempt < 3 && transient(&e) => {
                    attempt += 1;
                    eprintln!("Upload of {path} interrupted ({e:#}); resuming");
                    std::thread::sleep(Duration::from_secs(1 << attempt));
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Send only the chunks the host's current version lacks.
    fn upload_delta(&self, file: &Path, path: &str, hash: &str, old: &str) -> Result<()> {
        let remote = self.chunks(path)?;
        ensure!(remote.hash == old, CommitError::Changed);
        let (local, _) = files::chunks(file)?;
        ensure!(local.hash == hash, "source changed during transfer");
        let theirs: HashMap<&str, &files::Chunk> =
            remote.chunks.iter().map(|c| (c.hash.as_str(), c)).collect();
        let mut ops: Vec<DeltaOp> = vec![];
        let mut ranges: VecDeque<(u64, u64)> = VecDeque::new();
        let mut reused = 0;
        for chunk in &local.chunks {
            match theirs
                .get(chunk.hash.as_str())
                .filter(|r| r.len == chunk.len)
            {
                Some(r) => {
                    reused += r.len;
                    match ops.last_mut() {
                        Some(DeltaOp::Copy(offset, len)) if *offset + *len == r.offset => {
                            *len += r.len
                        }
                        _ => ops.push(DeltaOp::Copy(r.offset, r.len)),
                    }
                }
                None => {
                    match ops.last_mut() {
                        Some(DeltaOp::Data(len)) => *len += chunk.len,
                        _ => ops.push(DeltaOp::Data(chunk.len)),
                    }
                    match ranges.back_mut() {
                        Some((offset, len)) if *offset + *len == chunk.offset => *len += chunk.len,
                        _ => ranges.push_back((chunk.offset, chunk.len)),
                    }
                }
            }
        }
        let recipe = serde_json::to_vec(&serde_json::json!({ "ops": ops }))?;
        let mut prefix = u32::try_from(recipe.len())?.to_be_bytes().to_vec();
        prefix.extend(recipe);
        let length = prefix.len() as u64 + ranges.iter().map(|(_, len)| len).sum::<u64>();
        let body = DeltaBody {
            prefix: io::Cursor::new(prefix),
            file: File::open(file)?,
            ranges,
            left: 0,
        };
        checked(
            self.uploader
                .post(format!("{}/delta", self.url))
                .bearer_auth(&self.token)
                .query(&[("path", path), ("hash", hash), ("old", old)])
                .query(&[("size", local.size)])
                .header("content-length", length)
                .body(Body::sized(Counted(body), length)),
        )?;
        item!("DELTA  {path}  ({reused} of {} bytes reused)", local.size);
        Ok(())
    }

    fn transfer(&self, root: &Path, job: &Job, cache: &HashCache) -> Result<()> {
        let file = files::resolve(root, &job.path)?;
        let old = job.old.as_deref();
        if job.push {
            self.upload(&file, &job.path, &job.hash, old)
        } else {
            let size = Some(job.size);
            self.download(
                &job.path,
                &file,
                Some(&job.hash),
                size,
                old,
                &job.path,
                cache,
            )
        }
    }

    /// Run transfers on a small worker pool. A failure is reported and the rest
    /// continue; `done` is called for each success. Returns the failed paths.
    fn run(
        &self,
        root: &Path,
        jobs: &[Job],
        cache: &HashCache,
        done: impl Fn(&Job) + Sync,
    ) -> Vec<String> {
        let failures = Mutex::new(vec![]);
        let (began, before) = (Instant::now(), MOVED.load(Ordering::Relaxed));
        let total: u64 = jobs.iter().map(|j| j.size).sum();
        let finished = AtomicUsize::new(0);
        let over = AtomicBool::new(false);
        // An older host accepts only WORKERS uploads at once.
        let many_uploads = jobs.iter().any(|j| j.push) && self.features().small;
        let (small, rest): (Vec<&Job>, Vec<&Job>) = jobs
            .iter()
            .partition(|j| (!j.push || many_uploads) && j.size < files::SMALL);
        std::thread::scope(|outer| {
            // Ends the progress thread however the workers finish: a panic
            // in one must not leave this scope waiting for it forever.
            struct Over<'a>(&'a AtomicBool);
            impl Drop for Over<'_> {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::Release);
                }
            }
            let _over = Over(&over);
            // A large sync says how it is going, so a long transfer does not
            // look like a hang.
            if total >= PROGRESS_MIN && !crate::runlog::quiet() {
                outer.spawn(|| {
                    let mut last = Instant::now();
                    while !over.load(Ordering::Acquire) {
                        std::thread::sleep(Duration::from_millis(200));
                        if last.elapsed() < PROGRESS_EVERY || over.load(Ordering::Acquire) {
                            continue;
                        }
                        last = Instant::now();
                        let moved = MOVED.load(Ordering::Relaxed).saturating_sub(before);
                        let rate = moved as f64 / began.elapsed().as_secs_f64();
                        eprintln!(
                            "  ... {} of {} files done, {} transferred ({}/s)",
                            finished.load(Ordering::Relaxed),
                            jobs.len(),
                            size(moved),
                            size(rate as u64)
                        );
                    }
                });
            }
            for (jobs, workers) in [(&small, SMALL_WORKERS), (&rest, WORKERS)] {
                let next = AtomicUsize::new(0);
                std::thread::scope(|scope| {
                    for _ in 0..workers.min(jobs.len()) {
                        scope.spawn(|| {
                            // After --max-time, finish the file in progress and stop.
                            while !crate::runlog::stopping()
                                && let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed))
                            {
                                match self.transfer(root, job, cache) {
                                    Ok(()) => done(job),
                                    Err(e) => {
                                        eprintln!("FAILED  {}  ({e:#})", job.path);
                                        failures
                                            .lock()
                                            .unwrap_or_else(PoisonError::into_inner)
                                            .push(job.path.clone());
                                    }
                                }
                                finished.fetch_add(1, Ordering::Relaxed);
                            }
                        });
                    }
                });
            }
        });
        let moved = MOVED.load(Ordering::Relaxed).saturating_sub(before);
        if moved > 0 {
            let seconds = began.elapsed().as_secs_f64();
            println!(
                "Transferred {} in {seconds:.1} s ({}/s)",
                size(moved),
                size((moved as f64 / seconds.max(0.001)) as u64)
            );
        }
        let mut failures = failures
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        failures.sort();
        failures
    }

    /// Where the versions a two-way pair last agreed on are kept, and what
    /// they are. The pair is the share's identity on its computer, so the
    /// same share reached by name or by address keeps one history. History
    /// of hosts and clients up to 0.8.4 (keyed by the address, and kept in
    /// the folder) is picked up; a dry run only reads it.
    fn history(
        &self,
        root: &Path,
        remote: &Listing,
        dry: bool,
    ) -> Result<(PathBuf, BTreeMap<String, String>)> {
        let id = remote
            .share_id
            .as_deref()
            .context("upgrade the host to support two-way sync")?;
        let legacy = hex::encode(Sha256::digest(format!("{}:{id}", self.url)));
        let pair = match &remote.share_uid {
            Some(uid) => hex::encode(Sha256::digest(format!("share:{uid}"))),
            None => legacy.clone(),
        };
        let dir = crate::state::folder(root);
        let path = dir.join(format!("two-way-{}.json", &pair[..32]));
        let older = [
            dir.join(format!("two-way-{}.json", &legacy[..32])),
            root.join(format!(".jalantol-{legacy}.json")),
        ];
        let mut read_from = path.clone();
        if !path.exists() {
            for old in older.iter().filter(|o| **o != path) {
                if !old.exists() {
                    continue;
                }
                if dry {
                    read_from = old.clone();
                } else {
                    crate::state::create(root)?;
                    crate::state::adopt(old, &path);
                }
                break;
            }
        }
        let previous = match read_from.symlink_metadata() {
            Ok(meta) => {
                ensure!(meta.is_file(), "invalid sync history");
                serde_json::from_reader(std::io::BufReader::new(File::open(&read_from)?))
                    .context("invalid sync history. Back up both folders before resetting it")?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(e.into()),
        };
        Ok((path, previous))
    }

    /// Moves `path` into the share's trash, if it still has `hash` there.
    fn trash(&self, path: &str, hash: &str) -> Result<()> {
        retrying(|| {
            Ok(self
                .uploader
                .delete(format!("{}/file", self.url))
                .bearer_auth(&self.token)
                .query(&[("path", path), ("old", hash)]))
        })?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn reconcile(
        &self,
        root: &Path,
        local: Listing,
        remote: Listing,
        dry: bool,
        cache: &HashCache,
        max_change: Option<u8>,
        options: &TwoWay,
    ) -> Result<()> {
        type Hashes = BTreeMap<String, String>;
        fn hashes(list: Listing) -> Result<(Hashes, HashMap<String, u64>)> {
            let mut sizes = HashMap::new();
            let hashes = list
                .entries
                .into_iter()
                .map(|entry| {
                    files::validate(&entry.path)?;
                    sizes.insert(entry.path.clone(), entry.size);
                    Ok((entry.path, entry.hash.context("missing file hash")?))
                })
                .collect::<Result<_>>()?;
            Ok((hashes, sizes))
        }
        /// A file one side deleted since the last sync.
        struct Deletion {
            path: String,
            /// The copy to remove is this computer's (deleted on the share).
            here: bool,
            hash: String,
            baseline: String,
        }
        if options.delete && !self.features().trash {
            let why = "the host is older than this version: upgrade Jalantol there to sync deletions with --delete";
            // A dry run still shows the plan, and says the real run would stop.
            ensure!(dry, "{why}");
            eprintln!("Note: {why}. The deletions below would not run.");
        }
        let (state, previous) = self.history(root, &remote, dry)?;
        let (local, local_sizes) = hashes(local)?;
        let (remote, remote_sizes) = hashes(remote)?;
        let paths: BTreeSet<_> = local.keys().chain(remote.keys()).collect();
        let clashes = colliding(paths.iter().map(|p| p.as_str()));
        let mut next = Hashes::new();
        let mut jobs = vec![];
        let mut deletions = vec![];
        // Printed once --max-change allows the run, so a stopped run does not
        // list transfers as if they had happened.
        let mut plan = vec![];
        let mut used = HashSet::new();
        let (mut sent, mut received, mut conflicts) = (0, 0, 0);
        let restored = "deletions are not synced without --delete";
        for path in paths {
            let baseline = previous.get(path);
            let here = local.get(path);
            let there = remote.get(path);
            if !(here.is_some() && there.is_some()) && collides(path, &clashes) {
                println!("CONFLICT  {path}  (name differs only by case or Unicode form)");
                conflicts += 1;
                if let Some(b) = baseline {
                    next.insert(path.clone(), b.clone());
                }
                continue;
            }
            // Whether --keep-local (`here`) or --keep-remote covers this path.
            let mut keep = |here: bool| {
                let list = if here {
                    &options.keep_local
                } else {
                    &options.keep_remote
                };
                let i = list.iter().position(|p| under(p, path))?;
                used.insert((here, i));
                Some(())
            };
            // Reconcile only when at most one side has changed since agreement.
            // A missing file is restored unless --delete, and a deletion never
            // wins over an edit on the other side.
            let (push, hash, old, note) = match (here, there) {
                (Some(a), Some(b)) if a == b => {
                    next.insert(path.clone(), a.clone());
                    continue;
                }
                (Some(a), None) | (None, Some(a)) => {
                    let push = here.is_some();
                    let deleted = match push {
                        true => "deleted on the share",
                        false => "deleted here",
                    };
                    match baseline {
                        Some(b) if b == a && options.delete => {
                            plan.push(format!(
                                "DELETE  {path}  ({deleted}; moved to the trash {})",
                                if push { "here" } else { "on the share" }
                            ));
                            deletions.push(Deletion {
                                path: path.clone(),
                                here: push,
                                hash: a.clone(),
                                baseline: b.clone(),
                            });
                            continue;
                        }
                        Some(b) if b == a => (push, a, None, format!("  ({deleted}; {restored})")),
                        Some(_) => (
                            push,
                            a,
                            None,
                            format!("  ({deleted}, edited on the other side: kept)"),
                        ),
                        None => (push, a, None, String::new()),
                    }
                }
                (Some(a), Some(b)) if baseline == Some(b) => (true, a, Some(b), String::new()),
                (Some(a), Some(b)) if baseline == Some(a) => (false, b, Some(a), String::new()),
                (Some(a), Some(b)) => {
                    if keep(true).is_some() {
                        (
                            true,
                            a,
                            Some(b),
                            "  (conflict: keeping this computer's version)".into(),
                        )
                    } else if keep(false).is_some() {
                        (
                            false,
                            b,
                            Some(a),
                            "  (conflict: keeping the share's version)".into(),
                        )
                    } else {
                        println!("CONFLICT  {path}  (both versions kept)");
                        conflicts += 1;
                        // Keep a conflict unresolved until both contents agree.
                        continue;
                    }
                }
                (None, None) => continue,
            };
            let direction = if push {
                sent += 1;
                "SEND"
            } else {
                received += 1;
                "GET"
            };
            plan.push(format!("{direction}  {path}{note}"));
            // Until the transfer succeeds, the old agreement still holds.
            if let Some(b) = baseline {
                next.insert(path.clone(), b.clone());
            }
            let sizes = if push { &local_sizes } else { &remote_sizes };
            jobs.push(Job {
                path: path.clone(),
                push,
                hash: hash.clone(),
                old: old.cloned(),
                size: sizes.get(path).copied().unwrap_or_default(),
            });
        }
        for (list, here) in [(&options.keep_local, true), (&options.keep_remote, false)] {
            for (i, path) in list.iter().enumerate() {
                if !used.contains(&(here, i)) {
                    eprintln!(
                        "No conflict at {}: {} only settles conflicts",
                        if path.is_empty() { "." } else { path },
                        if here {
                            "--keep-local"
                        } else {
                            "--keep-remote"
                        }
                    );
                }
            }
        }
        let changes = |push: bool| {
            jobs.iter()
                .filter(|j| j.push == push && j.old.is_some())
                .count()
                + deletions.iter().filter(|d| d.here != push).count()
        };
        let allowed = check_change(max_change, "in this folder", changes(false), local.len())
            .and_then(|()| check_change(max_change, "on the share", changes(true), remote.len()));
        if allowed.is_err() && !dry {
            return allowed;
        }
        for line in &plan {
            item!("{line}");
        }
        let mut failures = vec![];
        if !dry {
            crate::state::create(root)?;
            let save = |map: &Hashes| -> Result<()> {
                files::durable_write(&state, &serde_json::to_vec(map)?)
            };
            for d in &deletions {
                let result = if d.here {
                    files::resolve(root, &d.path)
                        .and_then(|file| verify_old(cache, &d.path, &file, &d.hash))
                        .and_then(|stamp| files::trash_ambient(root, &d.path, &stamp))
                        .map(drop)
                } else {
                    self.trash(&d.path, &d.hash)
                };
                if let Err(e) = result {
                    eprintln!("FAILED  {}  ({e:#})", d.path);
                    failures.push(d.path.clone());
                    next.insert(d.path.clone(), d.baseline.clone());
                }
            }
            let progress = Mutex::new((next, Instant::now()));
            failures.extend(self.run(root, &jobs, cache, |job| {
                let mut guard = progress.lock().unwrap_or_else(PoisonError::into_inner);
                let (map, saved) = &mut *guard;
                map.insert(job.path.clone(), job.hash.clone());
                // Persist progress now and then, so an interrupted run keeps it.
                if saved.elapsed() > Duration::from_secs(2) && save(map).is_ok() {
                    *saved = Instant::now();
                }
            }));
            let (next, _) = progress
                .into_inner()
                .unwrap_or_else(PoisonError::into_inner);
            if next != previous || !state.exists() {
                save(&next)?;
            }
            if options.delete {
                // Files this computer's trash has held for a month go for good.
                let _ = files::empty_trash_ambient(root, files::TRASH_DAYS);
            }
        }
        let mut summary = if dry {
            format!("Plan: {sent} to send, {received} to receive")
        } else {
            format!("Sync: {sent} sent, {received} received")
        };
        if !deletions.is_empty() {
            let n = deletions.len();
            summary += &if dry {
                format!(", {n} to delete")
            } else {
                format!(", {n} deleted")
            };
        }
        summary += &format!(", {}", count(conflicts, "conflict", "conflicts"));
        if !failures.is_empty() {
            summary += &format!(", {} failed", failures.len());
        }
        println!("{summary}");
        allowed?;
        ensure!(
            failures.is_empty(),
            "{} will be retried on the next sync",
            count(failures.len(), "failed transfer", "failed transfers")
        );
        if !dry && conflicts > 0 {
            return Err(Conflicts(format!(
                "{} to resolve: make both versions the same, keep both under different names, or choose one with --keep-local PATH or --keep-remote PATH, then sync again",
                count(conflicts, "conflict", "conflicts")
            ))
            .into());
        }
        Ok(())
    }

    pub fn sync(
        &self,
        folder: &Path,
        push: bool,
        replace: bool,
        dry_run: bool,
        two_way: Option<&TwoWay>,
        max_change: Option<u8>,
    ) -> Result<()> {
        let tree = self.features().tree;
        let first = if tree {
            self.list_tree("")?
        } else {
            self.list("", true)?
        };
        ensure!(
            !(push || two_way.is_some()) || first.write || dry_run,
            "read-only share. Restart with --write to upload"
        );
        let exists = folder.try_exists()?;
        ensure!(!push || exists, "local source does not exist");
        if !exists && !dry_run {
            fs::create_dir_all(folder)?;
        }
        let (root, local, cache) = if exists || !dry_run {
            let root = folder.canonicalize()?;
            let cache = folder_cache(&root, dry_run)?;
            let local = files::list_cached(&root, "", true, true, Some(&cache))?;
            (root, local, cache)
        } else {
            let local = Listing {
                write: true,
                ..Listing::default()
            };
            (folder.to_owned(), local, HashCache::memory())
        };
        let remote = match first.tree {
            Some(_) if local.entries.is_empty() => self.list("", true)?,
            Some(_) => self.descend(first, &local)?,
            None => first,
        };
        if !dry_run {
            let _ = cache.save();
        }
        if local.skipped + remote.skipped > 0 {
            eprintln!(
                "Hidden or unsupported entries skipped: {} local, {} remote",
                local.skipped, remote.skipped
            );
        }
        for (side, list) in [("local", &local.unreadable), ("remote", &remote.unreadable)] {
            for path in list {
                eprintln!("UNREADABLE  {side}  {path}  (in use, vanished or changing; skipped)");
            }
        }
        let result = if let Some(options) = two_way {
            self.reconcile(&root, local, remote, dry_run, &cache, max_change, options)
        } else {
            self.one_way(
                &root, local, remote, push, replace, dry_run, &cache, max_change,
            )
        };
        if !dry_run {
            let _ = cache.save();
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn one_way(
        &self,
        root: &Path,
        local: Listing,
        remote: Listing,
        push: bool,
        replace: bool,
        dry_run: bool,
        cache: &HashCache,
        max_change: Option<u8>,
    ) -> Result<()> {
        let (src, dst) = if push {
            (local, remote)
        } else {
            (remote, local)
        };
        let mut hashes = BTreeMap::new();
        for entry in dst.entries {
            hashes.insert(entry.path, entry.hash.context("missing destination hash")?);
        }
        for entry in &src.entries {
            files::validate(&entry.path)?;
        }
        let clashes = colliding(
            src.entries
                .iter()
                .map(|e| e.path.as_str())
                .chain(hashes.keys().map(String::as_str)),
        );
        let (mut same, mut skipped) = (0, 0);
        let mut jobs = vec![];
        // Printed once --max-change allows the run.
        let mut plan = vec![];
        for entry in src.entries {
            let path = entry.path;
            let hash = entry.hash.context("missing source hash")?;
            let old = hashes.get(&path);
            if old == Some(&hash) {
                same += 1;
                continue;
            }
            if old.is_none() && collides(&path, &clashes) {
                println!("SKIP collision  {path}  (name differs only by case or Unicode form)");
                skipped += 1;
                continue;
            }
            if old.is_some() && !replace {
                println!("SKIP changed  {path}");
                skipped += 1;
                continue;
            }
            let action = if old.is_some() { "UPDATE" } else { "ADD" };
            plan.push(format!("{action}  {path}  ({})", size(entry.size)));
            jobs.push(Job {
                old: old.cloned(),
                path,
                push,
                hash,
                size: entry.size,
            });
        }
        let allowed = check_change(
            max_change,
            if push {
                "on the share"
            } else {
                "in this folder"
            },
            jobs.iter().filter(|j| j.old.is_some()).count(),
            hashes.len(),
        );
        if allowed.is_err() && !dry_run {
            return allowed;
        }
        for line in &plan {
            item!("{line}");
        }
        let failures = if dry_run {
            vec![]
        } else {
            self.run(root, &jobs, cache, |_| {})
        };
        let mut summary = if dry_run {
            format!("Plan: {} to copy", jobs.len())
        } else {
            format!("Sync: {} copied", jobs.len() - failures.len())
        };
        summary += &format!(", {same} identical, {skipped} skipped");
        if !failures.is_empty() {
            summary += &format!(", {} failed", failures.len());
        }
        println!("{summary}");
        if skipped > 0 && !replace {
            eprintln!("Use --replace to update changed files from the source.")
        }
        allowed?;
        ensure!(
            failures.is_empty(),
            "{} will be retried on the next sync",
            count(failures.len(), "failed transfer", "failed transfers")
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_paths_cover_folders_and_counts_read_well() {
        assert!(under("", "a/b"));
        assert!(under("docs", "docs/a") && under("docs", "docs"));
        assert!(!under("docs", "docsx/a") && !under("docs/a", "docs"));
        assert_eq!(count(1, "conflict", "conflicts"), "1 conflict");
        assert_eq!(count(0, "conflict", "conflicts"), "0 conflicts");
    }

    #[test]
    fn sizes_read_like_people_write_them() {
        assert_eq!(size(46), "46 B");
        assert_eq!(size(2_493_302), "2.5 MB");
        assert_eq!(size(419_430_400), "419.4 MB");
        assert_eq!(size(1_200_000_000), "1.2 GB");
    }

    #[test]
    fn a_closed_port_is_explained_in_one_line() {
        // A port just freed can be taken by a test running beside this one
        // before the request reaches it: try a few, keep the first refused.
        let mut last = String::new();
        for _ in 0..10 {
            let port = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            let e = Client::new()
                .get(format!("http://127.0.0.1:{port}/list"))
                .send()
                .map_err(unreachable)
                .unwrap_err();
            last = format!("{e:#}");
            if last.starts_with(&format!("nothing is listening at 127.0.0.1:{port}")) {
                assert!(!last.contains("/list"), "{last}");
                return;
            }
        }
        panic!("no refused connection in ten tries: {last}");
    }

    #[test]
    fn collisions_cover_case_unicode_and_folders() {
        let paths = [
            "Photo.jpg",
            "photo.jpg",
            "cafe\u{301}",
            "café",
            "Docs/a",
            "docs/b",
            "x/y",
        ];
        let found = colliding(paths);
        for p in paths.iter().take(6) {
            assert!(collides(p, &found), "{p}");
        }
        assert!(!collides("x/y", &found));
        assert!(colliding(["a", "b", "a/b"]).is_empty());
    }

    #[test]
    fn features_parse() {
        let f = Features::parse("tree, range,delta");
        assert!(f.tree && f.range && f.delta && !f.resume);
        assert!(!Features::default().tree);
    }
}
