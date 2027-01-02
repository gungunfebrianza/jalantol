use crate::{
    access::{Answer, Proposal},
    files::{self, Chunks, CommitError, DeltaOp, HashCache, Listing, Stamp},
    harden::Secret,
    runlog::item,
    server::{Item, Outcome, TRAILER},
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
pub const WORKERS: usize = 4;
/// Small downloads spend their time waiting for the disk to flush, and flushes
/// that overlap are committed together, so more of them run at once.
const SMALL_WORKERS: usize = 32;
/// Writers for files that come many to an answer; see [`SMALL_WORKERS`].
const SAVERS: usize = 96;
/// New files up to this size travel many to a request when the host takes that.
pub const SMALL: u64 = files::SMALL;
/// Files at least this large are uploaded and downloaded resumably.
const RESUME_MIN: u64 = 4 << 20;
/// A transfer fails when no bytes arrive for this long.
const IDLE: Duration = Duration::from_secs(120);
/// How long a transfer waits for a host that answered before and went away:
/// restarting, or back from sleep or another network.
const PATIENCE: Duration = Duration::from_secs(60);
const CACHE_FILE: &str = ".jalantol-hashes.json";
const LOCK_FILE: &str = ".jalantol-sync.lock";
/// Progress is printed for transfers at least this large, this often.
const PROGRESS_MIN: u64 = 4 << 20;
const PROGRESS_EVERY: Duration = Duration::from_secs(2);

/// File bytes sent or received over the network by this process, for progress
/// and the transfer summary. Delta transfers count only what travelled.
static MOVED: AtomicU64 = AtomicU64::new(0);

/// Bytes sent and received by this process so far.
pub fn moved() -> u64 {
    MOVED.load(Ordering::Relaxed)
}

/// Counts what a request body yields towards `MOVED`, with optional rate limiting.
struct Counted<R> {
    inner: R,
    limiter: Option<std::sync::Arc<crate::server::RateLimiter>>,
}
impl<R> Counted<R> {
    fn new(inner: R, limiter: Option<std::sync::Arc<crate::server::RateLimiter>>) -> Self {
        Self { inner, limiter }
    }
}
impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            if let Some(lim) = &self.limiter {
                lim.throttle_blocking(n as u64);
            }
            MOVED.fetch_add(n as u64, Ordering::Relaxed);
        }
        Ok(n)
    }
}

struct SendProgress<R> {
    inner: R,
    total: u64,
    sent: u64,
    offset: u64,
    started: Instant,
    last_print: Option<Instant>,
    prev_len: usize,
    show: bool,
    limiter: Option<std::sync::Arc<crate::server::RateLimiter>>,
}
impl<R> SendProgress<R> {
    fn new(
        inner: R,
        total: u64,
        offset: u64,
        show: bool,
        limiter: Option<std::sync::Arc<crate::server::RateLimiter>>,
    ) -> Self {
        Self {
            inner,
            total,
            sent: 0,
            offset,
            started: Instant::now(),
            last_print: None,
            prev_len: 0,
            show,
            limiter,
        }
    }
    fn clear(&mut self) {
        if self.prev_len > 0 {
            eprint!("\r{}\r", " ".repeat(self.prev_len));
            let _ = io::stderr().flush();
            self.prev_len = 0;
        }
    }
}
impl<R: Read> Read for SendProgress<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n == 0 {
            self.clear();
            return Ok(0);
        }
        if let Some(lim) = &self.limiter {
            lim.throttle_blocking(n as u64);
        }
        self.sent += n as u64;
        MOVED.fetch_add(n as u64, Ordering::Relaxed);
        if self.show
            && self
                .last_print
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(200))
        {
            let done = self.offset + self.sent;
            let elapsed = self.started.elapsed().as_secs_f64();
            let rate = if elapsed >= 0.25 {
                self.sent as f64 / elapsed
            } else {
                0.0
            };
            let pct = (done.min(self.total) * 100)
                .checked_div(self.total)
                .unwrap_or(100);
            let speed = if rate > 0.0 {
                format!(" · {}/s", size(rate as u64))
            } else {
                String::new()
            };
            let eta = if rate > 1.0 && self.total > done {
                format!(
                    " · {} left",
                    eta_text(((self.total - done) as f64 / rate).ceil() as u64)
                )
            } else {
                String::new()
            };
            let line = format!(
                "  {pct:>3}%  {} / {}{speed}{eta}",
                size(done),
                size(self.total)
            );
            let len = line.chars().count();
            let pad = " ".repeat(self.prev_len.saturating_sub(len));
            eprint!("\r{line}{pad}");
            let _ = io::stderr().flush();
            self.last_print = Some(Instant::now());
            self.prev_len = len;
        }
        Ok(n)
    }
}
impl<R> Drop for SendProgress<R> {
    fn drop(&mut self) {
        self.clear();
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

/// A connection that broke while something was on its way.
#[derive(Debug)]
struct Interrupted(String);
impl fmt::Display for Interrupted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Interrupted {}

/// True for a broken connection, as opposed to an answer or a local problem.
fn broken(e: &anyhow::Error) -> bool {
    e.chain()
        .any(|c| c.is::<Interrupted>() || c.is::<Unreachable>() || c.is::<reqwest::Error>())
}

fn patience() -> Duration {
    // For the tests, which cannot wait a minute.
    std::env::var("JALANTOL_PATIENCE")
        .ok()
        .and_then(|s| s.parse().ok())
        .map_or(PATIENCE, Duration::from_secs)
}

/// The tries of one request or transfer.
#[derive(Default)]
struct Tries {
    /// When it first failed without getting further since.
    since: Option<Instant>,
    /// Failures in a row that got no further, of a host that does answer.
    stuck: u32,
    at: u64,
    /// Whether anything was tried again, so an earlier try may have worked.
    again: bool,
}

impl Tries {
    /// Notes that `at` bytes are there now.
    fn got(&mut self, at: u64) {
        if at > self.at {
            *self = Self {
                at,
                again: self.again,
                ..Self::default()
            };
        }
    }

    /// Waits as long as makes sense after `e`. False: give up.
    fn again(&mut self, peer: &Peer, e: &anyhow::Error) -> bool {
        let since = self.since.get_or_insert_with(Instant::now).elapsed();
        if since >= patience() || crate::runlog::stopping() {
            return false;
        }
        if !unreachable_error(e) {
            self.stuck += 1;
            if self.stuck > 4 {
                return false;
            }
        }
        self.again = true;
        if broken(e) || status(e) == Some(StatusCode::RANGE_NOT_SATISFIABLE) {
            return peer.await_host(e);
        }
        if retryable(e) {
            std::thread::sleep(Duration::from_millis(250) * (1 << self.stuck.min(4)));
            return true;
        }
        false
    }
}

/// Whether the host answers, over all requests to it.
#[derive(Default)]
struct Contact {
    /// It answered at least once.
    ever: bool,
    /// Since when it does not.
    lost: Option<Instant>,
    /// Downloads left and allowed, of a share with `--max-downloads`.
    downloads: Option<(u64, u64)>,
}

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

/// What neither side could be read of, for the end of a run.
fn unreadable(local: &Listing, remote: &Listing) -> Vec<String> {
    let mut all: Vec<String> = local.unreadable.clone();
    all.extend(remote.unreadable.iter().map(|p| format!("{p} (share)")));
    all
}

/// The part of a summary about them; a logged run's last line says it too.
fn not_read(paths: &[String]) -> String {
    let Some(first) = paths.first() else {
        return String::new();
    };
    let n = count(paths.len(), "file or folder", "files or folders");
    crate::runlog::remark(format!("{n} could not be read: {first}"));
    format!(", {} could not be read", paths.len())
}

/// `1 conflict`, `2 conflicts`.
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Asks a host's `/file` to remove an empty folder instead of a file.
pub const FOLDER: &str = "folder";

/// What a listing could not read, or holds but does not sync, such as a link.
/// Something is there, so it never counts as deleted.
struct Unknown(HashSet<String>);
impl Unknown {
    fn of(list: &Listing) -> Self {
        let paths = list.unreadable.iter().chain(&list.special);
        Self(paths.cloned().collect())
    }
    /// Whether `path` is one of them or inside one.
    fn covers(&self, path: &str) -> bool {
        !self.0.is_empty()
            && (self.0.contains(path) || ancestors(path).any(|dir| self.0.contains(dir)))
    }
}

/// The folders `path` is in: `a/b/c` is in `a/b` and `a`.
fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(path.rsplit_once('/'), |(dir, _)| dir.rsplit_once('/')).map(|(d, _)| d)
}

/// One side of a two-way sync, for [`FolderPlan`].
struct Side<'a> {
    files: &'a BTreeMap<String, String>,
    empty: &'a [String],
    unknown: &'a Unknown,
    /// Files this run moves to this side's trash.
    trashed: HashSet<&'a str>,
}
impl Side<'_> {
    fn folders(&self) -> BTreeSet<&str> {
        let inside = self.files.keys().flat_map(|f| ancestors(f));
        let empty = self.empty.iter();
        inside
            .chain(empty.flat_map(|d| std::iter::once(d.as_str()).chain(ancestors(d))))
            .collect()
    }
}

/// What a two-way sync does with folders that hold no files. The history
/// remembers them as `path/`, so a folder deleted on one side does not come
/// back from the other as an empty one.
#[derive(Default)]
struct FolderPlan {
    /// Folders to make and to remove: on this computer, and on the share.
    make: [Vec<String>; 2],
    remove: [Vec<String>; 2],
    /// Folders both sides have, or that are left as they are.
    keep: Vec<String>,
}
impl FolderPlan {
    fn new(
        previous: &BTreeMap<String, String>,
        sides: &[Side; 2],
        delete: bool,
        clashes: &HashSet<String>,
    ) -> Self {
        let known = |dir: &str| {
            let prefix = format!("{dir}/");
            let mut below = previous.range(prefix.clone()..);
            below.next().is_some_and(|(k, _)| k.starts_with(&prefix))
        };
        let folders = [sides[0].folders(), sides[1].folders()];
        let mut plan = Self::default();
        for (i, side) in sides.iter().enumerate() {
            let (other, theirs) = (&sides[1 - i], &folders[1 - i]);
            let unsure = |dir: &str| {
                other.unknown.covers(dir) || other.files.contains_key(dir) || collides(dir, clashes)
            };
            for dir in side.empty {
                if theirs.contains(dir.as_str()) || (known(dir) && (unsure(dir) || !delete)) {
                    plan.keep.push(dir.clone());
                } else if !known(dir) && !unsure(dir) {
                    plan.make[1 - i].push(dir.clone());
                }
            }
            if !delete {
                continue;
            }
            let staying: HashSet<&str> = side
                .files
                .keys()
                .filter(|f| !side.trashed.contains(f.as_str()))
                .flat_map(|f| ancestors(f))
                .collect();
            // Deepest first, so a folder is empty when its turn comes.
            for dir in folders[i].iter().rev() {
                if !theirs.contains(dir) && !staying.contains(dir) && known(dir) && !unsure(dir) {
                    plan.remove[i].push((*dir).to_owned());
                }
            }
        }
        plan
    }
}

/// `sync --delete` without `--max-change` still stops before it deletes a
/// large part of one side: a disk that is not connected looks like a folder
/// where everything was deleted. Small tidying up stays possible.
fn check_deletions(
    source: &str,
    side: &str,
    deleted: usize,
    total: usize,
    gone: bool,
) -> Result<()> {
    if (gone && deleted >= 2) || (deleted >= 10 && deleted * 100 > 30 * total) {
        return Err(TooManyChanges(format!(
            "stopped before writing anything: {deleted} of the {total} files {side} would be deleted, because they are gone {source}. Check that it is complete, for example that its disk is connected. See the files with --dry-run; if the deletions are right, run once with --max-change 100"
        ))
        .into());
    }
    Ok(())
}

/// A two-way sync where one side is suddenly empty, as when its disk is not
/// connected, would copy everything back to it: onto the disk it is mounted
/// on, instead of the one it belongs on.
fn check_restores(side: &str, source: &str, restores: usize, gone: bool) -> Result<()> {
    if gone && restores >= 2 {
        return Err(TooManyChanges(format!(
            "stopped before writing anything: all {restores} files {side} are gone since the last sync, so they would be copied back from {source}. Check that it is complete, for example that its disk is connected. If they should come back, run once with --max-change 100"
        ))
        .into());
    }
    Ok(())
}

/// How often a sync writes its history while files arrive: a history of a
/// million files is over 100 MB, and writing it should not be most of the work.
fn save_every(files: usize) -> Duration {
    Duration::from_secs(2 + (files / 10_000) as u64)
}

/// How to settle these conflicts, for the end of a run.
fn settle_hint(conflicts: &[String], clashing: &[String]) -> String {
    let choosable: Vec<&String> = conflicts.iter().filter(|p| !clashing.contains(p)).collect();
    let mut hint = match choosable.first() {
        Some(p) if choosable.len() == 1 => format!(
            "make both versions the same, keep both under different names, or choose one with --keep-local \"{p}\" or --keep-remote \"{p}\""
        ),
        Some(p) => format!(
            "make both versions the same, keep both under different names, or choose one with --keep-local \"{p}\" / --keep-remote \"{p}\" (or \".\" for all)"
        ),
        None => String::new(),
    };
    if let Some(p) = clashing.first() {
        if !hint.is_empty() {
            hint += ". ";
        }
        hint += &format!(
            "Names that differ only by case or Unicode form, such as \"{p}\", cannot be kept side by side: rename or remove one of them"
        );
    }
    hint
}

/// A file renamed on one side so that only its case or Unicode form
/// changed, as from `Report.pdf` to `report.pdf`. On a disk that does not
/// tell such names apart, the two cannot be side by side; the rename is
/// made on the other side too.
struct CaseRename {
    from: String,
    to: String,
    /// The rename is made on this computer (it was renamed on the share).
    here: bool,
    /// What the side that still has `from` has there: what both agreed on.
    hash: String,
    /// What the renamed side has at `to`, and its size.
    theirs: String,
    size: u64,
}

/// The [`CaseRename`]s among `paths`: two names in the same folder that
/// fold to the same, the old one as both last agreed on and still unchanged
/// on one side, the new one only on the other side.
fn case_renames(
    paths: &BTreeSet<&String>,
    previous: &BTreeMap<String, String>,
    local: &BTreeMap<String, String>,
    remote: &BTreeMap<String, String>,
    clashes: &HashSet<String>,
) -> Vec<CaseRename> {
    if clashes.is_empty() {
        return vec![];
    }
    let mut groups: HashMap<String, Vec<&String>> = HashMap::new();
    for path in paths.iter().filter(|p| clashes.contains(p.as_str())) {
        groups.entry(files::fold(path)).or_default().push(path);
    }
    let folder = |p: &str| p.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
    let mut out = vec![];
    for names in groups.values() {
        let [a, b] = names.as_slice() else { continue };
        if folder(a) != folder(b) {
            continue;
        }
        let (from, to) = match (previous.get(*a), previous.get(*b)) {
            (Some(_), None) => (*a, *b),
            (None, Some(_)) => (*b, *a),
            _ => continue,
        };
        let agreed = &previous[from];
        let rename = |here: bool| {
            let (kept, renamed) = if here {
                (local, remote)
            } else {
                (remote, local)
            };
            (kept.get(from) == Some(agreed)
                && !kept.contains_key(to.as_str())
                && !renamed.contains_key(from.as_str()))
            .then(|| renamed.get(to.as_str()).cloned())
            .flatten()
            .map(|theirs| CaseRename {
                from: from.clone(),
                to: to.clone(),
                here,
                hash: agreed.clone(),
                theirs,
                size: 0,
            })
        };
        out.extend(rename(true).or_else(|| rename(false)));
    }
    out.sort_by(|x, y| x.from.cmp(&y.from));
    out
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
            "stopped before writing anything: this run would overwrite or delete {changes} of the {total} files {side} ({}%), more than --max-change {limit}%. A folder that changed this much at once may be damaged, as by ransomware. See which files with --dry-run and open a few of them; if the change is expected, run once with --max-change 100",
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
        // Without the address, which holds the path and a token.
        let e = e.without_url();
        anyhow::Error::new(Interrupted(format!("the connection to {at} broke: {e}")))
    }
}

