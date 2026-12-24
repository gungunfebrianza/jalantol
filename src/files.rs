use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt,
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tempfile::{NamedTempFile, TempPath};
use unicode_normalization::UnicodeNormalization;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Entry {
    #[serde(default)]
    pub modified: Option<u64>,
    pub path: String,
    pub dir: bool,
    pub size: u64,
    pub hash: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Listing {
    #[serde(default)]
    pub share_id: Option<String>,
    pub folder: String,
    pub write: bool,
    pub entries: Vec<Entry>,
    pub skipped: usize,
    /// Files that vanished, were locked or kept changing while they were scanned.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<String>,
    /// Merkle hash of the listed folder. Only present in `tree` listings, where
    /// folder entries carry their own Merkle hash in `hash`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<String>,
}

// Apply the same portable name policy on both ends, even when pulling from a peer.
fn portable(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
        })
}

pub fn validate(rel: &str) -> Result<()> {
    ensure!(
        rel.split('/').all(portable),
        "invalid or hidden path: {rel:?}"
    );
    Ok(())
}

/// The name two paths share on a case-insensitive or normalizing file system
/// (Windows, macOS): Unicode NFC after lowercasing.
pub fn fold(rel: &str) -> String {
    rel.nfc().collect::<String>().to_lowercase().nfc().collect()
}

pub(crate) fn regular(m: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return false;
        } // includes junctions
    }
    m.is_file() || m.is_dir()
}

