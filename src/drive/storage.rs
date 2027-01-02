//! Catalog-only analytics, opt-in content reuse, and verified local archiving.
use super::{transfer::Job, *};
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize)]
struct CopyRef {
    remote: String,
    parent: String,
    checksum: String,
    name: String,
    size: u64,
}
fn hash_field(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn model(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "ckpt" | "safetensors" | "gguf" | "pt" | "pth" | "onnx"
        )
    })
}
fn protected(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.split('/').any(|p| p.starts_with("baper-"))
        || lower.ends_with(".bapsnap")
        || (model(path) && lower.contains("-of-"))
}

/// Days an object stays protected here after a paired device last asked for it.
/// Each device asks again every day, so this is how long one can be away.
const LEND_DAYS: i64 = 180;

/// Keeps `remote` for a paired device that may use it, also when history here
/// no longer does, as long as the object is still on Drive.
fn lend(db: &Connection, remote: &str) -> Result<()> {
    db.prepare_cached(
        "INSERT INTO pinned SELECT ?1,NULL,?2 WHERE EXISTS(SELECT 1 FROM jobs WHERE j_remote=?1)
         OR EXISTS(SELECT 1 FROM retired WHERE remote=?1)
         ON CONFLICT(remote) DO UPDATE SET expires=max(coalesce(expires,0),excluded.expires)",
    )?
    .execute(params![remote, now() + LEND_DAYS * 86400])?;
    Ok(())
}

