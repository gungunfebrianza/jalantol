use super::{transfer::Job, *};
use crate::files;
use std::{
    io::{BufWriter, Read},
    path::Path,
};

fn db_key(vault: &[u8; 32]) -> zeroize::Zeroizing<String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"jalantol/catalog/v1");
    hash.update(vault);
    zeroize::Zeroizing::new(format!("x'{}'", hex::encode(hash.finalize())))
}

/// Replaces `dest` with the staged file and makes both the data and the rename durable.
pub fn persist_durable(tmp: tempfile::NamedTempFile, dest: &Path) -> Result<()> {
    tmp.as_file().sync_all()?;
    tmp.persist(dest)?;
    #[cfg(unix)]
    if let Some(parent) = dest.parent() {
        fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

/// Read-only catalog connections. WAL lets them read a consistent snapshot while
/// the single writer keeps committing, so long reports never stall uploads.
pub struct Readers {
    path: PathBuf,
    key: zeroize::Zeroizing<String>,
    idle: Mutex<Vec<Connection>>,
}
pub struct Reader<'a> {
    pool: &'a Readers,
    db: Option<Connection>,
}
impl std::ops::Deref for Reader<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        self.db.as_ref().unwrap()
    }
}
impl Drop for Reader<'_> {
    fn drop(&mut self) {
        if let Some(db) = self.db.take() {
            let mut idle = self.pool.idle.lock().unwrap();
            if idle.len() < 4 && db.is_autocommit() {
                idle.push(db);
            }
        }
    }
}
impl Readers {
    pub fn new(dir: &Path, vault: &[u8; 32]) -> Self {
        Self {
            path: dir.join("catalog.jtdb"),
            key: db_key(vault),
            idle: Mutex::default(),
        }
    }
    /// A separate writable connection for `sqlcipher_export`: it reads a WAL
    /// snapshot like a reader, but may write the attached backup file.
    pub fn exporter(&self) -> Result<Connection> {
        let db = open_keyed(&self.path, &self.key)?;
        db.execute_batch("PRAGMA busy_timeout=10000;")?;
        Ok(db)
    }
    pub fn key(&self) -> &str {
        &self.key
    }
    pub fn get(&self) -> Result<Reader<'_>> {
        if let Some(db) = self.idle.lock().unwrap().pop() {
            return Ok(Reader {
                pool: self,
                db: Some(db),
            });
        }
        let db = open_keyed(&self.path, &self.key)?;
        db.execute_batch("PRAGMA query_only=1; PRAGMA busy_timeout=10000;")?;
        Ok(Reader {
            pool: self,
            db: Some(db),
        })
    }
}

fn open_keyed(path: &Path, key: &str) -> Result<Connection> {
    let db = Connection::open(path)?;
    let pragma =
        zeroize::Zeroizing::new(format!("PRAGMA key=\"{key}\"; PRAGMA temp_store=MEMORY;"));
    db.execute_batch(&pragma)?;
    let cipher: String = db
        .query_row("PRAGMA cipher_version", [], |r| r.get(0))
        .context("SQLCipher required")?;
    ensure!(!cipher.is_empty(), "SQLCipher unavailable");
    db.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    })
    .context("Cannot unlock the catalog. Check the original vault key.")?;
    Ok(db)
}

pub fn sealed_db(path: &Path, vault: &[u8; 32]) -> Result<Connection> {
    open_keyed(path, &db_key(vault))
}

/// Row counts of every ordinary table, used to prove a copy is complete.
fn table_counts(db: &Connection) -> Result<BTreeMap<String, i64>> {
    let names = db
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND sql NOT LIKE 'CREATE VIRTUAL%'")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    names
        .into_iter()
        .filter(|n| !n.starts_with("history_fts"))
        .map(|n| {
            let c = db.query_row(&format!("SELECT count(*) FROM \"{n}\""), [], |r| r.get(0))?;
            Ok((n, c))
        })
        .collect()
}

/// Runs SQLite's structural check and, for SQLCipher catalogs, the per-page HMAC check.
pub fn integrity(db: &Connection, full: bool) -> Result<()> {
    let quick: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    ensure!(quick == "ok", "catalog structure check failed: {quick}");
    if full {
        let mut q = db.prepare("PRAGMA cipher_integrity_check")?;
        let problems = q
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ensure!(
            problems.is_empty(),
            "catalog page authentication failed: {}",
            problems.into_iter().take(3).collect::<Vec<_>>().join("; ")
        );
        super::members::verify(db)?;
    }
    Ok(())
}