/// Resolve a validated relative path below `root` (which must be canonical).
/// Every existing component is checked with a cheap `lstat` to reject links and
/// junctions, and only the deepest existing ancestor is canonicalized.
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf> {
    validate(rel)?;
    let mut path = root.to_owned();
    let mut deepest = None;
    let mut missing = false;
    for part in rel.split('/') {
        path.push(part);
        if missing {
            continue;
        }
        match path.symlink_metadata() {
            Ok(m) => {
                ensure!(regular(&m), "unsafe path");
                deepest = Some(path.clone());
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => missing = true,
            Err(e) => return Err(e.into()),
        }
    }
    if let Some(existing) = deepest {
        ensure!(existing.canonicalize()?.starts_with(root), "unsafe path");
    }
    Ok(path)
}

fn hash_reader(reader: &mut impl Read, hint: u64) -> io::Result<String> {
    let mut hasher = Sha256::new();
    // One large buffer avoids thousands of small syscalls on big files.
    let mut buf = vec![0; (hint as usize).saturating_add(1).clamp(8 * 1024, 1 << 20)];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Lowercase hex SHA-256 of an open file from its current position.
pub fn hash_file(file: &mut File) -> Result<String> {
    let len = file.metadata().map_or(0, |m| m.len());
    Ok(hash_reader(file, len)?)
}

/// Lowercase hex SHA-256 of a file.
pub fn hash(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let len = file.metadata().map_or(0, |m| m.len());
    Ok(hash_reader(&mut file, len)?)
}

/// What a file looked like when it was observed: size, modification time and
/// cheap identity (inode/device and ctime on unix, creation time on Windows).
/// A file whose stamp is unchanged is assumed to have unchanged content.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub struct Stamp {
    #[serde(rename = "s")]
    pub size: u64,
    #[serde(rename = "m")]
    pub mtime: i64,
    #[serde(rename = "i")]
    pub id: u64,
    #[serde(rename = "c")]
    pub change: i64,
}

fn nanos(time: io::Result<SystemTime>) -> i64 {
    match time.map(|t| t.duration_since(UNIX_EPOCH)) {
        Ok(Ok(d)) => d.as_nanos().min(i64::MAX as u128) as i64,
        Ok(Err(e)) => -(e.duration().as_nanos().min(i64::MAX as u128) as i64),
        Err(_) => 0,
    }
}

impl Stamp {
    pub fn of(m: &Metadata) -> Self {
        #[cfg(unix)]
        let (id, change) = {
            use std::os::unix::fs::MetadataExt;
            (
                m.dev().wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ m.ino(),
                m.ctime().saturating_mul(1_000_000_000) + m.ctime_nsec(),
            )
        };
        #[cfg(windows)]
        let (id, change) = {
            use std::os::windows::fs::MetadataExt;
            // The file index needs an open handle; creation time changes
            // whenever a file is replaced by rename, which is what matters here.
            (
                u64::from(m.file_attributes() & 0x400),
                m.creation_time() as i64,
            )
        };
        #[cfg(not(any(unix, windows)))]
        let (id, change) = (0, 0);
        Self {
            size: m.len(),
            mtime: nanos(m.modified()),
            id,
            change,
        }
    }

    pub fn of_path(path: &Path) -> Result<Self> {
        Ok(Self::of(&path.symlink_metadata()?))
    }

    // A file modified within this window of being hashed could change again
    // without its mtime moving (coarse timestamps), so it is never cached.
    fn settled(&self) -> bool {
        let now = nanos(Ok(SystemTime::now()));
        now.saturating_sub(self.mtime) > 2_000_000_000
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct Cached {
    #[serde(flatten)]
    stamp: Stamp,
    #[serde(rename = "h")]
    hash: String,
}

#[derive(Serialize, Deserialize, Default)]
struct CacheFile {
    v: u32,
    entries: HashMap<String, Cached>,
}

/// Remembers file hashes by relative path and [`Stamp`], so unchanged files are
/// never re-read. Optionally persisted (atomically) to a JSON file.
pub struct HashCache {
    entries: Mutex<HashMap<String, Cached>>,
    file: Option<PathBuf>,
    dirty: AtomicBool,
}

impl HashCache {
    pub fn memory() -> Self {
        Self {
            entries: Mutex::default(),
            file: None,
            dirty: AtomicBool::new(false),
        }
    }

    /// Load a persisted cache; a missing or corrupt file starts empty.
    pub fn open(file: PathBuf) -> Self {
        let entries = File::open(&file)
            .ok()
            .and_then(|f| serde_json::from_reader::<_, CacheFile>(io::BufReader::new(f)).ok())
            .filter(|c| c.v == 1)
            .map(|c| c.entries)
            .unwrap_or_default();
        Self {
            entries: Mutex::new(entries),
            file: Some(file),
            dirty: AtomicBool::new(false),
        }
    }

    /// Per-user cache for a shared folder, outside the folder itself.
    /// `JALANTOL_CACHE_DIR` overrides the platform cache directory.
    pub fn for_share(root: &Path) -> Self {
        let dir = std::env::var_os("JALANTOL_CACHE_DIR")
            .map(PathBuf::from)
            .or_else(|| dirs::cache_dir().map(|d| d.join("jalantol")));
        match dir {
            Some(dir) => {
                let id = hex::encode(Sha256::digest(root.as_os_str().as_encoded_bytes()));
                Self::open(dir.join(format!("hashes-{}.json", &id[..16])))
            }
            None => Self::memory(),
        }
    }

    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Cached>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get(&self, rel: &str, stamp: &Stamp) -> Option<String> {
        self.map()
            .get(rel)
            .filter(|c| c.stamp == *stamp)
            .map(|c| c.hash.clone())
    }

    pub fn put(&self, rel: &str, stamp: Stamp, hash: String) {
        if !stamp.settled() {
            return;
        }
        let mut map = self.map();
        if map
            .get(rel)
            .is_none_or(|c| c.stamp != stamp || c.hash != hash)
        {
            map.insert(rel.to_owned(), Cached { stamp, hash });
            self.dirty.store(true, Ordering::Release);
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.map().len()
    }

    /// Drop entries for files that no longer exist (after a full scan).
    fn retain(&self, keep: &HashSet<String>) {
        let mut map = self.map();
        let before = map.len();
        map.retain(|k, _| keep.contains(k));
        if map.len() != before {
            self.dirty.store(true, Ordering::Release);
        }
    }

    /// Hash `path` (known as `rel`), reusing the cached value when the file is
    /// unchanged. The result is only returned if the file did not change while it
    /// was read, together with the stamp it belongs to.
    pub fn hash_stamped(&self, rel: &str, path: &Path) -> Result<(String, Stamp)> {
        let stamp = Stamp::of_path(path)?;
        if let Some(hash) = self.get(rel, &stamp) {
            return Ok((hash, stamp));
        }
        let (hash, stamp) = hash_stable(path)?;
        self.put(rel, stamp, hash.clone());
        Ok((hash, stamp))
    }

    pub fn save(&self) -> Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return Ok(());
        }
        let bytes = {
            let map = self.map();
            serde_json::to_vec(&CacheFile {
                v: 1,
                entries: map.clone(),
            })?
        };
        durable_write(file, &bytes).inspect_err(|_| self.dirty.store(true, Ordering::Release))
    }
}

/// Hash a file and make sure it did not change while it was being read.
pub fn hash_stable(path: &Path) -> Result<(String, Stamp)> {
    for _ in 0..2 {
        let before = Stamp::of_path(path)?;
        let hash = hash(path)?;
        if Stamp::of_path(path)? == before {
            return Ok((hash, before));
        }
    }
    bail!("file kept changing while it was read")
}

fn hash_jobs(
    jobs: &[(String, PathBuf)],
    cache: Option<&HashCache>,
) -> Vec<Result<(String, Stamp)>> {
    let work = |(rel, path): &(String, PathBuf)| {
        let (hash, stamp) = hash_stable(path)?;
        if let Some(cache) = cache {
            cache.put(rel, stamp, hash.clone());
        }
        Ok((hash, stamp))
    };
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(1, 8)
        .min(jobs.len());
    if workers <= 1 {
        return jobs.iter().map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let mut results: Vec<Option<Result<(String, Stamp)>>> = (0..jobs.len()).map(|_| None).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = vec![];
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(job) = jobs.get(i) else { break };
                        done.push((i, work(job)));
                    }
                    done
                })
            })
            .collect();
        for handle in handles {
            for (i, result) in handle.join().unwrap_or_default() {
                results[i] = Some(result);
            }
        }
    });
    results
        .into_iter()
        .map(|r| r.unwrap_or_else(|| Err(anyhow::anyhow!("hash worker failed"))))
        .collect()
}

