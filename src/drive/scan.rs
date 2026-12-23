use super::{
    queue::{ignored, modified},
    transfer::{Job, fingerprint},
    *,
};
use crate::files;
use sha2::{Digest, Sha256};
use std::{io::Read, sync::atomic::Ordering};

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
}
impl Batch {
    fn skip(&mut self, path: &str, reason: &str) {
        self.deferred |= reason != "excluded";
        self.excluded += 1;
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
            walk(root, &path, p, b, tx)?;
        } else {
            tx.send(path).map_err(|_| anyhow::anyhow!("scan stopped"))?
        }
    }
    Ok(())
}
impl Hub {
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
        });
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
        let run = std::thread::scope(|scope| {
            for _ in 0..prefs.hashers.min(prefs.readers).clamp(1, 8) {
                scope.spawn(|| {
                    let mut buf = vec![0u8; 256 * 1024];
                    loop {
                        let Ok(path) = rx.lock().unwrap().recv() else {
                            break;
                        };
                        if err.lock().unwrap().is_some() {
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
                            let stamp = modified(&m);
                            let size = m.len();
                            if prefs.settle > 0
                                && m.modified()?.elapsed().unwrap_or_default().as_secs()
                                    < prefs.settle
                            {
                                batch.lock().unwrap().skip(&path, "recently written");
                                return Ok(());
                            }
                            let last = self.last_copy(&path, dest)?;
                            let hash = match &last {
                                Some((_, j))
                                    if fast
                                        && j.size == size
                                        && stamp != 0
                                        && stamp == j.modified =>
                                {
                                    j.hash.clone()
                                }
                                _ => {
                                    let mut hash = Sha256::new();
                                    loop {
                                        let n = f.read(&mut buf)?;
                                        if n == 0 {
                                            break;
                                        }
                                        hash.update(&buf[..n]);
                                    }
                                    hex::encode(hash.finalize())
                                }
                            };
                            let after = f.metadata()?;
                            ensure!(
                                stamp == modified(&after) && size == after.len(),
                                "file changed while scanning. Preview again"
                            );
                            if let Some((id, j)) = last
                                && j.hash == hash
                                && j.size == size
                                && j.fingerprint == fingerprint
                                && (fast
                                    || self.google.meta(&j.remote)?.is_some_and(|m| j.same(&m)))
                            {
                                return batch.lock().unwrap().put(
                                    Job {
                                        modified: stamp,
                                        ..j
                                    },
                                    Some(id),
                                );
                            }
                            let j = Job {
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
                                reservation: None,
                                retries: 0,
                                modified: stamp,
                                created: now(),
                            };
                            ensure!(
                                j.total() <= 5_000_000_000_000,
                                "file exceeds 5 TB: {}",
                                j.path
                            );
                            batch.lock().unwrap().put(j, None)
                        })();
                        if let Err(e) = result {
                            *err.lock().unwrap() = Some(e)
                        }
                    }
                });
            }
            let result = if let Some((_, paths)) = &delta {
                paths
                    .iter()
                    .try_for_each(|path| walk(&self.root, path, &prefs, &batch, &tx))
            } else {
                walk(&self.root, source, &prefs, &batch, &tx)
            };
            drop(tx);
            result
        });
        run?;
        if let Some(e) = err.into_inner().unwrap() {
            return Err(e);
        }
        let b = batch.into_inner().unwrap();
        b.plan.execute_batch("COMMIT")?;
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
                token,
            },
            info,
        ))
    }
}