pub fn open(dir: &Path, vault: &[u8; 32]) -> Result<Connection> {
    let legacy = dir.join("catalog.sqlite3");
    let path = dir.join("catalog.jtdb");
    if legacy.try_exists()? && !path.try_exists()? {
        let tmp = files::stage(&path)?;
        // SQLCipher expects a path string; canonical Windows paths have an extended prefix.
        let dest = tmp.path().to_str().context("non-UTF8 catalog path")?;
        let old = Connection::open(&legacy)?;
        let check: String = old.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        ensure!(check == "ok", "legacy catalog is damaged: {check}");
        old.execute(
            "ATTACH DATABASE ? AS encrypted KEY ?",
            params![dest, db_key(vault).as_str()],
        )?;
        old.query_row("SELECT sqlcipher_export('encrypted')", [], |_| Ok(()))?;
        old.execute_batch("DETACH DATABASE encrypted")?;
        let migrated = sealed_db(tmp.path(), vault)?;
        integrity(&migrated, true)?;
        ensure!(
            table_counts(&old)? == table_counts(&migrated)?,
            "catalog migration incomplete"
        );
        drop(migrated);
        drop(old);
        files::commit(tmp, &path, None)?;
        // Keep the plaintext copy only under a name no agent will open again.
        for suffix in ["", "-wal", "-shm"] {
            let from = dir.join(format!("catalog.sqlite3{suffix}"));
            if from.try_exists()? {
                fs::rename(&from, dir.join(format!("catalog.sqlite3{suffix}.migrated")))?;
            }
        }
        eprintln!(
            "Catalog encrypted and verified. The old unencrypted copy is now catalog.sqlite3.migrated in {}. Delete it securely.",
            dir.display()
        );
    } else if legacy.try_exists()? {
        eprintln!(
            "Legacy unencrypted catalog retained. Secure the old catalog.sqlite3 and its sidecars after checking the migration."
        );
    }
    sealed_db(&path, vault)
}

pub fn space(dir: &Path, n: u64) -> Result<()> {
    let available = fs2::available_space(dir)?;
    ensure!(
        n <= available,
        "Not enough restore space. Need {n} bytes, {available} available"
    );
    Ok(())
}

/// "1 backup copy was", "3 backup copies were".
pub fn copies(n: u64) -> String {
    if n == 1 {
        "1 backup copy was".into()
    } else {
        format!("{n} backup copies were")
    }
}

/// Why a backup copy needs review: in the Drive Trash.
pub const TRASHED: &str = "Moved to the Drive Trash outside Jalantol";
/// Why a backup copy needs review: deleted, or no longer visible.
pub const DELETED: &str = "Deleted from Drive outside Jalantol";

impl Hub {
    pub fn cleanup(&self) -> Result<()> {
        let db = self.db();
        for e in fs::read_dir(&self.dir)? {
            let e = e?;
            if !e.file_type()?.is_file() {
                continue;
            }
            let name = e.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with(".plan-")
                && name.len() == 12
                && name[6..].bytes().all(|v| v.is_ascii_alphanumeric())
            {
                fs::remove_file(e.path())?;
                continue;
            }
            if let Some((remote,i))=name.strip_suffix(".part").and_then(|s|s.rsplit_once('-'))
                && google::valid_id(remote) && i.parse::<u64>().is_ok()
                && !db.query_row("SELECT EXISTS(SELECT 1 FROM jobs WHERE json_extract(data,'$.remote')=? AND state IN ('queued','uploading','review'))",[remote],|r|r.get::<_,bool>(0))?{
                    fs::remove_file(e.path())?;
                }
        }
        db.execute("DELETE FROM tickets WHERE day<date('now','-35 days')", [])?;
        Ok(())
    }