#[cfg_attr(not(feature = "drive"), allow(dead_code))]
pub fn list(root: &Path, sub: &str, recursive: bool, write: bool) -> Result<Listing> {
    list_cached(root, sub, recursive, write, None)
}

fn modified_secs(m: &Metadata) -> Option<u64> {
    m.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
}

/// Like [`list`], but recursive listings reuse and update `cache`, hash misses in
/// parallel and report files that disappear or cannot be read in `unreadable`
/// instead of failing the whole scan.
pub fn list_cached(
    root: &Path,
    sub: &str,
    recursive: bool,
    write: bool,
    cache: Option<&HashCache>,
) -> Result<Listing> {
    let mut entries = vec![];
    let mut skipped = 0;
    let mut unreadable = vec![];
    let mut misses = vec![];
    let mut folders = vec![sub.to_owned()];
    while let Some(prefix) = folders.pop() {
        let top = prefix == sub;
        let items = if prefix.is_empty() {
            fs::read_dir(root)
        } else {
            match resolve(root, &prefix) {
                Ok(dir) => fs::read_dir(dir),
                Err(e) if top => return Err(e),
                Err(_) => {
                    unreadable.push(prefix);
                    continue;
                }
            }
        };
        let items = match items {
            Ok(items) => items,
            Err(e) if top => return Err(e.into()),
            Err(_) => {
                unreadable.push(prefix);
                continue;
            }
        };
        for item in items {
            let Ok(item) = item else {
                skipped += 1;
                continue;
            };
            let Ok(name) = item.file_name().into_string() else {
                skipped += 1;
                continue;
            };
            if !portable(&name) {
                skipped += 1;
                continue;
            }
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let m = match item.metadata() {
                Ok(m) => m,
                Err(_) => {
                    unreadable.push(path);
                    continue;
                }
            };
            if !regular(&m) {
                skipped += 1;
                continue;
            }
            let dir = m.is_dir();
            if recursive && dir {
                folders.push(path);
                continue;
            }
            let hash = if recursive {
                let hit = cache.and_then(|c| c.get(&path, &Stamp::of(&m)));
                if hit.is_none() {
                    misses.push((entries.len(), path.clone(), item.path()));
                }
                hit
            } else {
                None
            };
            entries.push(Entry {
                modified: modified_secs(&m),
                path,
                dir,
                size: m.len(),
                hash,
            });
        }
    }
    if !misses.is_empty() {
        let jobs: Vec<_> = misses
            .iter()
            .map(|(_, rel, p)| (rel.clone(), p.clone()))
            .collect();
        let mut failed = HashSet::new();
        for ((index, rel, path), result) in misses.iter().zip(hash_jobs(&jobs, cache)) {
            match result {
                Ok((hash, stamp)) => {
                    let entry = &mut entries[*index];
                    entry.hash = Some(hash);
                    entry.size = stamp.size;
                    if let Ok(m) = path.symlink_metadata() {
                        entry.modified = modified_secs(&m);
                    }
                }
                Err(_) => {
                    failed.insert(*index);
                    unreadable.push(rel.clone());
                }
            }
        }
        if !failed.is_empty() {
            let mut index = 0;
            entries.retain(|_| {
                index += 1;
                !failed.contains(&(index - 1))
            });
        }
    }
    if let Some(cache) = cache
        && recursive
        && sub.is_empty()
    {
        let mut seen: HashSet<String> = entries.iter().map(|e| e.path.clone()).collect();
        // Keep hashes of files that were only temporarily unreadable.
        seen.extend(unreadable.iter().cloned());
        cache.retain(&seen);
    }
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then(a.path.cmp(&b.path)));
    unreadable.sort();
    Ok(Listing {
        share_id: Some(hex::encode(Sha256::digest(
            root.as_os_str().as_encoded_bytes(),
        ))),
        folder: root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        write,
        entries,
        skipped,
        unreadable,
        tree: None,
    })
}