#[derive(Clone, Copy, Default, Debug)]
struct Features {
    tree: bool,
    range: bool,
    resume: bool,
    delta: bool,
    stream: bool,
    batch: bool,
    keep: bool,
    offer: bool,
    /// The host takes many small uploads at once.
    small: bool,
    /// The host moves files into its trash for `sync --two-way --delete`.
    trash: bool,
    /// The host sends many small files in one answer.
    files: bool,
    /// The host takes empty folders in a batch.
    dirs: bool,
    /// The host lists its empty folders and removes them for a sync.
    rmdir: bool,
}

impl Features {
    fn parse(value: &str) -> Self {
        let has = |name| value.split(',').any(|f| f.trim() == name);
        Self {
            tree: has("tree"),
            range: has("range"),
            resume: has("resume"),
            delta: has("delta"),
            stream: has("stream"),
            batch: has("batch"),
            keep: has("keep"),
            offer: has("offer"),
            small: has("small"),
            trash: has("trash"),
            files: has("files"),
            dirs: has("dirs"),
            rmdir: has("rmdir"),
        }
    }
}

/// How new files are placed on the host.
#[derive(Clone, Default)]
pub struct How {
    /// Keep both files when a name is taken.
    pub keep: bool,
    /// An offer the host's owner accepted.
    pub offer: Option<String>,
}

impl How {
    fn query(&self) -> Vec<(&'static str, &str)> {
        let keep = self.keep.then_some(("keep", "true"));
        let offer = self.offer.as_deref().map(|id| ("offer", id));
        keep.into_iter().chain(offer).collect()
    }
}

/// True when the host wants its owner to accept the files first.
pub fn must_ask(e: &anyhow::Error) -> bool {
    status(e) == Some(StatusCode::PRECONDITION_REQUIRED)
}

/// An upload body that hashes the file as it is read and ends with the hash,
/// so the file is read once. If the file changed meanwhile, the checksum is
/// zeros, which the host refuses.
struct Hashed {
    sent: std::sync::Arc<AtomicU64>,
    file: io::Take<File>,
    digest: Option<Sha256>,
    stamp: Stamp,
    end: io::Cursor<Vec<u8>>,
}

impl Read for Hashed {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(digest) = &mut self.digest {
            let n = self.file.read(buf)?;
            if n > 0 || buf.is_empty() {
                digest.update(&buf[..n]);
                self.sent.fetch_add(n as u64, Ordering::Relaxed);
                return Ok(n);
            }
            let same =
                self.file.limit() == 0 && Stamp::of(&self.file.get_ref().metadata()?) == self.stamp;
            if self.file.limit() > 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let hash = self.digest.take().map(|d| hex::encode(d.finalize()));
            self.end = io::Cursor::new(match hash {
                Some(hash) if same => hash.into_bytes(),
                _ => vec![b'0'; TRAILER as usize],
            });
        }
        self.end.read(buf)
    }
}

pub struct Peer {
    client: Client,
    // Uploads cannot use that timeout: it would also cover sending the whole
    // body. The host drops stalled uploads instead, and TCP keepalive detects
    // a vanished peer.
    uploader: Client,
    url: String,
    token: Secret,
    features: Mutex<Option<Features>>,
    json_out: AtomicBool,
    limiter: Option<std::sync::Arc<crate::server::RateLimiter>>,
    contact: Mutex<Contact>,
    /// The folder of the share that paths are relative to, for `get` of a
    /// folder; unset for the whole share.
    base: std::sync::OnceLock<String>,
    /// What the last sync wrote, so `--watch` does not take it for a change.
    wrote: Mutex<Wrote>,
}

/// Paths a sync wrote or removed: in the local folder, and on the share.
#[derive(Default)]
pub struct Wrote {
    pub here: HashSet<String>,
    pub share: HashSet<String>,
}

/// A change the share's event stream told about.
pub enum Change {
    /// A file or folder arrived at, or was removed from, this path.
    At(String),
    /// Something changed, it does not say what.
    Unknown,
}

/// An HTTP error status from the peer.
#[derive(Debug)]
struct HttpError {
    status: StatusCode,
    message: String,
}
impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // An answer to HEAD has no text.
        match self.message.trim() {
            "" => write!(f, "{}", self.status),
            why => write!(f, "{}: {why}", self.status),
        }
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

fn failed(response: Response) -> anyhow::Error {
    let status = response.status();
    let message = response.text().unwrap_or_default();
    HttpError { status, message }.into()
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

/// Where an upload was saved, when that is not where it was sent to.
fn saved_elsewhere(r: &Response, path: &str) -> Option<String> {
    let raw = header_str(r, "x-jalantol-saved")?;
    let at = percent_encoding::percent_decode_str(raw)
        .decode_utf8()
        .ok()?;
    another_name(at.into_owned(), path)
}

/// `at` when it is a usable name other than `path`; it comes from the host.
fn another_name(at: String, path: &str) -> Option<String> {
    (at != path && files::validate(&at).is_ok()).then_some(at)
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

/// Where a large download with this hash is collected.
fn part_of(dest: &Path, hash: &str) -> PathBuf {
    let short = hash.get(..16).unwrap_or(hash);
    dest.with_file_name(format!(".jalantol-{short}.part"))
}

/// Publish a verified download, replacing `old` only if it is still there, and
/// seed `HashCache` so the next sync does not re-hash every downloaded file.
fn finish(
    tmp: tempfile::NamedTempFile,
    dest: &Path,
    old: Option<&str>,
    rel: &str,
    cache: &HashCache,
    hash: Option<&str>,
) -> Result<()> {
    publish(tmp, dest, old, rel, cache, hash)?;
    files::sync_parent(dest)
}

/// [`finish`] without making the name durable, which is done once per folder.
fn publish(
    tmp: tempfile::NamedTempFile,
    dest: &Path,
    old: Option<&str>,
    rel: &str,
    cache: &HashCache,
    hash: Option<&str>,
) -> Result<()> {
    match old {
        Some(old) => files::publish_over(tmp, dest, &verify_old(cache, rel, dest, old)?)?,
        None => files::publish_new(tmp, dest)?,
    }
    if let (Some(hash), Ok(stamp)) = (hash, Stamp::of_path(dest)) {
        cache.put(rel, stamp, hash.to_owned());
    }
    Ok(())
}

/// Writes one file of a batch, if it is what was planned.
fn save_small(root: &Path, job: &Job, data: &[u8], cache: &HashCache) -> Result<()> {
    ensure!(sha256(data) == job.hash, "source changed during transfer");
    let dest = files::resolve(root, &job.path)?;
    let old = job.old.as_deref();
    ensure!(
        old.is_some() || !dest.try_exists()?,
        "destination already exists"
    );
    let mut tmp = files::stage_content(&dest)?;
    tmp.write_all(data)?;
    publish(tmp, &dest, old, &job.path, cache, Some(&job.hash))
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
    limiter: Option<&crate::server::RateLimiter>,
) -> Result<u64> {
    let buf_len = total
        .and_then(|t| usize::try_from(t).ok())
        .map_or(256 * 1024, |n| n.clamp(4096, 256 * 1024));
    let mut buf = vec![0; buf_len];
    let mut count = 0u64;
    let started = Instant::now();
    let mut last_print: Option<Instant> = None;
    let mut prev_len = 0usize;
    loop {
        let n = match response.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                if prev_len > 0 {
                    eprintln!();
                }
                return Err(Interrupted(format!("transfer interrupted: {e}")).into());
            }
        };
        if let Some(lim) = limiter {
            lim.throttle_blocking(n as u64);
        }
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
            let len = line.chars().count();
            let pad = " ".repeat(prev_len.saturating_sub(len));
            eprint!("\r{line}{pad}");
            let _ = io::stderr().flush();
            last_print = Some(Instant::now());
            prev_len = len;
        }
    }
    if prev_len > 0 {
        eprint!("\r{}\r", " ".repeat(prev_len));
        let _ = io::stderr().flush();
    }
    Ok(count)
}

#[derive(Deserialize)]
struct Offered {
    id: String,
    state: Answer,
}

#[derive(Deserialize)]
struct Offset {
    offset: u64,
}

/// Request body of a delta upload: the recipe, then the new bytes it refers to.
struct DeltaBody {
    prefix: io::Cursor<Vec<u8>>,
    file: io::BufReader<File>,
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
    _live: files::Live,
    legacy: Option<(File, PathBuf)>,
}

/// Another sync of the same folder is running.
#[derive(Debug)]
pub struct Running(String);
impl fmt::Display for Running {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "another Jalantol sync is already running for {}", self.0)
    }
}
impl std::error::Error for Running {}

impl SyncLock {
    /// [`acquire`](Self::acquire), after waiting up to `limit` for another
    /// sync of the folder: two scheduled runs at once are not a mistake.
    pub fn wait(folder: &Path, push: bool, limit: Duration) -> Result<Self> {
        let began = Instant::now();
        loop {
            match Self::acquire(folder, push) {
                Err(e) if e.is::<Running>() && began.elapsed() < limit => {
                    std::thread::sleep(Duration::from_secs(1));
                }
                other => return other,
            }
        }
    }

    /// Whether another sync of `folder` holds its lock now. Makes nothing.
    pub fn busy(folder: &Path) -> bool {
        let Ok(root) = folder.canonicalize() else {
            return false;
        };
        let Ok(file) = File::open(crate::state::folder(&root).join("sync.lock")) else {
            return false;
        };
        fs2::FileExt::try_lock_exclusive(&file).is_err()
    }