    fn invalidate(tx: &Connection, id: i64, reason: &str) -> Result<()> {
        tx.execute(
            "INSERT OR REPLACE INTO invalid VALUES(?,?)",
            params![id, reason],
        )?;
        Ok(())
    }
    pub fn changes_page(&self, page: &Value) -> Result<()> {
        let mut lost = (0u64, 0u64, Vec::<String>::new());
        let cursor = page["nextPageToken"]
            .as_str()
            .or(page["newStartPageToken"].as_str())
            .context("missing Drive change cursor")?;
        let mut db = self.db();
        let tx = db.transaction()?;
        for change in page["changes"].as_array().context("invalid change list")? {
            let Some(remote) = change["fileId"].as_str() else {
                continue;
            };
            let m = &change["file"];
            if change["removed"] == true
                || m["trashed"] == true
                || m["mimeType"] == "application/vnd.google-apps.folder"
            {
                self.google.forget_folders();
            }
            let found = tx
                .prepare_cached(
                    "SELECT id,data FROM jobs WHERE j_remote=? AND state IN ('done','restoring')",
                )?
                .query_map([remote], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            // Keep the local mirror of Drive metadata current, so scans can skip
            // one metadata request per file.
            if change["removed"] == true || !m.is_object() {
                tx.prepare_cached("DELETE FROM remote_state WHERE remote=?")?
                    .execute([remote])?;
            } else if !found.is_empty() {
                tx.prepare_cached("INSERT OR REPLACE INTO remote_state VALUES(?,?,?)")?
                    .execute(params![remote, m.to_string(), now()])?;
            }
            for (id, data) in found {
                let j: Job = serde_json::from_str(&data)?;
                // Jalantol moves its own objects to the Trash only after taking
                // them out of the catalog: a backup still listed here was
                // trashed or deleted by someone else, or by malware.
                let (trashed, removed) = (m["trashed"] == true, change["removed"] == true);
                if trashed || removed {
                    let known: Option<String> = tx
                        .query_row("SELECT reason FROM invalid WHERE job=?", [id], |r| r.get(0))
                        .optional()?;
                    let reason = if removed { DELETED } else { TRASHED };
                    if known.as_deref() != Some(reason) {
                        if removed {
                            lost.1 += 1;
                        } else {
                            lost.0 += 1;
                        }
                        if lost.2.len() < 3 {
                            lost.2.push(j.path.clone());
                        }
                    }
                    Self::invalidate(&tx, id, reason)?;
                } else if !j.same(m) {
                    Self::invalidate(&tx, id, "Drive copy missing, moved or changed")?;
                } else {
                    tx.execute("DELETE FROM invalid WHERE job=? AND NOT EXISTS(SELECT 1 FROM damage WHERE remote=?)",params![id,j.remote])?;
                }
            }
        }
        tx.execute("INSERT OR REPLACE INTO meta VALUES ('cursor',?)", [cursor])?;
        tx.commit()?;
        drop(db);
        let (trashed, deleted, examples) = lost;
        if trashed > 0 {
            self.log("trash", &format!(
                "{} moved to the Drive Trash outside Jalantol (e.g. {}). Restore {} from the Trash in Google Drive within 30 days; until then Recovery lists {} as needing review",
                copies(trashed),
                examples.join(", "),
                if trashed == 1 { "it" } else { "them" },
                if trashed == 1 { "it" } else { "them" },
            ));
        }
        if deleted > 0 {
            self.log("trash", &format!(
                "{} deleted from Drive or no longer visible to Jalantol (e.g. {}). Check Drive and the account's connected apps",
                copies(deleted),
                examples.join(", ")
            ));
        }
        Ok(())
    }
    pub fn reconcile(&self) -> Result<()> {
        let _g = self
            .runtime
            .recheck
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Drive check already running"))?;
        let account = self.google.account()?;
        ensure!(
            account["user"]["permissionId"] == self.identify(),
            "Google account changed. Reconnect the original account"
        );
        *self.account.lock().unwrap() = account;
        self.sample_quota()?;
        let mut cursor = match self.config("cursor")? {
            Some(s) => s,
            None => {
                let s = self.google.cursor()?;
                self.set("cursor", &s)?;
                s
            }
        };
        loop {
            let page = self.google.changes(&cursor)?;
            self.changes_page(&page)?;
            let Some(next) = page["nextPageToken"].as_str() else {
                break;
            };
            ensure!(next != cursor, "Drive cursor stalled");
            cursor = next.to_owned();
        }
        self.set("health", "")?;
        self.set("last_check", &now().to_string())?;
        self.changed();
        Ok(())
    }
    pub fn audit(&self) -> Result<()> {
        let _g = self
            .runtime
            .audit
            .try_lock()
            .map_err(|_| anyhow::anyhow!("check already running"))?;
        let (mut id, mut bad, mut checked) = (0i64, 0, 0);
        let end: i64 = self
            .db()
            .query_row("SELECT coalesce(max(id),0) FROM jobs", [], |r| r.get(0))?;
        loop {
            let row=self.db().query_row("SELECT id,data FROM jobs WHERE state IN ('done','restoring') AND id>? AND id<=? ORDER BY id LIMIT 1",params![id,end],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?;
            let Some((next, data)) = row else { break };
            // Do not keep the database locked while contacting Drive.
            id = next;
            let j: Job = serde_json::from_str(&data)?;
            checked += 1;
            let meta = self.google.meta(&j.remote)?;
            if meta.as_ref().is_some_and(|m| j.same(m)) {
                self.db().execute("DELETE FROM invalid WHERE job=? AND NOT EXISTS(SELECT 1 FROM damage WHERE remote=?)",params![id,j.remote])?;
            } else {
                bad += 1;
                let reason = match &meta {
                    None => DELETED,
                    Some(m) if m["trashed"] == true => TRASHED,
                    Some(_) => "Drive metadata check failed",
                };
                Self::invalidate(&self.db(), id, reason)?;
            }
        }
        self.set(
            "audit_report",
            &format!("{checked} versions checked · {bad} issues"),
        )?;
        self.set("audit_at", &now().to_string())?;
        self.log(
            "audit",
            &format!("{checked} versions checked · {bad} issues"),
        );
        Ok(())
    }
    pub fn version(&self, id: i64) -> Result<Job> {
        let data:String=self.db().query_row("SELECT data FROM jobs WHERE id=? AND state='done' AND id NOT IN (SELECT job FROM invalid)",[id],|r|r.get(0)).context("version unavailable or already being restored")?;
        let mut j: Job = serde_json::from_str(&data)?;
        j.session.clear();
        Ok(j)
    }
    pub fn snapshot_manifest(&self, snap: i64, after: i64) -> Result<Value> {
        let db = self.db();
        ensure!(
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM ready_snapshots WHERE id=?)",
                [snap],
                |r| r.get::<_, bool>(0)
            )?,
            "Snapshot has missing, incomplete or busy files"
        );
        let (n, total, issues): (u64, u64, u64) = if after == 0 {
            db.query_row("SELECT count(*),coalesce(sum(json_extract(data,'$.size')),0),coalesce(sum(state!='done' OR job IN (SELECT job FROM invalid)),0) FROM members JOIN jobs ON jobs.id=job WHERE snap=?",[snap],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?
        } else {
            (1, 0, 0)
        };
        ensure!(
            n > 0 && issues == 0,
            "Snapshot has missing, incomplete or busy files"
        );
        let mut stmt=db.prepare("SELECT job,data,state,job IN (SELECT job FROM invalid) FROM members JOIN jobs ON jobs.id=job WHERE snap=? AND job>? ORDER BY job LIMIT 100")?;
        let mut rows = stmt.query(params![snap, after])?;
        let mut jobs = vec![];
        while let Some(r) = rows.next()? {
            ensure!(
                r.get::<_, String>(2)? == "done" && !r.get::<_, bool>(3)?,
                "Snapshot changed during restore"
            );
            let mut j: Job = serde_json::from_str(&r.get::<_, String>(1)?)?;
            j.session.clear();
            jobs.push(json!({"id":r.get::<_,i64>(0)?,"job":j}));
        }
        if after > 0 {
            return Ok(json!({"jobs":jobs}));
        }
        let root: Option<String> =
            db.query_row("SELECT root FROM snapshots WHERE id=?", [snap], |r| {
                r.get(0)
            })?;
        Ok(json!({"count":n,"total":total,"root":root,"jobs":jobs}))
    }
    pub fn diff(&self, a: i64, b: i64) -> Result<Value> {
        let db = self.db();
        let mut stmt=db.prepare("WITH versions AS (SELECT snap,json_extract(data,'$.path') path,json_extract(data,'$.hash') hash FROM members JOIN jobs ON jobs.id=job WHERE snap IN (?1,?2)) SELECT path,CASE WHEN min(snap)=max(snap) THEN CASE WHEN min(snap)=?1 THEN 'Removed' ELSE 'Added' END ELSE 'Changed' END FROM versions GROUP BY path HAVING count(*)=1 OR min(hash)<>max(hash) ORDER BY path LIMIT 501")?;
        ensure!(
            db.query_row(
                "SELECT count(*) FROM ready_snapshots WHERE id IN (?,?)",
                [a, b],
                |r| r.get::<_, i64>(0)
            )? == 2,
            "Choose two complete snapshots"
        );
        ensure!(a != b, "Choose two different snapshots");
        Ok(json!(
            stmt.query_map(params![a, b], |r| Ok(
                json!({"path":r.get::<_,String>(0)?,"change":r.get::<_,String>(1)?})
            ))?
            .collect::<rusqlite::Result<Vec<_>>>()?
        ))
    }
    pub fn kit(&self, key: &[u8; 32]) -> Result<PathBuf> {
        let tag = hex::encode(auth::random::<16>()?);
        // A readable local date to the second, and a counter for a second
        // export within the same second.
        let stamp = chrono::Local::now().format("%Y-%m-%d-%H%M%S").to_string();
        let out = (1..)
            .map(|n| {
                self.restore.join(if n == 1 {
                    format!("jalantol-{}-{stamp}.jtkit", self.device)
                } else {
                    format!("jalantol-{}-{stamp}-{n}.jtkit", self.device)
                })
            })
            .find(|p| !p.exists())
            .context("no kit name left")?;
        let mut tmp = files::stage(&out)?;
        let newest: i64;
        tmp.write_all(b"JTK1")?;
        tmp.write_all(tag.as_bytes())?;
        {
            let mut buf = BufWriter::new(&mut tmp);
            let mut i = 0u64;
            let mut record = |value: Value| -> Result<()> {
                let data =
                    auth::seal(key, &serde_json::to_vec(&value)?, &format!("kit/{tag}/{i}"))?;
                ensure!(data.len() <= 1048576, "record too large");
                buf.write_all(&(data.len() as u32).to_be_bytes())?;
                buf.write_all(&data)?;
                i += 1;
                Ok(())
            };
            record(json!({"format":1,"device":self.device,"at":now(),"account":self.identify()}))?;
            // One read snapshot for the whole export, so uploads go on meanwhile
            // and every job, member and root it lists agree. It opens while the
            // pin transaction holds the write lock, after the pins and before the
            // commit: it sees exactly the jobs the pins were taken from, so every
            // listed object is pinned. Dropping the transaction ends the snapshot.
            let reader = self.reader()?;
            let snapshot;
            {
                let mut db = self.db();
                let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                // Pins are leases held by the newest two kits. Older kits, and pins
                // from before leases existed, release their objects to retention.
                let previous = tx
                    .query_row("SELECT v FROM meta WHERE k='kit_last'", [], |r| {
                        r.get::<_, String>(0)
                    })
                    .optional()?
                    .unwrap_or_default();
                tx.execute("INSERT INTO pinned SELECT j_remote,?,NULL FROM jobs WHERE state IN ('done','restoring') AND j_remote!='' ON CONFLICT(remote) DO UPDATE SET kit=excluded.kit,expires=NULL",[&tag])?;
                tx.execute(
                    "DELETE FROM pinned WHERE kit IS NOT NULL AND kit NOT IN (?,?)",
                    params![tag, previous],
                )?;
                tx.execute("INSERT OR REPLACE INTO meta VALUES('kit_last',?)", [&tag])?;
                snapshot = reader.unchecked_transaction()?;
                snapshot.query_row("SELECT count(*) FROM meta", [], |_| Ok(()))?;
                tx.commit()?;
            }
            let db = &snapshot;
            newest = db.query_row("SELECT coalesce(max(id),0) FROM ready_snapshots", [], |r| {
                r.get::<_, i64>(0)
            })?;
            let mut stmt=db.prepare("SELECT id,data,finished,id IN(SELECT job FROM invalid) FROM jobs WHERE state IN ('done','restoring') ORDER BY id")?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let mut job: Job = serde_json::from_str(&r.get::<_, String>(1)?)?;
                job.session.clear();
                record(
                    json!({"id":r.get::<_,i64>(0)?,"job":job,"at":r.get::<_,i64>(2)?,"invalid":r.get::<_,bool>(3)?}),
                )?;
            }
            let mut stmt=db.prepare("SELECT snap,job,at,source,dest FROM members JOIN ready_snapshots snapshots ON snapshots.id=snap JOIN jobs ON jobs.id=job ORDER BY snap,job")?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                record(
                    json!({"snap":r.get::<_,i64>(0)?,"job_id":r.get::<_,i64>(1)?,"at":r.get::<_,i64>(2)?,"source":r.get::<_,String>(3)?,"dest":r.get::<_,String>(4)?}),
                )?;
            }
            // Each snapshot's membership root, so a restore can check the member
            // list above against what was sealed.
            let mut stmt = db.prepare(
                "SELECT id,root FROM ready_snapshots WHERE root IS NOT NULL ORDER BY id",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                record(json!({"snapshot":r.get::<_,i64>(0)?,"root":r.get::<_,String>(1)?}))?;
            }
            record(json!({"end":true}))?;
            buf.flush()?;
        }
        files::commit(tmp, &out, None)?;
        // What the dashboard needs to say how fresh the newest kit is.
        self.set(
            "kit",
            &json!({"at":now(),"snapshot":newest,"file":out.file_name().map(|n| n.to_string_lossy())})
                .to_string(),
        )?;
        self.log(
            "recovery",
            "Encrypted catalog exported to the restore directory",
        );
        Ok(out)
    }
}