enum Child<'a> {
    File(&'a str),
    Dir,
}

fn parent(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// Merkle hashes of every folder at or below `base` that contains files, from a
/// flat list of `(path, file hash)` pairs below `base`. A folder hash covers the
/// sorted names, kinds and hashes of its children, so equal hashes mean equal
/// subtrees on both peers. Empty folders are ignored, like in sync.
pub fn merkle<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    base: &str,
) -> BTreeMap<String, String> {
    let mut children: BTreeMap<&str, BTreeMap<&str, Child>> = BTreeMap::new();
    children.entry(base).or_default();
    for (path, hash) in files {
        let (mut dir, name) = parent(path);
        children
            .entry(dir)
            .or_default()
            .insert(name, Child::File(hash));
        while dir != base && !dir.is_empty() {
            let (up, name) = parent(dir);
            children.entry(up).or_default().insert(name, Child::Dir);
            dir = up;
        }
    }
    let mut dirs: Vec<&str> = children.keys().copied().collect();
    dirs.sort_by_key(|d| {
        std::cmp::Reverse(if d.is_empty() {
            0
        } else {
            d.matches('/').count() + 1
        })
    });
    let mut out = BTreeMap::new();
    for dir in dirs {
        let mut hasher = Sha256::new();
        for (name, child) in &children[dir] {
            let (kind, hash) = match child {
                Child::File(hash) => ("f", (*hash).to_owned()),
                Child::Dir => {
                    let path = if dir.is_empty() {
                        (*name).to_owned()
                    } else {
                        format!("{dir}/{name}")
                    };
                    ("d", out.get(&path).cloned().unwrap_or_default())
                }
            };
            hasher.update(format!("{kind}\0{name}\0{hash}\n"));
        }
        out.insert(dir.to_owned(), hex::encode(hasher.finalize()));
    }
    out
}

/// A one-level listing of `sub` where files carry their content hash and folders
/// carry their Merkle hash; `tree` is the Merkle hash of `sub` itself.
pub fn tree(root: &Path, sub: &str, write: bool, cache: Option<&HashCache>) -> Result<Listing> {
    let mut full = list_cached(root, sub, true, write, cache)?;
    let hashes = merkle(
        full.entries
            .iter()
            .filter_map(|e| Some((e.path.as_str(), e.hash.as_deref()?))),
        sub,
    );
    let direct = |path: &str| parent(path).0 == sub;
    let mut entries: Vec<Entry> = hashes
        .iter()
        .filter(|(path, _)| path.as_str() != sub && direct(path))
        .map(|(path, hash)| Entry {
            modified: None,
            path: path.clone(),
            dir: true,
            size: 0,
            hash: Some(hash.clone()),
        })
        .collect();
    entries.extend(full.entries.drain(..).filter(|e| direct(&e.path)));
    full.entries = entries;
    full.tree = hashes.get(sub).cloned();
    Ok(full)
}

pub fn stage(dest: &Path) -> Result<NamedTempFile> {
    let dir = dest.parent().unwrap_or(Path::new(""));
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    fs::create_dir_all(dir)?;
    Ok(tempfile::Builder::new()
        .prefix(".jalantol-")
        .tempfile_in(dir)?)
}

/// Treat an existing staging file (such as a completed `.part`) as a temp file
/// that is removed unless it is committed.
pub fn adopt(path: PathBuf) -> Result<NamedTempFile> {
    let file = File::options().read(true).write(true).open(&path)?;
    Ok(NamedTempFile::from_parts(
        file,
        TempPath::try_from_path(path)?,
    ))
}

/// Why a commit was refused. Callers can downcast an error to tell a stale
/// precondition apart from a file that another program is holding open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitError {
    Exists,
    Changed,
    /// The destination is open in another program (Windows sharing or lock
    /// violation). Retrying later may succeed.
    Busy,
}