    pub fn acquire(folder: &Path, push: bool) -> Result<Self> {
        if !folder.try_exists()? {
            ensure!(!push, "local source does not exist");
            refuse_missing(folder)?;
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
        let running = || anyhow::Error::new(Running(folder.display().to_string()));
        let file = open(&crate::state::create(&root)?.join("sync.lock"))?;
        fs2::FileExt::try_lock_exclusive(&file).map_err(|_| running())?;
        let path = root.join(LOCK_FILE);
        let legacy = open(&path)?;
        fs2::FileExt::try_lock_exclusive(&legacy).map_err(|_| running())?;
        let live = files::Live::new(LOCK_FILE);
        crate::runlog::register_cleanup(path.clone());
        Ok(Self {
            _file: file,
            _live: live,
            legacy: Some((legacy, path)),
        })
    }
}

impl Drop for SyncLock {
    fn drop(&mut self) {
        crate::runlog::clear_cleanup();
        // Removed while still locked, so no older version can take it between.
        if let Some((file, path)) = self.legacy.take() {
            let _ = fs::remove_file(&path);
            drop(file);
        }
    }
}

/// Where the state of `folder` would be kept if it existed: the canonical
/// path it had, as far as the folders above it still tell.
fn missing_root(folder: &Path) -> Option<PathBuf> {
    let abs = std::path::absolute(folder).ok()?;
    let mut rest = vec![];
    let mut at = abs.as_path();
    loop {
        if let Ok(real) = at.canonicalize() {
            return Some(rest.iter().rev().fold(real, |p, name| p.join(name)));
        }
        rest.push(at.file_name()?.to_owned());
        match at.parent() {
            Some(up) => at = up,
            None => break,
        }
    }
    // A drive that is not there at all, such as an unplugged E:.
    if cfg!(windows) {
        return Some(PathBuf::from(format!(r"\\?\{}", abs.display())));
    }
    Some(abs)
}

/// A folder that was synced before and is gone now is most likely on a disk
/// that is not connected: making it again would fill the disk it is mounted
/// on with a copy of the whole share, or make it look as if everything was
/// deleted.
fn refuse_missing(folder: &Path) -> Result<()> {
    let Some(root) = missing_root(folder) else {
        return Ok(());
    };
    let state = crate::state::folder(&root);
    let synced = fs::read_dir(&state).is_ok_and(|mut names| {
        names.any(|n| {
            n.is_ok_and(|n| {
                let name = n.file_name().to_string_lossy().into_owned();
                name == "hashes.json" || name.starts_with("two-way-")
            })
        })
    });
    ensure!(
        !synced,
        "{} does not exist, but it was synced before: is its disk connected? To start it again here, create the folder first",
        folder.display()
    );
    Ok(())
}

struct Job {
    path: String,
    push: bool,
    hash: String,
    old: Option<String>,
    size: u64,
}

/// Normalize beginner-typed remote paths (trim leading/trailing `/` and convert `\` -> `/`).
fn normalize_remote(raw: &str) -> String {
    raw.replace('\\', "/").trim_matches('/').to_owned()
}

/// Original spellings of path prefixes that differ only by case or Unicode
/// normalization from another prefix in `paths`.
fn colliding<'a>(paths: impl IntoIterator<Item = &'a str>) -> HashSet<String> {
    let mut first: HashMap<String, &str> = HashMap::new();
    let mut out: HashSet<String> = HashSet::new();
    for path in paths {
        let ends = path.match_indices('/').map(|(i, _)| i).chain([path.len()]);
        for end in ends {
            let prefix = &path[..end];
            let folded = files::fold(prefix);
            match first.get(&folded) {
                Some(&seen) if seen != prefix => {
                    out.insert(seen.to_owned());
                    out.insert(prefix.to_owned());
                }
                Some(_) => {}
                None => {
                    first.insert(folded, prefix);
                }
            }
        }
    }
    out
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
    pub fn with_key(host: &str, key: Secret) -> Result<Self> {
        Self::at(crate::devices::resolve(host)?, key)
    }

    /// Asks the host whether it takes the key. Not by listing the folder: an
    /// inbox key or a link may not do that.
    pub fn check(&self) -> Result<()> {
        let answer = self.answer(
            self.client
                .get(format!("{}/whoami", self.url))
                .bearer_auth(&*self.token),
        )?;
        if answer.status() == StatusCode::NOT_FOUND {
            // A host from before keys had roles.
            return self.list("", false).map(drop);
        }
        if !answer.status().is_success() {
            return Err(failed(answer));
        }
        Ok(())
    }

    /// Applies a transfer bandwidth limit in bytes/sec across all workers.
    pub fn set_limit(&mut self, bytes_per_sec: Option<u64>) {
        self.limiter =
            bytes_per_sec.map(|bps| std::sync::Arc::new(crate::server::RateLimiter::new(bps)));
    }

    fn at(addr: std::net::SocketAddrV4, key: Secret) -> Result<Self> {
        let build = |idle: Option<Duration>| {
            // The blocking client applies its timeout to waiting for the
            // response head and then to each body read separately, which makes
            // it an idle watchdog for downloads that may take hours in total.
            let builder = Client::builder();
            // Data nobody confirms ends an upload too, for example after the
            // host fell asleep; the system would wait a quarter of an hour.
            #[cfg(any(target_os = "android", target_os = "linux"))]
            let builder = builder.tcp_user_timeout(Duration::from_secs(60));
            builder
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
            json_out: AtomicBool::new(false),
            limiter: None,
            contact: Mutex::default(),
            base: std::sync::OnceLock::new(),
            wrote: Mutex::default(),
        })
    }

    /// The key this client uses.
    pub fn key(&self) -> Secret {
        self.token.clone()
    }

    /// What the syncs since the last call wrote.
    pub fn take_wrote(&self) -> Wrote {
        std::mem::take(&mut *self.wrote.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn wrote(&self, path: &str, here: bool) {
        let mut wrote = self.wrote.lock().unwrap_or_else(PoisonError::into_inner);
        let side = if here {
            &mut wrote.here
        } else {
            &mut wrote.share
        };
        side.insert(path.to_owned());
    }

    fn contact(&self) -> std::sync::MutexGuard<'_, Contact> {
        self.contact.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends a request and returns whatever the host answers.
    fn answer(&self, req: RequestBuilder) -> Result<Response> {
        let response = req.send().map_err(|e| self.explain(unreachable(e)))?;
        let mut contact = self.contact();
        contact.ever = true;
        if contact.lost.take().is_some() {
            eprintln!("Connected again");
        }
        contact.downloads = header_str(&response, "x-jalantol-downloads").and_then(|v| {
            let (left, limit) = v.split_once('/')?;
            Some((left.parse().ok()?, limit.parse().ok()?))
        });
        Ok(response)
    }

    /// Sends a request; an answer other than success is an error.
    fn ask(&self, req: RequestBuilder) -> Result<Response> {
        let response = self.answer(req)?;
        if !response.status().is_success() {
            return Err(failed(response));
        }
        Ok(response)
    }

    /// Like [`Self::ask`], trying again while the host is busy or away.
    fn retrying(&self, mut make: impl FnMut() -> Result<RequestBuilder>) -> Result<Response> {
        let mut tries = Tries::default();
        loop {
            match self.ask(make()?) {
                Err(e) if tries.again(self, &e) => {}
                result => return result,
            }
        }
    }

    /// The downloads a share allowed, once they are used up.
    fn used_up(&self) -> Option<u64> {
        let (left, limit) = self.contact().downloads?;
        (left == 0).then_some(limit)
    }

    /// A share that reached its download limit ends, which is no failure of
    /// the network.
    fn explain(&self, e: anyhow::Error) -> anyhow::Error {
        match self.used_up() {
            Some(limit) if unreachable_error(&e) => unreachable_because(format!(
                "this share has ended: it allowed {}",
                count(limit as usize, "download", "downloads")
            )),
            _ => e,
        }
    }

    /// Waits a moment for a host that went away. False when it never answered,
    /// has been away for too long, or ended.
    fn await_host(&self, e: &anyhow::Error) -> bool {
        let wait = {
            let mut contact = self.contact();
            if !contact.ever || contact.downloads.is_some_and(|(left, _)| left == 0) {
                return false;
            }
            if contact.lost.is_none() {
                eprintln!(
                    "Connection lost ({e:#}); trying again for up to {}",
                    eta_text(patience().as_secs())
                );
            }
            let away = contact.lost.get_or_insert_with(Instant::now).elapsed();
            if away >= patience() {
                return false;
            }
            (away / 2).clamp(Duration::from_millis(500), Duration::from_secs(5))
        };
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if crate::runlog::stopping() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    }

    /// `path` as the host knows it.
    fn remote(&self, path: &str) -> String {
        match self.base.get() {
            Some(base) => format!("{base}/{path}"),
            None => path.to_owned(),
        }
    }

    /// Whether the host has exactly this content at `path`: true after a try
    /// that worked, but whose answer was lost.
    fn has(&self, path: &str, hash: &str) -> bool {
        self.remote_sha256(path)
            .is_ok_and(|h| h.as_deref() == Some(hash))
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
        match self.answer(
            self.client
                .get(format!("{}/features", self.url))
                .bearer_auth(&*self.token),
        ) {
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
            .bearer_auth(&*self.token)
            .query(&[("path", self.remote(path))])
    }

    /// A listing, tried again while the host is busy, restarting or away, as
    /// transfers are: a host that blinks while a big tree is compared does
    /// not end the whole run.
    fn listing(&self, query: &[(&str, &str)]) -> Result<Listing> {
        let mut tries = Tries::default();
        loop {
            let req = self
                .client
                .get(format!("{}/list", self.url))
                .bearer_auth(&*self.token)
                .query(query);
            let got = self.ask(req).and_then(|response| {
                self.learn(&response);
                Ok(response.json::<Listing>()?)
            });
            match got {
                Err(e) if tries.again(self, &e) => {}
                result => return result,
            }
        }
    }

    fn list_with(&self, path: &str, flag: (&str, bool)) -> Result<Listing> {
        let on = if flag.1 { "true" } else { "false" };
        self.listing(&[("path", path), (flag.0, on)])
    }

    fn list(&self, path: &str, recursive: bool) -> Result<Listing> {
        self.list_with(path, ("recursive", recursive))
    }

    fn list_fresh(&self, path: &str, recursive: bool) -> Result<Listing> {
        let recursive = if recursive { "true" } else { "false" };
        self.listing(&[("path", path), ("recursive", recursive), ("fresh", "true")])
    }

    /// One level with Merkle folder hashes (hosts with the `tree` feature).
    fn list_tree(&self, path: &str) -> Result<Listing> {
        self.list_with(path, ("tree", true))
    }

    /// Calls `heard` once connected (with `None`) and for every change in the
    /// share, until it says stop or the stream ends. Downloads are no change.
    /// False: the host has no such stream.
    pub fn changes(&self, mut heard: impl FnMut(Option<Change>) -> bool) -> Result<bool> {
        let request = self.client.get(format!("{}/events", self.url));
        let response = request
            .bearer_auth(&*self.token)
            .timeout(crate::watch::STREAM)
            .send()
            .map_err(unreachable)?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(false);
        }
        if !response.status().is_success() {
            return Err(failed(response));
        }
        if !heard(None) {
            return Ok(true);
        }
        for line in io::BufRead::lines(io::BufReader::new(response)) {
            // Pings keep the stream open; only `data:` lines are changes.
            let line = line?;
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let event = serde_json::from_str::<serde_json::Value>(data.trim()).ok();
            let kind = event.as_ref().and_then(|e| e["kind"].as_str());
            // Somebody fetched a file: the share is as it was.
            if kind == Some("download") {
                continue;
            }
            let path = event.as_ref().and_then(|e| e["path"].as_str());
            let change = match path {
                Some(path) => Change::At(path.to_owned()),
                None => Change::Unknown,
            };
            if !heard(Some(change)) {
                break;
            }
        }
        Ok(true)
    }

    fn chunks(&self, path: &str) -> Result<Chunks> {
        let mut tries = Tries::default();
        loop {
            let req = self
                .client
                .get(format!("{}/chunks", self.url))
                .bearer_auth(&*self.token)
                .query(&[("path", self.remote(path))]);
            match self.ask(req).and_then(|r| Ok(r.json::<Chunks>()?)) {
                Err(e) if tries.again(self, &e) => {}
                result => return result,
            }
        }
    }

    /// Fetch only the subtrees whose Merkle hash differs from the local tree;
    /// identical subtrees are filled in from the local listing, and ignored
    /// remote folders/files are skipped before descending.
    fn descend(
        &self,
        first: Listing,
        local: &Listing,
        ignore: Option<&files::IgnoreRules>,
    ) -> Result<(Listing, usize)> {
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
            empty: first.empty.clone(),
            ..Listing::default()
        };
        // Each tree listing tells what could not be read in its whole
        // subtree, so the same locked file comes back once per level.
        let mut unreadable = BTreeSet::new();
        let mut special = BTreeSet::new();
        out.skipped = first.skipped;
        let mut level = vec![(String::new(), first)];
        let mut requests = 1;
        let mut excluded = 0usize;
        while !level.is_empty() {
            let mut wanted = vec![];
            for (dir, listing) in level {
                unreadable.extend(listing.unreadable);
                special.extend(listing.special);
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
                    if ignore.is_some_and(|rules| rules.is_ignored(&entry.path, entry.dir)) {
                        excluded += 1;
                        continue;
                    }
                    if !entry.dir {
                        out.entries.push(entry);
                    } else if entry.hash.is_some() && entry.hash.as_ref() == mine.get(&entry.path) {
                        same_below(&entry.path, &mut out.entries);
                    } else {
                        wanted.push(entry.path);
                    }
                }
            }
            requests += wanted.len();
            level = self.list_trees(wanted)?;
        }
        out.unreadable = unreadable.into_iter().collect();
        out.special = special.into_iter().collect();
        out.entries.sort_by(|a, b| a.path.cmp(&b.path));
        if std::env::var_os("JALANTOL_DEBUG").is_some() {
            eprintln!("Merkle comparison: {requests} listing requests");
        }
        Ok((out, excluded))
    }

    /// The tree listings of `dirs`, a few at a time: one round trip each,
    /// one after another, adds up on a tree where many folders changed.
    fn list_trees(&self, dirs: Vec<String>) -> Result<Vec<(String, Listing)>> {
        const AT_ONCE: usize = 8;
        if dirs.len() < 2 {
            return dirs
                .into_iter()
                .map(|dir| Ok((dir.clone(), self.list_tree(&dir)?)))
                .collect();
        }
        let n = dirs.len();
        let next = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        let got: Vec<Mutex<Option<Result<Listing>>>> =
            dirs.iter().map(|_| Mutex::default()).collect();
        std::thread::scope(|scope| {
            for _ in 0..AT_ONCE.min(n) {
                scope.spawn(|| {
                    while !failed.load(Ordering::Relaxed) {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(dir) = dirs.get(i) else { return };
                        let listing = self.list_tree(dir);
                        failed.fetch_or(listing.is_err(), Ordering::Relaxed);
                        *got[i].lock().unwrap_or_else(PoisonError::into_inner) = Some(listing);
                    }
                });
            }
        });
        let mut out = Vec::with_capacity(n);
        for (dir, slot) in dirs.into_iter().zip(got) {
            // One that was not fetched is left after another one failed.
            if let Some(listing) = slot.into_inner().unwrap_or_else(PoisonError::into_inner) {
                out.push((dir, listing?));
            }
        }
        ensure!(out.len() == n, "a folder listing failed");
        Ok(out)
    }

    pub fn ls(
        &self,
        path: &str,
        human: bool,
        recursive: bool,
        sort: &str,
        search: Option<&str>,
        json: bool,
    ) -> Result<()> {
        let path = normalize_remote(path);
        let mut list = if let Some(q) = search.map(str::trim).filter(|q| !q.is_empty()) {
            let req = self
                .client
                .get(format!("{}/list", self.url))
                .bearer_auth(&*self.token)
                .query(&[
                    ("path", path.as_str()),
                    ("q", q),
                    ("deep", "true"),
                    ("limit", "500"),
                ]);
            let response = self.ask(req)?;
            self.learn(&response);
            response.json::<Listing>()?
        } else if recursive {
            let req = self
                .client
                .get(format!("{}/list", self.url))
                .bearer_auth(&*self.token)
                .query(&[("path", path.as_str())])
                .query(&[("recursive", true), ("hashes", false)]);
            let response = self.ask(req)?;
            self.learn(&response);
            response.json::<Listing>()?
        } else {
            self.list(&path, false)?
        };
        match sort {
            "size" => list.entries.sort_by(|a, b| {
                b.dir
                    .cmp(&a.dir)
                    .then_with(|| b.size.cmp(&a.size))
                    .then_with(|| a.path.cmp(&b.path))
            }),
            "modified" => list.entries.sort_by(|a, b| {
                b.dir
                    .cmp(&a.dir)
                    .then_with(|| b.modified.unwrap_or(0).cmp(&a.modified.unwrap_or(0)))
                    .then_with(|| a.path.cmp(&b.path))
            }),
            _ => {}
        }
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "folder": list.folder,
                    "path": path,
                    "recursive": recursive,
                    "sort": sort,
                    "drop_only": list.drop_only,
                    "write": list.write,
                    "skipped": list.skipped,
                    "unreadable": list.unreadable,
                    "entries": list.entries,
                })
            );
            return Ok(());
        }
        if list.drop_only {
            println!(
                "Drop-only inbox: browsing is disabled. Upload a file with: jalantol send <host> <file>"
            );
            return Ok(());
        }
        let show_mtime = sort == "modified";
        let (mut files_n, mut dirs_n, mut total_bytes) = (0usize, 0usize, 0u64);
        for e in list.entries {
            let mtime_col = if show_mtime {
                let ts = e
                    .modified
                    .and_then(|s| chrono::DateTime::from_timestamp(s as i64, 0))
                    .map(|dt| {
                        dt.with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_else(|| "                ".into());
                format!("{ts}  ")
            } else {
                String::new()
            };
            if e.dir {
                dirs_n += 1;
                println!("{:>12}  {mtime_col}{}/", "<DIR>", e.path)
            } else {
                files_n += 1;
                total_bytes = total_bytes.saturating_add(e.size);
                if human {
                    println!("{:>12}  {mtime_col}{}", size(e.size), e.path)
                } else {
                    println!("{:>12}  {mtime_col}{}", e.size, e.path)
                }
            }
        }
        if human && (files_n > 0 || dirs_n > 0) {
            let mut summary = Vec::new();
            if files_n > 0 {
                summary.push(format!(
                    "{} ({})",
                    count(files_n, "file", "files"),
                    size(total_bytes)
                ));
            }
            if dirs_n > 0 {
                summary.push(count(dirs_n, "folder", "folders"));
            }
            println!("Total: {}", summary.join(", "));
        }
        if list.skipped > 0 {
            eprintln!("Skipped {} hidden or unsupported entries", list.skipped)
        }
        if !list.unreadable.is_empty() {
            eprintln!("{} entries could not be read", list.unreadable.len())
        }
        Ok(())
    }

    pub fn ping(&self, json: bool) -> Result<()> {
        let mut rtts = Vec::with_capacity(3);
        let mut supports_ping = true;
        for i in 0..3 {
            let started = Instant::now();
            let path = if supports_ping { "ping" } else { "features" };
            let res = self
                .client
                .get(format!("{}/{path}", self.url))
                .bearer_auth(&*self.token)
                .send()
                .map_err(unreachable)?;
            if i == 0 && res.status() == StatusCode::NOT_FOUND {
                supports_ping = false;
                let retry_start = Instant::now();
                self.ask(
                    self.client
                        .get(format!("{}/features", self.url))
                        .bearer_auth(&*self.token),
                )?;
                rtts.push(retry_start.elapsed().as_secs_f64() * 1000.0);
                continue;
            }
            if !res.status().is_success() {
                return Err(failed(res));
            }
            let _ = io::copy(&mut res.take(64), &mut io::sink());
            rtts.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        rtts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let rtt_ms = rtts[rtts.len() / 2];

        let mut throughput_mb_s: Option<f64> = None;
        let mut probe_bytes: u64 = 0;
        if supports_ping {
            const PROBE: usize = 4 * 1024 * 1024;
            let started = Instant::now();
            let mut res = self.ask(
                self.client
                    .get(format!("{}/ping", self.url))
                    .bearer_auth(&*self.token)
                    .query(&[("bytes", PROBE)]),
            )?;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = res.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                probe_bytes += n as u64;
            }
            let secs = started.elapsed().as_secs_f64().max(0.0005);
            throughput_mb_s = Some((probe_bytes as f64 / 1e6) / secs);
        }
        let relay_suspected = throughput_mb_s.is_some_and(|mb| mb < 3.0);
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "host": self.url.strip_prefix("http://").unwrap_or(&self.url),
                    "rtt_ms": (rtt_ms * 10.0).round() / 10.0,
                    "throughput_mb_s": throughput_mb_s.map(|v| (v * 10.0).round() / 10.0),
                    "bytes": probe_bytes,
                    "relay_suspected": relay_suspected,
                })
            );
            return Ok(());
        }
        let target = self.url.strip_prefix("http://").unwrap_or(&self.url);
        println!("Link to {target}");
        println!("  Latency:    {rtt_ms:.1} ms (median of {})", rtts.len());
        match throughput_mb_s {
            Some(mb) => {
                println!("  Throughput: {mb:.1} MB/s ({} test)", size(probe_bytes));
                if relay_suspected {
                    println!(
                        "  Status:     Slow (< 3 MB/s) — may be relayed via Tailscale DERP; check `tailscale status`"
                    );
                } else {
                    println!("  Status:     Fast direct link");
                }
            }
            None => {
                println!(
                    "  Throughput: unavailable (older host — upgrade Jalantol on the host for speed tests)"
                );
            }
        }
        Ok(())
    }

    /// Downloads a file, or a folder with everything in it.
    pub fn get(&self, path: &str, output: Option<PathBuf>, replace: bool) -> Result<()> {
        let path = normalize_remote(path);
        let path = path.as_str();
        files::validate(path)?;
        let e = match self.get_one(path, output.clone(), replace) {
            Err(e) => e,
            done => return done,
        };
        match status(&e) {
            // Asking for a folder as a file is refused; so are odd names. Hosts
            // up to 0.8.7 on Windows say that a folder is missing.
            Some(StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND) => match self.list(path, true) {
                Ok(_) if output.as_deref() == Some(Path::new("-")) => {
                    bail!("{path} is a folder, which cannot be written to stdout")
                }
                Ok(all) => self.get_folder(path, all, output, replace),
                Err(_) if status(&e) == Some(StatusCode::NOT_FOUND) => {
                    bail!("the share has no file or folder named {path}")
                }
                Err(_) => Err(e),
            },
            _ => Err(e),
        }
    }

    fn get_folder(
        &self,
        path: &str,
        mut all: Listing,
        output: Option<PathBuf>,
        replace: bool,
    ) -> Result<()> {
        let leaf = path.rsplit('/').next().unwrap();
        let origin = format!("{}/{path}", self.url);
        let unfinished = |dir: &Path| {
            let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_owned());
            crate::state::folder(&dir).join("unfinished-get")
        };
        let dest = match output {
            // Left unfinished by this same command: go on there.
            Some(out) if fs::read_to_string(unfinished(&out)).is_ok_and(|o| o == origin) => out,
            Some(out) if out.is_dir() || out.to_string_lossy().ends_with(['/', '\\']) => {
                out.join(leaf)
            }
            Some(out) => out,
            None => PathBuf::from(leaf),
        };
        let inside = format!("{path}/");
        all.entries.retain(|e| !e.dir);
        for entry in &mut all.entries {
            let rel = entry.path.strip_prefix(&inside);
            entry.path = rel.context("the host listed another folder")?.to_owned();
        }
        all.empty = std::mem::take(&mut all.empty)
            .into_iter()
            .filter_map(|dir| Some(dir.strip_prefix(&inside)?.to_owned()))
            .collect();
        if all.skipped > 0 {
            eprintln!("Hidden or unsupported entries skipped: {}", all.skipped);
        }
        for path in &all.unreadable {
            eprintln!("UNREADABLE  {path}  (no permission, in use or changing; skipped)");
        }
        fs::create_dir_all(&dest).with_context(|| format!("create {}", dest.display()))?;
        let root = dest.canonicalize()?;
        // Files that are there already are kept, so this also goes on with a
        // download that stopped.
        let cache = HashCache::memory();
        let here = files::list_cached_filtered(&root, "", true, true, Some(&cache), None)?;
        let _ = self.base.set(path.to_owned());
        crate::state::create(&root)?;
        fs::write(unfinished(&root), &origin)?;
        self.one_way(&root, here, all, false, replace, false, &cache, None, false)?;
        let _ = fs::remove_file(unfinished(&root));
        // Only when nothing else is remembered about this folder.
        let _ = fs::remove_dir(crate::state::folder(&root));
        println!("Saved {}", dest.display());
        Ok(())
    }

    fn get_one(&self, path: &str, output: Option<PathBuf>, replace: bool) -> Result<()> {
        use std::io::IsTerminal;
        if output.as_deref() == Some(Path::new("-")) {
            let mut response = self.retrying(|| Ok(self.get_file(path)))?;
            let size = response.content_length().context("missing file size")?;
            let claimed = header_str(&response, "x-jalantol-sha256").map(str::to_owned);
            let mut digest = Sha256::new();
            let show = io::stderr().is_terminal() && !io::stdout().is_terminal();
            let count = {
                let stdout = io::stdout();
                let mut out = BufWriter::new(stdout.lock());
                let count = receive_with_progress(
                    &mut response,
                    &mut out,
                    &mut digest,
                    Some(size),
                    0,
                    show,
                    self.limiter.as_deref(),
                )?;
                out.flush()?;
                count
            };
            ensure!(count == size, "incomplete transfer");
            let computed = hex::encode(digest.finalize());
            if let Some(hash) = claimed.as_deref() {
                ensure!(computed == hash, "source changed during transfer");
            } else {
                self.check_received(path, &computed)?;
            }
            return Ok(());
        }
        let leaf = path.rsplit('/').next().unwrap();
        let dest = match output {
            Some(out) if out.is_dir() || out.to_string_lossy().ends_with(['/', '\\']) => {
                out.join(leaf)
            }
            Some(out) => out,
            None => PathBuf::from(leaf),
        };
        let exists = dest.try_exists()?;
        if !replace {
            // A folder may be meant to go on with; the host knows what it is.
            ensure!(
                !exists || dest.is_dir(),
                "destination already exists: {} (add --replace to update it, or choose another output path)",
                dest.display()
            );
        }
        let show_progress = io::stderr().is_terminal();
        let (hash, size) = if self.features().range {
            let checking = format!("Checking {path}…");
            if show_progress {
                eprint!("\r{checking}");
                let _ = io::stderr().flush();
            }
            let head_res = self.ask(
                self.client
                    .head(format!("{}/file", self.url))
                    .bearer_auth(&*self.token)
                    .query(&[("path", path)]),
            );
            if show_progress {
                eprint!("\r{}\r", " ".repeat(checking.chars().count()));
                let _ = io::stderr().flush();
            }
            let head = head_res?;
            (
                header_str(&head, "x-jalantol-sha256").map(str::to_owned),
                // content_length() reports the (empty) body of a HEAD response.
                header_str(&head, "content-length").and_then(|v| v.parse().ok()),
            )
        } else {
            // The answer to a download says it as well, without the bytes.
            if dest.is_dir() {
                drop(self.ask(self.get_file(path))?);
            }
            (None, None)
        };
        ensure!(
            !dest.is_dir(),
            "there is a folder named {} already; choose another output path",
            dest.display()
        );
        let cache = HashCache::memory();
        let rel = dest.to_string_lossy().into_owned();
        let old = if replace && exists {
            let (local_hash, local_stamp) = files::hash_stable(&dest)?;
            cache.put(&rel, local_stamp, local_hash.clone());
            if hash.as_deref() == Some(local_hash.as_str()) {
                println!("Unchanged {}", dest.display());
                return Ok(());
            }
            Some(local_hash)
        } else {
            None
        };
        let started = Instant::now();
        self.download_with_progress(
            path,
            &dest,
            hash.as_deref(),
            size,
            old.as_deref(),
            &rel,
            &cache,
            show_progress,
        )?;
        let elapsed = started.elapsed().as_secs_f64();
        let bytes = size.or_else(|| dest.metadata().ok().map(|m| m.len()));
        if let Some(b) = bytes.filter(|&b| b > 0 && elapsed >= 0.05) {
            let rate = (b as f64 / elapsed.max(0.001)) as u64;
            println!(
                "Saved {} ({} in {:.1} s, {}/s)",
                dest.display(),
                crate::client::size(b),
                elapsed,
                crate::client::size(rate),
            );
        } else {
            println!("Saved {}", dest.display());
        }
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
        let mut tries = Tries::default();
        loop {
            let result = self.download_once(path, dest, expected, size, old, rel, cache, progress);
            let Err(e) = result else { return Ok(()) };
            // A large file goes on from what is there.
            if let Some(part) = expected.and_then(|hash| fs::metadata(part_of(dest, hash)).ok()) {
                tries.got(part.len());
            }
            if !tries.again(self, &e) {
                return Err(e);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn download_once(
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
            match self.download_delta(path, dest, hash, old, rel, cache) {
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
        let mut response = self.retrying(|| Ok(self.get_file(path)))?;
        let size = response.content_length().context("missing file size")?;
        let claimed = header_str(&response, "x-jalantol-sha256").map(str::to_owned);
        if let Some(hash) = expected {
            check_claim(&response, hash)?;
        }
        let mut tmp = files::stage_content(dest)?;
        let mut digest = Sha256::new();
        let count = {
            let cap = usize::try_from(size)
                .unwrap_or(1 << 20)
                .clamp(4096, 1 << 20);
            let mut out = BufWriter::with_capacity(cap, tmp.as_file_mut());
            let count = receive_with_progress(
                &mut response,
                &mut out,
                &mut digest,
                Some(size),
                0,
                progress,
                self.limiter.as_deref(),
            )?;
            out.flush()?;
            count
        };
        ensure!(count == size, Interrupted("incomplete transfer".into()));
        let computed = hex::encode(digest.finalize());
        if let Some(hash) = expected.or(claimed.as_deref()) {
            ensure!(computed == hash, "source changed during transfer");
        } else {
            self.check_received(path, &computed)?;
        }
        finish(tmp, dest, old, rel, cache, Some(&computed))
    }

    /// A host sends a very large file without its hash in front, and knows it
    /// once the file went out: asks for it then. A host that cannot say (one
    /// that stopped after this download, say) leaves only the size checked,
    /// which is said and does not throw the download away.
    fn check_received(&self, path: &str, computed: &str) -> Result<()> {
        match self.remote_sha256(path) {
            Ok(Some(hash)) => ensure!(computed == hash, "source changed during transfer"),
            Ok(None) | Err(_) => eprintln!(
                "Warning: only the size of {path} was checked, because the host gave no SHA-256 for it"
            ),
        }
        Ok(())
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
        let shared = part_of(dest, hash);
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
            let mut buf = vec![0u8; 1 << 20];
            let mut left = have;
            let mut hashed = 0u64;
            while left > 0 {
                let want = (left as usize).min(buf.len());
                let n = file.read(&mut buf[..want])?;
                if n == 0 {
                    break;
                }
                digest.update(&buf[..n]);
                hashed += n as u64;
                left -= n as u64;
            }
            have = hashed;
        }
        let mut req = self.get_file(path).header(header::IF_RANGE, etag(hash));
        if have > 0 {
            req = req.header(header::RANGE, format!("bytes={have}-"));
        }
        let mut response = match self.answer(req) {
            Ok(r) => r,
            Err(e) => {
                if have == 0 {
                    drop(file);
                    let _ = fs::remove_file(&part);
                }
                return Err(e);
            }
        };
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
                if !self.json_out.load(Ordering::Relaxed) {
                    item!("RESUME  {path}  ({have} of {total} bytes kept)");
                }
                total
            }
            StatusCode::OK => {
                have = 0;
                digest = Sha256::new();
                file.set_len(0)?;
                response.content_length().context("missing file size")?
            }
            status => {
                if have == 0
                    || matches!(
                        status,
                        StatusCode::UNAUTHORIZED
                            | StatusCode::FORBIDDEN
                            | StatusCode::NOT_FOUND
                            | StatusCode::GONE
                    )
                {
                    drop(file);
                    let _ = fs::remove_file(&part);
                }
                return Err(failed(response));
            }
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
                self.limiter.as_deref(),
            );
            // Keep whatever arrived for the next attempt.
            out.flush()?;
            received
        };
        let received = match received {
            Ok(n) => n,
            Err(e) => {
                if have == 0 && file.metadata().is_ok_and(|m| m.len() == 0) {
                    drop(file);
                    let _ = fs::remove_file(&part);
                }
                return Err(e);
            }
        };
        ensure!(
            have + received == total,
            Interrupted("incomplete transfer; it will resume".into())
        );
        if hex::encode(digest.finalize()) != hash {
            drop(file);
            fs::remove_file(&part)?;
            bail!("source changed during transfer");
        }
        drop(file);
        finish(files::adopt(part)?, dest, old, rel, cache, Some(hash))
    }

    /// Rebuild a changed file from chunks of the local copy, fetching only the
    /// missing ranges.
    fn download_delta(
        &self,
        path: &str,
        dest: &Path,
        hash: &str,
        old: &str,
        rel: &str,
        cache: &HashCache,
    ) -> Result<()> {
        let remote = self.chunks(path)?;
        ensure!(remote.hash == hash, "source changed during transfer");
        // Validate untrusted chunk metadata before any allocation or range math.
        let mut expected_off = 0u64;
        for c in &remote.chunks {
            ensure!(
                c.len > 0 && c.len <= files::CDC_MAX as u64 && c.offset == expected_off,
                "invalid remote chunk metadata"
            );
            expected_off = expected_off
                .checked_add(c.len)
                .ok_or_else(|| anyhow!("invalid remote chunk length"))?;
        }
        ensure!(expected_off == remote.size, "invalid remote chunk table");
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
            // Reuse one buffer across chunks instead of allocating up to 4 MiB per chunk.
            let mut chunk_buf: Vec<u8> = Vec::new();
            let mut i = 0;
            while i < remote.chunks.len() {
                let chunk = &remote.chunks[i];
                if let Some(mine) = reusable(chunk) {
                    files::read_at_into(&mut source, mine.offset, mine.len, &mut chunk_buf)?;
                    whole.update(&chunk_buf);
                    out.write_all(&chunk_buf)?;
                    reused += chunk.len;
                    i += 1;
                    continue;
                }
                let mut j = i;
                let mut bytes = 0u64;
                while j < remote.chunks.len() && reusable(&remote.chunks[j]).is_none() {
                    let next_bytes = bytes
                        .checked_add(remote.chunks[j].len)
                        .ok_or_else(|| anyhow!("invalid remote chunk range"))?;
                    if bytes > 0 && next_bytes > (64 << 20) {
                        break;
                    }
                    bytes = next_bytes;
                    j += 1;
                }
                let start = chunk.offset;
                let end = start
                    .checked_add(bytes)
                    .and_then(|v| v.checked_sub(1))
                    .ok_or_else(|| anyhow!("invalid remote chunk range"))?;
                let mut response = self.ask(
                    self.get_file(path)
                        .header(header::RANGE, format!("bytes={start}-{end}"))
                        .header(header::IF_MATCH, etag(hash)),
                )?;
                ensure!(
                    response.status() == StatusCode::PARTIAL_CONTENT,
                    "host ignored the range request"
                );
                for missing in &remote.chunks[i..j] {
                    let len = usize::try_from(missing.len)?;
                    chunk_buf.resize(len, 0);
                    response.read_exact(&mut chunk_buf[..len])?;
                    if let Some(lim) = &self.limiter {
                        lim.throttle_blocking(missing.len);
                    }
                    MOVED.fetch_add(missing.len, Ordering::Relaxed);
                    ensure!(
                        sha256(&chunk_buf[..len]) == missing.hash,
                        "source changed during transfer"
                    );
                    whole.update(&chunk_buf[..len]);
                    out.write_all(&chunk_buf[..len])?;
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
        if let Ok(new_stamp) = Stamp::of_path(dest) {
            cache.put(rel, new_stamp, hash.to_owned());
        }
        if !self.json_out.load(Ordering::Relaxed) {
            item!("DELTA  {path}  ({reused} of {} bytes reused)", remote.size);
        }
        Ok(())
    }

    /// Tells the host what is coming. `None`: an older host, which never asks.
    pub fn offer(&self, want: &Proposal) -> Result<Option<(String, Answer)>> {
        if !self.features().offer {
            return Ok(None);
        }
        let made: Offered = self
            .retrying(|| {
                Ok(self
                    .client
                    .post(format!("{}/offer", self.url))
                    .bearer_auth(&*self.token)
                    .json(want))
            })?
            .json()?;
        Ok(Some((made.id, made.state)))
    }

    /// The owner's answer; the host holds the request until there is one.
    pub fn offer_state(&self, id: &str) -> Result<Answer> {
        let state: Offered = self
            .retrying(|| {
                Ok(self
                    .client
                    .get(format!("{}/offer", self.url))
                    .bearer_auth(&*self.token)
                    .query(&[("offer", id)]))
            })?
            .json()?;
        Ok(state.state)
    }

    /// Uploads small new files in one request; one result per file, in order.
    pub fn put_batch(
        &self,
        items: Vec<(Item, Vec<u8>)>,
        how: &How,
    ) -> Result<Vec<Result<Option<String>>>> {
        if !self.features().batch {
            return items
                .into_iter()
                .map(|(item, data)| {
                    self.can_keep(how)?;
                    let sent = self.retrying(|| {
                        Ok(self
                            .uploader
                            .put(format!("{}/file", self.url))
                            .bearer_auth(&*self.token)
                            .query(&[("path", &item.path), ("hash", &item.hash)])
                            .query(&how.query())
                            .body(data.clone()))
                    });
                    match sent {
                        Ok(r) => Ok(Ok(saved_elsewhere(&r, &item.path))),
                        Err(e) if status(&e).is_none() => Err(e),
                        Err(e) => Ok(Err(e)),
                    }
                })
                .collect();
        }
        let count = items.len();
        let mut body = vec![];
        for (item, data) in items {
            let head = serde_json::to_vec(&item)?;
            body.extend((head.len() as u32).to_be_bytes());
            body.extend(head);
            body.extend(data);
        }
        let body: std::sync::Arc<[u8]> = body.into();
        let outcomes: Vec<Outcome> = self
            .retrying(|| {
                let len = body.len() as u64;
                Ok(self
                    .uploader
                    .post(format!("{}/batch", self.url))
                    .bearer_auth(&*self.token)
                    .query(&how.query())
                    .body(Body::sized(
                        Counted::new(io::Cursor::new(body.clone()), self.limiter.clone()),
                        len,
                    )))
            })?
            .json()?;
        ensure!(outcomes.len() == count, "the host answered for other files");
        Ok(outcomes
            .into_iter()
            .map(|o| match StatusCode::from_u16(o.status) {
                Err(_) => Ok(another_name(o.path, "")),
                Ok(status) => Err(HttpError {
                    status,
                    message: o.error,
                }
                .into()),
            })
            .collect())
    }

    /// Whether the host takes empty folders.
    pub fn takes_folders(&self) -> bool {
        self.features().dirs
    }

    fn can_keep(&self, how: &How) -> Result<()> {
        ensure!(
            !how.keep || self.features().keep,
            "the other device runs an older Jalantol that cannot keep both files; update it, or send without --keep-both"
        );
        Ok(())
    }

    fn remote_sha256(&self, path: &str) -> Result<Option<String>> {
        let resp = self
            .client
            .head(format!("{}/file", self.url))
            .bearer_auth(&*self.token)
            .query(&[("path", path)])
            .send()
            .map_err(unreachable)?;
        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(failed(resp));
        }
        if let Some(hash) = header_str(&resp, "x-jalantol-sha256") {
            return Ok(Some(hash.to_owned()));
        }
        let features = self.learn(&resp);
        // Files larger than HASH_ON_DEMAND (1 GiB) that are not yet cached omit
        // `x-jalantol-sha256` on HEAD; ask `/chunks` to hash just this file when
        // supported, or fall back to listing its parent folder on legacy hosts.
        if features.delta {
            return match self.chunks(path) {
                Ok(chunks) => Ok(Some(chunks.hash)),
                Err(e) if status(&e) == Some(StatusCode::NOT_FOUND) => Ok(None),
                Err(e) => Err(e),
            };
        }
        let parent = path.rsplit_once('/').map_or("", |(d, _)| d);
        let listing = self.list(parent, false)?;
        Ok(listing
            .entries
            .into_iter()
            .find(|e| !e.dir && e.path == path)
            .and_then(|e| e.hash))
    }

    pub fn send(&self, file: &Path, remote: Option<String>, replace: bool) -> Result<()> {
        use std::io::IsTerminal;
        if file == Path::new("-") {
            let path = remote.as_deref().context(
                "provide a remote filename when reading from stdin, e.g. ... | jalantol send HOST - report.txt",
            )?;
            files::validate(path)?;
            let mut tmp = tempfile::NamedTempFile::new()?;
            let mut digest = Sha256::new();
            let mut buf = vec![0u8; 256 * 1024];
            {
                let mut stdin = io::stdin().lock();
                loop {
                    let n = stdin.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    digest.update(&buf[..n]);
                    tmp.write_all(&buf[..n])?;
                }
                tmp.flush()?;
            }
            let hash = hex::encode(digest.finalize());
            let old = if replace {
                self.remote_sha256(path)?
            } else {
                None
            };
            if old.as_deref() == Some(hash.as_str()) {
                println!("Unchanged {path}");
                return Ok(());
            }
            let show = io::stderr().is_terminal();
            self.upload_with_progress(tmp.path(), path, &hash, old.as_deref(), show)?;
            println!("Sent {path}");
            return Ok(());
        }
        ensure!(
            !file.is_dir(),
            "select a file (to send an entire folder, use: jalantol sync HOST FOLDER --push)"
        );
        ensure!(file.is_file(), "select a file");
        let name = file
            .file_name()
            .and_then(|n| n.to_str())
            .context("invalid filename")?;
        let remote_norm = remote.as_deref().map(normalize_remote);
        let path = remote_norm.as_deref().unwrap_or(name);
        files::validate(path)?;
        let show = io::stderr().is_terminal();
        let checking = format!("Hashing {path}…");
        if show {
            eprint!("\r{checking}");
            let _ = io::stderr().flush();
        }
        let digest = files::hash(file);
        if show {
            eprint!("\r{}\r", " ".repeat(checking.chars().count()));
            let _ = io::stderr().flush();
        }
        let hash = digest?;
        let old = if replace {
            self.remote_sha256(path)?
        } else {
            None
        };
        if old.as_deref() == Some(hash.as_str()) {
            println!("Unchanged {path}");
            return Ok(());
        }
        let started = Instant::now();
        let file_len = file.metadata().ok().map(|m| m.len());
        if let Err(e) = self.upload_with_progress(file, path, &hash, old.as_deref(), show) {
            if !replace && e.to_string().contains("already exists") {
                return Err(anyhow!(
                    "{e} (add --replace to update it, or specify a different remote name)"
                ));
            }
            return Err(e);
        }
        let elapsed = started.elapsed().as_secs_f64();
        if let Some(b) = file_len.filter(|&b| b > 0 && elapsed >= 0.05) {
            let rate = (b as f64 / elapsed.max(0.001)) as u64;
            println!(
                "Sent {path} ({} in {:.1} s, {}/s)",
                size(b),
                elapsed,
                size(rate),
            );
        } else {
            println!("Sent {path}");
        }
        Ok(())
    }

    pub fn guest_create(
        &self,
        path: &str,
        ttl: Duration,
        max_downloads: Option<u32>,
        qr: bool,
        json_out: bool,
    ) -> Result<()> {
        files::validate(path)?;
        let mut body = serde_json::json!({
            "path": path,
            "ttl_secs": ttl.as_secs(),
        });
        if let Some(max) = max_downloads {
            body["max_downloads"] = serde_json::json!(max);
        }
        let info: serde_json::Value = self
            .ask(
                self.client
                    .post(format!("{}/guest-link", self.url))
                    .bearer_auth(&*self.token)
                    .json(&body),
            )?
            .json()?;
        let rel_url = info["url"]
            .as_str()
            .context("missing url in guest-link response")?;
        let full_url = format!("{}{rel_url}", self.url);
        if json_out {
            let mut out = info;
            out["full_url"] = serde_json::json!(full_url);
            println!("{}", serde_json::to_string(&out)?);
            return Ok(());
        }
        println!("{full_url}");
        let ttl_secs = info["ttl_secs"].as_u64().unwrap_or(ttl.as_secs());
        let cap = match info["max_downloads"].as_u64() {
            Some(1) => " · 1 download max".to_owned(),
            Some(n) => format!(" · {n} downloads max"),
            None => String::new(),
        };
        println!(
            "File: {path} · expires in {}{cap} (folder key stays private)",
            eta_text(ttl_secs)
        );
        if qr {
            match crate::qr::terminal(&full_url) {
                Some(code) => {
                    println!("Scan to open on your phone:");
                    print!("{code}");
                }
                None => {
                    eprintln!("QR code skipped: address is too long for a compact terminal QR.")
                }
            }
        }
        Ok(())
    }

    pub fn guest_list(&self, json_out: bool) -> Result<()> {
        let info: serde_json::Value = self
            .ask(
                self.client
                    .get(format!("{}/guest-links", self.url))
                    .bearer_auth(&*self.token),
            )?
            .json()?;
        if json_out {
            println!("{}", serde_json::to_string(&info)?);
            return Ok(());
        }
        let links = info["links"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        if links.is_empty() {
            println!("No active guest links on {}.", self.url);
            return Ok(());
        }
        for l in links {
            let ticket = l["ticket"].as_str().unwrap_or_default();
            let path = l["path"].as_str().unwrap_or_default();
            let exp = l["expires_in_secs"].as_u64().unwrap_or(0);
            let dl = l["downloads"].as_u64().unwrap_or(0);
            let max = l["max_downloads"]
                .as_u64()
                .map(|m| format!("/{m}"))
                .unwrap_or_default();
            println!(
                "{ticket}  {path}  (expires in {}, downloads {dl}{max})",
                eta_text(exp)
            );
        }
        Ok(())
    }

    pub fn guest_revoke(&self, ticket: &str) -> Result<()> {
        let clean = ticket
            .trim()
            .split('?')
            .next()
            .unwrap_or("")
            .rsplit('/')
            .next()
            .unwrap_or("");
        ensure!(
            clean.len() == 48 && clean.bytes().all(|b| b.is_ascii_hexdigit()),
            "provide a 48-character guest link ticket (or full /g/<ticket> URL)"
        );
        let resp = self
            .client
            .delete(format!("{}/guest-link/{clean}", self.url))
            .bearer_auth(&*self.token)
            .send()
            .map_err(unreachable)?;
        if resp.status() == StatusCode::NOT_FOUND {
            bail!("guest link not found or already expired");
        }
        if !resp.status().is_success() {
            return Err(failed(resp));
        }
        println!("Revoked guest link {clean}.");
        Ok(())
    }

    /// Read-only cryptographic verification of a local folder against a remote share.
    /// Bypasses local hash cache to freshly re-hash files from disk.
    pub fn verify(
        &self,
        folder: &Path,
        exclude: &[String],
        exclude_junk: bool,
        json_out: bool,
    ) -> Result<()> {
        let root = folder.canonicalize().context("select an existing folder")?;
        ensure!(root.is_dir(), "select a folder");
        let rules = files::IgnoreRules::load(&root, exclude, exclude_junk);
        let ignore = (!rules.is_empty()).then_some(&rules);
        let remote_listing = self.list_fresh("", true)?;
        ensure!(
            !remote_listing.drop_only,
            "cannot verify against a drop-only inbox"
        );
        let local_listing = files::list_cached_filtered(&root, "", true, false, None, ignore)?;
        let remote_map: HashMap<String, String> = remote_listing
            .entries
            .into_iter()
            .filter(|e| !e.dir && !ignore.is_some_and(|r| r.is_ignored(&e.path, false)))
            .filter_map(|e| Some((e.path, e.hash?)))
            .collect();
        let local_map: HashMap<String, String> = local_listing
            .entries
            .into_iter()
            .filter(|e| !e.dir)
            .filter_map(|e| Some((e.path, e.hash?)))
            .collect();
        let mut matched = 0usize;
        let mut mismatched = Vec::new();
        let mut missing_local = Vec::new();
        let mut extra_local = Vec::new();
        for (path, rhash) in &remote_map {
            match local_map.get(path) {
                Some(lhash) if lhash == rhash => matched += 1,
                Some(_) => mismatched.push(path.clone()),
                None => missing_local.push(path.clone()),
            }
        }
        for path in local_map.keys() {
            if !remote_map.contains_key(path) {
                extra_local.push(path.clone());
            }
        }
        mismatched.sort();
        missing_local.sort();
        extra_local.sort();
        let ok = mismatched.is_empty() && missing_local.is_empty() && extra_local.is_empty();
        if json_out {
            println!(
                "{}",
                serde_json::json!({
                    "ok": ok,
                    "folder": crate::server::shown(&root),
                    "matched": matched,
                    "mismatched": mismatched,
                    "missing_local": missing_local,
                    "extra_local": extra_local,
                    "unreadable_local": local_listing.unreadable,
                    "unreadable_remote": remote_listing.unreadable,
                })
            );
        } else {
            for p in &mismatched {
                println!("MISMATCH  {p}");
            }
            for p in &missing_local {
                println!("MISSING   {p}");
            }
            for p in &extra_local {
                println!("EXTRA     {p}");
            }
            println!(
                "Verified {}: {matched} identical, {} mismatched, {} missing locally, {} extra locally",
                crate::server::shown(&root),
                mismatched.len(),
                missing_local.len(),
                extra_local.len()
            );
        }
        if !ok {
            return Err(crate::runlog::NeedsAttention(format!(
                "verification found {} difference(s)",
                mismatched.len() + missing_local.len() + extra_local.len()
            ))
            .into());
        }
        Ok(())
    }

    /// Uploads a new file, reading it once: its checksum follows its bytes.
    /// `token` names this upload, so another run continues it.
    /// `at` follows how many of its bytes the host has or is being sent.
    pub fn put_streamed(
        &self,
        file: &Path,
        path: &str,
        token: &str,
        how: &How,
        at: &std::sync::Arc<AtomicU64>,
    ) -> Result<Option<String>> {
        self.can_keep(how)?;
        let features = self.features();
        if !features.stream {
            self.upload(file, path, &files::hash(file)?, None)?;
            return Ok(None);
        }
        let mut tries = Tries::default();
        loop {
            let mut input = File::open(file)?;
            let stamp = Stamp::of(&input.metadata()?);
            let size = stamp.size;
            let resumable = size >= RESUME_MIN;
            let offset = if resumable {
                let have = self
                    .retrying(|| {
                        Ok(self
                            .client
                            .get(format!("{}/resume", self.url))
                            .bearer_auth(&*self.token)
                            .query(&[("path", path), ("stream", token)]))
                    })?
                    .json::<Offset>()?
                    .offset;
                if have > size { 0 } else { have }
            } else {
                0
            };
            tries.got(offset);
            if offset > 0 && !tries.again {
                item!("RESUME  {path}  ({offset} of {size} bytes kept)");
            }
            // The checksum covers the whole file, also what is there already.
            let digest = files::digest_of(&mut (&mut input).take(offset))?;
            let len = size - offset + TRAILER;
            at.store(offset, Ordering::Relaxed);
            let body = Hashed {
                sent: at.clone(),
                file: input.take(size - offset),
                digest: Some(digest),
                stamp,
                end: io::Cursor::default(),
            };
            let mut req = self
                .uploader
                .put(format!("{}/file", self.url))
                .bearer_auth(&*self.token)
                .query(&[("path", path), ("stream", token)])
                .query(&[("size", size)])
                .query(&how.query());
            if resumable {
                req = req.query(&[("offset", offset)]);
            }
            match self.ask(
                req.header("content-length", len)
                    .body(Body::sized(Counted::new(body, self.limiter.clone()), len)),
            ) {
                Ok(r) => return Ok(saved_elsewhere(&r, path)),
                // An earlier try arrived, only its answer did not.
                Err(e)
                    if tries.again
                        && status(&e) == Some(StatusCode::CONFLICT)
                        && files::hash(file).is_ok_and(|hash| self.has(path, &hash)) =>
                {
                    return Ok(None);
                }
                Err(e) if tries.again(self, &e) => {}
                Err(e) => return Err(e),
            }
        }
    }

    fn upload(&self, file: &Path, path: &str, hash: &str, old: Option<&str>) -> Result<()> {
        self.upload_with_progress(file, path, hash, old, false)
    }

    fn upload_with_progress(
        &self,
        file: &Path,
        path: &str,
        hash: &str,
        old: Option<&str>,
        progress: bool,
    ) -> Result<()> {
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
            return self.upload_resumable(file, path, hash, old, size, progress);
        }
        let mut tried = 0;
        let sent = self.retrying(|| {
            tried += 1;
            let mut req = self
                .uploader
                .put(format!("{}/file", self.url))
                .bearer_auth(&*self.token)
                .query(&[("path", path), ("hash", hash)]);
            if let Some(old) = old {
                req = req.query(&[("old", old)])
            }
            let input = File::open(file)?;
            let len = input.metadata()?.len();
            let cap = (len.min(256 * 1024) as usize).max(4096);
            let buffered = io::BufReader::with_capacity(cap, input);
            Ok(req.header("content-length", len).body(Body::sized(
                SendProgress::new(buffered, len, 0, progress, self.limiter.clone()),
                len,
            )))
        });
        match sent {
            Err(e)
                if tried > 1
                    && status(&e) == Some(StatusCode::CONFLICT)
                    && self.has(path, hash) =>
            {
                Ok(())
            }
            sent => sent.map(drop),
        }
    }

    fn upload_resumable(
        &self,
        file: &Path,
        path: &str,
        hash: &str,
        old: Option<&str>,
        size: u64,
        progress: bool,
    ) -> Result<()> {
        let mut tries = Tries::default();
        loop {
            let offset = self
                .retrying(|| {
                    Ok(self
                        .client
                        .get(format!("{}/resume", self.url))
                        .bearer_auth(&*self.token)
                        .query(&[("path", path), ("hash", hash)]))
                })?
                .json::<Offset>()?
                .offset;
            let offset = if offset > size { 0 } else { offset };
            tries.got(offset);
            if offset > 0 && !tries.again && !self.json_out.load(Ordering::Relaxed) {
                item!("RESUME  {path}  ({offset} of {size} bytes kept)");
            }
            let mut input = File::open(file)?;
            input.seek(SeekFrom::Start(offset))?;
            let len = size - offset;
            let cap = (len.min(256 * 1024) as usize).max(4096);
            let buffered = io::BufReader::with_capacity(cap, input.take(len));
            let mut req = self
                .uploader
                .put(format!("{}/file", self.url))
                .bearer_auth(&*self.token)
                .query(&[("path", path), ("hash", hash)])
                .query(&[("size", size), ("offset", offset)]);
            if let Some(old) = old {
                req = req.query(&[("old", old)])
            }
            let req = req.header("content-length", len).body(Body::sized(
                SendProgress::new(buffered, size, offset, progress, self.limiter.clone()),
                len,
            ));
            match self.ask(req) {
                Ok(_) => return Ok(()),
                Err(e)
                    if tries.again
                        && status(&e) == Some(StatusCode::CONFLICT)
                        && self.has(path, hash) =>
                {
                    return Ok(());
                }
                Err(e) if tries.again(self, &e) => {}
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
            file: io::BufReader::with_capacity(256 * 1024, File::open(file)?),
            ranges,
            left: 0,
        };
        self.ask(
            self.uploader
                .post(format!("{}/delta", self.url))
                .bearer_auth(&*self.token)
                .query(&[("path", path), ("hash", hash), ("old", old)])
                .query(&[("size", local.size)])
                .header("content-length", length)
                .body(Body::sized(
                    Counted::new(body, self.limiter.clone()),
                    length,
                )),
        )?;
        if !self.json_out.load(Ordering::Relaxed) {
            item!("DELTA  {path}  ({reused} of {} bytes reused)", local.size);
        }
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
        json_out: bool,
        done: impl Fn(&Job) + Sync,
    ) -> Vec<String> {
        let failures = Mutex::new(vec![]);
        let (began, before) = (Instant::now(), MOVED.load(Ordering::Relaxed));
        let total: u64 = jobs.iter().map(|j| j.size).sum();
        let finished = AtomicUsize::new(0);
        let over = (Mutex::new(false), std::sync::Condvar::new());
        let batch = jobs.iter().any(|j| j.push) && self.features().batch;
        let (new, jobs_left): (Vec<&Job>, Vec<&Job>) = jobs
            .iter()
            .partition(|j| batch && j.push && j.old.is_none() && j.size < SMALL);
        // An older host accepts only WORKERS uploads at once.
        let many_uploads = jobs.iter().any(|j| j.push) && self.features().small;
        let (small, rest): (Vec<&Job>, Vec<&Job>) = jobs_left
            .into_iter()
            .partition(|j| (!j.push || many_uploads) && j.size < files::SMALL);
        // Uploads take the host's upload slots, so they stay one kind after
        // the other. Downloads do not: a large file starts at once instead of
        // waiting behind thousands of small ones.
        let (small_pulls, small_pushes): (Vec<&Job>, Vec<&Job>) =
            small.into_iter().partition(|j| !j.push);
        let (large_pulls, large_pushes): (Vec<&Job>, Vec<&Job>) =
            rest.into_iter().partition(|j| !j.push);
        let work = |jobs: &[&Job], workers: usize| {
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
        };
        std::thread::scope(|outer| {
            // Ends the progress thread immediately when workers finish (0 ms exit tail).
            struct Over<'a>(&'a (Mutex<bool>, std::sync::Condvar));
            impl Drop for Over<'_> {
                fn drop(&mut self) {
                    *self.0.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
                    self.0.1.notify_all();
                }
            }
            let _over = Over(&over);
            // A multi-file or large sync reports live throughput & ETA so a
            // long transfer never looks hung and Desktop can plot speed.
            if (total >= PROGRESS_MIN || jobs.len() >= 5) && !crate::runlog::quiet() {
                outer.spawn(|| {
                    let (lock, cv) = &over;
                    let mut done_flag = lock.lock().unwrap_or_else(PoisonError::into_inner);
                    while !*done_flag {
                        let (g, _) = cv
                            .wait_timeout(done_flag, PROGRESS_EVERY)
                            .unwrap_or_else(PoisonError::into_inner);
                        done_flag = g;
                        if *done_flag {
                            break;
                        }
                        let moved = MOVED.load(Ordering::Relaxed).saturating_sub(before);
                        let secs = began.elapsed().as_secs_f64().max(0.001);
                        let rate = moved as f64 / secs;
                        let eta = if rate > 1.0 && total > moved {
                            format!(
                                ", ~{} left",
                                eta_text(((total - moved) as f64 / rate).ceil() as u64)
                            )
                        } else {
                            String::new()
                        };
                        eprintln!(
                            "  ... {} of {} files done, {} / {} transferred ({}/s{eta})",
                            finished.load(Ordering::Relaxed),
                            jobs.len(),
                            size(moved),
                            size(total),
                            size(rate as u64)
                        );
                    }
                });
            }
            let large = outer.spawn(|| work(&large_pulls, WORKERS));
            let uploads = outer.spawn(|| {
                self.push_small(root, &new, &done, &finished, &failures);
                work(&small_pushes, SMALL_WORKERS);
                work(&large_pushes, WORKERS);
            });
            let small = self.pull_small(root, small_pulls, cache, &done, &finished);
            work(&small, SMALL_WORKERS);
            // Joined before `_over` ends the progress thread.
            for handle in [uploads, large] {
                if let Err(panic) = handle.join() {
                    std::panic::resume_unwind(panic);
                }
            }
        });
        let moved = MOVED.load(Ordering::Relaxed).saturating_sub(before);
        if moved > 0 && !json_out {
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

    /// Fetches small files of a sync many at a time, so each does not wait for
    /// its own round trip. Returns the jobs that still have to be done: the
    /// uploads, and whatever did not work this way.
    fn pull_small<'a>(
        &self,
        root: &Path,
        jobs: Vec<&'a Job>,
        cache: &HashCache,
        done: &(impl Fn(&Job) + Sync),
        finished: &AtomicUsize,
    ) -> Vec<&'a Job> {
        let (pulls, mut left): (Vec<_>, Vec<_>) = jobs.into_iter().partition(|j| !j.push);
        if pulls.len() < 2 || !self.features().files {
            left.extend(pulls);
            return left;
        }
        let mut groups: Vec<&[&Job]> = vec![];
        let mut rest = pulls.as_slice();
        while !rest.is_empty() {
            let mut bytes = 0;
            let count = rest
                .iter()
                .take(200)
                .take_while(|j| {
                    bytes += j.size;
                    bytes <= 4 << 20
                })
                .count()
                .max(1);
            let (group, later) = rest.split_at(count);
            groups.push(group);
            rest = later;
        }
        // What is still open of a group, and what was saved of it.
        type Open<'a> = Mutex<(usize, Vec<&'a Job>)>;
        let open: Vec<Open<'a>> = groups
            .iter()
            .map(|group| Mutex::new((group.len(), vec![])))
            .collect();
        // Reported once a group is through and its folders are flushed: a sync
        // that remembers a file must find it, also after a power cut.
        let settle = |group: usize, job: Option<&'a Job>| {
            let saved = {
                let mut open = open[group].lock().unwrap_or_else(PoisonError::into_inner);
                open.0 -= 1;
                open.1.extend(job);
                if open.0 > 0 {
                    return;
                }
                std::mem::take(&mut open.1)
            };
            let folders: BTreeSet<&str> = saved
                .iter()
                .map(|j| j.path.rsplit_once('/').map_or("", |(folder, _)| folder))
                .collect();
            for folder in folders {
                // The files are there either way; some file systems cannot.
                let _ = files::sync_parent(&root.join(folder).join("-"));
            }
            saved.into_iter().for_each(done);
        };
        let next = AtomicUsize::new(0);
        let missed = Mutex::new(vec![]);
        let miss = |job| {
            let mut missed = missed.lock().unwrap_or_else(PoisonError::into_inner);
            missed.push(job);
        };
        // Few connections, many writers: each file waits for its own flush.
        let (send, got) = std::sync::mpsc::sync_channel::<(usize, &'a Job, Vec<u8>)>(SMALL_WORKERS);
        let got = Mutex::new(got);
        std::thread::scope(|scope| {
            for _ in 0..SAVERS.min(pulls.len()) {
                scope.spawn(|| {
                    loop {
                        let item = got.lock().unwrap_or_else(PoisonError::into_inner).recv();
                        let Ok((group, job, data)) = item else {
                            return;
                        };
                        match save_small(root, job, &data, cache) {
                            Ok(()) => {
                                finished.fetch_add(1, Ordering::Relaxed);
                                settle(group, Some(job));
                            }
                            // Tried once more on its own, which reports why.
                            Err(_) => {
                                miss(job);
                                settle(group, None);
                            }
                        }
                    }
                });
            }
            for _ in 0..WORKERS.min(groups.len()) {
                let send = send.clone();
                let (next, groups, miss, settle) = (&next, &groups, &miss, &settle);
                scope.spawn(move || {
                    while !crate::runlog::stopping() {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(group) = groups.get(at) else { return };
                        let mut read = 0;
                        let _ = self.fetch_small(group, |job, data| {
                            read += 1;
                            match data {
                                Some(data) => drop(send.send((at, job, data))),
                                None => {
                                    miss(job);
                                    settle(at, None);
                                }
                            }
                        });
                        for job in &group[read..] {
                            miss(job);
                            settle(at, None);
                        }
                    }
                });
            }
            drop(send);
        });
        // Groups nobody started, after --max-time: those jobs stay undone.
        let started = next.load(Ordering::Relaxed).min(groups.len());
        left.extend(groups[started..].iter().copied().flatten());
        left.extend(missed.into_inner().unwrap_or_else(PoisonError::into_inner));
        left
    }

    /// One `POST /files`. Calls `each` for every file in order, with `None` for
    /// one the host could not send.
    fn fetch_small<'a>(
        &self,
        group: &[&'a Job],
        mut each: impl FnMut(&'a Job, Option<Vec<u8>>),
    ) -> Result<()> {
        let paths: Vec<String> = group.iter().map(|j| self.remote(&j.path)).collect();
        let mut response = self.retrying(|| {
            Ok(self
                .client
                .post(format!("{}/files", self.url))
                .bearer_auth(&*self.token)
                .json(&paths))
        })?;
        for job in group {
            let mut len = [0; 4];
            response.read_exact(&mut len)?;
            let len = u32::from_be_bytes(len) as usize;
            ensure!(len <= 64 << 10, "invalid answer from the host");
            let mut head = vec![0; len];
            response.read_exact(&mut head)?;
            let head: crate::server::Sent = serde_json::from_slice(&head)?;
            if !head.error.is_empty() {
                each(job, None);
                continue;
            }
            ensure!(
                head.size <= crate::server::BATCH_FILE,
                "invalid answer from the host"
            );
            let mut data = vec![0; head.size as usize];
            response.read_exact(&mut data)?;
            if let Some(limiter) = &self.limiter {
                limiter.throttle_blocking(head.size);
            }
            MOVED.fetch_add(head.size, Ordering::Relaxed);
            each(job, Some(data));
        }
        Ok(())
    }

    /// Sends new small files of a sync many at a time.
    fn push_small(
        &self,
        root: &Path,
        jobs: &[&Job],
        done: &(impl Fn(&Job) + Sync),
        finished: &AtomicUsize,
        failures: &Mutex<Vec<String>>,
    ) {
        let fail = |job: &Job, e: &anyhow::Error| {
            eprintln!("FAILED  {}  ({e:#})", job.path);
            failures
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(job.path.clone());
        };
        for group in jobs.chunks(200) {
            if crate::runlog::stopping() {
                return;
            }
            let (mut items, mut sent) = (vec![], vec![]);
            for job in group {
                let read = || -> Result<Vec<u8>> {
                    let file = files::resolve(root, &job.path)?;
                    let data = fs::read(&file)?;
                    // What was planned, not what the file became since.
                    ensure!(sha256(&data) == job.hash, "source changed since scan");
                    Ok(data)
                };
                match read() {
                    Ok(data) => {
                        let item = Item {
                            path: job.path.clone(),
                            size: data.len() as u64,
                            hash: job.hash.clone(),
                            dir: false,
                        };
                        items.push((item, data));
                        sent.push(*job);
                    }
                    Err(e) => fail(job, &e),
                }
            }
            if !items.is_empty() {
                match self.put_batch(items, &How::default()) {
                    Ok(results) => {
                        for (job, result) in sent.into_iter().zip(results) {
                            match result {
                                Ok(_) => done(job),
                                // The answer to an earlier try got lost.
                                Err(e)
                                    if status(&e) == Some(StatusCode::CONFLICT)
                                        && self.has(&job.path, &job.hash) =>
                                {
                                    done(job)
                                }
                                Err(e) => fail(job, &e),
                            }
                        }
                    }
                    Err(e) => sent.into_iter().for_each(|job| fail(job, &e)),
                }
            }
            finished.fetch_add(group.len(), Ordering::Relaxed);
        }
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

    /// Makes a [`CaseRename`] on the side that does not have it yet. Returns
    /// what is still to be copied: the renamed file, when it was also edited,
    /// or, on the share, which cannot rename, the file under its new name.
    fn rename(&self, root: &Path, r: &CaseRename, cache: &HashCache) -> Result<Option<Job>> {
        if !r.here {
            self.trash(&r.from, &r.hash)?;
            return Ok(Some(Job {
                path: r.to.clone(),
                push: true,
                hash: r.theirs.clone(),
                old: None,
                size: r.size,
            }));
        }
        let file = files::resolve(root, &r.from)?;
        verify_old(cache, &r.from, &file, &r.hash)?;
        let target = files::resolve(root, &r.to)?;
        // On a disk that tells the names apart, something else may have
        // arrived at the new name meanwhile: it is not replaced.
        if target.symlink_metadata().is_ok() {
            ensure!(
                target.canonicalize()? == file.canonicalize()?,
                "{} is there already",
                r.to
            );
        }
        fs::rename(&file, &target)?;
        files::sync_parent(&target)?;
        Ok((r.theirs != r.hash).then(|| Job {
            path: r.to.clone(),
            push: false,
            hash: r.theirs.clone(),
            old: Some(r.hash.clone()),
            size: r.size,
        }))
    }

    /// Moves `path` into the share's trash, if it still has `hash` there.
    fn trash(&self, path: &str, hash: &str) -> Result<()> {
        self.retrying(|| {
            Ok(self
                .uploader
                .delete(format!("{}/file", self.url))
                .bearer_auth(&*self.token)
                .query(&[("path", path), ("old", hash)]))
        })?;
        Ok(())
    }

    /// Makes empty folders on this computer (`here`) or on the share. Returns
    /// those that could not be made.
    fn make_folders(&self, root: &Path, dirs: &[String], here: bool) -> Result<Vec<String>> {
        let mut missed = vec![];
        let mut failed = |dir: &str, e: &anyhow::Error| {
            eprintln!("FAILED  {dir}/  ({e:#})");
            missed.push(dir.to_owned());
        };
        if here {
            for dir in dirs {
                if let Err(e) = files::resolve(root, dir).and_then(|d| Ok(fs::create_dir_all(d)?)) {
                    failed(dir, &e);
                }
            }
            return Ok(missed);
        }
        for some in dirs.chunks(500) {
            let items = some.iter().map(|dir| {
                let item = Item {
                    path: dir.clone(),
                    size: 0,
                    hash: String::new(),
                    dir: true,
                };
                (item, vec![])
            });
            let made = self.put_batch(items.collect(), &How::default())?;
            for (dir, result) in some.iter().zip(made) {
                if let Err(e) = result {
                    failed(dir, &e);
                }
            }
        }
        Ok(missed)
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
        json_out: bool,
    ) -> Result<()> {
        type Hashes = BTreeMap<String, String>;
        type MetaMap = HashMap<String, (u64, Option<u64>)>;
        fn hashes(list: Listing) -> Result<(Hashes, MetaMap)> {
            let mut meta = HashMap::new();
            let hashes = list
                .entries
                .into_iter()
                .map(|entry| {
                    files::validate(&entry.path)?;
                    meta.insert(entry.path.clone(), (entry.size, entry.modified));
                    Ok((entry.path, entry.hash.context("missing file hash")?))
                })
                .collect::<Result<_>>()?;
            Ok((hashes, meta))
        }
        fn fmt_meta(m: Option<(u64, Option<u64>)>) -> String {
            let Some((bytes, ts)) = m else {
                return "unknown".into();
            };
            let when = ts
                .and_then(|s| chrono::DateTime::from_timestamp(s as i64, 0))
                .map(|dt| {
                    dt.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string()
                });
            match when {
                Some(t) => format!("{}, {t}", size(bytes)),
                None => size(bytes),
            }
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
        let unknown = [Unknown::of(&local), Unknown::of(&remote)];
        let empty = [local.empty.clone(), remote.empty.clone()];
        let unreadable = unreadable(&local, &remote);
        let (local, local_meta) = hashes(local)?;
        let (remote, remote_meta) = hashes(remote)?;
        let paths: BTreeSet<_> = local.keys().chain(remote.keys()).collect();
        let clashes = colliding(
            paths
                .iter()
                .map(|p| p.as_str())
                .chain(empty.iter().flatten().map(String::as_str)),
        );
        let mut renames = case_renames(&paths, &previous, &local, &remote, &clashes);
        // A host that cannot trash cannot take the old name away.
        renames.retain(|r| r.here || self.features().trash);
        for r in &mut renames {
            let meta = if r.here { &remote_meta } else { &local_meta };
            r.size = meta.get(&r.to).map_or(0, |(size, _)| *size);
        }
        let renamed: HashSet<&str> = renames
            .iter()
            .flat_map(|r| [r.from.as_str(), r.to.as_str()])
            .collect();
        let mut next = Hashes::new();
        let mut jobs = vec![];
        let mut deletions = vec![];
        // Printed once --max-change allows the run, so a stopped run does not
        // list transfers as if they had happened.
        let mut plan = vec![];
        let mut json_items: Vec<serde_json::Value> = vec![];
        let mut conflict_paths: Vec<String> = vec![];
        // Conflicts of names that differ only by case: no --keep settles them.
        let mut clashing: Vec<String> = vec![];
        let mut used = HashSet::new();
        let (mut sent, mut received, mut conflicts) = (0, 0, 0);
        // Files gone on one side that this run copies back from the other:
        // to this computer, and to the share.
        let mut restores = [0usize; 2];
        let restored = "deletions are not synced without --delete";
        for rename in &renames {
            let (side, note) = if rename.here {
                ("here", "renamed on the share")
            } else {
                ("on the share", "renamed here")
            };
            plan.push(format!(
                "RENAME  {}  ->  {}  ({note}; renamed {side})",
                rename.from, rename.to
            ));
            if json_out {
                json_items.push(serde_json::json!({
                    "action": "RENAME",
                    "path": rename.to,
                    "from": rename.from,
                    "size": 0,
                    "note": note,
                }));
            }
        }
        for path in paths {
            if renamed.contains(path.as_str()) {
                continue;
            }
            let baseline = previous.get(path);
            let here = local.get(path);
            let there = remote.get(path);
            // Not deleted: this side could not read it, or has a link there.
            if (here.is_none() && unknown[0].covers(path))
                || (there.is_none() && unknown[1].covers(path))
            {
                if let Some(b) = baseline {
                    next.insert(path.clone(), b.clone());
                }
                continue;
            }
            if !(here.is_some() && there.is_some()) && collides(path, &clashes) {
                if !json_out {
                    println!("CONFLICT  {path}  (name differs only by case or Unicode form)");
                }
                conflicts += 1;
                conflict_paths.push(path.clone());
                clashing.push(path.clone());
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
                            let del_note = format!(
                                "{deleted}; moved to the trash {}",
                                if push { "here" } else { "on the share" }
                            );
                            plan.push(format!("DELETE  {path}  ({del_note})"));
                            if json_out {
                                json_items.push(serde_json::json!({
                                    "action": "DELETE",
                                    "path": path,
                                    "size": 0,
                                    "note": del_note,
                                }));
                            }
                            deletions.push(Deletion {
                                path: path.clone(),
                                here: push,
                                hash: a.clone(),
                                baseline: b.clone(),
                            });
                            continue;
                        }
                        Some(b) if b == a => {
                            restores[usize::from(push)] += 1;
                            (push, a, None, format!("  ({deleted}; {restored})"))
                        }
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
                        if !json_out {
                            let lmeta = local_meta.get(path).copied();
                            let rmeta = remote_meta.get(path).copied();
                            let newer =
                                match (lmeta.and_then(|(_, t)| t), rmeta.and_then(|(_, t)| t)) {
                                    (Some(lt), Some(rt)) if lt > rt => " · local newer",
                                    (Some(lt), Some(rt)) if rt > lt => " · remote newer",
                                    _ => "",
                                };
                            println!(
                                "CONFLICT  {path}  (local: {} · remote: {}{newer}; both versions kept)",
                                fmt_meta(lmeta),
                                fmt_meta(rmeta),
                            );
                        }
                        conflicts += 1;
                        conflict_paths.push(path.clone());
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
            let meta = if push { &local_meta } else { &remote_meta };
            let fsize = meta.get(path).map_or(0, |(sz, _)| *sz);
            if json_out {
                json_items.push(serde_json::json!({
                    "action": direction,
                    "path": path,
                    "size": fsize,
                    "note": note.trim(),
                }));
            }
            jobs.push(Job {
                path: path.clone(),
                push,
                hash: hash.clone(),
                old: old.cloned(),
                size: fsize,
            });
        }
        for (path, hash) in &previous {
            let gone = !local.contains_key(path) && !remote.contains_key(path);
            if gone && !path.ends_with('/') && unknown.iter().any(|u| u.covers(path)) {
                next.insert(path.clone(), hash.clone());
            }
        }
        let folders = if self.features().rmdir {
            let trashed = |here: bool| {
                let on_side = deletions.iter().filter(move |d| d.here == here);
                on_side.map(|d| d.path.as_str()).collect()
            };
            let side = |i: usize, files, here| Side {
                files,
                empty: &empty[i],
                unknown: &unknown[i],
                trashed: trashed(here),
            };
            let sides = [side(0, &local, true), side(1, &remote, false)];
            FolderPlan::new(&previous, &sides, options.delete, &clashes)
        } else {
            // An older host does not tell which of its folders are empty.
            let kept = previous.keys().filter_map(|k| k.strip_suffix('/'));
            FolderPlan {
                keep: kept.map(str::to_owned).collect(),
                ..FolderPlan::default()
            }
        };
        for (action, dirs) in [
            ("GET", &folders.make[0]),
            ("SEND", &folders.make[1]),
            ("DELETE", &folders.remove[0]),
            ("DELETE", &folders.remove[1]),
        ] {
            for dir in dirs {
                plan.push(format!("{action}  {dir}/  (empty folder)"));
                if json_out {
                    json_items.push(serde_json::json!({
                        "action": action,
                        "path": format!("{dir}/"),
                        "size": 0,
                        "note": "(empty folder)",
                    }));
                }
            }
        }
        for (list, here) in [(&options.keep_local, true), (&options.keep_remote, false)] {
            for (i, path) in list.iter().enumerate() {
                if used.contains(&(here, i)) {
                    continue;
                }
                let flag = if here {
                    "--keep-local"
                } else {
                    "--keep-remote"
                };
                let shown = if path.is_empty() { "." } else { path };
                if clashing.iter().any(|c| under(path, c)) {
                    eprintln!(
                        "{flag} cannot settle names at {shown} that differ only by case or Unicode form: rename or remove one of them, on either side"
                    );
                } else {
                    eprintln!("No conflict at {shown}: {flag} only settles conflicts");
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
            .and_then(|()| check_change(max_change, "on the share", changes(true), remote.len()))
            .and_then(|()| {
                let deleted = |here: bool| deletions.iter().filter(|d| d.here == here).count();
                if max_change.is_some() {
                    return Ok(());
                }
                let (here, there) = ("in this folder", "on the share");
                check_deletions(there, here, deleted(true), local.len(), remote.is_empty())?;
                check_deletions(here, there, deleted(false), remote.len(), local.is_empty())
            })
            .and_then(|()| {
                // Also with --max-change: it counts what is overwritten, and
                // a copy back overwrites nothing.
                if max_change == Some(100) {
                    return Ok(());
                }
                let (here, there) = ("in this folder", "on the share");
                check_restores(here, there, restores[0], local.is_empty())?;
                check_restores(there, here, restores[1], remote.is_empty())
            });
        if allowed.is_err() && !dry {
            return allowed;
        }
        if !json_out {
            for line in &plan {
                item!("{line}");
            }
        }
        let began = Instant::now();
        let before_moved = MOVED.load(Ordering::Relaxed);
        let mut failures = vec![];
        // What this run did, not what it planned.
        let moved = [AtomicUsize::new(0), AtomicUsize::new(0)];
        let mut removed = 0;
        let mut renamed_ok = 0;
        if !dry {
            crate::state::create(root)?;
            let save = |map: &Hashes| -> Result<()> {
                files::durable_write(&state, &serde_json::to_vec(map)?)
            };
            for r in &renames {
                match self.rename(root, r, cache) {
                    Ok(then) => {
                        renamed_ok += 1;
                        self.wrote(&r.from, r.here);
                        self.wrote(&r.to, r.here);
                        if r.here {
                            next.insert(r.to.clone(), r.hash.clone());
                        }
                        jobs.extend(then);
                    }
                    Err(e) => {
                        eprintln!("FAILED  {} -> {}  ({e:#})", r.from, r.to);
                        failures.push(r.from.clone());
                        next.insert(r.from.clone(), r.hash.clone());
                    }
                }
            }
            for d in &deletions {
                let result = if d.here {
                    files::resolve(root, &d.path)
                        .and_then(|file| verify_old(cache, &d.path, &file, &d.hash))
                        .and_then(|stamp| files::trash_ambient(root, &d.path, &stamp))
                        .map(drop)
                } else {
                    self.trash(&d.path, &d.hash)
                };
                match result {
                    Ok(()) => {
                        removed += 1;
                        self.wrote(&d.path, d.here);
                    }
                    Err(e) => {
                        eprintln!("FAILED  {}  ({e:#})", d.path);
                        failures.push(d.path.clone());
                        next.insert(d.path.clone(), d.baseline.clone());
                    }
                }
            }
            let marker = |dir: &str| (format!("{dir}/"), String::new());
            next.extend(folders.keep.iter().map(|d| marker(d)));
            for dir in &folders.remove[0] {
                // A folder that still holds something, such as hidden files, stays.
                let gone = files::resolve(root, dir).and_then(|d| Ok(fs::remove_dir(d)?));
                if gone.is_err() {
                    next.extend([marker(dir)]);
                }
            }
            for dir in &folders.remove[1] {
                if self.trash(dir, FOLDER).is_err() {
                    next.extend([marker(dir)]);
                }
            }
            for (dirs, here) in [(&folders.remove[0], true), (&folders.remove[1], false)] {
                dirs.iter().for_each(|dir| self.wrote(dir, here));
            }
            for (dirs, here) in [(&folders.make[0], true), (&folders.make[1], false)] {
                let missed = self.make_folders(root, dirs, here)?;
                next.extend(
                    dirs.iter()
                        .filter(|d| !missed.contains(d))
                        .map(|d| marker(d)),
                );
                for dir in dirs.iter().filter(|d| !missed.contains(d)) {
                    self.wrote(dir, here);
                }
                failures.extend(missed.into_iter().map(|d| format!("{d}/")));
            }
            let progress = Mutex::new((next, Instant::now()));
            let saving = AtomicBool::new(false);
            failures.extend(self.run(root, &jobs, cache, json_out, |job| {
                moved[usize::from(job.push)].fetch_add(1, Ordering::Relaxed);
                self.wrote(&job.path, !job.push);
                let snapshot = {
                    let mut guard = progress.lock().unwrap_or_else(PoisonError::into_inner);
                    let (map, saved) = &mut *guard;
                    map.insert(job.path.clone(), job.hash.clone());
                    // Snapshot under lock, then flush to disk outside the mutex so
                    // none of the 32 workers stall behind `fsync`. A history of
                    // many files takes long to write, so it is written less often.
                    if saved.elapsed() > save_every(map.len())
                        && !saving.swap(true, Ordering::AcqRel)
                    {
                        Some(map.clone())
                    } else {
                        None
                    }
                };
                if let Some(snap) = snapshot {
                    let _ = save(&snap);
                    // Counted from when the write ended, so a slow one is not
                    // followed by the next at once.
                    progress.lock().unwrap_or_else(PoisonError::into_inner).1 = Instant::now();
                    saving.store(false, Ordering::Release);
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
        let send_bytes: u64 = jobs
            .iter()
            .filter(|j| j.push)
            .map(|j| j.size)
            .fold(0u64, u64::saturating_add);
        let receive_bytes: u64 = jobs
            .iter()
            .filter(|j| !j.push)
            .map(|j| j.size)
            .fold(0u64, u64::saturating_add);
        let (sent, received, deleted, renamed) = if dry {
            (sent, received, deletions.len(), renames.len())
        } else {
            let done = |i: usize| moved[i].load(Ordering::Relaxed);
            (done(1), done(0), removed, renamed_ok)
        };
        if json_out {
            let moved = MOVED.load(Ordering::Relaxed).saturating_sub(before_moved);
            println!(
                "{}",
                serde_json::json!({
                    "mode": "two-way",
                    "dry_run": dry,
                    "sent": sent,
                    "received": received,
                    "send_bytes": send_bytes,
                    "receive_bytes": receive_bytes,
                    "deleted": deleted,
                    "renamed": renamed,
                    "conflicts": conflict_paths,
                    "unreadable": unreadable,
                    "failures": failures,
                    "items": json_items,
                    "moved_bytes": moved,
                    "seconds": (began.elapsed().as_secs_f64() * 100.0).round() / 100.0,
                })
            );
        } else {
            let mut summary = if dry {
                format!("Plan: {sent} to send, {received} to receive")
            } else {
                format!("Sync: {sent} sent, {received} received")
            };
            if !deletions.is_empty() {
                summary += &if dry {
                    format!(", {deleted} to delete")
                } else {
                    format!(", {deleted} deleted")
                };
            }
            if !renames.is_empty() {
                summary += &if dry {
                    format!(", {renamed} to rename")
                } else {
                    format!(", {renamed} renamed")
                };
            }
            summary += &format!(", {}", count(conflicts, "conflict", "conflicts"));
            if !failures.is_empty() {
                summary += &format!(", {} failed", failures.len());
            }
            summary += &not_read(&unreadable);
            if dry && send_bytes.saturating_add(receive_bytes) > 0 {
                summary += &format!(
                    " ({} total)",
                    size(send_bytes.saturating_add(receive_bytes))
                );
            }
            println!("{summary}");
            if dry && conflicts > 0 {
                println!(
                    "Resolve conflicts when ready: {}",
                    settle_hint(&conflict_paths, &clashing)
                );
            }
        }
        allowed?;
        let failed = (!failures.is_empty()).then(|| {
            format!(
                "{} will be retried on the next sync",
                count(failures.len(), "failed transfer", "failed transfers")
            )
        });
        if !dry && conflicts > 0 {
            // Conflicts need someone, failures only another run: the exit
            // code says the first, the message both.
            let also = failed.map(|f| format!("; {f}")).unwrap_or_default();
            return Err(Conflicts(format!(
                "{} to resolve: {}, then sync again{also}",
                count(conflicts, "conflict", "conflicts"),
                settle_hint(&conflict_paths, &clashing)
            ))
            .into());
        }
        if let Some(failed) = failed {
            bail!("{failed}");
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync(
        &self,
        folder: &Path,
        push: bool,
        replace: bool,
        dry_run: bool,
        two_way: Option<&TwoWay>,
        max_change: Option<u8>,
        excludes: &[String],
        exclude_junk: bool,
        json_out: bool,
    ) -> Result<()> {
        struct JsonGuard<'a>(&'a AtomicBool);
        impl Drop for JsonGuard<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Relaxed);
            }
        }
        self.json_out.store(json_out, Ordering::Relaxed);
        let _json_guard = JsonGuard(&self.json_out);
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
        if !exists {
            refuse_missing(folder)?;
        }
        if !exists && !dry_run {
            fs::create_dir_all(folder)?;
        }
        let ignore = if exists || !dry_run {
            let root_for_ignore = folder.canonicalize().unwrap_or_else(|_| folder.to_owned());
            files::IgnoreRules::load(&root_for_ignore, excludes, exclude_junk)
        } else {
            files::IgnoreRules::load(folder, excludes, exclude_junk)
        };
        let ignore_ref = (!ignore.is_empty()).then_some(&ignore);
        let (root, local, cache) = if exists || !dry_run {
            let root = folder.canonicalize()?;
            if !dry_run {
                let _ = files::sweep_temps_filtered(
                    &files::Source::Ambient,
                    &root,
                    Duration::from_secs(24 * 3600),
                    Duration::from_secs(10),
                    ignore_ref,
                );
            }
            let cache = folder_cache(&root, dry_run)?;
            let local =
                files::list_cached_filtered(&root, "", true, true, Some(&cache), ignore_ref)?;
            (root, local, cache)
        } else {
            let local = Listing {
                write: true,
                ..Listing::default()
            };
            (folder.to_owned(), local, HashCache::memory())
        };
        let (mut remote, mut excluded_remote) = match first.tree {
            Some(_) if local.entries.is_empty() && ignore_ref.is_none() => {
                (self.list("", true)?, 0)
            }
            Some(_) => self.descend(first, &local, ignore_ref)?,
            None => (first, 0),
        };
        if let Some(rules) = ignore_ref {
            let before = remote.entries.len();
            remote.entries.retain(|e| !rules.is_ignored(&e.path, e.dir));
            remote.empty.retain(|dir| !rules.is_ignored(dir, true));
            excluded_remote += before - remote.entries.len();
            if excluded_remote > 0 {
                eprintln!("Excluded {excluded_remote} remote entries via ignore rules");
            }
        }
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
                eprintln!(
                    "UNREADABLE  {side}  {path}  (no permission, in use or changing; skipped)"
                );
            }
        }
        let result = if let Some(options) = two_way {
            self.reconcile(
                &root, local, remote, dry_run, &cache, max_change, options, json_out,
            )
        } else {
            self.one_way(
                &root, local, remote, push, replace, dry_run, &cache, max_change, json_out,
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
        json_out: bool,
    ) -> Result<()> {
        let unreadable = unreadable(&local, &remote);
        let (src, dst) = if push {
            (local, remote)
        } else {
            (remote, local)
        };
        let unknown = Unknown::of(&dst);
        // An older host does not tell which of its folders are empty.
        let mut folders = src.empty.clone();
        if push && !self.features().rmdir {
            folders.clear();
        }
        let there: HashSet<String> = dst
            .entries
            .iter()
            .flat_map(|e| ancestors(&e.path))
            .chain(dst.empty.iter().map(String::as_str))
            .chain(dst.empty.iter().flat_map(|d| ancestors(d)))
            .map(str::to_owned)
            .collect();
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
        let mut json_items: Vec<serde_json::Value> = vec![];
        for entry in src.entries {
            let path = entry.path;
            let hash = entry.hash.context("missing source hash")?;
            let old = hashes.get(&path);
            if old == Some(&hash) {
                same += 1;
                continue;
            }
            // The destination has something there that it cannot read.
            if old.is_none() && unknown.covers(&path) {
                skipped += 1;
                continue;
            }
            if old.is_none() && collides(&path, &clashes) {
                if !json_out {
                    println!("SKIP collision  {path}  (name differs only by case or Unicode form)");
                }
                skipped += 1;
                continue;
            }
            if old.is_some() && !replace {
                if !json_out {
                    println!("SKIP changed  {path}");
                }
                skipped += 1;
                continue;
            }
            let action = if old.is_some() { "UPDATE" } else { "ADD" };
            plan.push(format!("{action}  {path}  ({})", size(entry.size)));
            if json_out {
                json_items.push(serde_json::json!({
                    "action": action,
                    "path": path,
                    "size": entry.size,
                }));
            }
            jobs.push(Job {
                old: old.cloned(),
                path,
                push,
                hash,
                size: entry.size,
            });
        }
        folders.retain(|dir| {
            files::validate(dir).is_ok()
                && !there.contains(dir)
                && !hashes.contains_key(dir)
                && !unknown.covers(dir)
                && !collides(dir, &clashes)
        });
        for dir in &folders {
            plan.push(format!("ADD  {dir}/  (empty folder)"));
            if json_out {
                json_items.push(serde_json::json!({
                    "action": "ADD",
                    "path": format!("{dir}/"),
                    "size": 0,
                }));
            }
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
        if !json_out {
            for line in &plan {
                item!("{line}");
            }
        }
        if let Some((left, _)) = self.contact().downloads
            && !push
            && left < jobs.len() as u64
        {
            eprintln!(
                "This share allows {} more, so not all of the {} can be copied",
                count(left as usize, "download", "downloads"),
                count(jobs.len(), "file", "files")
            );
        }
        let began = Instant::now();
        let before_moved = MOVED.load(Ordering::Relaxed);
        // Counted as they finish: after --max-time some never started.
        let copied = AtomicUsize::new(0);
        let mut failures = if dry_run {
            vec![]
        } else {
            self.run(root, &jobs, cache, json_out, |job| {
                copied.fetch_add(1, Ordering::Relaxed);
                self.wrote(&job.path, !push);
            })
        };
        let copied = copied.into_inner();
        if !dry_run {
            let missed = self.make_folders(root, &folders, !push)?;
            for dir in folders.iter().filter(|d| !missed.contains(d)) {
                self.wrote(dir, !push);
            }
            failures.extend(missed.into_iter().map(|d| format!("{d}/")));
        }
        let total_bytes: u64 = jobs.iter().map(|j| j.size).fold(0u64, u64::saturating_add);
        if json_out {
            let moved = MOVED.load(Ordering::Relaxed).saturating_sub(before_moved);
            println!(
                "{}",
                serde_json::json!({
                    "mode": if push { "push" } else { "pull" },
                    "dry_run": dry_run,
                    "copied": if dry_run { jobs.len() } else { copied },
                    "total_bytes": total_bytes,
                    "identical": same,
                    "skipped": skipped,
                    "unreadable": unreadable,
                    "failures": failures,
                    "items": json_items,
                    "moved_bytes": moved,
                    "seconds": (began.elapsed().as_secs_f64() * 100.0).round() / 100.0,
                })
            );
        } else {
            let mut summary = if dry_run {
                format!("Plan: {} to copy", jobs.len())
            } else {
                format!("Sync: {copied} copied")
            };
            summary += &format!(", {same} identical, {skipped} skipped");
            summary += &not_read(&unreadable);
            if !failures.is_empty() {
                summary += &format!(", {} failed", failures.len());
            }
            if dry_run && total_bytes > 0 {
                summary += &format!(" ({} total)", size(total_bytes));
            }
            println!("{summary}");
            if skipped > 0 && !replace {
                eprintln!("Use --replace to update changed files from the source.")
            }
        }
        allowed?;
        if !failures.is_empty() {
            let n = failures.len();
            if let Some(limit) = self.used_up() {
                bail!(
                    "{} not copied: this share allowed {} and has ended",
                    count(n, "file was", "files were"),
                    count(limit as usize, "download", "downloads")
                );
            }
            if self.base.get().is_some() {
                bail!(
                    "{} not copied. Run the same command again to go on",
                    count(n, "file was", "files were")
                );
            }
            bail!(
                "{} will be retried on the next sync",
                count(n, "failed transfer", "failed transfers")
            );
        }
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
    fn only_a_rename_of_an_unchanged_file_is_a_case_rename() {
        let map = |items: &[(&str, &str)]| -> BTreeMap<String, String> {
            items
                .iter()
                .map(|(p, h)| ((*p).to_owned(), (*h).to_owned()))
                .collect()
        };
        let renames = |previous, local, remote| {
            let (previous, local, remote) = (map(previous), map(local), map(remote));
            let paths: BTreeSet<&String> = local.keys().chain(remote.keys()).collect();
            let clashes = colliding(paths.iter().map(|p| p.as_str()));
            case_renames(&paths, &previous, &local, &remote, &clashes)
                .into_iter()
                .map(|r| (r.from, r.to, r.here))
                .collect::<Vec<_>>()
        };
        let agreed = [("Foo.txt", "1")];
        assert_eq!(
            renames(&agreed, &[("Foo.txt", "1")], &[("foo.txt", "1")]),
            [("Foo.txt".into(), "foo.txt".into(), true)]
        );
        assert_eq!(
            renames(&agreed, &[("FOO.txt", "2")], &[("Foo.txt", "1")]),
            [("Foo.txt".into(), "FOO.txt".into(), false)]
        );
        // Edited where it was not renamed: a conflict for someone to settle.
        assert!(renames(&agreed, &[("Foo.txt", "2")], &[("foo.txt", "1")]).is_empty());
        // Two new names, or both on one side: not a rename.
        assert!(renames(&[], &[("Foo.txt", "1")], &[("foo.txt", "1")]).is_empty());
        let both = [("Foo.txt", "1"), ("foo.txt", "1")];
        assert!(renames(&agreed, &both, &[("Foo.txt", "1")]).is_empty());
        // A folder that changed case is left as a conflict.
        let agreed = [("Docs/a", "1")];
        assert!(renames(&agreed, &[("Docs/a", "1")], &[("docs/a", "1")]).is_empty());
    }

    #[test]
    fn an_empty_side_with_files_to_copy_back_stops_the_sync() {
        assert!(check_restores("here", "on the share", 1, true).is_ok());
        assert!(check_restores("here", "on the share", 500, false).is_ok());
        let stopped = check_restores("here", "on the share", 2, true).unwrap_err();
        assert!(stopped.is::<TooManyChanges>());
        let hint = settle_hint(&["a".into(), "B".into()], &["B".into()]);
        assert!(hint.contains("--keep-local \"a\""), "{hint}");
        assert!(hint.contains("such as \"B\""), "{hint}");
        assert!(save_every(1_000_000) > Duration::from_secs(60));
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
            let Err(e) = Client::new()
                .get(format!("http://127.0.0.1:{port}/list"))
                .send()
                .map_err(unreachable)
            else {
                continue;
            };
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