impl Hub {
    /// A recovery kit this device exported, by file name, for download.
    pub fn kit_file(&self, name: &str) -> Result<(String, fs::File, u64)> {
        ensure!(
            name.starts_with("jalantol-")
                && name.ends_with(".jtkit")
                && name.len() <= 200
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
            "invalid recovery kit name"
        );
        let path = self.restore.join(name);
        let meta = fs::symlink_metadata(&path).context("recovery kit not found on this device")?;
        ensure!(meta.is_file(), "recovery kit not found on this device");
        let file = fs::File::open(&path)?;
        let size = file.metadata()?.len();
        Ok((name.to_owned(), file, size))
    }
}

fn read_kit(
    input: &Path,
    key: &[u8; 32],
    mut visit: impl FnMut(Value) -> Result<()>,
) -> Result<()> {
    let mut f = std::io::BufReader::new(fs::File::open(input)?);
    let mut header = [0; 36];
    f.read_exact(&mut header)?;
    ensure!(&header[..4] == b"JTK1", "invalid recovery kit");
    let tag = std::str::from_utf8(&header[4..])?;
    for i in 0u64.. {
        let mut len = [0; 4];
        f.read_exact(&mut len)?;
        let n = u32::from_be_bytes(len);
        ensure!((40..=1048576).contains(&n), "invalid record length");
        let mut data = vec![0; n as usize];
        f.read_exact(&mut data)?;
        let plain = auth::unseal(key, &data, &format!("kit/{tag}/{i}"))?;
        let record: Value = serde_json::from_slice(&plain)?;
        if record["end"] == true {
            ensure!(f.read(&mut [0])? == 0, "trailing data");
            break;
        }
        visit(record)?;
    }
    Ok(())
}
pub fn unpack(input: &Path, output: &Path, key: &[u8; 32]) -> Result<()> {
    let mut tmp = files::stage(output)?;
    read_kit(input, key, |v| {
        serde_json::to_writer(&mut tmp, &v)?;
        tmp.write_all(b"\n")?;
        Ok(())
    })?;
    files::commit(tmp, output, None)
}
/// What `drive restore-kit` restores: a snapshot, one path (newest, or in that
/// snapshot), or one version.
pub struct Selection {
    pub snapshot: Option<i64>,
    pub path: Option<String>,
    pub version: Option<i64>,
}

