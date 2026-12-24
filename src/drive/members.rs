//! Structurally shared snapshot membership.
//!
//! A snapshot is a list of parts, one per source directory (or per hash bucket
//! of a very large directory). Each part points to a content-addressed set of
//! job IDs, so an unchanged directory costs one row per snapshot instead of one
//! row per file, and every snapshot carries a Merkle-style root digest.
//! Readers keep using the `members(snap, job)` view.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Directories with more files than this are split into hash buckets.
const SPLIT_OVER: usize = 1024;
const BUCKETS: u8 = 64;
/// Pseudo directory for members whose job row no longer exists.
const ORPHAN: &str = "\u{0}orphan/";

fn split(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(i) => (&path[..=i], &path[i + 1..]),
        None => ("", path),
    }
}
fn part_key(dir: &str, bucket: u8) -> String {
    format!("{dir}\u{1}{bucket}")
}
fn bucket(name: &str) -> u8 {
    Sha256::digest(name.as_bytes())[0] % BUCKETS
}
/// Range of part keys that belong to exactly one directory.
fn dir_range(dir: &str) -> (String, String) {
    (format!("{dir}\u{1}"), format!("{dir}\u{2}"))
}

/// Empties the staging table that collects the jobs of the snapshot being written.
pub fn stage_begin(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS stage_members(job INTEGER PRIMARY KEY); DELETE FROM stage_members;",
    )?;
    Ok(())
}
pub fn stage(db: &Connection, job: i64) -> Result<()> {
    db.prepare_cached("INSERT OR IGNORE INTO stage_members VALUES(?)")?
        .execute([job])?;
    Ok(())
}

fn set_digest(jobs: impl IntoIterator<Item = i64>) -> [u8; 32] {
    let mut h = Sha256::new();
    for j in jobs {
        h.update(j.to_be_bytes());
    }
    h.finalize().into()
}

/// Root over parts in key order, each as (key, set digest).
fn root_digest<'a>(parts: impl IntoIterator<Item = (&'a str, &'a [u8; 32])>) -> String {
    let mut root = Sha256::new();
    for (part, digest) in parts {
        root.update((part.len() as u32).to_be_bytes());
        root.update(part.as_bytes());
        root.update(digest);
    }
    hex::encode(root.finalize())
}

/// Groups one directory's members (name -> job) into parts, as `seal` stores them.
fn groups(names: BTreeMap<&str, i64>) -> BTreeMap<u8, BTreeSet<i64>> {
    let mut groups: BTreeMap<u8, BTreeSet<i64>> = BTreeMap::new();
    let split_dir = names.len() > SPLIT_OVER;
    for (name, job) in names {
        groups
            .entry(if split_dir { bucket(name) } else { 0 })
            .or_default()
            .insert(job);
    }
    groups
}

/// The root digest `seal` records for a membership of (job, path) pairs, so a
/// copy of the membership (a recovery kit) can be checked without the catalog.
pub fn root_of<'a>(members: impl IntoIterator<Item = (i64, &'a str)>) -> String {
    let mut dirs: BTreeMap<&str, BTreeMap<&str, i64>> = BTreeMap::new();
    for (job, path) in members {
        let (dir, name) = split(path);
        dirs.entry(dir).or_default().insert(name, job);
    }
    let mut parts = BTreeMap::new();
    for (dir, names) in dirs {
        for (b, jobs) in groups(names) {
            parts.insert(part_key(dir, b), set_digest(jobs));
        }
    }
    root_digest(parts.iter().map(|(k, d)| (k.as_str(), d)))
}