impl Hub {
    // Never send paths, upload sessions, credentials or keys in a content query.
    pub(super) fn local_matches(&self, v: &Value) -> Result<Value> {
        let hashes = v["hashes"].as_array().context("missing hashes")?;
        ensure!(hashes.len() <= 128, "too many hashes");
        // A peer whose snapshots use objects of this device renews their pins:
        // a file it never changes again never looks them up again, and
        // retention here must not trash what its backups still need.
        if let Some(pins) = v["pin"].as_array() {
            ensure!(pins.len() <= 128, "too many pins");
            let db = self.db();
            for remote in pins.iter().filter_map(Value::as_str) {
                if google::valid_id(remote) {
                    lend(&db, remote)?;
                }
            }
        }
        let mut found = BTreeMap::new();
        if !self.prefs()?.dedup && !(v["repair"] == true && self.prefs()?.heal) {
            return Ok(json!(found));
        }
        let db = self.db();
        let mut q=db.prepare_cached("SELECT data FROM jobs WHERE json_extract(data,'$.hash')=? AND state='done'
            AND json_extract(data,'$.fingerprint')=? AND id NOT IN (SELECT job FROM invalid) ORDER BY id DESC LIMIT 1")?;
        for hash in hashes {
            let key = hash
                .as_str()
                .filter(|s| hash_field(s))
                .context("bad digest")?;
            let Some(data) = q
                .query_row(params![key, v["fingerprint"].as_str().unwrap_or("")], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?
            else {
                continue;
            };
            let j: Job = serde_json::from_str(&data)?;
            if j.encrypted != (v["encrypted"] == true) || !hash_field(&j.checksum) {
                continue;
            }
            if v["agent"].is_string() || !self.peers.is_empty() || self.coordinator.is_some() {
                lend(&db, &j.remote)?;
            }
            let name = j
                .original_name
                .unwrap_or_else(|| j.path.rsplit('/').next().unwrap().to_owned());
            found.insert(
                key,
                CopyRef {
                    remote: j.remote,
                    parent: j.parent,
                    checksum: j.checksum,
                    name,
                    size: j.size,
                },
            );
        }
        Ok(json!(found))
    }
    /// Objects this device's backups reuse from paired devices: asks each peer
    /// to keep them for longer. A satellite asks its coordinator, which keeps
    /// its own and passes the request on. Run once a day.
    pub(super) fn renew_pins(&self) -> Result<()> {
        if self.peers.is_empty() && self.coordinator.is_none() {
            return Ok(());
        }
        let borrowed: Vec<String> = self
            .reader()?
            .prepare(
                "SELECT DISTINCT j_remote FROM jobs WHERE state IN ('done','restoring') AND j_remote!=''
                 AND j_remote NOT IN (SELECT remote FROM managed)",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if borrowed.is_empty() {
            return Ok(());
        }
        let chunks = borrowed.chunks(128).map(|c| json!(c));
        if let Some(host) = &self.coordinator {
            // One device that is away must not stop the rest of the list.
            let mut failed = Ok(());
            for pins in chunks {
                let sent = self.call(host, &json!({"op":"lookup","hashes":[],"pin":pins}));
                failed = failed.and(sent.map(|_| ()));
            }
            return failed;
        }
        self.pass_pins(&chunks.collect::<Vec<_>>(), None)
    }
    /// Asks every peer except `skip` to keep the objects in `chunks`.
    fn pass_pins(&self, chunks: &[Value], skip: Option<&str>) -> Result<()> {
        let mut failed = vec![];
        for (name, host) in &self.peers {
            if Some(name.as_str()) == skip {
                continue;
            }
            for pins in chunks {
                let request = json!({"op":"matches","device":name,"hashes":[],"pin":pins});
                if let Err(e) = self.call(host, &request) {
                    failed.push(format!("{name}: {e}"));
                    break;
                }
            }
        }
        ensure!(
            failed.is_empty(),
            "could not renew shared copies on {}",
            failed.join("; ")
        );
        Ok(())
    }
    pub(super) fn matches(&self, v: &Value, skip: Option<&str>) -> Result<Value> {
        let mut all = self.local_matches(v)?;
        // A satellite reaches the other devices only through this coordinator.
        if v["pin"].is_array() {
            self.pass_pins(std::slice::from_ref(&v["pin"]), skip)?;
        }
        if !self.prefs()?.dedup && !(v["repair"] == true && self.prefs()?.heal) {
            return Ok(all);
        }
        let peers: Vec<_> = self
            .peers
            .iter()
            .filter(|(name, _)| Some(name.as_str()) != skip)
            .collect();
        for chunk in peers.chunks(4) {
            let missing: Vec<_> = v["hashes"]
                .as_array()
                .context("Missing hashes")?
                .iter()
                .filter(|key| all.get(key.as_str().unwrap_or("")).is_none())
                .collect();
            if missing.is_empty() {
                break;
            }
            std::thread::scope(|scope| {
                let calls=chunk.iter().map(|(name,host)|{
                    let request=json!({"op":"matches","device":name,"hashes":missing,"fingerprint":v["fingerprint"],"encrypted":v["encrypted"],"repair":v["repair"]});
                    scope.spawn(move ||self.call(host,&request))
                }).collect::<Vec<_>>();
                for call in calls {
                    if let Ok(Ok(Value::Object(items))) = call.join() {
                        for (k, item) in items {
                            if hash_field(&k) && all.get(&k).is_none() {
                                all[&k] = item;
                            }
                        }
                    }
                }
            });
        }
        Ok(all)
    }
    pub(super) fn recovery_copy(&self, j: &Job) -> Result<Option<Job>> {
        let query = json!({"op":"lookup","hashes":[j.hash],"encrypted":j.encrypted,"fingerprint":j.fingerprint,"repair":true});
        let matches = if let Some(host) = &self.coordinator {
            self.call(host, &query).unwrap_or_default()
        } else {
            self.matches(&query, None)?
        };
        let Ok(c) = serde_json::from_value::<CopyRef>(matches[&j.hash].clone()) else {
            return Ok(None);
        };
        if c.remote == j.remote || !google::valid_id(&c.remote) || c.size != j.size {
            return Ok(None);
        }
        let mut copy = j.clone();
        copy.remote = c.remote;
        copy.original_name = Some(c.name);
        copy.marker.clear();
        copy.parent = c.parent;
        copy.checksum = c.checksum;
        if self
            .google
            .meta(&copy.remote)?
            .is_some_and(|m| copy.same(&m))
            && copy.read_back(self, std::io::sink())? == copy.checksum
        {
            return Ok(Some(copy));
        }
        Ok(None)
    }
    pub(super) fn reuse_plan(&self, db: &Connection) -> Result<(usize, u64)> {
        let mut cursor = 0i64;
        let mut metadata = BTreeMap::new();
        let cap = (self.prefs()?.metadata_mb * 128).min(16384) as usize;
        let (mut count, mut bytes) = (0, 0);
        loop {
            let group=db.prepare_cached("SELECT rowid,data FROM plan WHERE known IS NULL AND rowid>? ORDER BY rowid LIMIT 128")?
                .query_map([cursor],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if group.is_empty() {
                break;
            }
            let jobs = group
                .into_iter()
                .map(|(id, data)| Ok((id, serde_json::from_str::<Job>(&data)?)))
                .collect::<Result<Vec<_>>>()?;
            let query = json!({"op":"lookup","hashes":jobs.iter().map(|(_,j)|&j.hash).collect::<std::collections::BTreeSet<_>>(),
                "fingerprint":jobs[0].1.fingerprint,"encrypted":self.encrypted});
            let found = if let Some(host) = &self.coordinator {
                self.call(host, &query).unwrap_or_default()
            } else {
                self.matches(&query, None)?
            };
            for (id, mut j) in jobs {
                cursor = id;
                let Ok(c) = serde_json::from_value::<CopyRef>(found[&j.hash].clone()) else {
                    continue;
                };
                if j.size != c.size
                    || !google::valid_id(&c.remote)
                    || !hash_field(&c.checksum)
                    || (!j.encrypted && c.checksum != j.hash)
                    || c.name.contains(['/', '\\'])
                {
                    continue;
                }
                j.original_name = Some(c.name);
                j.remote = c.remote;
                j.parent = c.parent;
                j.checksum = c.checksum;
                if metadata.len() >= cap {
                    metadata.clear();
                }
                if !metadata.contains_key(&j.remote) {
                    metadata.insert(j.remote.clone(), self.google.meta(&j.remote)?);
                }
                if !metadata[&j.remote].as_ref().is_some_and(|m| j.same(m)) {
                    continue;
                }
                db.execute(
                    "UPDATE plan SET data=? WHERE rowid=?",
                    params![serde_json::to_string(&j)?, id],
                )?;
                count += 1;
                bytes += j.total();
            }
        }
        Ok((count, bytes))
    }

    pub(super) fn inventory(&self, after: i64) -> Result<Value> {
        // Keyset pagination keeps the dashboard's working set bounded.
        let db = self.reader()?;
        let mut q=db.prepare_cached("SELECT id,data,finished,EXISTS(SELECT 1 FROM archived WHERE job=j.id),
            NOT EXISTS(SELECT 1 FROM jobs k WHERE k.j_path=j.j_path AND k.id>j.id AND k.state!='cancelled')
            FROM jobs j WHERE id>? AND state='done'
            AND NOT EXISTS(SELECT 1 FROM invalid WHERE job=j.id)
            AND NOT EXISTS(SELECT 1 FROM jobs n WHERE n.j_path=j.j_path
            AND n.j_dest=j.j_dest AND n.state IN ('done','restoring') AND n.id>j.id)
            ORDER BY id LIMIT 400")?;
        let mut rows = q.query([after])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let j: Job = serde_json::from_str(&r.get::<_, String>(1)?)?;
            let archived = r.get::<_, bool>(3)?;
            let id = r.get::<_, i64>(0)?;
            out.push(json!({"id":id,"key":format!("{}:{id}", self.device),"path":j.path,"size":j.size,"modified":j.modified/1_000_000_000,
                "dest":j.dest,"hash":j.hash,"remote":j.remote,"finished":r.get::<_,i64>(2)?,"archived":archived,
                "alias":j.original_name.is_some(),"encrypted":j.encrypted,"latest":r.get::<_,bool>(4)?}));
        }
        Ok(json!({"items":out}))
    }

    // The daily review is read-only. Keep at most N checkpoint timestamps per folder.
    pub(super) fn retention_review(&self, p: &Prefs) -> Result<(u64, u64)> {
        type RecentModels = std::collections::BTreeSet<(u64, i64, Option<u64>)>;
        let mut groups: BTreeMap<(String, String), RecentModels> = BTreeMap::new();
        let (mut after, mut count, mut bytes) = (0, 0, 0);
        let cutoff = now() as u64 - p.archive_days * 86400;
        loop {
            let page = self.inventory(after)?;
            let entries = page["items"].as_array().unwrap();
            for item in entries {
                after = item["id"].as_i64().unwrap();
                let path = item["path"].as_str().unwrap();
                let modified = item["modified"].as_u64().unwrap();
                let candidate = item["latest"] == true
                    && item["archived"] == false
                    && !protected(path)
                    && modified > 0
                    && modified < cutoff;
                let mut size = candidate.then(|| item["size"].as_u64().unwrap());
                if model(path) && !protected(path) && item["archived"] == false {
                    let folder = path.rsplit_once('/').map_or("", |x| x.0);
                    let top = groups
                        .entry((item["dest"].as_str().unwrap().into(), folder.into()))
                        .or_default();
                    top.insert((modified, after, size));
                    if top.len() <= p.keep_models {
                        continue;
                    }
                    size = top.pop_first().unwrap().2;
                }
                if let Some(n) = size {
                    count += 1;
                    bytes += n;
                }
            }
            if entries.len() < 400 {
                break;
            }
        }
        Ok((count, bytes))
    }
    fn retention_check(&self, id: i64, j: &Job) -> Result<()> {
        let p = self.prefs()?;
        let seconds = j.modified / 1_000_000_000;
        ensure!(
            seconds > 0 && seconds + p.archive_days * 86400 < now() as u64,
            "This file is too recent for your retention policy"
        );
        ensure!(
            !protected(&j.path),
            "Keep Baper recovery folders and model shards intact"
        );
        if model(&j.path) {
            // Only this folder's rows are read, through the (dest, folder) index,
            // instead of paging through the whole catalog.
            let dir = j.path.rfind('/').map_or("", |i| &j.path[..=i]);
            let db = self.reader()?;
            let mut q = db.prepare_cached(
                "SELECT j.id,j.data FROM jobs j WHERE j.j_dest=? AND j.j_dir=? AND j.state='done'
                 AND NOT EXISTS(SELECT 1 FROM invalid WHERE job=j.id)
                 AND NOT EXISTS(SELECT 1 FROM archived WHERE job=j.id)
                 AND NOT EXISTS(SELECT 1 FROM jobs n WHERE n.j_path=j.j_path AND n.j_dest=j.j_dest
                   AND n.state IN ('done','restoring') AND n.id>j.id)",
            )?;
            let mut rows = q.query(params![j.dest, dir])?;
            let mut newer = 0;
            while let Some(r) = rows.next()? {
                let other: i64 = r.get(0)?;
                let k: Job = serde_json::from_str(&r.get::<_, String>(1)?)?;
                if model(&k.path)
                    && !protected(&k.path)
                    && (k.modified / 1_000_000_000, other) > (seconds, id)
                {
                    newer += 1;
                }
            }
            ensure!(newer >= p.keep_models, "Protected by checkpoint retention");
        }
        Ok(())
    }
    /// Settles archive moves interrupted by a crash: if the file is gone it was
    /// moved, so record it; if it is still there the move never happened.
    pub(super) fn finish_archiving(&self) -> Result<()> {
        let pending = self
            .db()
            .prepare("SELECT job,path FROM archiving")?
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (job, path) in pending {
            // Only a file that is really gone was moved. One that is still there,
            // changed or not, was kept; anything else is decided on a later start.
            let Ok(resolved) = crate::files::resolve(&self.root, &path) else {
                // A path that can no longer be resolved never will be: drop the
                // row instead of reporting it on every start.
                self.db()
                    .execute("DELETE FROM archiving WHERE job=?", [job])?;
                self.log(
                    "archive",
                    &format!("Interrupted archive of {path} dropped: invalid path"),
                );
                continue;
            };
            let present = match resolved.symlink_metadata() {
                Ok(_) => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(e.to_string()),
            };
            let present = match present {
                Ok(present) => present,
                Err(e) => {
                    self.log(
                        "archive",
                        &format!("Interrupted archive of {path} left for the next start: {e}"),
                    );
                    continue;
                }
            };
            let mut db = self.db();
            let tx = db.transaction()?;
            if !present {
                tx.execute(
                    "INSERT OR REPLACE INTO archived(job,at) VALUES(?,?)",
                    params![job, now()],
                )?;
            }
            tx.execute("DELETE FROM archiving WHERE job=?", [job])?;
            tx.commit()?;
            drop(db);
            self.log(
                "archive",
                &if present {
                    format!("Interrupted archive of {path} not applied; file kept")
                } else {
                    format!("Interrupted archive of {path} completed")
                },
            );
        }
        Ok(())
    }
    fn local_file(&self, id: i64, j: &Job) -> Result<PathBuf> {
        self.retention_check(id, j)?;
        let latest: i64 = self.db().query_row(
            "SELECT max(id) FROM jobs WHERE j_path=? AND state!='cancelled'",
            [&j.path],
            |r| r.get(0),
        )?;
        ensure!(
            latest == id,
            "Only the newest version of this source file can be archived"
        );
        let mut f = scan::open_checked(&self.root, &j.path)?;
        let mut hash = Sha256::new();
        let len = transfer::hash_reader(&mut f, &mut hash)?;
        ensure!(
            len == j.size
                && hex::encode(hash.finalize()) == j.hash
                && queue::modified(&f.metadata()?) == j.modified,
            "Local file changed. Back up again first"
        );
        let path = crate::files::resolve(&self.root, &j.path)?;
        ensure!(
            same_file::Handle::from_file(f)? == same_file::Handle::from_path(&path)?,
            "Source changed during review"
        );
        Ok(path)
    }

    pub(super) fn archive(&self, v: &Value) -> Result<Value> {
        ensure!(
            v["device"] == self.device && self.coordinator.is_none() && !self.runtime.read_only,
            "Archive on the source computer only"
        );
        let id = v["id"].as_i64().context("missing ID")?;
        let _guard = self
            .runtime
            .restore
            .try_write()
            .map_err(|_| anyhow::anyhow!("Another recovery is active"))?;
        let j = self.version(id)?;
        if v["op"] == "review_archive" {
            self.local_file(id, &j)?;
            let token = hex::encode(auth::random::<24>()?);
            *self.runtime.archive.lock().unwrap() = Some((id, token.clone(), Instant::now()));
            return Ok(json!({"token":token,"path":j.path,"size":j.size,"hash":j.hash}));
        }
        self.require_integrity()?;
        let (approved, token, when) = self
            .runtime
            .archive
            .lock()
            .unwrap()
            .take()
            .context("Preview this file first")?;
        ensure!(
            approved == id && v["token"] == token && when.elapsed() < Duration::from_secs(300),
            "Review expired"
        );
        ensure!(
            self.google.meta(&j.remote)?.is_some_and(|m| j.same(&m)),
            "Drive copy changed"
        );
        ensure!(
            j.read_back(self, std::io::sink())? == j.checksum,
            "Drive readback failed"
        );
        let path = self.local_file(id, &j)?;
        // Journal first: a crash between the move and the catalog update is
        // reconciled at the next start instead of leaving the file unaccounted.
        self.db().execute(
            "INSERT OR REPLACE INTO archiving VALUES(?,?,?,?,?)",
            params![id, j.path, j.size as i64, j.modified as i64, now()],
        )?;
        // Last look right before the move: same size, time and identity as verified.
        let unchanged = (|| -> Result<()> {
            let f = scan::open_checked(&self.root, &j.path)?;
            let st = scan::stamp(&f)?;
            ensure!(
                st.size == j.size
                    && st.modified == j.modified
                    && (j.file_id.is_empty() || st.file_id.is_empty() || st.file_id == j.file_id)
                    && same_file::Handle::from_file(f)? == same_file::Handle::from_path(&path)?,
                "Local file changed. Back up again first"
            );
            Ok(())
        })();
        let moved = unchanged.and_then(|_| {
            #[cfg(not(test))]
            trash::delete(&path)?;
            #[cfg(test)]
            fs::rename(&path, self.restore.join(format!("mock-trash-{id}")))?;
            Ok(())
        });
        if let Err(e) = moved {
            self.db()
                .execute("DELETE FROM archiving WHERE job=?", [id])?;
            return Err(e);
        }
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            tx.execute(
                "INSERT OR REPLACE INTO archived(job,at) VALUES(?,?)",
                params![id, now()],
            )?;
            tx.execute("DELETE FROM archiving WHERE job=?", [id])?;
            tx.commit()?;
        }
        self.log(
            "archived",
            &format!("Version {id} verified and moved to local trash"),
        );
        self.changed();
        Ok(json!({"archived":true}))
    }
}