/// Snapshots, sizes and dates in a kit, without writing its catalog anywhere.
pub fn kit_summary(input: &Path, key: &[u8; 32]) -> Result<Value> {
    let mut header = Value::Null;
    let mut sizes = BTreeMap::new();
    let mut versions = 0u64;
    let mut flagged = 0u64;
    let mut snaps: BTreeMap<i64, (i64, String, String, u64, u64)> = BTreeMap::new();
    read_kit(input, key, |r| {
        if r["format"] == 1 {
            header = r;
        } else if r["job"].is_object() {
            versions += 1;
            if r["invalid"] == true {
                flagged += 1;
            }
            sizes.insert(
                r["id"].as_i64().context("missing job id")?,
                r["job"]["size"].as_u64().unwrap_or(0),
            );
        } else if let Some(snap) = r["snap"].as_i64() {
            // Jobs come before members in a kit, so each size is known here.
            let size = r["job_id"].as_i64().and_then(|id| sizes.get(&id)).copied();
            let e = snaps.entry(snap).or_insert((
                r["at"].as_i64().unwrap_or(0),
                r["dest"].as_str().unwrap_or_default().to_owned(),
                r["source"].as_str().unwrap_or_default().to_owned(),
                0,
                0,
            ));
            e.3 += 1;
            e.4 += size.unwrap_or(0);
        }
        Ok(())
    })?;
    let snapshots: Vec<Value> = snaps
        .into_iter()
        .rev()
        .map(|(id, (at, dest, source, files, bytes))| {
            json!({"snapshot":id,"at":at,"dest":dest,"source":source,"files":files,"bytes":bytes})
        })
        .collect();
    Ok(
        json!({"device":header["device"],"exported":header["at"],"versions":versions,
        "flagged":flagged,"snapshots":snapshots}),
    )
}

