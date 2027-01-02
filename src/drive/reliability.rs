//! Recovery checks and reference-safe local maintenance. Remote trash is always reviewed.
use super::{transfer::Job, *};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
const MIB: u64 = 1024 * 1024;

/// Recursively removes empty subdirectories and `dir` itself if empty.
/// Never deletes files and silently ignores non-empty dirs or permission errors.
fn remove_empty_tree(dir: &std::path::Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            remove_empty_tree(&e.path());
        }
    }
    let _ = fs::remove_dir(dir);
}

pub(super) struct Review {
    token: String,
    when: Instant,
    plan: Value,
    kind: String,
}
impl Hub {
    pub(super) fn catalog_tag(&self) -> Result<String> {
        if let Some(id) = self.config("catalog_tag")? {
            return Ok(id);
        }
        self.db().execute(
            "INSERT OR IGNORE INTO meta VALUES('catalog_tag',?)",
            [hex::encode(auth::random::<24>()?)],
        )?;
        self.config("catalog_tag")?
            .context("Missing catalog identity")
    }
    pub(super) fn budgets(&self, p: &Prefs) -> Result<()> {
        ensure!(
            (128..=65536).contains(&p.temp_mb)
                && (8..=4096).contains(&p.metadata_mb)
                && (128..=1048576).contains(&p.catalog_mb)
                && (1..=1024).contains(&p.log_mb)
                && (1..=720).contains(&p.stale_hours)
                && (1..=1440).contains(&p.idle_minutes)
                && p.scrub_files <= 1000
                && [p.keep_daily, p.keep_weekly, p.keep_monthly, p.keep_versions]
                    .iter()
                    .all(|n| (1..=3650).contains(n)),
            "Invalid resource or retention limit"
        );
        let db = self.db();
        let page: u64 = db
            .query_row("PRAGMA cipher_page_size", [], |r| r.get::<_, String>(0))?
            .parse()?;
        ensure!(page > 0, "Invalid SQLCipher page size");
        let pages: u64 = db.query_row("PRAGMA page_count", [], |r| r.get(0))?;
        let max_pages = (p.catalog_mb * MIB / page).max(pages);
        db.execute_batch(&format!(
            "PRAGMA cache_size=-{};PRAGMA journal_size_limit={};PRAGMA max_page_count={};",
            p.metadata_mb * 512,
            p.log_mb * MIB,
            max_pages
        ))?;
        self.readers
            .set_cache_kb(-((p.metadata_mb as i64) * 64).max(2048));
        self.runtime
            .idle
            .store(p.idle_minutes * 60, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
    /// Bytes of temporary files in the data directory. Measured at most every
    /// few seconds; writers adjust the cached figure in between.
    pub(super) fn temp_usage(&self) -> Result<u64> {
        let mut cache = self.runtime.temp.lock().unwrap();
        if let Some((at, n)) = *cache
            && at.elapsed() < Duration::from_secs(5)
        {
            return Ok(n);
        }
        let n = self.measure_temp()?;
        *cache = Some((Instant::now(), n));
        Ok(n)
    }
    pub(super) fn temp_added(&self, n: u64) {
        if let Some((_, used)) = self.runtime.temp.lock().unwrap().as_mut() {
            *used += n;
        }
    }
    /// Forces the next `temp_usage` to measure again after files were removed.
    pub(super) fn temp_changed(&self) {
        *self.runtime.temp.lock().unwrap() = None;
    }
    fn measure_temp(&self) -> Result<u64> {
        let mut size = 0;
        for e in fs::read_dir(&self.dir)? {
            let e = e?;
            let name = e.file_name();
            let name = name.to_string_lossy();
            if e.file_type()?.is_file()
                && (name.ends_with(".part")
                    || name.starts_with(".plan-")
                    || name.starts_with(".jalantol-"))
            {
                size += e.metadata()?.len()
            }
        }
        Ok(size)
    }
    pub(super) fn collect(&self, p: &Prefs) -> Result<usize> {
        // Temporary files belong to a running scan. Skip them, but still compact the
        // catalog, so a long scan never postpones scrub and repair indefinitely.
        let Ok(_scan) = self.scanning.try_lock() else {
            self.compact(p)?;
            return Ok(0);
        };
        let mut preview = self.preview.lock().unwrap();
        if preview
            .as_ref()
            .is_some_and(|v| v.created.elapsed().as_secs() >= 1800)
        {
            preview.take();
        }
        let _frames = self.runtime.frame_lock.lock().unwrap();
        let mut removed = 0;
        for e in fs::read_dir(&self.dir)? {
            let e = e?;
            if !e.file_type()?.is_file()
                || e.metadata()?
                    .modified()?
                    .elapsed()
                    .unwrap_or_default()
                    .as_secs()
                    < p.stale_hours * 3600
            {
                continue;
            }
            let name = e.file_name();
            let Some(name) = name.to_str() else { continue };
            let tmp = |prefix: &str| {
                let base = name
                    .strip_suffix("-wal")
                    .or_else(|| name.strip_suffix("-shm"))
                    .or_else(|| name.strip_suffix("-journal"))
                    .unwrap_or(name);
                base.strip_prefix(prefix).is_some_and(|tail| {
                    tail.len() == 6 && tail.bytes().all(|b| b.is_ascii_alphanumeric())
                })
            };
            let orphan = if let Some((remote, i)) =
                name.strip_suffix(".part").and_then(|s| s.rsplit_once('-'))
            {
                google::valid_id(remote)&&i.parse::<u64>().is_ok()&&!self.db().query_row("SELECT EXISTS(SELECT 1 FROM jobs WHERE j_remote=? AND state IN ('queued','uploading','review'))",[remote],|r|r.get::<_,bool>(0))?
            } else {
                (tmp(".plan-") && preview.is_none()) || tmp(".jalantol-") || tmp(".tmp")
            };
            if orphan {
                fs::remove_file(e.path())?;
                removed += 1;
            }
        }
        drop(preview);
        drop(_frames);
        // Sweep orphaned `.tmp*` files left by interrupted Baper receipt writes.
        if let Ok(entries) = fs::read_dir(self.dir.join("baper")) {
            for e in entries.flatten() {
                let Ok(meta) = e.metadata() else { continue };
                if !meta.is_file()
                    || meta
                        .modified()
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .unwrap_or_default()
                        .as_secs()
                        < p.stale_hours * 3600
                {
                    continue;
                }
                if e.file_name().to_str().is_some_and(|n| {
                    n.strip_prefix(".tmp").is_some_and(|tail| {
                        tail.len() == 6 && tail.bytes().all(|b| b.is_ascii_alphanumeric())
                    })
                }) && fs::remove_file(e.path()).is_ok()
                {
                    removed += 1;
                }
            }
        }
        // Sweep orphaned `.jalantol-*` staging files in `self.restore` and inside
        // `restore-*` subdirectories (plus empty stale `restore-test-*` canary trees).
        let stale_secs = p.stale_hours * 3600;
        let is_stale_tmp = |meta: &fs::Metadata, name: &std::ffi::OsStr| -> bool {
            meta.is_file()
                && meta
                    .modified()
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .unwrap_or_default()
                    .as_secs()
                    >= stale_secs
                && name.to_str().is_some_and(|n| {
                    let base = n
                        .strip_suffix("-wal")
                        .or_else(|| n.strip_suffix("-shm"))
                        .or_else(|| n.strip_suffix("-journal"))
                        .unwrap_or(n);
                    base.strip_prefix(".jalantol-kit-")
                        .or_else(|| n.strip_prefix(".jalantol-"))
                        .is_some_and(|tail| {
                            tail.len() == 6 && tail.bytes().all(|b| b.is_ascii_alphanumeric())
                        })
                })
        };
        let mut dirs_to_walk = vec![self.restore.clone()];
        let mut stale_canaries = Vec::new();
        let mut depth_guard = 0usize;
        while let Some(dir) = dirs_to_walk.pop() {
            depth_guard += 1;
            if depth_guard > 4096 {
                break;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for e in entries.flatten() {
                let path = e.path();
                // Use symlink_metadata so symlinks inside restore are never followed.
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_dir() {
                    let is_root = dir == self.restore;
                    let name = e.file_name();
                    let name_str = name.to_str().unwrap_or("");
                    if !is_root || name_str.starts_with("restore-") {
                        dirs_to_walk.push(path.clone());
                    }
                    if is_root
                        && name_str.starts_with("restore-test-")
                        && meta
                            .modified()
                            .ok()
                            .and_then(|t| t.elapsed().ok())
                            .unwrap_or_default()
                            .as_secs()
                            >= stale_secs
                    {
                        stale_canaries.push(path);
                    }
                } else if is_stale_tmp(&meta, &e.file_name()) && fs::remove_file(&path).is_ok() {
                    removed += 1;
                }
            }
        }
        // Remove emptied stale canary trees after sweeping any stale temp files inside them.
        for canary in stale_canaries {
            remove_empty_tree(&canary);
        }
        self.temp_changed();
        self.compact(p)?;
        Ok(removed)
    }
    fn compact(&self, p: &Prefs) -> Result<()> {
        let mut db = self.db();
        // Reclaim superseded unpublished scans and abandoned cancellations without touching resumable data.
        db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS discard_scans(id INTEGER PRIMARY KEY); DELETE FROM discard_scans;")?;
        db.execute("INSERT INTO discard_scans SELECT id FROM snapshots s WHERE at<? AND source NOT GLOB 'Baper-*'
          AND id NOT IN (SELECT id FROM ready_snapshots)
          AND EXISTS(SELECT 1 FROM ready_snapshots n WHERE n.source=s.source AND n.dest=s.dest AND n.id>s.id)
          AND (id IN(SELECT snap FROM unfinished) OR EXISTS(SELECT 1 FROM members JOIN jobs ON jobs.id=job WHERE snap=s.id AND state='cancelled'))
          AND NOT EXISTS(SELECT 1 FROM members JOIN jobs ON jobs.id=job WHERE snap=s.id AND state IN ('review','uploading','queued')) LIMIT 100",
          [now()-(p.stale_hours*3600) as i64])?;
        let tx = db.transaction()?;
        let discard = tx
            .prepare("SELECT id FROM discard_scans")?
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for snap in discard {
            members::drop_snapshot(&tx, snap)?;
        }
        tx.execute_batch("
          DELETE FROM unfinished WHERE snap IN discard_scans;
          DELETE FROM snap_summary WHERE snap IN discard_scans; DELETE FROM snapshots WHERE id IN discard_scans;
          DELETE FROM jobs WHERE state='cancelled' AND id<(SELECT max(id) FROM jobs)
             AND id NOT IN (SELECT job FROM members) AND id NOT IN(SELECT replacement FROM repairs)
             AND (j_remote='' OR j_remote NOT IN (SELECT remote FROM live_pins));
          DELETE FROM managed WHERE remote NOT IN (SELECT j_remote FROM jobs WHERE j_remote!='')
            AND remote NOT IN (SELECT j_marker FROM jobs WHERE j_marker!='')
            AND remote NOT IN (SELECT remote FROM retired);
          DELETE FROM pinned WHERE expires IS NOT NULL AND expires<CAST(strftime('%s','now') AS INTEGER);
          DELETE FROM hash_cache WHERE checked<CAST(strftime('%s','now') AS INTEGER)-90*86400;
          DELETE FROM remote_state WHERE remote NOT IN (SELECT j_remote FROM jobs WHERE j_remote!='') AND remote NOT IN (SELECT remote FROM retired);
          DELETE FROM meta WHERE k LIKE 'guard_allow:%' AND CAST(v AS INTEGER)<CAST(strftime('%s','now') AS INTEGER)-3600;
          ")?;
        let stale_seen: Vec<String> = {
            let cutoff_day = now() - 86_400;
            let cutoff_week = now() - 7 * 86_400;
            let mut q = tx.prepare("SELECT k,v FROM meta WHERE k LIKE 'guard_seen:%'")?;
            q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .filter_map(Result::ok)
                .filter(|(_, raw)| {
                    let Ok(v) = serde_json::from_str::<Value>(raw) else {
                        return true;
                    };
                    let any_changed = v["changed"].as_object().is_some_and(|m| {
                        m.values()
                            .any(|t| t.as_i64().is_some_and(|x| x > cutoff_day))
                    });
                    let any_typed = v["typed"].as_object().is_some_and(|m| {
                        m.values()
                            .any(|t| t.as_i64().is_some_and(|x| x > cutoff_week))
                    });
                    let any_notes = v["notes"].as_object().is_some_and(|m| {
                        m.values().any(|folders| {
                            folders.as_object().is_some_and(|f| {
                                f.values()
                                    .any(|t| t.as_i64().is_some_and(|x| x > cutoff_day))
                            })
                        })
                    });
                    !(any_changed || any_typed || any_notes)
                })
                .map(|(k, _)| k)
                .collect()
        };
        for k in stale_seen {
            tx.execute("DELETE FROM meta WHERE k=?", [k])?;
        }
        members::collect(&tx)?;
        tx.commit()?;
        db.execute("DELETE FROM events WHERE id IN (SELECT id FROM (SELECT id,sum(length(CAST(detail AS BLOB))+length(op)+64) OVER(ORDER BY id DESC) AS used FROM events) WHERE used>?)",[p.log_mb*MIB])?;
        db.execute_batch("DELETE FROM outbox WHERE at<CAST(strftime('%s','now') AS INTEGER)-30*86400; DELETE FROM tickets WHERE day<date('now','-35 days'); DELETE FROM ledger WHERE day<date('now','-365 days'); DELETE FROM usage WHERE day<date('now','-365 days'); DELETE FROM quota WHERE day<date('now','-365 days'); PRAGMA incremental_vacuum(200); PRAGMA wal_checkpoint(TRUNCATE);")?;
        let _ = db.execute_batch("INSERT INTO history_fts(history_fts) VALUES('optimize');");
        Ok(())
    }
    /// Full catalog check: structure plus SQLCipher's per-page authentication.
    /// Destructive maintenance refuses to run until the latest check passed.
    pub(super) fn full_check_running(&self) -> bool {
        self.runtime
            .full_check
            .load(std::sync::atomic::Ordering::Acquire)
    }
    pub(super) fn check_catalog(&self, full: bool) -> Result<()> {
        // A full check reads every page: a second one at the same time (startup
        // and a dashboard request, say) would only double the work.
        struct Running<'a>(&'a std::sync::atomic::AtomicBool);
        impl Drop for Running<'_> {
            fn drop(&mut self) {
                self.0.store(false, std::sync::atomic::Ordering::Release);
            }
        }
        let _running = if full {
            ensure!(
                !self
                    .runtime
                    .full_check
                    .swap(true, std::sync::atomic::Ordering::AcqRel),
                "Catalog check pending: a full check is running."
            );
            Some(Running(&self.runtime.full_check))
        } else {
            None
        };
        let result = {
            let db = self.reader()?;
            catalog::integrity(&db, full)
        };
        let report = json!({"at":now(),"ok":result.is_ok(),"full":full,
            "detail":result.as_ref().err().map(|e| e.to_string()).unwrap_or_default()});
        self.set("integrity", &report.to_string())?;
        if full || result.is_err() {
            // Kept apart: a later quick check must not clear damage that was
            // found. Only a full check that passes does.
            self.set("integrity_full", &report.to_string())?;
        }
        if let Err(e) = &result {
            self.log("integrity", &e.to_string());
        }
        result
    }
    pub(super) fn require_integrity(&self) -> Result<()> {
        if self.config("integrity_full")?.is_none() {
            // No full check yet (a new catalog, or one from before full results
            // were kept): an older failure may have been overwritten by a quick
            // check, so run the full one now, once. While one is already
            // running (the startup check), the answer is "pending".
            self.check_catalog(true)?;
        }
        let report: Value = self
            .config("integrity")?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        ensure!(
            report["ok"] == true,
            "Catalog check pending or failed. Wait for the check, or see its backup copies with `jalantol drive restore-catalog --device {}`.",
            self.device
        );
        let full: Value = self
            .config("integrity_full")?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        ensure!(
            full["ok"] == true,
            "The last full catalog check failed. Wait for a full check to pass, or see its backup copies with `jalantol drive restore-catalog --device {}`.",
            self.device
        );
        Ok(())
    }
    /// Keeps three rotating, verified, encrypted copies of the catalog next to it.
    /// Taken from a read connection, so uploads keep running meanwhile.
    pub(super) fn backup_catalog(&self) -> Result<Option<PathBuf>> {
        let newest: i64 =
            self.db()
                .query_row("SELECT coalesce(max(id),0) FROM ready_snapshots", [], |r| {
                    r.get(0)
                })?;
        let last = self
            .config("catalog_backup")?
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .unwrap_or(Value::Null);
        if newest == 0
            || (last["snap"].as_i64() == Some(newest))
            || last["at"].as_i64().is_some_and(|t| now() - t < 3600)
        {
            return Ok(None);
        }
        let slot = (last["slot"].as_u64().unwrap_or(COPIES - 1) + 1) % COPIES;
        let out = copy_path(&self.dir, slot);
        let tmp = crate::files::stage(&out)?;
        let dest = tmp
            .path()
            .to_str()
            .context("non-UTF8 catalog path")?
            .to_owned();
        {
            let db = self.readers.exporter()?;
            db.execute(
                "ATTACH DATABASE ? AS backup KEY ?",
                params![dest, self.readers.key()],
            )?;
            let exported = db.query_row("SELECT sqlcipher_export('backup')", [], |_| Ok(()));
            db.execute_batch("DETACH DATABASE backup")?;
            exported?;
        }
        {
            let copy = catalog::sealed_db(tmp.path(), &self.vault)?;
            catalog::integrity(&copy, true)?;
        }
        catalog::persist_durable(tmp, &out)?;
        self.set(
            "catalog_backup",
            &json!({"at":now(),"snap":newest,"slot":slot,"file":out.file_name().map(|n|n.to_string_lossy().to_string())}).to_string(),
        )?;
        Ok(Some(out))
    }
    pub(super) fn housekeeping(&self) -> Result<()> {
        let p = self.prefs()?;
        let n = self.collect(&p)?;
        if n > 0 {
            self.log("cleanup", &format!("{n} abandoned files removed"));
        }
        // Page authentication once a day; the catalog backup only after it passed.
        if self.config("integrity_day")?.as_ref() != Some(&day()) && !self.full_check_running() {
            self.check_catalog(true)?;
            self.set("integrity_day", &day())?;
        }
        if let Some(file) = self.backup_catalog()? {
            self.log(
                "catalog backup",
                &format!("Verified copy saved as {}", file.display()),
            );
        }
        if p.paused || self.config("power")?.is_some_and(|v| !v.is_empty()) {
            return Ok(());
        }
        if p.scrub_files > 0 && self.config("scrub_day")?.as_ref() != Some(&day()) {
            self.scrub(p.scrub_files)?;
            self.set("scrub_day", &day())?;
        }
        if p.heal {
            self.repair()?;
        }
        Ok(())
    }
    pub(super) fn scrub(&self, limit: usize) -> Result<Value> {
        let _lock = self
            .runtime
            .audit
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Integrity check already running"))?;
        let cursor = self
            .config("scrub_cursor")?
            .and_then(|x| x.parse::<i64>().ok())
            .unwrap_or(0);
        let rows = self
            .db()
            .prepare(
                "SELECT id,data FROM jobs j WHERE id>? AND state='done' AND NOT EXISTS(
            SELECT 1 FROM jobs k WHERE k.j_remote=j.j_remote AND k.state='done' AND k.id<j.id)
            ORDER BY id LIMIT ?",
            )?
            .query_map(params![cursor, limit], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let (mut checked, mut bad, mut bytes) = (0, 0, 0u64);
        for (id, data) in &rows {
            let j: Job = serde_json::from_str(data)?;
            let good = if self.google.meta(&j.remote)?.is_some_and(|m| j.same(&m)) {
                match j.read_back(self, std::io::sink()) {
                    Ok(wire) => Some(wire == j.checksum),
                    // Only what the bytes themselves prove counts as damage.
                    Err(e) if damaged_copy(&e) => Some(false),
                    // A network blip, an expired sign-in or a full quota says
                    // nothing about the copy: stop and check again later.
                    Err(e)
                        if google::fault(&e.to_string()) != google::Fault::File
                            || e.downcast_ref::<std::io::Error>().is_some() =>
                    {
                        return Err(e);
                    }
                    // Something about this one file that is not damage (a
                    // download quota, a missing older key): move on without a verdict.
                    Err(e) => {
                        self.log("scrub", &format!("Job {id} not checked: {e}"));
                        None
                    }
                }
            } else {
                Some(false)
            };
            let mut db = self.db();
            let tx = db.transaction()?;
            if good.is_none() {
                // No verdict: only the cursor moves.
            } else if good == Some(true) {
                tx.execute("DELETE FROM damage WHERE remote=?", [&j.remote])?;
                tx.execute(
                    "DELETE FROM invalid WHERE job IN(SELECT id FROM jobs WHERE j_remote=? AND j_hash=?)",
                    params![j.remote, j.hash],
                )?;
                bytes += j.total();
            } else {
                bad += 1;
                tx.execute("INSERT OR IGNORE INTO damage VALUES(?)", [&j.remote])?;
                tx.execute(
                    "INSERT OR REPLACE INTO invalid SELECT id,'Full recovery check failed' FROM jobs WHERE state IN ('done','restoring') AND j_remote=?",
                    [&j.remote],
                )?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO meta VALUES('scrub_cursor',?)",
                [id.to_string()],
            )?;
            tx.commit()?;
            checked += usize::from(good.is_some());
        }
        let last = rows.last().map_or(cursor, |x| x.0);
        if rows.len() < limit
            || !self.db().query_row(
                "SELECT EXISTS(SELECT 1 FROM jobs WHERE state='done' AND id>?)",
                [last],
                |r| r.get::<_, bool>(0),
            )?
        {
            self.set("scrub_cursor", "0")?;
        }
        let report = json!({"at":now(),"checked":checked,"bad":bad,"bytes":bytes});
        self.set("scrub_report", &report.to_string())?;
        self.log(
            "scrub",
            &format!("{checked} objects checked, {bad} failed, {bytes} bytes verified"),
        );
        Ok(report)
    }

    // Repair preserves the original version ID and snapshot membership. Never overwrite a Drive object.
    fn relink(&self, old: i64, replacement: &Job) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let data: String = tx.query_row(
            "SELECT data FROM jobs WHERE id=? AND state='done' AND id IN (SELECT job FROM invalid)",
            [old],
            |r| r.get(0),
        )?;
        let mut j: Job = serde_json::from_str(&data)?;
        ensure!(
            j.hash == replacement.hash
                && j.size == replacement.size
                && j.encrypted == replacement.encrypted
                && j.fingerprint == replacement.fingerprint,
            "Incompatible recovery copy"
        );
        let previous = j.remote.clone();
        j.remote = replacement.remote.clone();
        j.original_name = Some(
            replacement
                .original_name
                .clone()
                .unwrap_or_else(|| replacement.path.rsplit('/').next().unwrap().into()),
        );
        j.parent = replacement.parent.clone();
        j.checksum = replacement.checksum.clone();
        tx.execute(
            "UPDATE jobs SET data=? WHERE id=?",
            params![serde_json::to_string(&j)?, old],
        )?;
        tx.execute("DELETE FROM invalid WHERE job=?", [old])?;
        tx.execute("DELETE FROM repairs WHERE old=?", [old])?;
        tx.execute("DELETE FROM damage WHERE remote=?1 AND NOT EXISTS(SELECT 1 FROM jobs WHERE j_remote=?1)",[&previous])?;
        tx.commit()?;
        drop(db);
        // The path now shares the replacement's object: leave a marker so
        // `drive restore-drive` still finds it. Best effort, after the commit
        // and outside the catalog lock; the catalog and kits are what
        // restores rely on.
        if j.marker.is_empty() {
            j.marker = self.google.id()?;
            self.db()
                .execute("INSERT OR IGNORE INTO managed VALUES(?)", [&j.marker])?;
            match j.create_marker(self) {
                Ok(()) => {
                    self.db().execute(
                        "UPDATE jobs SET data=json_set(data,'$.marker',?) WHERE id=?",
                        params![j.marker, old],
                    )?;
                }
                Err(e) => self.log(
                    "repair",
                    &format!("No restore marker for {}: {e:#}", j.path),
                ),
            }
        }
        self.log(
            "healed",
            &format!("Recovered version {old} from verified content. Refresh your recovery kit."),
        );
        Ok(())
    }
    pub(super) fn finish_repairs(&self, id: i64) -> Result<()> {
        let rows = self
            .db()
            .prepare("SELECT old FROM repairs WHERE replacement=?")?
            .query_map([id], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if rows.is_empty() {
            return Ok(());
        }
        let j = self.version(id)?;
        ensure!(
            j.read_back(self, std::io::sink())? == j.checksum,
            "Replacement failed recovery check"
        );
        for old in rows {
            self.relink(old, &j)?;
        }
        Ok(())
    }
    pub(super) fn repair(&self) -> Result<Value> {
        let _lock = self
            .runtime
            .maintenance
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Maintenance already running"))?;
        let _scan = self
            .scanning
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Scan active"))?;
        self.db().execute("DELETE FROM repairs WHERE replacement IN(SELECT id FROM jobs WHERE state='cancelled') OR old NOT IN(SELECT job FROM invalid)",[])?;
        let cursor = self
            .config("repair_cursor")?
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        let rows=self.db().prepare("SELECT j.id,data,repairs.replacement FROM invalid JOIN jobs j ON job=j.id LEFT JOIN repairs ON old=j.id WHERE j.state='done' AND j.id>? ORDER BY j.id LIMIT 32")?.query_map([cursor],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<i64>>(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let (mut linked, mut queued) = (0, 0);
        for (id, data, pending) in &rows {
            self.set("repair_cursor", &id.to_string())?;
            if let Some(new) = pending {
                if self.version(*new).is_ok() {
                    self.finish_repairs(*new)?;
                    linked += 1;
                }
                continue;
            }
            let mut j: Job = serde_json::from_str(data)?;
            if let Some(copy) = self.recovery_copy(&j)? {
                self.relink(*id, &copy)?;
                linked += 1;
                continue;
            }
            let Ok(mut file) = scan::open_checked(&self.root, &j.path) else {
                continue;
            };
            let mut hash = Sha256::new();
            if transfer::hash_reader(&mut file, &mut hash)? != j.size
                || hex::encode(hash.finalize()) != j.hash
                || self.busy(&j.path, &j.dest)?
            {
                continue;
            }
            j.modified = queue::modified(&file.metadata()?);
            j.remote.clear();
            j.parent.clear();
            j.checksum.clear();
            j.session.clear();
            j.reservation = None;
            j.original_name = None;
            j.marker.clear();
            j.done = 0;
            j.retries = 0;
            j.created = now();
            let mut db = self.db();
            let tx = db.transaction()?;
            tx.execute(
                "INSERT INTO jobs(data,state) VALUES(?,'queued')",
                [serde_json::to_string(&j)?],
            )?;
            tx.execute(
                "INSERT INTO repairs VALUES(?,?)",
                params![id, tx.last_insert_rowid()],
            )?;
            tx.commit()?;
            queued += 1;
        }
        if queued > 0 {
            self.wake_workers();
        }
        if rows.len() < 32 {
            self.set("repair_cursor", "0")?;
        }
        if !rows.is_empty() {
            self.log(
                "repair",
                &format!("{linked} recovered, {queued} replacement uploads queued"),
            );
        }
        Ok(json!({"linked":linked,"queued":queued,"examined":rows.len()}))
    }
}

/// Whether a read-back failed because of the stored bytes: a wrong checksum,
/// a wrong length, or a frame that does not decrypt.
pub(super) fn damaged_copy(e: &anyhow::Error) -> bool {
    const DAMAGE: [&str; 5] = [
        "download checksum failed",
        "extra data after download",
        "wrong key or damaged encrypted record",
        "truncated encrypted record",
        "Drive checksum mismatch",
    ];
    let text = format!("{e:#}");
    google::fault(&text) == google::Fault::File && DAMAGE.iter().any(|m| text.contains(m))
}
fn keep_bucket(set: &mut BTreeSet<String>, key: String, limit: usize) -> bool {
    set.len() < limit && set.insert(key)
}
impl Hub {
    // Keep one newest snapshot in each daily, weekly and monthly bucket per watched tree.
    pub(super) fn retention_plan(db: &Connection, p: &Prefs) -> Result<Value> {
        let mut snapshots = Vec::new();
        let mut versions = Vec::new();
        let mut last = None;
        let (mut days, mut weeks, mut months) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        let mut q = db.prepare(
            "SELECT id,at,source,dest FROM ready_snapshots ORDER BY source,dest,id DESC",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let (id, at, source, dest) = (
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            );
            if source.starts_with("Baper-") || db.query_row("SELECT EXISTS(SELECT 1 FROM members JOIN jobs ON jobs.id=job WHERE snap=? AND (j_path LIKE 'Baper-%' OR j_path LIKE '%.bapsnap'))",[id],|r|r.get::<_,bool>(0))? {
                continue;
            }
            let key = (source.clone(), dest.clone());
            if last.as_ref() != Some(&key) {
                days.clear();
                weeks.clear();
                months.clear();
                last = Some(key);
            }
            // Days, weeks and months as the person living here counts them,
            // not UTC: at UTC+7 a 06:00 backup belongs to today, not yesterday.
            let time = chrono::DateTime::from_timestamp(at, 0)
                .context("Bad snapshot timestamp")?
                .with_timezone(&chrono::Local);
            let keep = keep_bucket(&mut days, time.format("%F").to_string(), p.keep_daily)
                | keep_bucket(&mut weeks, time.format("%G-%V").to_string(), p.keep_weekly)
                | keep_bucket(
                    &mut months,
                    time.format("%Y-%m").to_string(),
                    p.keep_monthly,
                );
            if !keep {
                snapshots.push(json!({"id":id,"at":at,"path":source,"dest":dest}));
            }
            if snapshots.len() >= 250 {
                break;
            }
        }
        let retiring: BTreeSet<i64> = snapshots
            .iter()
            .map(|x| x["id"].as_i64().unwrap())
            .collect();
        let mut q=db.prepare("SELECT id,data,finished FROM jobs j WHERE state='done' AND id NOT IN (SELECT job FROM archived)
            AND id NOT IN (SELECT job FROM invalid) AND id NOT IN(SELECT replacement FROM repairs)
            AND j_remote NOT IN(SELECT remote FROM live_pins)
            AND (j_remote IN (SELECT remote FROM managed) OR json_extract(data,'$.original_name') IS NOT NULL)
            AND EXISTS(SELECT 1 FROM jobs n WHERE n.j_path=j.j_path
            AND n.j_dest=j.j_dest AND n.id>j.id AND n.state='done'
            AND n.id NOT IN(SELECT job FROM invalid) LIMIT 1 OFFSET ?) ORDER BY id")?;
        let mut rows = q.query([p.keep_versions - 1])?;
        let mut members = db.prepare("SELECT snap FROM members WHERE job=?")?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            let j: Job = serde_json::from_str(&r.get::<_, String>(1)?)?;
            if j.path.split('/').any(|x| x.starts_with("Baper-")) || j.path.ends_with(".bapsnap") {
                continue;
            }
            let mut refs = members.query([id])?;
            let mut held = false;
            while let Some(m) = refs.next()? {
                if !retiring.contains(&m.get::<_, i64>(0)?) {
                    held = true;
                    break;
                }
            }
            if held {
                continue;
            }
            versions.push(
                json!({"id":id,"path":j.path,"dest":j.dest,"at":r.get::<_,i64>(2)?,"size":j.size}),
            );
            if versions.len() >= 250 {
                break;
            }
        }
        Ok(json!({"snapshots":snapshots,"versions":versions}))
    }
    pub(super) fn prune(db: &Connection, plan: &Value) -> Result<()> {
        for s in plan["snapshots"].as_array().unwrap() {
            let id = s["id"].as_i64().unwrap();
            members::drop_snapshot(db, id)?;
            db.execute("DELETE FROM snap_summary WHERE snap=?", [id])?;
            db.execute("DELETE FROM snapshots WHERE id=?", [id])?;
        }
        for v in plan["versions"].as_array().unwrap() {
            let id = v["id"].as_i64().unwrap();
            let data:String=db.query_row("SELECT data FROM jobs WHERE id=? AND state='done' AND NOT EXISTS(SELECT 1 FROM members WHERE job=jobs.id)",[id],|r|r.get(0))?;
            let job: Job = serde_json::from_str(&data)?;
            if job.original_name.is_none() {
                db.execute(
                    "INSERT OR IGNORE INTO retired VALUES(?,?,?)",
                    params![job.remote, data, now()],
                )?;
            } else if !job.marker.is_empty() {
                // Deduplicated paths own a `.jtref` marker on Drive; retire it so
                // pruning does not leave permanent orphaned markers behind.
                let mut marker_job = job.clone();
                marker_job.remote = job.marker.clone();
                marker_job.checksum.clear();
                db.execute(
                    "INSERT OR IGNORE INTO retired VALUES(?,?,?)",
                    params![job.marker, serde_json::to_string(&marker_job)?, now()],
                )?;
            }
            db.execute("DELETE FROM jobs WHERE id=?", [id])?;
            db.execute("UPDATE totals SET n=max(0,n-1),bytes=max(0,bytes-?1),older=max(0,older-?1) WHERE dest=?2",params![job.done,job.dest])?;
        }
        members::collect(db)?;
        Ok(())
    }
    fn unreferenced(&self, remote: &str) -> Result<bool> {
        Ok(self.reader()?.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM jobs WHERE j_remote=?1)
             AND NOT EXISTS(SELECT 1 FROM jobs WHERE j_marker=?1)
             AND NOT EXISTS(SELECT 1 FROM live_pins WHERE remote=?1)
             AND EXISTS(SELECT 1 FROM retired WHERE remote=?1)",
            [remote],
            |r| r.get(0),
        )?)
    }
    fn cloud_plan(&self, apply: bool, approved: &Value) -> Result<Value> {
        let tag = self.catalog_tag()?;
        let candidates = self
            .reader()?
            .prepare(
                "SELECT data FROM retired r WHERE at<=? AND remote NOT IN(SELECT remote FROM live_pins)
                 AND NOT EXISTS(SELECT 1 FROM jobs WHERE j_remote=r.remote)
                 AND NOT EXISTS(SELECT 1 FROM jobs WHERE j_marker=r.remote)
                 ORDER BY at,remote LIMIT 100",
            )?
            .query_map([now() - 86400], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut objects = Vec::new();
        for data in candidates {
            let j: Job = serde_json::from_str(&data)?;
            if !self.unreferenced(&j.remote)? {
                continue;
            }
            let Some(m) = self.google.meta(&j.remote)? else {
                // Already deleted externally: retire the zombie row so LIMIT 100 never wedges.
                self.db()
                    .execute("DELETE FROM managed WHERE remote=?", [&j.remote])?;
                self.db()
                    .execute("DELETE FROM retired WHERE remote=?", [&j.remote])?;
                continue;
            };
            if m["trashed"] == true {
                self.db()
                    .execute("DELETE FROM managed WHERE remote=?", [&j.remote])?;
                self.db()
                    .execute("DELETE FROM retired WHERE remote=?", [&j.remote])?;
                continue;
            }
            let is_marker = !j.marker.is_empty() && j.remote == j.marker;
            let matches = m["appProperties"]["catalog"] == tag && (is_marker || j.same(&m));
            if !matches {
                // Externally modified or belongs to another catalog: drop from `retired`
                // without touching Drive so mismatched rows never wedge `LIMIT 100`.
                self.db()
                    .execute("DELETE FROM retired WHERE remote=?", [&j.remote])?;
                continue;
            }
            let obj_size = if is_marker {
                m["size"]
                    .as_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0)
            } else {
                j.total()
            };
            let entry = json!({"path":j.path,"dest":j.dest,"remote":j.remote,"size":obj_size,"checksum":j.checksum});
            if apply {
                if !approved["objects"]
                    .as_array()
                    .is_some_and(|list| list.contains(&entry))
                {
                    continue;
                }
                ensure!(
                    self.unreferenced(&j.remote)?,
                    "A reference appeared. Review again"
                );
                self.google.move_to_trash(&j.remote)?;
                self.db()
                    .execute("DELETE FROM managed WHERE remote=?", [&j.remote])?;
                self.db()
                    .execute("DELETE FROM retired WHERE remote=?", [&j.remote])?;
                self.log(
                    "Drive Trash",
                    &format!("Moved reviewed object {} to Trash", j.remote),
                );
            }
            objects.push(entry);
        }
        Ok(json!({"objects":objects}))
    }
    pub(super) fn review_storage(&self, v: &Value) -> Result<Value> {
        ensure!(
            self.coordinator.is_none() && !self.runtime.read_only && v["device"] == self.device,
            "Review on the local coordinator only"
        );
        let _lock = self
            .runtime
            .maintenance
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Maintenance in progress"))?;
        let _scan = self
            .scanning
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Scan in progress"))?;
        let _restore = self
            .runtime
            .restore
            .try_write()
            .map_err(|_| anyhow::anyhow!("Recovery in progress"))?;
        let op = v["op"].as_str().context("Missing operation")?;
        let (action, kind) = op.split_once('_').context("Unknown review")?;
        let apply = action == "apply";
        if apply {
            self.require_integrity()?;
        }
        let approved = if apply {
            ensure!(
                self.preview.lock().unwrap().is_none(),
                "Finish the pending upload preview before cleanup"
            );
            let review = self
                .runtime
                .gc
                .lock()
                .unwrap()
                .take()
                .context("Preview first")?;
            ensure!(
                review.token == v["token"]
                    && review.kind == kind
                    && review.when.elapsed().as_secs() < 300,
                "Invalid or expired review"
            );
            review.plan
        } else {
            Value::Null
        };
        let plan = if kind == "retention" {
            let p = self.prefs()?;
            if apply {
                let mut db = self.db();
                let tx = db.transaction()?;
                let actual = Self::retention_plan(&tx, &p)?;
                ensure!(actual == approved, "Catalog changed. Review again");
                Self::prune(&tx, &actual)?;
                tx.commit()?;
                actual
            } else {
                let db = self.reader()?;
                Self::retention_plan(&db, &p)?
            }
        } else {
            ensure!(kind == "cleanup", "Unknown action");
            self.cloud_plan(apply, &approved)?
        };
        if apply {
            self.log(kind, "Completed reviewed items");
            return Ok(plan);
        }
        let token = hex::encode(auth::random::<24>()?);
        *self.runtime.gc.lock().unwrap() = Some(Review {
            token: token.clone(),
            when: Instant::now(),
            plan: plan.clone(),
            kind: kind.into(),
        });
        Ok(json!({"token":token,"plan":plan}))
    }
}

/// Preview or apply history pruning (and optional Drive Trash cleanup of retired
/// objects older than 24h) directly on a device catalog, for headless satellites.
pub(super) fn retention_cli(
    dir: &std::path::Path,
    vault: &[u8; 32],
    device: &str,
    apply: bool,
    trash: bool,
    google: Option<&google::Google>,
    json_out: bool,
) -> Result<String> {
    ensure!(dir.join("catalog.jtdb").is_file(), "unknown device");
    let _lock = if apply {
        let lock = fs::File::create(dir.join("agent.lock"))?;
        lock.try_lock()
            .context("stop the running Drive agent before applying retention from the CLI")?;
        Some(lock)
    } else {
        None
    };
    let mut db = if apply {
        let conn = catalog::open(dir, vault)?;
        catalog::integrity(&conn, true)?;
        conn
    } else {
        catalog::Readers::new(dir, vault).exporter()?
    };
    let prefs: Prefs = db
        .query_row("SELECT v FROM meta WHERE k='prefs'", [], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let plan = Hub::retention_plan(&db, &prefs)?;
    let snap_count = plan["snapshots"].as_array().map_or(0, Vec::len);
    let ver_count = plan["versions"].as_array().map_or(0, Vec::len);
    let ver_bytes: u64 = plan["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v["size"].as_u64())
        .sum();
    if apply && (snap_count > 0 || ver_count > 0) {
        let tx = db.transaction()?;
        Hub::prune(&tx, &plan)?;
        tx.execute(
            "INSERT INTO events(at,op,detail) VALUES(?,?,?)",
            params![
                now(),
                "retention",
                format!("Pruned {snap_count} snapshots and {ver_count} versions from CLI")
            ],
        )?;
        tx.commit()?;
    }
    let retired_rows = db
        .prepare(
            "SELECT data FROM retired r WHERE at<=? AND remote NOT IN(SELECT remote FROM live_pins)
             AND NOT EXISTS(SELECT 1 FROM jobs WHERE j_remote=r.remote)
             AND NOT EXISTS(SELECT 1 FROM jobs WHERE j_marker=r.remote)
             ORDER BY at,remote LIMIT 100",
        )?
        .query_map([now() - 86400], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut trash_objects = Vec::new();
    let mut trashed = 0usize;
    if trash {
        let google = google.context("Google sign-in required for --trash")?;
        let tag: Option<String> = db
            .query_row("SELECT v FROM meta WHERE k='catalog_tag'", [], |r| r.get(0))
            .optional()?;
        if let Some(tag) = tag {
            for data in &retired_rows {
                let j: Job = serde_json::from_str(data)?;
                let Some(m) = google.meta(&j.remote)? else {
                    if apply {
                        db.execute("DELETE FROM managed WHERE remote=?", [&j.remote])?;
                        db.execute("DELETE FROM retired WHERE remote=?", [&j.remote])?;
                    }
                    continue;
                };
                if m["trashed"] == true {
                    if apply {
                        db.execute("DELETE FROM managed WHERE remote=?", [&j.remote])?;
                        db.execute("DELETE FROM retired WHERE remote=?", [&j.remote])?;
                    }
                    continue;
                }
                let is_marker = !j.marker.is_empty() && j.remote == j.marker;
                if m["appProperties"]["catalog"] != tag || (!is_marker && !j.same(&m)) {
                    if apply {
                        db.execute("DELETE FROM retired WHERE remote=?", [&j.remote])?;
                    }
                    continue;
                }
                let obj_size = if is_marker {
                    m["size"]
                        .as_str()
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0)
                } else {
                    j.total()
                };
                let entry = json!({
                    "path": j.path,
                    "dest": j.dest,
                    "remote": j.remote,
                    "size": obj_size,
                    "checksum": j.checksum,
                });
                if apply {
                    google.move_to_trash(&j.remote)?;
                    db.execute("DELETE FROM managed WHERE remote=?", [&j.remote])?;
                    db.execute("DELETE FROM retired WHERE remote=?", [&j.remote])?;
                    db.execute(
                        "INSERT INTO events(at,op,detail) VALUES(?,?,?)",
                        params![
                            now(),
                            "Drive Trash",
                            format!("Moved reviewed object {} to Trash from CLI", j.remote)
                        ],
                    )?;
                    trashed += 1;
                }
                trash_objects.push(entry);
            }
        }
    }
    if json_out {
        return Ok(serde_json::to_string(&json!({
            "device": device,
            "applied": apply,
            "snapshots": plan["snapshots"],
            "versions": plan["versions"],
            "version_bytes": ver_bytes,
            "retired_eligible": retired_rows.len(),
            "trash_objects": trash_objects,
            "trashed": trashed,
        }))?);
    }
    let mut lines = vec![format!(
        "{device} ({})",
        if apply { "applied" } else { "dry run" }
    )];
    lines.push(format!(
        "  History: {snap_count} expired snapshot(s), {ver_count} old version(s) ({ver_bytes} bytes)"
    ));
    lines.push(format!(
        "  Retired objects older than 24h (Drive Trash eligible): {}",
        retired_rows.len()
    ));
    if trash {
        lines.push(format!(
            "  Drive Trash: {} verified object(s){}",
            trash_objects.len(),
            if apply {
                format!(" ({trashed} moved to Trash)")
            } else {
                " (re-run with --trash --apply to move to Drive Trash)".into()
            }
        ));
    } else if !apply && (snap_count > 0 || ver_count > 0) {
        lines.push(format!(
            "  Re-run with `jalantol drive retention --device {device} --apply` to prune history."
        ));
    }
    Ok(lines.join("\n"))
}

/// How many copies of its catalog a device keeps.
pub(super) const COPIES: u64 = 3;
fn copy_path(dir: &std::path::Path, slot: u64) -> PathBuf {
    dir.join(format!("catalog.bak-{slot}.jtdb"))
}

/// What the last check of this catalog found wrong, or nothing. Read from the
/// check's own record, so a Drive check that works does not hide it: it stays
/// until a full check passes.
pub(super) fn damage(db: &Connection) -> Result<Option<String>> {
    for k in ["integrity_full", "integrity"] {
        let report: Option<String> = db
            .query_row("SELECT v FROM meta WHERE k=?", [k], |r| r.get(0))
            .optional()?;
        let report: Value = report
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        if report["ok"] == false {
            let detail = report["detail"].as_str().unwrap_or_default();
            return Ok(Some(
                if detail.is_empty() {
                    "a check failed"
                } else {
                    detail
                }
                .into(),
            ));
        }
    }
    Ok(None)
}
pub(super) fn damage_notice(detail: &str, device: &str) -> String {
    format!(
        "Catalog damaged: {detail}. Stop the agent, then run `jalantol drive restore-catalog --device {device}` to see its backup copies."
    )
}

/// A copy of the catalog that passed the full check, and the newest snapshot in it.
struct CatalogCopy {
    slot: u64,
    snapshots: i64,
    newest: i64,
}
/// Opens a catalog file, checks every page and reads its newest snapshot. It
/// only reads, and leaves a write-ahead log beside the file as it is.
fn inspect_copy(path: &std::path::Path, vault: &[u8; 32]) -> Result<(i64, i64)> {
    let db = catalog::sealed_db(path, vault)?;
    db.set_db_config(
        rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
        true,
    )?;
    catalog::integrity(&db, true)?;
    Ok(db.query_row(
        "SELECT count(*),coalesce(max(at),0) FROM ready_snapshots",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

/// Lists the copies of a device's catalog and, with `apply`, puts one back:
/// the one with the newest snapshot, or `chosen`. The catalog it replaces is
/// kept beside it. Nothing on Drive changes.
pub(super) fn restore_catalog_cli(
    dir: &std::path::Path,
    vault: &[u8; 32],
    device: &str,
    chosen: Option<u64>,
    apply: bool,
) -> Result<String> {
    let cat = dir.join("catalog.jtdb");
    let side = |suffix: &str| dir.join(format!("catalog.jtdb{suffix}"));
    ensure!(
        cat.is_file() || (0..COPIES).any(|n| copy_path(dir, n).is_file()),
        "unknown device"
    );
    let lock = fs::File::create(dir.join("agent.lock"))?;
    if apply {
        lock.try_lock()
            .context("stop the running Drive agent before restoring its catalog")?;
    }
    let mut lines = vec![format!("Catalog copies of {device}:")];
    let mut good = vec![];
    for slot in 0..COPIES {
        let path = copy_path(dir, slot);
        if !path.is_file() {
            lines.push(format!("  {slot}: none yet"));
            continue;
        }
        match inspect_copy(&path, vault) {
            Ok((snapshots, newest)) => {
                lines.push(format!(
                    "  {slot}: passed the full check, {snapshots} snapshot(s), newest {}",
                    status::when(newest)
                ));
                good.push(CatalogCopy {
                    slot,
                    snapshots,
                    newest,
                });
            }
            Err(e) => lines.push(format!("  {slot}: cannot be used: {e:#}")),
        }
    }
    let best = good.iter().max_by_key(|c| (c.newest, c.snapshots));
    if !apply {
        lines.push(match best {
            Some(c) => format!(
                "Stop the agent, then put copy {} back with `jalantol drive restore-catalog --device {device} --apply`. Backups made after it stay on Drive, but are not in it.",
                c.slot
            ),
            None => "No copy can be used. Files can still be restored from a recovery kit or with `jalantol drive restore-drive`.".into(),
        });
        return Ok(lines.join("\n"));
    }
    let pick = match chosen {
        Some(n) => good
            .iter()
            .find(|c| c.slot == n)
            .with_context(|| format!("copy {n} cannot be used\n{}", lines.join("\n")))?,
        None => best.with_context(|| format!("no copy can be used\n{}", lines.join("\n")))?,
    };
    // Going back loses the newer history, so a good catalog is only replaced
    // when a copy was named.
    if chosen.is_none() && cat.is_file() && inspect_copy(&cat, vault).is_ok() {
        bail!(
            "the catalog of {device} passes its full check, so nothing was changed. To go back to an older copy anyway, name it with --copy"
        );
    }
    let from = copy_path(dir, pick.slot);
    let size = |p: &std::path::Path| fs::metadata(p).map_or(0, |m| m.len());
    let current = ["", "-wal", "-shm"].map(side);
    let need = size(&from) + current.iter().map(|p| size(p)).sum::<u64>();
    let free = fs2::available_space(dir)?;
    ensure!(
        need <= free,
        "not enough disk space: {} needed, {} free in {}",
        crate::client::size(need),
        crate::client::size(free),
        dir.display()
    );
    // Prepared and checked in full before anything is touched.
    let mut staged = crate::files::stage(&cat)?;
    std::io::copy(&mut fs::File::open(&from)?, staged.as_file_mut())?;
    {
        let db = catalog::sealed_db(staged.path(), vault)?;
        db.execute_batch(
            "DELETE FROM meta WHERE k IN ('integrity','integrity_full','integrity_day','health')",
        )?;
        db.execute(
            "INSERT INTO events(at,op,detail) VALUES(?,?,?)",
            params![
                now(),
                "catalog restored",
                format!("Copy {} was put back from the command line", pick.slot)
            ],
        )?;
        catalog::integrity(&db, true)?;
    }
    // The old catalog is copied aside, with its write-ahead log, before it goes.
    let mut kept = None;
    if current.iter().any(|p| p.is_file()) {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let aside = dir.join(format!("catalog.damaged-{stamp}.jtdb"));
        for (path, suffix) in current.iter().zip(["", "-wal", "-shm"]) {
            if !path.is_file() {
                continue;
            }
            let to = dir.join(format!("catalog.damaged-{stamp}.jtdb{suffix}"));
            let mut tmp = crate::files::stage(&to)?;
            std::io::copy(&mut fs::File::open(path)?, tmp.as_file_mut())?;
            ensure!(!to.exists(), "{} is there already", to.display());
            catalog::persist_durable(tmp, &to)?;
        }
        kept = Some(aside);
    }
    // A log left behind would be applied to the restored catalog.
    for path in &current[1..] {
        match fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(e).with_context(|| {
                    format!("could not remove {}; close what uses it", path.display())
                });
            }
            _ => {}
        }
    }
    catalog::persist_durable(staged, &cat)?;
    drop(lock);
    let mut said = format!(
        "Put catalog copy {} of {device} back: {} snapshot(s), newest {}.\nBackups made after it are not in it. Their files stay on Drive, and the next backup uploads what it misses again.\nStart the agent: it checks the catalog in full first.",
        pick.slot,
        pick.snapshots,
        status::when(pick.newest)
    );
    if let Some(aside) = kept {
        said.push_str(&format!(
            "\nThe catalog it replaced is kept as {}.",
            aside.display()
        ));
    }
    Ok(said)
}

/// Reclaims unused SQLite pages and truncates the WAL file for an offline device catalog.
pub(super) fn vacuum_cli(dir: &std::path::Path, vault: &[u8; 32], device: &str) -> Result<String> {
    let cat = dir.join("catalog.jtdb");
    ensure!(cat.is_file(), "unknown device");
    let lock = fs::File::create(dir.join("agent.lock"))?;
    lock.try_lock()
        .context("stop the running Drive agent before vacuuming the catalog")?;
    let before = fs::metadata(&cat).map(|m| m.len()).unwrap_or(0);
    let conn = catalog::open(dir, vault)?;
    catalog::integrity(&conn, true)?;
    members::collect(&conn)?;
    let _ = conn.execute_batch("INSERT INTO history_fts(history_fts) VALUES('optimize');");
    conn.execute_batch("PRAGMA auto_vacuum=INCREMENTAL; VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
    drop(conn);
    let after = fs::metadata(&cat).map(|m| m.len()).unwrap_or(0);
    let saved = before.saturating_sub(after);
    Ok(format!(
        "Vacuumed {device} catalog: {} -> {} (reclaimed {})",
        crate::client::size(before),
        crate::client::size(after),
        crate::client::size(saved)
    ))
}
