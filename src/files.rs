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

/// Files below this size are transferred many at a time.
pub const SMALL: u64 = 256 * 1024;

#[derive(Serialize, Deserialize, Default)]
pub struct Listing {
    #[serde(default)]
    pub share_id: Option<String>,
    /// The share's identity on its computer: the host's own ID mixed with
    /// the folder, so two computers sharing the same path differ. Two-way
    /// history is kept under it. Hosts before 0.8.5 send only `share_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_uid: Option<String>,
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

/// File metadata as read through `std` or through a `cap-std` directory capability.
pub trait Meta {
    fn size(&self) -> u64;
    fn folder(&self) -> bool;
    fn file(&self) -> bool;
    fn mtime(&self) -> io::Result<SystemTime>;
    /// Cheap identity and status-change time, see [`Stamp`].
    fn identity(&self) -> (u64, i64);
    /// A Windows reparse point: symbolic link or junction.
    fn reparse(&self) -> bool;
}

impl Meta for Metadata {
    fn size(&self) -> u64 {
        self.len()
    }
    fn folder(&self) -> bool {
        self.is_dir()
    }
    fn file(&self) -> bool {
        self.is_file()
    }
    fn mtime(&self) -> io::Result<SystemTime> {
        self.modified()
    }
    fn identity(&self) -> (u64, i64) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            identity(self.dev(), self.ino(), self.ctime(), self.ctime_nsec())
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            identity(self.file_attributes(), self.creation_time())
        }
        #[cfg(not(any(unix, windows)))]
        (0, 0)
    }
    fn reparse(&self) -> bool {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            self.file_attributes() & 0x400 != 0
        }
        #[cfg(not(windows))]
        false
    }
}

impl Meta for cap_std::fs::Metadata {
    fn size(&self) -> u64 {
        self.len()
    }
    fn folder(&self) -> bool {
        self.is_dir()
    }
    fn file(&self) -> bool {
        self.is_file()
    }
    fn mtime(&self) -> io::Result<SystemTime> {
        self.modified().map(|t| t.into_std())
    }
    fn identity(&self) -> (u64, i64) {
        #[cfg(unix)]
        {
            use cap_std::fs::MetadataExt;
            identity(self.dev(), self.ino(), self.ctime(), self.ctime_nsec())
        }
        #[cfg(windows)]
        {
            use cap_std::fs::MetadataExt;
            identity(self.file_attributes(), self.creation_time())
        }
        #[cfg(not(any(unix, windows)))]
        (0, 0)
    }
    fn reparse(&self) -> bool {
        #[cfg(windows)]
        {
            use cap_std::fs::MetadataExt;
            self.file_attributes() & 0x400 != 0
        }
        #[cfg(not(windows))]
        false
    }
}

#[cfg(unix)]
fn identity(dev: u64, ino: u64, ctime: i64, ctime_nsec: i64) -> (u64, i64) {
    (
        dev.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ ino,
        ctime.saturating_mul(1_000_000_000) + ctime_nsec,
    )
}

#[cfg(windows)]
fn identity(attributes: u32, created: u64) -> (u64, i64) {
    // The file index needs an open handle; creation time changes whenever a
    // file is replaced by rename, which is what matters here.
    (u64::from(attributes & 0x400), created as i64)
}

