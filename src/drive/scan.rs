use super::{
    queue::{ignored, modified},
    transfer::{Job, fingerprint},
    *,
};
use crate::files;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Seek, SeekFrom},
    sync::atomic::{AtomicBool, Ordering},
};

/// What a scan remembers about a file to decide whether it changed.
pub struct Stamp {
    pub size: u64,
    pub modified: u64,
    /// ctime on Unix, ChangeTime on Windows (ns since 1970); 0 if unavailable.
    pub change: u64,
    /// dev-inode on Unix, volume-index on Windows; empty if unavailable.
    pub file_id: String,
}

#[cfg(unix)]
fn identity(f: &fs::File) -> Result<(u64, String)> {
    use std::os::unix::fs::MetadataExt;
    let m = f.metadata()?;
    let change = (m.ctime().max(0) as u64)
        .saturating_mul(1_000_000_000)
        .saturating_add(m.ctime_nsec().max(0) as u64);
    Ok((change, format!("{:x}-{:x}", m.dev(), m.ino())))
}
#[cfg(windows)]
fn identity(f: &fs::File) -> Result<(u64, String)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandle,
        GetFileInformationByHandleEx,
    };
    let handle = f.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;
    // SAFETY: `handle` stays valid while `f` is borrowed, and both out-parameters
    // are correctly sized, zero-initialised plain-data structs.
    let (info, basic) = unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        let mut basic: FILE_BASIC_INFO = std::mem::zeroed();
        ensure!(
            GetFileInformationByHandle(handle, &mut info) != 0
                && GetFileInformationByHandleEx(
                    handle,
                    FileBasicInfo,
                    (&mut basic as *mut FILE_BASIC_INFO).cast(),
                    std::mem::size_of::<FILE_BASIC_INFO>() as u32,
                ) != 0,
            "file identity unavailable"
        );
        (info, basic)
    };
    // FILETIME counts 100 ns intervals since 1601.
    let change = (basic.ChangeTime as i128 - 116_444_736_000_000_000).max(0) as u64 * 100;
    Ok((
        change,
        format!(
            "{:x}-{:x}{:08x}",
            info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
        ),
    ))
}
#[cfg(not(any(unix, windows)))]
fn identity(_: &fs::File) -> Result<(u64, String)> {
    Ok((0, String::new()))
}
fn scan_stamp(f: &fs::File) -> Result<Stamp> {
    stamp(f)
}
pub fn stamp(f: &fs::File) -> Result<Stamp> {
    let m = f.metadata()?;
    let (change, file_id) = identity(f).unwrap_or_default();
    Ok(Stamp {
        size: m.len(),
        modified: modified(&m),
        change,
        file_id,
    })
}
/// Cached hashes are re-verified at least this often, so a silent edit that
/// preserved every timestamp is still caught within a month.
const CACHE_DAYS: i64 = 30;

pub fn open_checked(root: &std::path::Path, rel: &str) -> Result<fs::File> {
    let path = files::resolve(root, rel)?;
    let f = fs::File::open(&path)?;
    ensure!(
        f.metadata()?.is_file()
            && same_file::Handle::from_file(f.try_clone()?)?
                == same_file::Handle::from_path(files::resolve(root, rel)?)?,
        "source replaced during open"
    );
    Ok(f)
}

fn shards(
    root: &std::path::Path,
    path: &str,
    p: &Prefs,
    cache: &Mutex<BTreeMap<String, bool>>,
) -> Result<bool> {
    let name = path.rsplit('/').next().unwrap();
    let Some((stem, suffix)) = name.rsplit_once("-of-") else {
        return Ok(true);
    };
    let Some((prefix, part)) = stem.rsplit_once('-') else {
        return Ok(true);
    };
    let Some((count, ext)) = suffix.split_once('.') else {
        return Ok(true);
    };
    if !matches!(ext, "safetensors" | "gguf" | "pt" | "onnx" | "bin")
        || part.parse::<usize>().is_err()
    {
        return Ok(true);
    }
    let Ok(n) = count.parse::<usize>() else {
        return Ok(true);
    };
    ensure!(
        (1..=10000).contains(&n) && part.len() <= 10,
        "invalid checkpoint shard count"
    );
    let base = &path[..path.len() - name.len()];
    let key = format!("{base}{prefix}-{}-of-{suffix}", part.len());
    let mut table = cache.lock().unwrap();
    if let Some(v) = table.get(&key) {
        return Ok(*v);
    }
    for i in 1..=n {
        let sibling = format!("{base}{prefix}-{i:0width$}-of-{suffix}", width = part.len());
        let file = files::resolve(root, &sibling)?;
        if !file.is_file()
            || file.metadata()?.len() == 0
            || (p.settle > 0
                && file
                    .metadata()?
                    .modified()?
                    .elapsed()
                    .unwrap_or_default()
                    .as_secs()
                    < p.settle)
            || p.excludes
                .iter()
                .any(|s| !s.is_empty() && sibling.contains(s))
        {
            table.insert(key, false);
            return Ok(false);
        }
    }
    table.insert(key, true);
    Ok(true)
}