/// Checks the stored membership: every shared set still hashes to its digest,
/// and every snapshot root still covers its parts. Each set is read once, however
/// many snapshots share it.
pub fn verify(db: &Connection) -> Result<()> {
    // A catalog from before shared membership (checked before its upgrade) has none.
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='member_sets')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    let mut digests = BTreeMap::new();
    {
        let mut q = db.prepare("SELECT id,digest FROM member_sets")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let digest: Vec<u8> = r.get(1)?;
            let digest: [u8; 32] = digest
                .try_into()
                .map_err(|_| anyhow::anyhow!("membership set has a malformed digest"))?;
            digests.insert(r.get::<_, i64>(0)?, digest);
        }
    }
    let mut q = db.prepare("SELECT set_id,job FROM member_items ORDER BY set_id,job")?;
    let mut rows = q.query([])?;
    let mut current: Option<(i64, Sha256)> = None;
    let mut seen = BTreeSet::new();
    let mut finish = |set: i64, h: Sha256| -> Result<()> {
        let got: [u8; 32] = h.finalize().into();
        ensure!(
            digests.get(&set) == Some(&got),
            "membership set {set} does not match its digest"
        );
        seen.insert(set);
        Ok(())
    };
    while let Some(r) = rows.next()? {
        let (set, job): (i64, i64) = (r.get(0)?, r.get(1)?);
        match &mut current {
            Some((id, h)) if *id == set => h.update(job.to_be_bytes()),
            _ => {
                if let Some((id, h)) = current.take() {
                    finish(id, h)?;
                }
                let mut h = Sha256::new();
                h.update(job.to_be_bytes());
                current = Some((set, h));
            }
        }
    }
    if let Some((id, h)) = current {
        finish(id, h)?;
    }
    // A set is never empty: one without any items lost every member.
    if let Some(set) = digests.keys().find(|id| !seen.contains(*id)) {
        bail!("membership set {set} does not match its digest");
    }
    let mut snaps = db.prepare("SELECT id,root FROM snapshots WHERE root IS NOT NULL")?;
    let mut parts = db.prepare(
        "SELECT p.part,s.digest FROM snapshot_parts p JOIN member_sets s ON s.id=p.set_id WHERE p.snap=? ORDER BY p.part",
    )?;
    let mut rows = snaps.query([])?;
    while let Some(r) = rows.next()? {
        let (snap, root): (i64, String) = (r.get(0)?, r.get(1)?);
        let listed = parts
            .query_map([snap], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut items = Vec::with_capacity(listed.len());
        for (part, digest) in listed {
            let digest: [u8; 32] = digest
                .try_into()
                .map_err(|_| anyhow::anyhow!("membership set has a malformed digest"))?;
            items.push((part, digest));
        }
        ensure!(
            root_digest(items.iter().map(|(k, d)| (k.as_str(), d))) == root,
            "snapshot {snap} membership does not match its root"
        );
    }
    Ok(())
}

fn store_set(db: &Connection, jobs: &BTreeSet<i64>) -> Result<(i64, [u8; 32])> {
    let digest = set_digest(jobs.iter().copied());
    if let Some(id) = db
        .prepare_cached("SELECT id FROM member_sets WHERE digest=?")?
        .query_row([&digest[..]], |r| r.get::<_, i64>(0))
        .optional()?
    {
        return Ok((id, digest));
    }
    db.prepare_cached("INSERT INTO member_sets(digest,n) VALUES(?,?)")?
        .execute(params![&digest[..], jobs.len()])?;
    let id = db.last_insert_rowid();
    let mut add = db.prepare_cached("INSERT INTO member_items VALUES(?,?)")?;
    for j in jobs {
        add.execute(params![id, j])?;
    }
    Ok((id, digest))
}