pub(crate) fn regular(m: &impl Meta) -> bool {
    // Links are never followed; on Windows this includes junctions.
    !m.reparse() && (m.file() || m.folder())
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
    pub fn of(m: &impl Meta) -> Self {
        let (id, change) = m.identity();
        Self {
            size: m.size(),
            mtime: nanos(m.mtime()),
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

/// What a listing entry looked like, from either kind of metadata.
struct Info {
    folder: bool,
    regular: bool,
    size: u64,
    modified: Option<u64>,
    stamp: Stamp,
}

impl Info {
    fn of(m: &impl Meta) -> Self {
        Self {
            folder: m.folder(),
            regular: regular(m),
            size: m.size(),
            modified: modified_secs(m),
            stamp: Stamp::of(m),
        }
    }
}

/// Where listings and hashes read from: a plain folder, or a directory
/// capability that keeps every lookup inside a shared folder even when a
/// component is swapped for a link while it is being read.
#[derive(Clone, Copy)]
pub enum Source<'a> {
    Ambient,
    Confined(&'a cap_std::fs::Dir),
}

impl Source<'_> {
    /// Display name of the listed folder.
    pub fn folder_name(&self, root: &Path) -> String {
        root.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    fn entries(&self, root: &Path, rel: &str) -> Result<Vec<(Option<String>, io::Result<Info>)>> {
        Ok(match self {
            Self::Ambient => {
                let dir = if rel.is_empty() {
                    root.to_owned()
                } else {
                    resolve(root, rel)?
                };
                fs::read_dir(dir)?
                    .map(|item| match item {
                        Ok(item) => (
                            item.file_name().into_string().ok(),
                            item.metadata().map(|m| Info::of(&m)),
                        ),
                        Err(e) => (None, Err(e)),
                    })
                    .collect()
            }
            Self::Confined(dir) => {
                let items = if rel.is_empty() {
                    dir.entries()?
                } else {
                    validate(rel)?;
                    dir.read_dir(rel)?
                };
                items
                    .map(|item| match item {
                        Ok(item) => (
                            item.file_name().into_string().ok(),
                            item.metadata().map(|m| Info::of(&m)),
                        ),
                        Err(e) => (None, Err(e)),
                    })
                    .collect()
            }
        })
    }

    fn info(&self, root: &Path, rel: &str) -> io::Result<Info> {
        match self {
            Self::Ambient => root.join(rel).symlink_metadata().map(|m| Info::of(&m)),
            Self::Confined(dir) => dir.symlink_metadata(rel).map(|m| Info::of(&m)),
        }
    }

    /// Hash `rel` and make sure it did not change while it was being read.
    pub fn hash_stable(&self, root: &Path, rel: &str) -> Result<(String, Stamp)> {
        let Self::Confined(dir) = self else {
            return hash_stable(&root.join(rel));
        };
        for _ in 0..2 {
            let before = Stamp::of(&dir.symlink_metadata(rel)?);
            let hash = hash_file(&mut dir.open(rel)?.into_std())?;
            if Stamp::of(&dir.symlink_metadata(rel)?) == before {
                return Ok((hash, before));
            }
        }
        bail!("file kept changing while it was read")
    }
}

fn hash_jobs(
    source: &Source,
    root: &Path,
    jobs: &[String],
    cache: Option<&HashCache>,
) -> Vec<Result<(String, Stamp)>> {
    let work = |rel: &String| {
        let (hash, stamp) = source.hash_stable(root, rel)?;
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

fn modified_secs(m: &impl Meta) -> Option<u64> {
    m.mtime()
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
    list_from(&Source::Ambient, root, sub, recursive, write, cache)
}

/// [`list_cached`] reading through `source`; `root` names the listed folder.
pub fn list_from(
    source: &Source,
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
        let items = match source.entries(root, &prefix) {
            Ok(items) => items,
            Err(e) if top => return Err(e),
            Err(_) => {
                unreadable.push(prefix);
                continue;
            }
        };
        for (name, info) in items {
            let Some(name) = name else {
                skipped += 1;
                continue;
            };
            if !portable(&name) {
                // Jalantol's own hash caches, locks and partial files are not
                // the user's: they are never listed and not worth a warning.
                if !name.starts_with(".jalantol-") {
                    skipped += 1;
                }
                continue;
            }
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let Ok(m) = info else {
                unreadable.push(path);
                continue;
            };
            if !m.regular {
                skipped += 1;
                continue;
            }
            let dir = m.folder;
            if recursive && dir {
                folders.push(path);
                continue;
            }
            let hash = if recursive {
                let hit = cache.and_then(|c| c.get(&path, &m.stamp));
                if hit.is_none() {
                    misses.push((entries.len(), path.clone()));
                }
                hit
            } else {
                None
            };
            entries.push(Entry {
                modified: m.modified,
                path,
                dir,
                size: m.size,
                hash,
            });
        }
    }
    if !misses.is_empty() {
        let jobs: Vec<_> = misses.iter().map(|(_, rel)| rel.clone()).collect();
        let mut failed = HashSet::new();
        for ((index, rel), result) in misses.iter().zip(hash_jobs(source, root, &jobs, cache)) {
            match result {
                Ok((hash, stamp)) => {
                    let entry = &mut entries[*index];
                    entry.hash = Some(hash);
                    entry.size = stamp.size;
                    if let Ok(m) = source.info(root, rel) {
                        entry.modified = m.modified;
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
        share_uid: None,
        folder: source.folder_name(root),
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
pub fn tree(
    source: &Source,
    root: &Path,
    sub: &str,
    write: bool,
    cache: Option<&HashCache>,
) -> Result<Listing> {
    let mut full = list_from(source, root, sub, true, write, cache)?;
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

/// A staging file for a file people will open as their own, such as a
/// download: created with the usual permissions (0666 less the umask, often
/// 0644). Other staging files hold state, keys and catalogs, and stay private
/// to this account (0600).
pub fn stage_content(dest: &Path) -> Result<NamedTempFile> {
    let dir = dest.parent().unwrap_or(Path::new(""));
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    fs::create_dir_all(dir)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".jalantol-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    Ok(builder.tempfile_in(dir)?)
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
    // The new content keeps the old file's permissions, as an edit would.
    #[cfg(unix)]
    if let Ok(meta) = fs::metadata(dest) {
        let _ = tmp.as_file().set_permissions(meta.permissions());
    }
    tmp.as_file().sync_all()?;
    persist(tmp, dest, Some(expected))?;
    sync_parent(dest)
}

/// The folder that holds `rel` inside a share, opened through the share's
/// directory capability. Staging, the precondition check and the commit all
/// run relative to this handle, so a component swapped for a link after the
/// path was validated cannot redirect them outside the share.
pub struct Anchor {
    dir: cap_std::fs::Dir,
    name: String,
}

/// Staging names this process is writing right now. On Windows a file's
/// directory entry often keeps its creation time while it stays open, so the
/// sweep cannot tell a live upload from an abandoned one by age alone.
static LIVE: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());

/// Keeps `name` out of [`sweep_temps`] while it is held.
pub struct Live(String);

impl Live {
    pub fn new(name: &str) -> Self {
        *LIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(name.to_owned())
            .or_default() += 1;
        Self(name.to_owned())
    }

    fn held(name: &str) -> bool {
        LIVE.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(name)
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(n) = live.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                live.remove(&self.0);
            }
        }
    }
}

/// Makes new names in `dir` durable. The capability's own handle cannot be
/// synced: on Linux cap-std opens folders with O_PATH, and fsync on that fails
/// with EBADF, so the folder is opened again for reading.
#[cfg(unix)]
fn sync_folder(dir: &cap_std::fs::Dir) -> io::Result<()> {
    dir.open(".")?.sync_all()
}

/// A staging file inside an [`Anchor`]'s folder, removed unless committed.
pub struct Staged {
    dir: cap_std::fs::Dir,
    name: String,
    file: Option<File>,
    _live: Live,
}

impl Staged {
    pub fn as_file(&self) -> &File {
        self.file
            .as_ref()
            .expect("staging file is open until commit")
    }

    pub fn reopen(&self) -> io::Result<File> {
        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true).write(true);
        Ok(self.dir.open_with(&self.name, &options)?.into_std())
    }

    pub fn hash(&self) -> Result<String> {
        hash_file(&mut self.dir.open(&self.name)?.into_std())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        self.file.take();
        if !self.name.is_empty() {
            let _ = self.dir.remove_file(&self.name);
        }
    }
}

/// Six random alphanumerics, the same shape as `tempfile` names.
fn temp_suffix(attempt: u32) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_i64(nanos(Ok(SystemTime::now())));
    h.write_u32(std::process::id());
    h.write_u32(attempt);
    let mut x = h.finish();
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    (0..6)
        .map(|_| {
            let c = ALPHABET[(x % 62) as usize] as char;
            x /= 62;
            c
        })
        .collect()
}

impl Anchor {
    /// Opens the folder of `rel` below `share`, creating it when `create` is set.
    pub fn new(share: &cap_std::fs::Dir, rel: &str, create: bool) -> Result<Self> {
        validate(rel)?;
        let (folder, name) = parent(rel);
        let dir = if folder.is_empty() {
            share.try_clone()?
        } else {
            if create {
                share.create_dir_all(folder)?;
            }
            share.open_dir(folder)?
        };
        Ok(Self {
            dir,
            name: name.to_owned(),
        })
    }

    /// Metadata of `name` in this folder, never following a link.
    pub fn metadata(&self, name: &str) -> io::Result<cap_std::fs::Metadata> {
        self.dir.symlink_metadata(name)
    }

    pub fn exists(&self) -> io::Result<bool> {
        match self.metadata(&self.name) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn stamp(&self) -> io::Result<Stamp> {
        self.metadata(&self.name).map(|m| Stamp::of(&m))
    }

    /// Opens or creates the resumable part file `name` without truncating it.
    pub fn part(&self, name: &str) -> io::Result<File> {
        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        Ok(self.dir.open_with(name, &options)?.into_std())
    }

    pub fn stage(&self) -> io::Result<Staged> {
        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        for attempt in 0.. {
            let name = format!(".jalantol-{}", temp_suffix(attempt));
            match self.dir.open_with(&name, &options) {
                Ok(file) => {
                    return Ok(Staged {
                        dir: self.dir.try_clone()?,
                        _live: Live::new(&name),
                        name,
                        file: Some(file.into_std()),
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempt < 16 => {}
                Err(e) => return Err(e),
            }
        }
        unreachable!()
    }

    /// Treats an existing staging file (a completed part) as staged.
    pub fn adopt(&self, name: &str) -> io::Result<Staged> {
        let file = self.part(name)?;
        Ok(Staged {
            dir: self.dir.try_clone()?,
            name: name.to_owned(),
            file: Some(file),
            _live: Live::new(name),
        })
    }

    /// Publishes `staged` as this name. With `expected`, the existing file is
    /// replaced only if it still has that stamp; without, an existing file is
    /// never replaced.
    pub fn commit(&self, mut staged: Staged, expected: Option<&Stamp>) -> Result<()> {
        if let Some(file) = staged.file.take() {
            file.sync_all()?;
        }
        let mut delay = Duration::from_millis(50);
        for attempt in 0.. {
            let result = match expected {
                Some(expected) => {
                    match self.stamp() {
                        Ok(now) if now == *expected => {}
                        _ => bail!(CommitError::Changed),
                    }
                    staged.dir.rename(&staged.name, &self.dir, &self.name)
                }
                None => self.link_new(&staged),
            };
            match result {
                Ok(()) => {
                    staged.name.clear();
                    break;
                }
                Err(e) if expected.is_none() && e.kind() == io::ErrorKind::AlreadyExists => {
                    bail!(CommitError::Exists)
                }
                Err(e) if busy(&e) && attempt < 5 => {
                    std::thread::sleep(delay);
                    delay *= 2;
                }
                Err(e) if busy(&e) => bail!(CommitError::Busy),
                Err(e) => return Err(e.into()),
            }
        }
        // The file is published either way, so a failed sync is not an upload
        // failure; it is reported once per process, not once per upload.
        #[cfg(unix)]
        if let Err(e) = sync_folder(&self.dir) {
            static REPORTED: std::sync::Once = std::sync::Once::new();
            REPORTED.call_once(|| eprintln!("Folder sync after publishing: {e}"));
        }
        Ok(())
    }

    /// Publishes without replacing: a hard link fails if the name exists. File
    /// systems without hard links fall back to a checked rename, which the
    /// caller's per-path lock keeps from racing with other uploads.
    fn link_new(&self, staged: &Staged) -> io::Result<()> {
        match staged.dir.hard_link(&staged.name, &self.dir, &self.name) {
            Ok(()) => {
                let _ = staged.dir.remove_file(&staged.name);
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
            Err(_) => match self.exists()? {
                true => Err(io::ErrorKind::AlreadyExists.into()),
                false => staged.dir.rename(&staged.name, &self.dir, &self.name),
            },
        }
    }
}

/// Where `sync --two-way --delete` moves the files it removes: a folder in
/// the share or the synced folder, by date. Its name starts with a dot, so it
/// is never listed or synced; empty it when you no longer need what is in it.
pub const TRASH: &str = ".jalantol-trash";

/// Days a removed file stays in the trash before it is emptied on its own.
pub const TRASH_DAYS: i64 = 30;

/// True when the trash's day folder `day` (`YYYY-MM-DD`) is at least `days`
/// old. Other names in the trash are never touched.
pub fn trash_expired(day: &str, days: i64) -> bool {
    chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .is_ok_and(|d| (chrono::Local::now().date_naive() - d).num_days() >= days)
}

/// Removes the day folders of `root`'s trash that are `days` old or older
/// (all of them with 0). Returns how many it removed.
pub fn empty_trash_ambient(root: &Path, days: i64) -> Result<usize> {
    let trash = root.join(TRASH);
    let Ok(entries) = fs::read_dir(&trash) else {
        return Ok(0);
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type()?;
        if kind.is_dir() && trash_expired(&name, days) {
            fs::remove_dir_all(entry.path())?;
            removed += 1;
        }
    }
    if fs::read_dir(&trash).is_ok_and(|mut e| e.next().is_none()) {
        let _ = fs::remove_dir(&trash);
    }
    Ok(removed)
}

/// [`empty_trash_ambient`] for a share, through its directory capability.
pub fn empty_trash_confined(root: &cap_std::fs::Dir, days: i64) -> usize {
    let Ok(entries) = root.read_dir(TRASH) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        if is_dir
            && trash_expired(&name, days)
            && root.remove_dir_all(format!("{TRASH}/{name}")).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

/// `TRASH/YYYY-MM-DD/rel` for a file removed today, numbered like
/// `name (2).ext` when `taken` says that place is already used.
pub fn trash_rel(rel: &str, taken: impl Fn(&str) -> bool) -> String {
    let day = chrono::Local::now().format("%Y-%m-%d");
    let first = format!("{TRASH}/{day}/{rel}");
    if !taken(&first) {
        return first;
    }
    let (dir, name) = first.rsplit_once('/').expect("trash paths have folders");
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    (2..)
        .map(|n| format!("{dir}/{stem} ({n}){ext}"))
        .find(|p| !taken(p))
        .expect("a free name")
}

/// Moves `rel` of the local folder `root` into its trash, if the file still
/// has the identity `expected` (checked just before the move). Returns where
/// it went, relative to `root`.
pub fn trash_ambient(root: &Path, rel: &str, expected: &Stamp) -> Result<String> {
    let from = resolve(root, rel)?;
    let to_rel = trash_rel(rel, |p| root.join(p).symlink_metadata().is_ok());
    let to = root.join(&to_rel);
    fs::create_dir_all(to.parent().expect("trash paths have folders"))?;
    match Stamp::of_path(&from) {
        Ok(now) if now == *expected => {}
        _ => bail!(CommitError::Changed),
    }
    if let Err(e) = fs::rename(&from, &to) {
        if busy(&e) {
            bail!(CommitError::Busy);
        }
        return Err(e.into());
    }
    sync_parent(&from)?;
    sync_parent(&to)?;
    Ok(to_rel)
}

impl Anchor {
    /// Moves this file into the trash of the share whose folder is `root`,
    /// if it still has the identity `expected`. Everything runs through the
    /// share's directory capability, so a link cannot redirect the move.
    pub fn trash(&self, root: &cap_std::fs::Dir, rel: &str, expected: &Stamp) -> Result<String> {
        let to_rel = trash_rel(rel, |p| root.symlink_metadata(p).is_ok());
        let (parent, name) = to_rel.rsplit_once('/').expect("trash paths have folders");
        root.create_dir_all(parent)?;
        let into = root.open_dir(parent)?;
        match self.stamp() {
            Ok(now) if now == *expected => {}
            _ => bail!(CommitError::Changed),
        }
        if let Err(e) = self.dir.rename(&self.name, &into, name) {
            if busy(&e) {
                bail!(CommitError::Busy);
            }
            return Err(e.into());
        }
        #[cfg(unix)]
        {
            let _ = sync_folder(&self.dir);
            let _ = sync_folder(&into);
        }
        Ok(to_rel)
    }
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

/// Removes an abandoned staging file. On Windows it is opened with no sharing
/// and deleted on close, so a file another process still has open (an upload or
/// download in progress) fails to open and stays.
fn remove_unused(source: &Source, root: &Path, rel: &str) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const DELETE: u32 = 0x0001_0000;
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        match source {
            Source::Ambient => fs::OpenOptions::new()
                .access_mode(DELETE)
                .share_mode(0)
                .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
                .open(root.join(rel))
                .is_ok(),
            Source::Confined(share) => {
                use cap_std::fs::OpenOptionsExt as _;
                share
                    .open_with(
                        rel,
                        cap_std::fs::OpenOptions::new()
                            .access_mode(DELETE)
                            .share_mode(0)
                            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE),
                    )
                    .is_ok()
            }
        }
    }
    #[cfg(not(windows))]
    match source {
        Source::Ambient => fs::remove_file(root.join(rel)).is_ok(),
        Source::Confined(share) => share.remove_file(rel).is_ok(),
    }
}

/// How long an untouched resumable part file is kept, at least: an upload
/// paused overnight or over a weekend can still resume.
const PART_MAX_AGE: Duration = Duration::from_secs(7 * 86_400);

/// Best-effort removal of abandoned staging files older than `max_age` (part
/// files: [`PART_MAX_AGE`]), within a time budget. Returns how many were removed.
pub fn sweep_temps(source: &Source, root: &Path, max_age: Duration, budget: Duration) -> usize {
    let start = Instant::now();
    let mut removed = 0;
    let mut folders = vec![String::new()];
    let age = |time: io::Result<SystemTime>| time.ok().and_then(|t| t.elapsed().ok());
    while let Some(dir) = folders.pop() {
        // Staging names are hidden, so this reads raw entries, not a listing.
        let items: Vec<(String, bool, bool, Option<Duration>)> = match source {
            Source::Ambient => {
                let path = if dir.is_empty() {
                    root.to_owned()
                } else {
                    root.join(&dir)
                };
                let Ok(items) = fs::read_dir(path) else {
                    continue;
                };
                items
                    .flatten()
                    .filter_map(|item| {
                        let name = item.file_name().into_string().ok()?;
                        let m = item.metadata().ok()?;
                        Some((name, regular(&m), m.is_dir(), age(m.modified())))
                    })
                    .collect()
            }
            Source::Confined(share) => {
                let items = if dir.is_empty() {
                    share.entries()
                } else {
                    share.read_dir(&dir)
                };
                let Ok(items) = items else { continue };
                items
                    .flatten()
                    .filter_map(|item| {
                        let name = item.file_name().into_string().ok()?;
                        let m = item.metadata().ok()?;
                        Some((name, regular(&m), m.is_dir(), age(m.mtime())))
                    })
                    .collect()
            }
        };
        for (name, regular, is_dir, age) in items {
            let limit = if name.ends_with(".part") {
                max_age.max(PART_MAX_AGE)
            } else {
                max_age
            };
            let old = age.is_some_and(|age| age > limit);
            if start.elapsed() > budget {
                return removed;
            }
            if !regular {
                continue;
            }
            let rel = if dir.is_empty() {
                name.clone()
            } else {
                format!("{dir}/{name}")
            };
            if is_dir {
                if portable(&name) {
                    folders.push(rel);
                }
            } else if is_temp_name(&name)
                && old
                && !Live::held(&name)
                && remove_unused(source, root, &rel)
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

    /// Links a folder to `target`: a symlink, or on Windows without the
    /// privilege for one, a junction.
    fn link_dir(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, link).is_ok();
        #[cfg(windows)]
        return std::os::windows::fs::symlink_dir(target, link).is_ok()
            || std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .is_ok_and(|o| o.status.success());
        #[cfg(not(any(unix, windows)))]
        false
    }

    fn write_staged(at: &Anchor, text: &str) -> Result<Staged> {
        let tmp = at.stage()?;
        let mut file = tmp.as_file();
        file.write_all(text.as_bytes())?;
        Ok(tmp)
    }

    fn staging_left(dir: &Path) -> usize {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".jalantol-"))
            .count()
    }

    #[test]
    #[cfg(unix)]
    fn folders_sync_through_the_capability() -> Result<()> {
        // A failed sync is only logged during uploads, so prove here that it works
        // for both the share handle and a subfolder opened from it (as `Anchor` does).
        let d = tempfile::tempdir()?;
        fs::create_dir(d.path().join("sub"))?;
        let share = cap_std::fs::Dir::open_ambient_dir(d.path(), cap_std::ambient_authority())?;
        sync_folder(&share)?;
        sync_folder(&share.open_dir("sub")?)?;
        Ok(())
    }

    #[test]
    fn confined_writes_commit_once_and_never_leave_the_share() -> Result<()> {
        let d = tempfile::tempdir()?;
        let base = d.path().canonicalize()?;
        let (share, outside) = (base.join("share"), base.join("outside"));
        fs::create_dir_all(share.join("sub"))?;
        fs::create_dir(&outside)?;
        fs::write(outside.join("secret"), "outside")?;
        let dir = cap_std::fs::Dir::open_ambient_dir(&share, cap_std::ambient_authority())?;

        let at = Anchor::new(&dir, "sub/new.txt", false)?;
        at.commit(write_staged(&at, "one")?, None)?;
        assert_eq!(fs::read_to_string(share.join("sub/new.txt"))?, "one");
        // Creating never replaces, and a refused commit leaves no staging file.
        let refused = at.commit(write_staged(&at, "two")?, None).unwrap_err();
        assert_eq!(
            refused.downcast_ref::<CommitError>(),
            Some(&CommitError::Exists)
        );
        let stale = at.stamp()?;
        at.commit(write_staged(&at, "three")?, Some(&stale))?;
        assert_eq!(fs::read_to_string(share.join("sub/new.txt"))?, "three");
        // Replacing needs the stamp the old content was verified with.
        let refused = at.commit(write_staged(&at, "four")?, Some(&stale));
        assert!(refused.is_err() || Stamp::of_path(&share.join("sub/new.txt"))? != stale);
        assert_eq!(staging_left(&share.join("sub")), 0);
        // Resumable parts survive until they are adopted and committed.
        let at = Anchor::new(&dir, "sub/big.bin", false)?;
        at.part(".jalantol-up-test.part")?.write_all(b"partial")?;
        assert_eq!(at.metadata(".jalantol-up-test.part")?.len(), 7);
        let part = at.adopt(".jalantol-up-test.part")?;
        assert_eq!(
            part.hash()?,
            hash(&share.join("sub/.jalantol-up-test.part"))?
        );
        at.commit(part, None)?;
        assert_eq!(fs::read(share.join("sub/big.bin"))?, b"partial");
        assert_eq!(staging_left(&share.join("sub")), 0);

        if !link_dir(&outside, &share.join("link")) {
            eprintln!("skipped: cannot create a directory link here");
            return Ok(());
        }
        // Validation rejects the link, and so does every confined operation.
        assert!(resolve(&share, "link/secret").is_err());
        assert!(Anchor::new(&dir, "link/new.txt", true).is_err());
        let confined = Source::Confined(&dir);
        assert!(confined.hash_stable(&share, "link/secret").is_err());
        assert!(list_from(&confined, &share, "link", true, false, None).is_err());
        let listing = list_from(&confined, &share, "", true, false, None)?;
        assert!(listing.entries.iter().all(|e| !e.path.starts_with("link")));

        // The folder is swapped for a link after its anchor was opened: the
        // commit follows the handle, never the link.
        let at = Anchor::new(&dir, "sub/late.txt", false)?;
        let staged = write_staged(&at, "late")?;
        if fs::rename(share.join("sub"), base.join("moved")).is_ok()
            && link_dir(&outside, &share.join("sub"))
        {
            at.commit(staged, None)?;
            assert_eq!(fs::read_to_string(base.join("moved/late.txt"))?, "late");
        } else {
            // Windows keeps an open folder from being renamed: nothing to swap.
            at.commit(staged, None)?;
            assert_eq!(fs::read_to_string(share.join("sub/late.txt"))?, "late");
        }
        assert!(!outside.join("late.txt").exists());
        assert_eq!(fs::read_dir(&outside)?.count(), 1);
        Ok(())
    }

    #[test]
    fn vanished_and_locked_files_do_not_fail_the_scan() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path().canonicalize()?;
        fs::write(root.join("ok"), "fine")?;
        let jobs = vec!["gone".to_owned(), "ok".to_owned()];
        let results = hash_jobs(&Source::Ambient, &root, &jobs, None);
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
        let t = tree(&Source::Ambient, &root, "", false, None)?;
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
            tree(&Source::Ambient, &root, "a", false, None)?
                .tree
                .as_deref(),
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
        // Resumable parts outlive an overnight pause; abandoned ones still go.
        age(&d.path().join("sub/.jalantol-x.part"), 8 * 86_400);
        fs::write(d.path().join(".jalantol-paused.part"), "")?;
        age(&d.path().join(".jalantol-paused.part"), 12 * 3600);
        assert_eq!(
            sweep_temps(
                &Source::Ambient,
                d.path(),
                Duration::from_secs(3600),
                Duration::from_secs(5)
            ),
            2
        );
        assert!(d.path().join(".jalantol-hashes.json").exists());
        assert!(d.path().join(".jalantol-fresh1").exists());
        assert!(d.path().join(".jalantol-paused.part").exists());
        assert!(!d.path().join("sub/.jalantol-x.part").exists());
        // An upload still writing an old-looking staging file keeps it.
        fs::write(d.path().join(".jalantol-liveup"), "")?;
        age(&d.path().join(".jalantol-liveup"), 7200);
        let live = Live::new(".jalantol-liveup");
        let sweep = || {
            sweep_temps(
                &Source::Ambient,
                d.path(),
                Duration::from_secs(3600),
                Duration::from_secs(5),
            )
        };
        assert_eq!(sweep(), 0);
        drop(live);
        // Another process's open handle (Windows can tell; elsewhere the
        // writer keeps the modification time current).
        #[cfg(windows)]
        {
            let open = File::open(d.path().join(".jalantol-liveup"))?;
            assert_eq!(sweep(), 0);
            drop(open);
        }
        assert_eq!(sweep(), 1);
        assert!(!d.path().join(".jalantol-liveup").exists());
        // The server sweeps through the share's capability.
        fs::write(d.path().join("sub/.jalantol-capold"), "")?;
        age(&d.path().join("sub/.jalantol-capold"), 7200);
        let share = cap_std::fs::Dir::open_ambient_dir(d.path(), cap_std::ambient_authority())?;
        let confined = || {
            sweep_temps(
                &Source::Confined(&share),
                d.path(),
                Duration::from_secs(3600),
                Duration::from_secs(5),
            )
        };
        #[cfg(windows)]
        {
            let open = File::open(d.path().join("sub/.jalantol-capold"))?;
            assert_eq!(confined(), 0);
            drop(open);
        }
        assert_eq!(confined(), 1);
        assert!(!d.path().join("sub/.jalantol-capold").exists());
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