impl fmt::Display for CommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Exists => "destination already exists",
            Self::Changed => "destination changed since scan",
            Self::Busy => "destination is in use by another program; retry shortly",
        })
    }
}
impl std::error::Error for CommitError {}

fn busy(e: &io::Error) -> bool {
    // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION
    cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33))
}

fn persist(mut tmp: NamedTempFile, dest: &Path, expected: Option<&Stamp>) -> Result<()> {
    let mut delay = Duration::from_millis(50);
    for attempt in 0.. {
        if let Some(expected) = expected {
            // Re-check identity immediately before the rename.
            match Stamp::of_path(dest) {
                Ok(now) if now == *expected => {}
                _ => bail!(CommitError::Changed),
            }
        }
        let result = if expected.is_some() {
            tmp.persist(dest)
        } else {
            tmp.persist_noclobber(dest)
        };
        match result {
            Ok(_) => return Ok(()),
            Err(e) if expected.is_none() && e.error.kind() == io::ErrorKind::AlreadyExists => {
                bail!(CommitError::Exists)
            }
            Err(e) if busy(&e.error) && attempt < 5 => {
                tmp = e.file;
                std::thread::sleep(delay);
                delay *= 2;
            }
            Err(e) if busy(&e.error) => bail!(CommitError::Busy),
            Err(e) => return Err(e.error.into()),
        }
    }
    unreachable!()
}

/// Flush a directory entry change (rename/create) to disk. No-op on Windows,
/// where NTFS journals the rename itself.
pub fn sync_parent(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
        File::open(dir.unwrap_or(Path::new(".")))?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

// Never expose a partial file. Replacement needs the destination hash from the plan.
#[cfg_attr(not(feature = "drive"), allow(dead_code))]
pub fn commit(tmp: NamedTempFile, dest: &Path, old: Option<&str>) -> Result<()> {
    match old {
        Some(old) => {
            let stamp = Stamp::of_path(dest).map_err(|_| CommitError::Changed)?;
            let (hash, stamp) = match hash(dest) {
                Ok(h) if Stamp::of_path(dest).is_ok_and(|s| s == stamp) => (h, stamp),
                _ => bail!(CommitError::Changed),
            };
            ensure!(hash == old, CommitError::Changed);
            commit_over(tmp, dest, &stamp)
        }
        None => commit_new(tmp, dest),
    }
}

/// Publish `tmp` at a new path, never replacing an existing file.
pub fn commit_new(tmp: NamedTempFile, dest: &Path) -> Result<()> {
    tmp.as_file().sync_all()?;
    persist(tmp, dest, None)?;
    sync_parent(dest)
}

/// Replace `dest`, but only if it still has the identity it had when its old
/// content was verified.
pub fn commit_over(tmp: NamedTempFile, dest: &Path, expected: &Stamp) -> Result<()> {
    tmp.as_file().sync_all()?;
    persist(tmp, dest, Some(expected))?;
    sync_parent(dest)
}

/// Atomically and durably replace `dest` with `bytes`.
pub fn durable_write(dest: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = stage(dest)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    let mut delay = Duration::from_millis(50);
    for attempt in 0.. {
        match tmp.persist(dest) {
            Ok(_) => break,
            Err(e) if busy(&e.error) && attempt < 5 => {
                tmp = e.file;
                std::thread::sleep(delay);
                delay *= 2;
            }
            Err(e) if busy(&e.error) => bail!(CommitError::Busy),
            Err(e) => return Err(e.error.into()),
        }
    }
    sync_parent(dest)
}

/// Names of Jalantol staging files: `tempfile` names (`.jalantol-XXXXXX`) and
/// resumable `.part` files. State, cache and lock files never match.
pub fn is_temp_name(name: &str) -> bool {
    name.strip_prefix(".jalantol-").is_some_and(|rest| {
        rest.ends_with(".part")
            || (rest.len() == 6 && rest.bytes().all(|b| b.is_ascii_alphanumeric()))
    })
}

/// Best-effort removal of abandoned staging files older than `max_age`, within
/// a time budget. Returns how many were removed.
pub fn sweep_temps(root: &Path, max_age: Duration, budget: Duration) -> usize {
    let start = Instant::now();
    let mut removed = 0;
    let mut folders = vec![root.to_owned()];
    while let Some(dir) = folders.pop() {
        let Ok(items) = fs::read_dir(&dir) else {
            continue;
        };
        for item in items.flatten() {
            if start.elapsed() > budget {
                return removed;
            }
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            let Ok(m) = item.metadata() else { continue };
            if !regular(&m) {
                continue;
            }
            if m.is_dir() {
                if portable(&name) {
                    folders.push(item.path());
                }
            } else if is_temp_name(&name)
                && m.modified()
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age > max_age)
                && fs::remove_file(item.path()).is_ok()
            {
                removed += 1;
            }
        }
    }
    removed
}