/// Writes snapshot `snap` from the staged jobs. With a base snapshot, staged jobs
/// replace the base members at the `touched` paths and every untouched directory
/// is shared with the base. Returns the snapshot's root digest.
pub fn seal(db: &Connection, snap: i64, base: Option<(i64, &BTreeSet<String>)>) -> Result<String> {
    let root = seal_parts(db, snap, base)?;
    db.execute(
        "INSERT OR IGNORE INTO blocked SELECT * FROM unverified WHERE snap=?",
        [snap],
    )?;
    Ok(root)
}
/// `seal` without updating `blocked`: used by the schema upgrade, which keeps
/// the existing rows and runs while the views are being rebuilt.
pub fn seal_parts(
    db: &Connection,
    snap: i64,
    base: Option<(i64, &BTreeSet<String>)>,
) -> Result<String> {
    ensure!(
        !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM snapshot_parts WHERE snap=?)",
            [snap],
            |r| r.get::<_, bool>(0)
        )?,
        "snapshot already sealed"
    );
    // Directory -> (name -> job) for the final membership of every rebuilt directory.
    let mut dirs: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    {
        let mut q = db
            .prepare("SELECT s.job,j.j_path FROM stage_members s LEFT JOIN jobs j ON j.id=s.job")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let job: i64 = r.get(0)?;
            // A member whose job row is gone keeps blocking its snapshot, as before.
            let path = r
                .get::<_, Option<String>>(1)?
                .unwrap_or_else(|| format!("{ORPHAN}{job}"));
            let (dir, name) = split(&path);
            dirs.entry(dir.to_owned())
                .or_default()
                .insert(name.to_owned(), job);
        }
    }
    let mut parts: BTreeMap<String, (i64, [u8; 32])> = BTreeMap::new();
    if let Some((base, touched)) = base {
        let touched_dirs: BTreeSet<String> = touched
            .iter()
            .map(|p| split(p).0.to_owned())
            .chain(dirs.keys().cloned())
            .collect();
        // Rebuilt directories start from the base membership minus touched paths.
        let mut q = db.prepare(
            "SELECT i.job,j.j_path FROM snapshot_parts p JOIN member_items i ON i.set_id=p.set_id
             LEFT JOIN jobs j ON j.id=i.job WHERE p.snap=? AND p.part>=? AND p.part<?",
        )?;
        for dir in &touched_dirs {
            let (lo, hi) = dir_range(dir);
            let mut rows = q.query(params![base, lo, hi])?;
            let entry = dirs.entry(dir.clone()).or_default();
            while let Some(r) = rows.next()? {
                let job: i64 = r.get(0)?;
                let path = r
                    .get::<_, Option<String>>(1)?
                    .unwrap_or_else(|| format!("{ORPHAN}{job}"));
                if touched.contains(&path) {
                    continue;
                }
                entry.entry(split(&path).1.to_owned()).or_insert(job);
            }
        }
        // Untouched directories are shared with the base as-is.
        let mut q = db.prepare(
            "SELECT p.part,p.set_id,s.digest FROM snapshot_parts p JOIN member_sets s ON s.id=p.set_id WHERE p.snap=?",
        )?;
        let mut rows = q.query([base])?;
        while let Some(r) = rows.next()? {
            let part: String = r.get(0)?;
            let dir = part.split('\u{1}').next().unwrap_or_default();
            if touched_dirs.contains(dir) {
                continue;
            }
            let digest: Vec<u8> = r.get(2)?;
            parts.insert(
                part,
                (
                    r.get(1)?,
                    digest
                        .try_into()
                        .map_err(|_| anyhow::anyhow!("bad set digest"))?,
                ),
            );
        }
    }
    for (dir, names) in dirs {
        if names.is_empty() {
            continue;
        }
        let names = names.iter().map(|(n, j)| (n.as_str(), *j)).collect();
        for (b, jobs) in groups(names) {
            parts.insert(part_key(&dir, b), store_set(db, &jobs)?);
        }
    }
    let mut add = db.prepare_cached("INSERT INTO snapshot_parts VALUES(?,?,?)")?;
    for (part, (set, _)) in &parts {
        add.execute(params![snap, part, set])?;
    }
    let root = root_digest(parts.iter().map(|(k, (_, d))| (k.as_str(), d)));
    db.execute(
        "UPDATE snapshots SET root=? WHERE id=?",
        params![root, snap],
    )?;
    db.execute("DELETE FROM stage_members", [])?;
    Ok(root)
}

/// Removes a snapshot's membership. Shared sets are reclaimed later by `collect`.
pub fn drop_snapshot(db: &Connection, snap: i64) -> Result<()> {
    db.execute("DELETE FROM snapshot_parts WHERE snap=?", [snap])?;
    db.execute("DELETE FROM blocked WHERE snap=?", [snap])?;
    Ok(())
}

/// Deletes member sets that no snapshot references any more.
pub fn collect(db: &Connection) -> Result<usize> {
    db.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS orphan_sets(id INTEGER PRIMARY KEY); DELETE FROM orphan_sets;
         INSERT INTO orphan_sets SELECT id FROM member_sets s WHERE NOT EXISTS(SELECT 1 FROM snapshot_parts p WHERE p.set_id=s.id);
         DELETE FROM member_items WHERE set_id IN (SELECT id FROM orphan_sets);",
    )?;
    Ok(db.execute(
        "DELETE FROM member_sets WHERE id IN (SELECT id FROM orphan_sets)",
        [],
    )?)
}