/// `kit_summary` as a table for a terminal.
pub fn summary_table(v: &Value) -> String {
    let date = |t: &Value| {
        t.as_i64()
            .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
            .map(|d| {
                d.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_else(|| "unknown".into())
    };
    let mut out = format!(
        "Recovery kit for {}, exported {}\n{} versions ({} flagged)\n\n{:>8}  {:<16}  {:<14}  {:>6}  {:>10}\n",
        v["device"].as_str().unwrap_or("?"),
        date(&v["exported"]),
        v["versions"].as_u64().unwrap_or(0),
        v["flagged"].as_u64().unwrap_or(0),
        "Snapshot",
        "Taken",
        "Destination",
        "Files",
        "Size"
    );
    for s in v["snapshots"].as_array().into_iter().flatten() {
        let folder = match s["source"].as_str().unwrap_or_default() {
            "" => s["dest"].as_str().unwrap_or_default().to_owned(),
            src => format!("{}/{src}", s["dest"].as_str().unwrap_or_default()),
        };
        out.push_str(&format!(
            "{:>8}  {:<16}  {:<14}  {:>6}  {:>10}\n",
            s["snapshot"].as_i64().unwrap_or(0),
            date(&s["at"]),
            folder,
            s["files"].as_u64().unwrap_or(0),
            crate::client::size(s["bytes"].as_u64().unwrap_or(0))
        ));
    }
    if v["snapshots"].as_array().is_none_or(|a| a.is_empty()) {
        out.push_str("No snapshots in this kit.\n");
    }
    out
}

pub fn restore_kit(
    input: &Path,
    output: &Path,
    key: &[u8; 32],
    backup: Option<&[u8; 32]>,
    google: &google::Google,
    pick: Selection,
) -> Result<()> {
    let Selection {
        snapshot,
        path,
        version,
    } = pick;
    ensure!(!output.try_exists()?, "choose a new output folder");
    ensure!(
        version.is_some() != (snapshot.is_some() || path.is_some()),
        "select one version, one snapshot or one path"
    );
    if let Some(p) = &path {
        files::validate(p)?;
    }
    let file = tempfile::NamedTempFile::new()?;
    let mut db = sealed_db(file.path(), &auth::random()?)?;
    let tx = db.transaction()?;
    tx.execute_batch("CREATE TABLE copies(id INTEGER PRIMARY KEY,data TEXT);CREATE TABLE selected(id INTEGER PRIMARY KEY);")?;
    let mut account = None;
    let mut sealed_root = None;
    read_kit(input, key, |r| {
        if r["format"] == 1 {
            account = r["account"].as_str().map(String::from);
        }
        if snapshot.is_some() && r["snapshot"].as_i64() == snapshot {
            sealed_root = r["root"].as_str().map(String::from);
        }
        if r["job"].is_object() && r["invalid"] != true {
            let id = r["id"].as_i64().context("missing job id")?;
            if version.is_none() || version == Some(id) {
                tx.prepare_cached("INSERT INTO copies VALUES(?,?)")?
                    .execute(params![id, r["job"].to_string()])?;
            }
        }
        if snapshot.is_some() && r["snap"].as_i64() == snapshot {
            tx.prepare_cached("INSERT INTO selected VALUES(?)")?
                .execute([r["job_id"].as_i64().context("missing member")?])?;
        }
        Ok(())
    })?;
    if let Some(id) = version {
        tx.execute("INSERT INTO selected VALUES(?)", [id])?;
    }
    if let (Some(p), None) = (&path, snapshot) {
        // The newest good version of that path.
        tx.execute(
            "INSERT INTO selected SELECT max(id) FROM copies WHERE json_extract(data,'$.path')=? HAVING count(*)>0",
            [p],
        )?;
    }
    tx.commit()?;
    let (n, missing): (u64, u64) = db.query_row(
        "SELECT count(*),count(*)-count(data) FROM selected LEFT JOIN copies USING(id)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    ensure!(
        n > 0 && missing == 0,
        "selection missing or incomplete in this recovery kit"
    );
    // Kits from before membership roots carry none; newer ones must match.
    // The whole snapshot is checked even when only one of its files is wanted.
    if let Some(root) = sealed_root {
        let members = db
            .prepare("SELECT id,json_extract(data,'$.path') FROM selected JOIN copies USING(id)")?
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ensure!(
            super::members::root_of(members.iter().map(|(id, p)| (*id, p.as_str()))) == root,
            "this recovery kit's file list does not match the snapshot it was sealed with"
        );
    }
    if let (Some(p), Some(snap)) = (&path, snapshot) {
        db.execute(
            "DELETE FROM selected WHERE id NOT IN (SELECT id FROM copies WHERE json_extract(data,'$.path')=?)",
            [p],
        )?;
        ensure!(
            db.query_row("SELECT count(*) FROM selected", [], |r| r.get::<_, u64>(0))? > 0,
            "{p} is not in snapshot {snap}"
        );
    }
    let (n, total): (u64, u64) = db.query_row(
        "SELECT count(*),coalesce(sum(json_extract(data,'$.size')),0) FROM selected JOIN copies USING(id)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    ensure!(
        google.account()?["user"]["permissionId"] == account.context("no account id")?,
        "sign into the original Google account"
    );
    let mut stmt = db.prepare("SELECT data FROM selected JOIN copies USING(id) ORDER BY id")?;
    let mut rows = stmt.query([])?;
    fs::create_dir(output)?;
    let root = output.canonicalize()?;
    space(&root, total)?;
    // A progress line on stderr every few seconds: the desktop app shows it.
    let (mut done, mut bytes, mut shown) = (0u64, 0u64, std::time::Instant::now());
    while let Some(r) = rows.next()? {
        let j: Job = serde_json::from_str(&r.get::<_, String>(0)?)?;
        let path = files::resolve(&root, &j.path)?;
        let mut tmp = files::stage(&path)?;
        ensure!(
            tmp.path().canonicalize()?.starts_with(&root),
            "unsafe restore folder"
        );
        j.download(google, backup, &mut tmp)?;
        files::resolve(&root, &j.path)?;
        files::commit(tmp, &path, None)?;
        done += 1;
        bytes += j.size;
        if shown.elapsed() >= std::time::Duration::from_secs(2) || done == n {
            shown = std::time::Instant::now();
            eprintln!(
                "Restored {done} of {n} files ({} of {})",
                crate::client::size(bytes),
                crate::client::size(total)
            );
        }
    }
    println!("Restored and verified {n} files");
    Ok(())
}
pub fn bundle(source: &Path, output: &Path, max_kib: u64) -> Result<()> {
    let root = source.canonicalize()?;
    ensure!(
        root.is_dir() && (1..=65536).contains(&max_kib),
        "invalid source or small-file threshold"
    );
    let mut tmp = files::stage(output)?;
    ensure!(
        !tmp.path().canonicalize()?.starts_with(&root),
        "choose an output outside the input tree"
    );
    let mut builder = tar::Builder::new(&mut tmp);
    let mut n = 0;
    let mut dirs = vec![String::new()];
    while let Some(dir) = dirs.pop() {
        for entry in files::list(&root, &dir, false, false)?.entries {
            if queue::ignored(&entry.path) {
                continue;
            }
            if entry.dir {
                dirs.push(entry.path);
                continue;
            }
            if entry.size > max_kib * 1024 {
                continue;
            }
            let mut f = scan::open_checked(&root, &entry.path)?;
            let before = f.metadata()?;
            builder.append_file(&entry.path, &mut f)?;
            ensure!(
                queue::modified(&before) == queue::modified(&f.metadata()?),
                "source changed during bundling"
            );
            n += 1;
        }
    }
    ensure!(n > 0, "no matching files");
    builder.finish()?;
    drop(builder);
    files::commit(tmp, output, None)?;
    println!("Bundled {n} small files");
    Ok(())
}