pub const CDC_MIN: usize = 256 * 1024;
pub const CDC_AVG: usize = 1024 * 1024;
pub const CDC_MAX: usize = 4 * 1024 * 1024;
/// Files at least this large are replaced with content-defined deltas.
pub const DELTA_MIN: u64 = 8 * 1024 * 1024;

/// One step of a delta upload: copy a byte range of the old version, or take
/// the next `n` bytes from the request body.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DeltaOp {
    Copy(u64, u64),
    Data(u64),
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub offset: u64,
    pub len: u64,
    pub hash: String,
}

/// FastCDC (2020) chunk list of a file with a SHA-256 per chunk and the full
/// file hash, so two peers can tell which byte ranges they already share.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Chunks {
    pub hash: String,
    pub size: u64,
    pub chunks: Vec<Chunk>,
}

pub fn chunks_of(reader: impl Read) -> Result<Chunks> {
    let mut whole = Sha256::new();
    let mut chunks = vec![];
    let mut size = 0;
    for chunk in fastcdc::v2020::StreamCDC::new(reader, CDC_MIN, CDC_AVG, CDC_MAX) {
        let chunk = chunk.map_err(io::Error::from)?;
        whole.update(&chunk.data);
        size += chunk.length as u64;
        chunks.push(Chunk {
            offset: chunk.offset,
            len: chunk.length as u64,
            hash: hex::encode(Sha256::digest(&chunk.data)),
        });
    }
    Ok(Chunks {
        hash: hex::encode(whole.finalize()),
        size,
        chunks,
    })
}

/// Chunk a file, making sure it did not change while it was read.
pub fn chunks(path: &Path) -> Result<(Chunks, Stamp)> {
    let before = Stamp::of_path(path)?;
    let chunks = chunks_of(io::BufReader::with_capacity(1 << 20, File::open(path)?))?;
    ensure!(
        Stamp::of_path(path)? == before && chunks.size == before.size,
        "file changed while it was read"
    );
    Ok((chunks, before))
}

