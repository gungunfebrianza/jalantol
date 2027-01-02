//! Versioned catalog schema. Tables move forward through a numbered ladder in
//! one immediate transaction. Views and triggers are derived objects: they are
//! dropped and recreated whenever their definitions change, so a release that
//! changes their logic never leaves an older catalog with stale behaviour.
use super::*;
use sha2::{Digest, Sha256};

/// Highest schema step this release understands.
pub const VERSION: i64 = 7;

// Base tables shared by every catalog created since 0.5. Safe to re-run.
pub(super) const BASE: &str = "
CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY,v TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS jobs(id INTEGER PRIMARY KEY, data TEXT NOT NULL, state TEXT NOT NULL, hold INTEGER DEFAULT 0, next INTEGER DEFAULT 0, error TEXT DEFAULT '', finished INTEGER DEFAULT 0);
CREATE INDEX IF NOT EXISTS queue ON jobs(state,hold,next);
CREATE INDEX IF NOT EXISTS files ON jobs(json_extract(data,'$.path'),json_extract(data,'$.dest'),state);
CREATE INDEX IF NOT EXISTS history ON jobs(finished DESC,id DESC) WHERE state IN ('done','restoring');
CREATE TABLE IF NOT EXISTS totals(dest TEXT PRIMARY KEY,n INTEGER,bytes INTEGER,older INTEGER);
CREATE TABLE IF NOT EXISTS baper_gate(source TEXT PRIMARY KEY, dest TEXT NOT NULL, mode TEXT NOT NULL DEFAULT '', cleanup TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS schedules(id INTEGER PRIMARY KEY,source TEXT,dest TEXT,rule TEXT,next INTEGER,error TEXT DEFAULT '', UNIQUE(source,dest));
CREATE TABLE IF NOT EXISTS usage(day TEXT PRIMARY KEY,sent INTEGER DEFAULT 0);
CREATE INDEX IF NOT EXISTS remote ON jobs(json_extract(data,'$.remote'));
CREATE INDEX IF NOT EXISTS content_hash ON jobs(json_extract(data,'$.hash'),state);
CREATE INDEX IF NOT EXISTS waiting ON jobs((state='uploading') DESC,(state='review') DESC,id)
  WHERE state NOT IN ('done','restoring','cancelled');
CREATE TABLE IF NOT EXISTS backlog(id INTEGER PRIMARY KEY, n INTEGER, remaining INTEGER);
INSERT OR IGNORE INTO backlog SELECT 1,count(*),coalesce(sum(max(0,json_extract(data,'$.size')-json_extract(data,'$.done'))),0) FROM jobs WHERE state IN ('queued','review','uploading');
CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY, at INTEGER,op TEXT,detail TEXT);
CREATE TABLE IF NOT EXISTS invalid(job INTEGER PRIMARY KEY, reason TEXT);
CREATE TABLE IF NOT EXISTS archived(job INTEGER PRIMARY KEY,at INTEGER);
CREATE TABLE IF NOT EXISTS snapshots(id INTEGER PRIMARY KEY,at INTEGER,source TEXT,dest TEXT);
CREATE TABLE IF NOT EXISTS snap_summary(snap INTEGER PRIMARY KEY,files INTEGER,excluded INTEGER);
CREATE TABLE IF NOT EXISTS members(snap INTEGER,job INTEGER, PRIMARY KEY(snap,job)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS tickets(id TEXT PRIMARY KEY,agent TEXT,day TEXT,n INTEGER,ack INTEGER,attempt INTEGER,at INTEGER);
CREATE INDEX IF NOT EXISTS today ON tickets(day);
CREATE TABLE IF NOT EXISTS outbox(ticket TEXT PRIMARY KEY,ack INTEGER,unused INTEGER,at INTEGER);
CREATE TABLE IF NOT EXISTS ledger(day TEXT PRIMARY KEY,ack INTEGER,retry INTEGER,pending INTEGER);
CREATE INDEX IF NOT EXISTS by_job ON members(job);
CREATE INDEX IF NOT EXISTS by_source ON snapshots(source,dest,id);
CREATE TABLE IF NOT EXISTS unfinished(snap INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS pinned(remote TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS retired(remote TEXT PRIMARY KEY,data TEXT,at INTEGER);
CREATE TABLE IF NOT EXISTS repairs(old INTEGER PRIMARY KEY,replacement INTEGER);
CREATE INDEX IF NOT EXISTS repair_target ON repairs(replacement);
CREATE TABLE IF NOT EXISTS damage(remote TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS managed(remote TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS blocked(snap INTEGER,job INTEGER,PRIMARY KEY(snap,job)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS blocked_job ON blocked(job);
CREATE TABLE IF NOT EXISTS quota(day TEXT PRIMARY KEY,used INTEGER);
";

// Step 2: indexed virtual columns so hot queries stop re-parsing JSON.
// `j_dir` keeps the trailing slash ("a/b/"), or is empty for top-level files.
const STEP2: &str = "
ALTER TABLE jobs ADD COLUMN j_path TEXT GENERATED ALWAYS AS (json_extract(data,'$.path')) VIRTUAL;
ALTER TABLE jobs ADD COLUMN j_dest TEXT GENERATED ALWAYS AS (json_extract(data,'$.dest')) VIRTUAL;
ALTER TABLE jobs ADD COLUMN j_remote TEXT GENERATED ALWAYS AS (json_extract(data,'$.remote')) VIRTUAL;
ALTER TABLE jobs ADD COLUMN j_hash TEXT GENERATED ALWAYS AS (json_extract(data,'$.hash')) VIRTUAL;
ALTER TABLE jobs ADD COLUMN j_dir TEXT GENERATED ALWAYS AS (rtrim(json_extract(data,'$.path'),replace(json_extract(data,'$.path'),'/',''))) VIRTUAL;
CREATE INDEX IF NOT EXISTS jobs_path ON jobs(j_path,id);
CREATE INDEX IF NOT EXISTS jobs_remote ON jobs(j_remote);
CREATE INDEX IF NOT EXISTS jobs_folder ON jobs(j_dest,j_dir,state);
CREATE INDEX IF NOT EXISTS jobs_latest ON jobs(j_path,j_dest,id) WHERE state IN ('done','restoring');
";

// Step 3: generation guard, pin leases, archive journal, scan caches.
const STEP3: &str = "
ALTER TABLE jobs ADD COLUMN gen INTEGER NOT NULL DEFAULT 0;
ALTER TABLE pinned ADD COLUMN kit TEXT;
ALTER TABLE pinned ADD COLUMN expires INTEGER;
UPDATE pinned SET kit='legacy' WHERE kit IS NULL AND expires IS NULL;
CREATE TABLE IF NOT EXISTS archiving(job INTEGER PRIMARY KEY, path TEXT NOT NULL, size INTEGER NOT NULL, modified INTEGER NOT NULL, at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS hash_cache(path TEXT PRIMARY KEY, size INTEGER NOT NULL, modified INTEGER NOT NULL, change INTEGER NOT NULL, file TEXT NOT NULL, hash TEXT NOT NULL, checked INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS remote_state(remote TEXT PRIMARY KEY, data TEXT NOT NULL, seen INTEGER NOT NULL) WITHOUT ROWID;
";

// Step 4: structurally shared snapshot membership (see members.rs).
const STEP4: &str = "
CREATE TABLE IF NOT EXISTS member_sets(id INTEGER PRIMARY KEY, digest BLOB NOT NULL UNIQUE, n INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS member_items(set_id INTEGER NOT NULL, job INTEGER NOT NULL, PRIMARY KEY(set_id,job)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS member_items_job ON member_items(job,set_id);
CREATE TABLE IF NOT EXISTS snapshot_parts(snap INTEGER NOT NULL, part TEXT NOT NULL, set_id INTEGER NOT NULL, PRIMARY KEY(snap,part)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS snapshot_parts_set ON snapshot_parts(set_id,snap);
ALTER TABLE snapshots ADD COLUMN root TEXT;
";

// Step 6: index `.jtref` markers and remove the duplicate `remote` index.
const STEP6: &str = "
ALTER TABLE jobs ADD COLUMN j_marker TEXT GENERATED ALWAYS AS (coalesce(json_extract(data,'$.marker'),'')) VIRTUAL;
CREATE INDEX IF NOT EXISTS jobs_marker ON jobs(j_marker) WHERE j_marker != '';
DROP INDEX IF EXISTS remote;
";

// Step 7: drop the legacy `files` expression index superseded by `jobs_path` and `jobs_latest`.
const STEP7: &str = "
DROP INDEX IF EXISTS files;
";

// Views and triggers. Recreated whenever this text (or the FTS flag) changes.
const DEFINITIONS: &str = "
CREATE TRIGGER count_upload AFTER UPDATE OF state ON jobs
WHEN new.state='done' AND old.state='uploading'
BEGIN
  INSERT INTO totals VALUES(json_extract(new.data,'$.dest'),1,json_extract(new.data,'$.done'),
    COALESCE((SELECT json_extract(data,'$.done') FROM jobs
    WHERE j_dest=json_extract(new.data,'$.dest')
    AND j_path=json_extract(new.data,'$.path')
    AND state IN ('done','restoring') ORDER BY id DESC LIMIT 1 OFFSET 3),0))
  ON CONFLICT(dest) DO UPDATE SET n=n+1,bytes=bytes+excluded.bytes,older=older+excluded.older;
END;
CREATE TRIGGER backlog_new AFTER INSERT ON jobs WHEN new.state IN ('queued','review','uploading')
BEGIN UPDATE backlog SET n=n+1,remaining=remaining+max(0,json_extract(new.data,'$.size')-json_extract(new.data,'$.done')); END;
CREATE TRIGGER backlog_update AFTER UPDATE OF state,data ON jobs
BEGIN UPDATE backlog SET
  n=n+(new.state IN ('queued','review','uploading'))-(old.state IN ('queued','review','uploading')),
  remaining=remaining+(new.state IN ('queued','review','uploading'))*max(0,json_extract(new.data,'$.size')-json_extract(new.data,'$.done'))
    -(old.state IN ('queued','review','uploading'))*max(0,json_extract(old.data,'$.size')-json_extract(old.data,'$.done')); END;
CREATE TRIGGER ticket_new AFTER INSERT ON tickets
BEGIN INSERT INTO ledger VALUES(new.day,0,new.n*new.attempt,new.n)
  ON CONFLICT(day) DO UPDATE SET retry=retry+excluded.retry,pending=pending+new.n; END;
CREATE TRIGGER ticket_paid AFTER UPDATE OF ack ON tickets WHEN old.ack IS NULL
BEGIN UPDATE ledger SET ack=ack+new.ack,pending=pending-new.n WHERE day=new.day; END;
CREATE TRIGGER ticket_refund AFTER DELETE ON tickets WHEN old.ack IS NULL
BEGIN UPDATE ledger SET retry=retry-old.n*old.attempt,pending=pending-old.n WHERE day=old.day; END;
CREATE VIEW members AS SELECT p.snap AS snap, i.job AS job FROM snapshot_parts p JOIN member_items i ON i.set_id=p.set_id;
CREATE VIEW unverified AS SELECT m.snap,m.job FROM members m LEFT JOIN jobs j ON j.id=m.job
  WHERE j.id IS NULL OR j.state NOT IN ('done','restoring') OR length(coalesce(json_extract(j.data,'$.checksum'),''))!=64
  OR EXISTS(SELECT 1 FROM invalid WHERE job=m.job);
CREATE TRIGGER recheck_member AFTER UPDATE OF state,data ON jobs
  WHEN new.state IN ('done','restoring') OR old.state IN ('done','restoring')
  BEGIN
    DELETE FROM blocked WHERE job=new.id;
    INSERT OR IGNORE INTO blocked SELECT * FROM unverified WHERE job=new.id;
  END;
CREATE TRIGGER flag_member AFTER INSERT ON invalid
  BEGIN INSERT OR IGNORE INTO blocked SELECT snap,job FROM members WHERE job=new.job; END;
CREATE TRIGGER clear_member AFTER DELETE ON invalid
  BEGIN
    DELETE FROM blocked WHERE job=old.job;
    INSERT OR IGNORE INTO blocked SELECT * FROM unverified WHERE job=old.job;
  END;
CREATE VIEW ready_snapshots AS SELECT s.* FROM snapshots s JOIN snap_summary z ON s.id=z.snap
  WHERE z.files>0 AND NOT EXISTS(SELECT 1 FROM unfinished WHERE snap=s.id)
  AND NOT EXISTS(SELECT 1 FROM blocked WHERE snap=s.id);
CREATE VIEW live_pins AS SELECT remote FROM pinned WHERE kit IS NOT NULL OR expires IS NULL OR expires>CAST(strftime('%s','now') AS INTEGER);
";

// Full-text history search. Only installed when this SQLite build has FTS5 trigram.
const FTS: &str = "
CREATE TRIGGER history_add AFTER UPDATE OF state ON jobs
  WHEN new.state IN ('done','restoring') AND old.state NOT IN ('done','restoring')
  BEGIN INSERT OR REPLACE INTO history_fts(rowid,path) VALUES(new.id,json_extract(new.data,'$.path')); END;
CREATE TRIGGER history_insert AFTER INSERT ON jobs WHEN new.state IN ('done','restoring')
  BEGIN INSERT OR REPLACE INTO history_fts(rowid,path) VALUES(new.id,json_extract(new.data,'$.path')); END;
CREATE TRIGGER history_drop AFTER DELETE ON jobs
  BEGIN DELETE FROM history_fts WHERE rowid=old.id; END;
";

fn columns(db: &Connection, table: &str) -> Result<Vec<String>> {
    let mut q = db.prepare(&format!("SELECT name FROM pragma_table_xinfo('{table}')"))?;
    Ok(q.query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
fn has(db: &Connection, kind: &str, name: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type=? AND name=?)",
        [kind, name],
        |r| r.get(0),
    )?)
}
// Runs a step, skipping `ALTER TABLE t ADD COLUMN c` when `c` already exists so
// a step interrupted by a crash before `user_version` moved can simply run again.
fn run_step(db: &Connection, step: &str) -> Result<()> {
    for stmt in step.split(";\n").map(str::trim).filter(|s| !s.is_empty()) {
        let words: Vec<&str> = stmt.split_whitespace().take(6).collect();
        if let ["ALTER", "TABLE", table, "ADD", "COLUMN", name] = words[..]
            && columns(db, table)?.iter().any(|c| c == name)
        {
            continue;
        }
        db.execute_batch(stmt)?;
    }
    Ok(())
}
fn fts_available(db: &Connection) -> bool {
    db.execute_batch(
        "CREATE VIRTUAL TABLE IF NOT EXISTS temp.fts_probe USING fts5(x, tokenize='trigram'); DROP TABLE temp.fts_probe;",
    )
    .is_ok()
}
fn fingerprint(fts: bool) -> String {
    let mut h = Sha256::new();
    h.update(DEFINITIONS);
    if fts {
        h.update(FTS);
    }
    hex::encode(h.finalize())
}

/// Brings any catalog from 0.5 onwards up to `VERSION`. A newer catalog is refused.
pub fn migrate(db: &Connection) -> Result<()> {
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(
        version <= VERSION,
        "This catalog was written by a newer Jalantol. Upgrade before opening it"
    );
    let fts = fts_available(db);
    let defs = fingerprint(fts);
    let saved: Option<String> = if has(db, "table", "meta")? {
        db.query_row("SELECT v FROM meta WHERE k='schema_defs'", [], |r| r.get(0))
            .optional()?
    } else {
        None
    };
    if version == VERSION && saved.as_deref() == Some(defs.as_str()) {
        return Ok(());
    }
    // Enable incremental vacuum on new catalogs so `PRAGMA incremental_vacuum` in
    // `compact()` actually reclaims freed pages online.
    if version == 0 {
        db.execute_batch("PRAGMA auto_vacuum=INCREMENTAL;")?;
    }
    db.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| -> Result<()> {
        // Derived objects reference tables the ladder may rename. Drop them all first.
        let derived = db
            .prepare("SELECT type,name FROM sqlite_master WHERE type IN ('view','trigger') AND name NOT LIKE 'sqlite_%'")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (kind, name) in derived {
            db.execute_batch(&format!(
                "DROP {} IF EXISTS \"{name}\"",
                kind.to_uppercase()
            ))?;
        }
        if version < 1 {
            db.execute_batch(BASE)?;
        }
        if version < 2 {
            run_step(db, STEP2)?;
        }
        if version < 3 {
            run_step(db, STEP3)?;
        }
        if version < 4 {
            run_step(db, STEP4)?;
            if has(db, "table", "members")? {
                db.execute_batch("ALTER TABLE members RENAME TO members_v3")?;
                let snaps = db
                    .prepare("SELECT DISTINCT snap FROM members_v3 ORDER BY snap")?
                    .query_map([], |r| r.get::<_, i64>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for snap in snaps {
                    members::stage_begin(db)?;
                    db.execute(
                        "INSERT OR IGNORE INTO stage_members SELECT job FROM members_v3 WHERE snap=?",
                        [snap],
                    )?;
                    members::seal_parts(db, snap, None)?;
                }
                db.execute_batch("DROP TABLE members_v3")?;
            }
        }
        if version < 5 && fts {
            db.execute_batch(
                "CREATE VIRTUAL TABLE IF NOT EXISTS history_fts USING fts5(path, tokenize='trigram');
                 DELETE FROM history_fts;
                 INSERT INTO history_fts(rowid,path) SELECT id,json_extract(data,'$.path') FROM jobs WHERE state IN ('done','restoring');",
            )?;
        }
        if version < 6 {
            run_step(db, STEP6)?;
        }
        if version < 7 {
            run_step(db, STEP7)?;
        }
        if fts && !has(db, "table", "history_fts")? {
            db.execute_batch(
                "CREATE VIRTUAL TABLE history_fts USING fts5(path, tokenize='trigram');
                 INSERT INTO history_fts(rowid,path) SELECT id,json_extract(data,'$.path') FROM jobs WHERE state IN ('done','restoring');",
            )?;
        }
        db.execute_batch(DEFINITIONS)?;
        if fts {
            db.execute_batch(FTS)?;
        }
        db.execute(
            "INSERT OR REPLACE INTO meta VALUES('schema_defs',?)",
            [&defs],
        )?;
        db.execute(
            "INSERT OR REPLACE INTO meta VALUES('fts',?)",
            [if fts { "1" } else { "0" }],
        )?;
        db.execute_batch(&format!("PRAGMA user_version={VERSION}"))?;
        Ok(())
    })();
    match result {
        Ok(()) => db.execute_batch("COMMIT")?,
        Err(e) => {
            let _ = db.execute_batch("ROLLBACK");
            return Err(e.context("catalog upgrade failed; the catalog was left unchanged"));
        }
    }
    Ok(())
}