/// Identifies a scan: its start in Unix milliseconds times 1000, plus a salt
/// drawn once per program. Never the same twice in a program, and two programs
/// (the desktop app beside the CLI) differ unless their salts match.
pub(super) fn run_id() -> i64 {
    static LAST: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    static SALT: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    let salt = *SALT.get_or_init(|| {
        auth::random::<2>().map_or(std::process::id() as i64 % 1000, |b| {
            i64::from(u16::from_le_bytes(b)) % 1000
        })
    });
    let now = chrono::Utc::now().timestamp_millis() * 1000 + salt;
    let mut last = LAST.load(Ordering::Relaxed);
    loop {
        // Steps of 1000 keep the salt.
        let next = now.max(last + 1000);
        match LAST.compare_exchange_weak(last, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(seen) => last = seen,
        }
    }
}

pub struct Preview {
    pub base: Option<i64>,
    pub deferred: bool,
    pub excluded: u64,
    pub excludes: Vec<String>,
    pub settle: u64,
    pub dedup: bool,
    pub watermark: i64,
    pub token: String,
    pub selection: (String, String, String),
    pub plan: Connection,
    pub saved: u64,
    pub created: Instant,
    /// What the guard looks at before this plan is queued.
    pub signals: guard::Signals,
    _file: tempfile::NamedTempFile,
}
impl Preview {
    pub fn each(&self, mut f: impl FnMut(Job, Option<i64>) -> Result<()>) -> Result<()> {
        let mut stmt = self
            .plan
            .prepare("SELECT data,known FROM plan ORDER BY rowid")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            f(serde_json::from_str(&r.get::<_, String>(0)?)?, r.get(1)?)?;
        }
        Ok(())
    }
}