/// Read exactly `len` bytes at `offset`.
pub fn read_at(file: &mut File, offset: u64, len: u64) -> Result<Vec<u8>> {
    use std::io::{Seek, SeekFrom};
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0; usize::try_from(len).context("chunk too large")?];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_paths() {
        for bad in [
            "",
            ".",
            "..",
            ".git/config",
            "/x",
            "x/../y",
            "D:/file",
            "a//b",
            "x\\y",
            "file:stream",
            "NUL.txt",
            "com1",
            "lpt².txt",
            "x.",
            "x ",
            "a\nb",
        ] {
            assert!(validate(bad).is_err(), "{bad}");
        }
        validate("folder/冬 & summer #1.txt").unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn rejects_links() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path().canonicalize()?;
        std::os::unix::fs::symlink("/", root.join("escape"))?;
        assert!(resolve(&root, "escape/etc/passwd").is_err());
        assert!(list(&root, "", true, false)?.entries.is_empty());
        Ok(())
    }

    #[test]
    fn resolve_existing_and_missing() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path().canonicalize()?;
        fs::create_dir_all(root.join("a/b"))?;
        fs::write(root.join("a/b/c"), "x")?;
        assert_eq!(resolve(&root, "a/b/c")?, root.join("a").join("b").join("c"));
        assert_eq!(
            resolve(&root, "a/new/deeper")?,
            root.join("a").join("new").join("deeper")
        );
        assert!(resolve(&root, "../a").is_err());
        Ok(())
    }

    #[test]
    fn hash_matches_sha256_for_large_files() -> Result<()> {
        let d = tempfile::tempdir()?;
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7) as u8).collect();
        let path = d.path().join("big");
        fs::write(&path, &data)?;
        assert_eq!(hash(&path)?, hex::encode(Sha256::digest(&data)));
        fs::write(&path, "")?;
        assert_eq!(hash(&path)?, hex::encode(Sha256::digest(b"")));
        Ok(())
    }

    fn age(path: &Path, secs: u64) {
        let old = SystemTime::now() - Duration::from_secs(secs);
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(old)
            .unwrap();
    }

    #[test]
    fn cache_reuses_and_invalidates() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path().canonicalize()?;
        let store = tempfile::tempdir()?;
        let file = store.path().join("cache.json");
        fs::create_dir(root.join("sub"))?;
        for name in ["one", "sub/two"] {
            fs::write(root.join(name), name)?;
            age(&root.join(name), 60);
        }
        let cache = HashCache::open(file.clone());
        let first = list_cached(&root, "", true, false, Some(&cache))?;
        assert_eq!(cache.len(), 2);
        cache.save()?;
        let cache = HashCache::open(file.clone());
        assert_eq!(cache.len(), 2);
        // Same content hash, but served from the cache: a planted wrong hash
        // proves the file was not re-read while its stamp is unchanged.
        let stamp = Stamp::of_path(&root.join("one"))?;
        cache.map().get_mut("one").unwrap().hash = "planted".into();
        let again = list_cached(&root, "", true, false, Some(&cache))?;
        assert_eq!(again.entries[0].hash.as_deref(), Some("planted"));
        // Any change of size or mtime is a miss.
        fs::write(root.join("one"), "changed")?;
        age(&root.join("one"), 30);
        assert_ne!(Stamp::of_path(&root.join("one"))?, stamp);
        let changed = list_cached(&root, "", true, false, Some(&cache))?;
        assert_eq!(
            changed.entries[0].hash.as_deref(),
            Some(hex::encode(Sha256::digest(b"changed")).as_str())
        );
        assert_eq!(first.entries[1].hash, changed.entries[1].hash);
        fs::remove_file(root.join("sub/two"))?;
        list_cached(&root, "", true, false, Some(&cache))?;
        assert_eq!(cache.len(), 1);
        Ok(())
    }

    #[test]
    fn fresh_files_are_not_cached() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path().canonicalize()?;
        fs::write(root.join("new"), "x")?;
        let cache = HashCache::memory();
        list_cached(&root, "", true, false, Some(&cache))?;
        assert_eq!(cache.len(), 0);
        Ok(())
    }

    #[test]
    fn vanished_and_locked_files_do_not_fail_the_scan() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path().canonicalize()?;
        fs::write(root.join("ok"), "fine")?;
        let jobs = vec![
            ("gone".to_owned(), root.join("gone")),
            ("ok".to_owned(), root.join("ok")),
        ];
        let results = hash_jobs(&jobs, None);
        assert!(results[0].is_err() && results[1].is_ok());
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            fs::write(root.join("locked"), "secret")?;
            let _hold = File::options()
                .read(true)
                .share_mode(0)
                .open(root.join("locked"))?;
            let listing = list(&root, "", true, false)?;
            assert_eq!(listing.unreadable, ["locked"]);
            assert_eq!(listing.entries.len(), 1);
        }
        Ok(())
    }

    #[test]
    fn merkle_detects_any_difference() {
        let a = [("x/1", "h1"), ("x/y/2", "h2"), ("3", "h3")];
        let base = merkle(a, "");
        assert_eq!(
            base,
            merkle([("3", "h3"), ("x/y/2", "h2"), ("x/1", "h1")], "")
        );
        assert_eq!(base.len(), 3);
        let edited = merkle([("x/1", "h1"), ("x/y/2", "other"), ("3", "h3")], "");
        assert_ne!(base[""], edited[""]);
        assert_ne!(base["x/y"], edited["x/y"]);
        let renamed = merkle([("x/1", "h1"), ("x/z/2", "h2"), ("3", "h3")], "");
        assert_ne!(base[""], renamed[""]);
        assert_eq!(base["x/y"], merkle([("x/y/2", "h2")], "x/y")["x/y"]);
        // A file and a folder with the same name hash differently.
        assert_ne!(merkle([("a", "h")], "")[""], merkle([("a/b", "h")], "")[""]);
    }

    #[test]
    fn tree_listing_has_folder_hashes() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path().canonicalize()?;
        fs::create_dir_all(root.join("a/b"))?;
        fs::write(root.join("a/b/c"), "c")?;
        fs::write(root.join("top"), "t")?;
        let t = tree(&root, "", false, None)?;
        let full = list(&root, "", true, false)?;
        let m = merkle(
            full.entries
                .iter()
                .map(|e| (e.path.as_str(), e.hash.as_deref().unwrap())),
            "",
        );
        assert_eq!(t.tree.as_deref(), Some(m[""].as_str()));
        assert_eq!(t.entries.len(), 2);
        assert!(t.entries[0].dir && t.entries[0].hash.as_deref() == Some(m["a"].as_str()));
        assert_eq!(
            tree(&root, "a", false, None)?.tree.as_deref(),
            Some(m["a"].as_str())
        );
        Ok(())
    }

    #[test]
    fn commit_checks_identity_and_kind() -> Result<()> {
        let d = tempfile::tempdir()?;
        let dest = d.path().join("f");
        let tmp = stage(&dest)?;
        commit(tmp, &dest, None)?;
        let tmp = stage(&dest)?;
        let err = commit(tmp, &dest, None).unwrap_err();
        assert_eq!(err.downcast_ref(), Some(&CommitError::Exists));
        let stamp = Stamp::of_path(&dest)?;
        fs::write(&dest, "edited behind our back")?;
        let tmp = stage(&dest)?;
        let err = commit_over(tmp, &dest, &stamp).unwrap_err();
        assert_eq!(err.downcast_ref(), Some(&CommitError::Changed));
        let mut tmp = stage(&dest)?;
        tmp.write_all(b"new")?;
        commit(tmp, &dest, Some(&hash(&dest)?))?;
        assert_eq!(fs::read(&dest)?, b"new");
        durable_write(&dest, b"durable")?;
        assert_eq!(fs::read(&dest)?, b"durable");
        assert_eq!(fs::read_dir(d.path())?.count(), 1);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn open_destination_is_busy_not_conflict() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir()?;
        let dest = d.path().join("f");
        fs::write(&dest, "x")?;
        let stamp = Stamp::of_path(&dest)?;
        let _hold = File::options().read(true).share_mode(1).open(&dest)?;
        let err = commit_over(stage(&dest)?, &dest, &stamp).unwrap_err();
        assert_eq!(err.downcast_ref(), Some(&CommitError::Busy));
        Ok(())
    }

    #[test]
    fn temp_names_and_sweep() -> Result<()> {
        assert!(is_temp_name(".jalantol-a1B2c3"));
        assert!(is_temp_name(".jalantol-up-0123456789abcdef.part"));
        assert!(is_temp_name(".jalantol-0123456789abcdef.part"));
        for keep in [
            ".jalantol-sync.lock",
            ".jalantol-hashes.json",
            ".jalantol-0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.json",
            "jalantol-abcdef",
        ] {
            assert!(!is_temp_name(keep), "{keep}");
        }
        let d = tempfile::tempdir()?;
        fs::create_dir(d.path().join("sub"))?;
        for name in [
            ".jalantol-abcdef",
            "sub/.jalantol-x.part",
            ".jalantol-hashes.json",
        ] {
            fs::write(d.path().join(name), "")?;
            age(&d.path().join(name), 7200);
        }
        fs::write(d.path().join(".jalantol-fresh1"), "")?;
        assert_eq!(
            sweep_temps(d.path(), Duration::from_secs(3600), Duration::from_secs(5)),
            2
        );
        assert!(d.path().join(".jalantol-hashes.json").exists());
        assert!(d.path().join(".jalantol-fresh1").exists());
        Ok(())
    }

    #[test]
    fn folding_finds_collisions() {
        assert_eq!(fold("Photo.JPG"), fold("photo.jpg"));
        assert_eq!(fold("cafe\u{301}"), fold("café"));
        assert_ne!(fold("a"), fold("b"));
    }

    #[test]
    fn chunks_survive_local_edits() -> Result<()> {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut data: Vec<u8> = (0..12_000_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state as u8
            })
            .collect();
        let before = chunks_of(&data[..])?;
        assert_eq!(before.hash, hex::encode(Sha256::digest(&data)));
        assert_eq!(
            before.chunks.iter().map(|c| c.len).sum::<u64>(),
            data.len() as u64
        );
        assert!(before.chunks.iter().all(|c| c.len as usize <= CDC_MAX));
        data.splice(5_000_000..5_000_010, [1, 2, 3]);
        let after = chunks_of(&data[..])?;
        let known: HashSet<_> = before.chunks.iter().map(|c| &c.hash).collect();
        let reused: u64 = after
            .chunks
            .iter()
            .filter(|c| known.contains(&c.hash))
            .map(|c| c.len)
            .sum();
        assert!(reused > data.len() as u64 * 2 / 3, "reused {reused}");
        Ok(())
    }
}