struct Batch {
    deferred: bool,
    plan: Connection,
    excluded: u64,
    count: u64,
    bytes: u64,
    saved: u64,
    identical: u64,
    examples: Vec<Value>,
    reasons: Vec<String>,
    signals: guard::Signals,
    /// Paths left out, to count those that were backed up before.
    skipped_paths: Vec<String>,
}
impl Batch {
    fn skip(&mut self, path: &str, reason: &str) {
        self.deferred |= reason != "excluded";
        self.excluded += 1;
        if self.skipped_paths.len() < 100_000 {
            self.skipped_paths.push(path.to_owned());
        }
        if self.reasons.len() < 12 {
            self.reasons.push(format!("{path} · {reason}"))
        }
    }
    fn put(&mut self, j: Job, known: Option<i64>) -> Result<()> {
        if known.is_some() {
            self.identical += 1;
            self.saved += j.size;
        } else {
            self.count += 1;
            self.bytes += j.total();
            if self.examples.len() < 40 {
                self.examples.push(json!({"path":j.path,"size":j.size}))
            }
        }
        self.plan
            .prepare_cached("INSERT INTO plan VALUES (?,?)")?
            .execute(params![serde_json::to_string(&j)?, known])?;
        Ok(())
    }
}
fn walk(
    root: &std::path::Path,
    source: &str,
    p: &Prefs,
    b: &Mutex<Batch>,
    tx: &std::sync::mpsc::SyncSender<String>,
    stop: &AtomicBool,
) -> Result<()> {
    let dir = if source.is_empty() {
        root.to_owned()
    } else {
        files::resolve(root, source)?
    };
    if !source.is_empty() {
        ensure!(
            !p.excludes
                .iter()
                .any(|s| !s.is_empty() && source.contains(s)),
            "excluded source"
        );
        if dir.is_file() {
            tx.send(source.to_owned())
                .map_err(|_| anyhow::anyhow!("scan stopped"))?;
            return Ok(());
        }
    }
    for item in fs::read_dir(dir)? {
        // A hasher already failed: the plan is void, stop walking the tree.
        ensure!(!stop.load(Ordering::Relaxed), "scan stopped");
        let item = item?;
        let name = item.file_name().to_string_lossy().to_string();
        let path = if source.is_empty() {
            name
        } else {
            format!("{source}/{name}")
        };
        if item.file_name().to_str().is_none()
            || files::validate(&path).is_err()
            || ignored(&path)
            || !files::regular(&item.metadata()?)
            || p.excludes.iter().any(|s| !s.is_empty() && path.contains(s))
        {
            b.lock().unwrap().skip(&path, "excluded");
            continue;
        }
        if item.metadata()?.is_dir() {
            ensure!(path.matches('/').count() < 128, "folder tree too deep");
            walk(root, &path, p, b, tx, stop)?;
        } else {
            tx.send(path).map_err(|_| anyhow::anyhow!("scan stopped"))?
        }
    }
    Ok(())
}
impl Hub {
    /// Whether `j`'s Drive copy is intact. Uses the local mirror of Drive state,
    /// kept current by the changes feed, while that feed was read recently.
    fn remote_intact(&self, j: &Job) -> Result<bool> {
        let fresh = self
            .config("last_check")?
            .and_then(|v| v.parse::<i64>().ok())
            .is_some_and(|t| now() - t < 900);
        if fresh
            && let Some(data) = self
                .db()
                .prepare_cached("SELECT data FROM remote_state WHERE remote=?")?
                .query_row([&j.remote], |r| r.get::<_, String>(0))
                .optional()?
        {
            return Ok(j.same(&serde_json::from_str(&data)?));
        }
        let m = self.google.meta(&j.remote)?;
        if let Some(m) = &m {
            self.db().execute(
                "INSERT OR REPLACE INTO remote_state VALUES(?,?,?)",
                params![j.remote, m.to_string(), now()],
            )?;
        }
        Ok(m.is_some_and(|m| j.same(&m)))
    }
    pub fn build_plan(
        &self,
        selection: (String, String, String),
        fast: bool,
        delta: Option<(i64, std::collections::BTreeSet<String>)>,
    ) -> Result<(Preview, Value)> {
        let (source, dest, _) = &selection;
        let prefs = self.prefs()?;
        let watermark = self
            .db()
            .query_row("SELECT COALESCE(max(id),0) FROM jobs", [], |r| r.get(0))?;
        let file = tempfile::Builder::new()
            .prefix(".plan-")
            .tempfile_in(&self.dir)?;
        let plan = catalog::sealed_db(file.path(), &self.vault)?;
        plan.execute_batch("PRAGMA journal_mode=OFF; PRAGMA cache_size=-2048; CREATE TABLE plan(data TEXT,known INTEGER); BEGIN")?;
        plan.execute_batch(&format!("PRAGMA max_page_count={}", prefs.temp_mb * 128))?;
        let batch = Mutex::new(Batch {
            deferred: false,
            plan,
            excluded: 0,
            count: 0,
            bytes: 0,
            saved: 0,
            identical: 0,
            examples: vec![],
            reasons: vec![],
            signals: guard::Signals::default(),
            skipped_paths: vec![],
        });
        // One time for every upload this scan plans: its backup run.
        let run = run_id();
        let fingerprint = if self.encrypted {
            fingerprint(self.backup.as_ref().context("missing backup key")?)
        } else {
            String::new()
        };
        self.runtime.scan_count.store(0, Ordering::Relaxed);
        let (tx, rx) = std::sync::mpsc::sync_channel::<String>(128);
        let rx = Mutex::new(rx);
        let shard_cache = Mutex::new(BTreeMap::new());
        let err = Mutex::new(None);
        let stop = AtomicBool::new(false);
        // Hashes computed by this scan, written back to the cache in one transaction.
        let learned = Mutex::new(Vec::<(String, Stamp, String)>::new());
        let run = std::thread::scope(|scope| {
            for _ in 0..prefs.hashers.min(prefs.readers).clamp(1, 8) {
                scope.spawn(|| {
                    let mut buf = vec![0u8; 1024 * 1024];
                    let cache = self.reader().ok();
                    loop {
                        let Ok(path) = rx.lock().unwrap().recv() else {
                            break;
                        };
                        if stop.load(Ordering::Relaxed) {
                            continue;
                        }
                        self.runtime.scan_count.fetch_add(1, Ordering::Relaxed);
                        let result = (|| -> Result<()> {
                            if self.busy(&path, dest)? {
                                batch.lock().unwrap().skip(&path, "already queued");
                                return Ok(());
                            }
                            if !shards(&self.root, &path, &prefs, &shard_cache)? {
                                batch.lock().unwrap().skip(&path, "incomplete model shards");
                                return Ok(());
                            }
                            let mut f = open_checked(&self.root, &path)?;
                            let m = f.metadata()?;
                            let st = scan_stamp(&f)?;
                            let stamp = st.modified;
                            let size = st.size;
                            if prefs.settle > 0
                                && m.modified()?.elapsed().unwrap_or_default().as_secs()
                                    < prefs.settle
                            {
                                batch.lock().unwrap().skip(&path, "recently written");
                                return Ok(());
                            }
                            let last = self.last_copy(&path, dest)?;
                            let cached = || -> Option<String> {
                                // Trust a cached hash only when every part of the stamp matches.
                                if st.change == 0 || st.file_id.is_empty() {
                                    return None;
                                }
                                cache.as_ref()?.prepare_cached("SELECT hash FROM hash_cache WHERE path=? AND size=? AND modified=? AND change=? AND file=? AND checked>?").ok()?
                                    .query_row(params![path,size as i64,stamp as i64,st.change as i64,st.file_id,now()-CACHE_DAYS*86400],|r|r.get::<_,String>(0)).ok()
                            };
                            let hash = match &last {
                                Some((_, j))
                                    if fast
                                        && j.size == size
                                        && stamp != 0
                                        && stamp == j.modified
                                        && (j.change == 0 || j.change == st.change)
                                        && (j.file_id.is_empty() || j.file_id == st.file_id) =>
                                {
                                    j.hash.clone()
                                }
                                _ => match cached() {
                                    Some(hash) => hash,
                                    None => {
                                        let mut hash = Sha256::new();
                                        loop {
                                            let n = f.read(&mut buf)?;
                                            if n == 0 {
                                                break;
                                            }
                                            hash.update(&buf[..n]);
                                        }
                                        let hash = hex::encode(hash.finalize());
                                        if st.change != 0 && !st.file_id.is_empty() {
                                            learned.lock().unwrap().push((
                                                path.clone(),
                                                scan_stamp(&f)?,
                                                hash.clone(),
                                            ));
                                        }
                                        hash
                                    }
                                },
                            };
                            let after = f.metadata()?;
                            ensure!(
                                stamp == modified(&after) && size == after.len(),
                                "file changed while scanning. Preview again"
                            );
                            let had = last.is_some();
                            let was_odd = last.as_ref().is_some_and(|(_, j)| j.odd);
                            if let Some((id, j)) = last
                                && j.hash == hash
                                && j.size == size
                                && j.fingerprint == fingerprint
                                && (fast || self.remote_intact(&j)?)
                            {
                                return batch.lock().unwrap().put(
                                    Job {
                                        modified: stamp,
                                        ..j
                                    },
                                    Some(id),
                                );
                            }
                            let mut j = Job {
                                path,
                                hash,
                                size,
                                dest: dest.clone(),
                                encrypted: self.encrypted,
                                fingerprint: fingerprint.clone(),
                                remote: String::new(),
                                parent: String::new(),
                                session: String::new(),
                                done: 0,
                                checksum: String::new(),
                                original_name: None,
                                marker: String::new(),
                                reservation: None,
                                retries: 0,
                                retry_since: 0,
                                modified: stamp,
                                created: now(),
                                format: transfer::FORMAT,
                                change: st.change,
                                file_id: st.file_id,
                                quarantined: 0,
                                odd: false,
                                run,
                                claim: 0,
                            };
                            ensure!(
                                j.total() <= 5_000_000_000_000,
                                "file exceeds 5 TB: {}",
                                j.path
                            );
                            // A changed file that stopped looking like its type,
                            // or one of another type that now looks random:
                            // what encrypting it in place leaves.
                            let wrong_type = guard::checked_type(&j.path)
                                && size >= guard::HEAD as u64
                                && {
                                    let mut head = [0u8; guard::HEAD];
                                    f.seek(SeekFrom::Start(0))?;
                                    f.read_exact(&mut head)?;
                                    guard::looks_wrong(&j.path, &head)
                                };
                            let renamed_orig = (!had)
                                .then(|| guard::renamed_original(&j.path))
                                .flatten()
                                .filter(|orig| !self.root.join(orig).exists());
                            let is_renamed_encrypted = match renamed_orig {
                                Some(orig) => self.backed_up(orig, dest)?,
                                None => false,
                            };
                            let random = !wrong_type
                                && (guard::sampled_type(&j.path) || is_renamed_encrypted)
                                && size >= guard::SAMPLE_MIN
                                && {
                                    let mut sample =
                                        vec![0u8; size.min(guard::SAMPLE as u64) as usize];
                                    f.seek(SeekFrom::Start(0))?;
                                    f.read_exact(&mut sample)?;
                                    guard::looks_random(&sample)
                                };
                            j.odd = wrong_type || random;
                            let wrong = had && !was_odd && wrong_type;
                            let scrambled = had && !was_odd && random;
                            let back = had
                                && !wrong
                                && !scrambled
                                && self.earlier_version(&j.path, dest, &j.hash)?;
                            // Its copy on Drive was trashed or failed a check,
                            // but the file itself is what was backed up.
                            let same = !had && self.earlier_version(&j.path, dest, &j.hash)?;
                            let mut b = batch.lock().unwrap();
                            if same {
                                b.signals.unchanged();
                            } else {
                                b.signals.note(&j.path, had, wrong, scrambled, back);
                                if is_renamed_encrypted && random {
                                    b.signals.note_renamed_encrypted(&j.path);
                                }
                            }
                            b.put(j, None)
                        })();
                        if let Err(e) = result {
                            stop.store(true, Ordering::Relaxed);
                            err.lock().unwrap().get_or_insert(e);
                        }
                    }
                });
            }
            let result = if let Some((_, paths)) = &delta {
                paths
                    .iter()
                    .try_for_each(|path| walk(&self.root, path, &prefs, &batch, &tx, &stop))
            } else {
                walk(&self.root, source, &prefs, &batch, &tx, &stop)
            };
            drop(tx);
            result
        });
        // A hasher's error explains a stopped walk better than "scan stopped".
        if let Some(e) = err.into_inner().unwrap() {
            return Err(e);
        }
        run?;
        let learned = learned.into_inner().unwrap();
        if !learned.is_empty() {
            let mut db = self.db();
            let tx = db.transaction()?;
            for (path, st, hash) in learned {
                tx.prepare_cached("INSERT OR REPLACE INTO hash_cache VALUES(?,?,?,?,?,?,?)")?
                    .execute(params![
                        path,
                        st.size as i64,
                        st.modified as i64,
                        st.change as i64,
                        st.file_id,
                        hash,
                        now()
                    ])?;
            }
            tx.commit()?;
        }
        let mut b = batch.into_inner().unwrap();
        b.plan.execute_batch("COMMIT")?;
        let mut signals = std::mem::take(&mut b.signals);
        signals.identical += b.identical;
        for path in &b.skipped_paths {
            signals.skipped += u64::from(self.backed_up(path, dest)?);
        }
        if let Some((_, paths)) = &delta {
            signals.partial = true;
            for path in paths {
                if !self.root.join(path).exists() {
                    signals.gone += u64::from(self.backed_up(path, dest)?);
                }
            }
        }
        let token = hex::encode(auth::random::<24>()?);
        let (reused, avoided) = if prefs.dedup {
            self.reuse_plan(&b.plan)?
        } else {
            (0, 0)
        };
        let info = json!({"token":token,"count":b.count,"bytes":b.bytes.saturating_sub(avoided),"reused":reused,"avoided":avoided,"identical":b.identical,"saved":b.saved,"excluded":b.excluded,"examples":b.examples,"reasons":b.reasons});
        Ok((
            Preview {
                base: delta.map(|x| x.0),
                deferred: b.deferred,
                excluded: b.excluded,
                excludes: prefs.excludes,
                settle: prefs.settle,
                dedup: prefs.dedup,
                watermark,
                selection,
                plan: b.plan,
                _file: file,
                saved: b.saved + avoided,
                created: Instant::now(),
                signals,
                token,
            },
            info,
        ))
    }
}
