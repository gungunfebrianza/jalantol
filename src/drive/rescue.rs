//! Restoring straight from Google Drive when neither the catalog nor a recovery
//! kit is left. Every object Jalantol uploads carries its kind, plaintext
//! length and the path it was uploaded for, and encrypted frames are bound to
//! the object's Drive ID, so each file can be checked without the catalog:
//! encrypted ones by their authenticated frames, plain ones by SHA-256. A path
//! that reused another path's object has a small `.jtref` marker instead.
use super::{
    transfer::{CHUNK, OVERHEAD},
    *,
};
use crate::files;
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::Read,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};

const FOLDER: &str = "application/vnd.google-apps.folder";
/// Where agents keep copies of their recovery kits, beside the device folders.
/// Device names never contain spaces, so this cannot be a device's folder.
pub const KITS: &str = "Jalantol/Recovery kits";
/// Downloads at once. Each holds at most one 8 MiB frame in memory.
const WORKERS: usize = 4;

#[derive(Clone)]
struct Found {
    /// The object whose bytes are this file: a `.jtref` marker names another.
    object: String,
    rel: String,
    encrypted: bool,
    /// Encrypted so that the same file gives the same bytes again.
    repeatable: bool,
    /// Plaintext bytes, as recorded at upload.
    length: u64,
    /// Bytes stored on Drive.
    size: u64,
    /// Drive's SHA-256 of what it stores now.
    checksum: Option<String>,
    /// The plaintext SHA-256 recorded at upload (plain files since 0.8.2).
    original: Option<String>,
    created: DateTime<Utc>,
    /// When the backup run that uploaded it began (uploads since 0.8.4).
    run: Option<i64>,
    /// Drive name or folder no longer match the path recorded at upload.
    moved: bool,
}

/// What a device left on Drive, newest version per path.
struct Inventory {
    top: String,
    newest: BTreeMap<String, Found>,
    /// Every version seen, before `--before` is applied: upload time, run, path.
    all: Vec<(DateTime<Utc>, Option<i64>, String)>,
    older: u64,
    later: u64,
    other: u64,
    /// Items whose names are hidden with a key that was not given.
    locked: u64,
}

/// Which versions to look at.
pub struct Pick<'a> {
    pub device: &'a str,
    pub dest: Option<&'a str>,
    /// Only versions uploaded before this time.
    pub before: Option<DateTime<Utc>>,
    /// Reads names hidden with `--hide-names`.
    pub key: Option<&'a [u8; 32]>,
}

/// `--before`: a day (local midnight), a local time (`2026-12-20 08:00`), or an RFC 3339 time.
pub fn parse_before(text: &str) -> Result<DateTime<Utc>> {
    let text = text.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(text) {
        return Ok(t.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(text, fmt) {
            return Ok(dt
                .and_local_timezone(chrono::Local)
                .earliest()
                .context("that local time does not exist")?
                .with_timezone(&Utc));
        }
    }
    let day = chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").context(
        "give a date like 2026-12-20, a local time like \"2026-12-20 08:00\", or an RFC 3339 time like 2026-12-20T08:00:00+07:00",
    )?;
    let midnight = day.and_hms_opt(0, 0, 0).context("bad date")?;
    Ok(midnight
        .and_local_timezone(chrono::Local)
        .earliest()
        .context("that local time does not exist")?
        .with_timezone(&Utc))
}

/// Drive bytes for `length` plaintext bytes, as uploads lay them out.
fn stored(length: u64, encrypted: bool) -> u64 {
    if encrypted {
        length + length.div_ceil(CHUNK - OVERHEAD).max(1) * OVERHEAD
    } else {
        length
    }
}

fn plain_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != ".."
}

fn kind(props: &Value) -> Option<bool> {
    match props["jalantol"].as_str() {
        Some("plain-v1") => Some(false),
        Some("encrypted-v1" | "encrypted-v2") => Some(true),
        _ => None,
    }
}

fn repeatable(props: &Value) -> bool {
    props["jalantol"] == "encrypted-v2"
}

fn number(v: &Value) -> Option<u64> {
    v.as_str().and_then(|n| n.parse().ok())
}

fn scan(google: &google::Google, pick: &Pick, keep_all: bool) -> Result<Inventory> {
    let mut top = format!("Jalantol/{}", pick.device);
    if let Some(d) = pick.dest {
        ensure!(
            plain_name(d),
            "give one destination folder name, e.g. Archive"
        );
        top = format!("{top}/{d}");
    }
    // Every copy of the folder: older agents could make one twice.
    let mut starts = google.find_folders(&top)?;
    if let (Some(d), Some(key)) = (pick.dest, pick.key) {
        let hidden = transfer::hide_name(key, "", d)?;
        starts.extend(google.find_folders(&format!("Jalantol/{}/{hidden}", pick.device))?);
    }
    ensure!(
        !starts.is_empty(),
        "no {top} folder made by Jalantol in this Drive account"
    );
    let mut inv = Inventory {
        top,
        newest: BTreeMap::new(),
        all: vec![],
        older: 0,
        later: 0,
        other: 0,
        locked: 0,
    };
    // Objects named by `.jtref` markers, looked up once each.
    let mut targets: BTreeMap<String, Option<Value>> = BTreeMap::new();
    let prefix = pick.dest.unwrap_or_default().to_owned();
    let mut stack: Vec<(String, String)> =
        starts.into_iter().map(|s| (s, prefix.clone())).collect();
    while let Some((folder, prefix)) = stack.pop() {
        for item in google.children(&folder)? {
            let name = item["name"].as_str().unwrap_or_default();
            let shown = match transfer::show_name(pick.key, &prefix, name) {
                transfer::Name::Plain => name.to_owned(),
                transfer::Name::Shown(name) => name,
                transfer::Name::Locked => {
                    inv.locked += 1;
                    continue;
                }
            };
            let name = shown.as_str();
            let id = item["id"].as_str().unwrap_or_default();
            if !plain_name(name) || !google::valid_id(id) {
                inv.other += 1;
                continue;
            }
            let rel = if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            };
            if item["mimeType"] == FOLDER {
                stack.push((id.to_owned(), rel));
                continue;
            }
            let props = &item["appProperties"];
            let created = item["createdTime"]
                .as_str()
                .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                .map(|t| t.with_timezone(&Utc));
            let Some(created) = created else {
                inv.other += 1;
                continue;
            };
            let found = if props["jalantol"] == "ref-v1" {
                let (Some(rel), Some(target), Some(length)) = (
                    rel.strip_suffix(".jtref"),
                    props["target"].as_str().filter(|t| google::valid_id(t)),
                    number(&props["length"]),
                ) else {
                    inv.other += 1;
                    continue;
                };
                if !targets.contains_key(target) {
                    targets.insert(target.to_owned(), google.meta(target)?);
                }
                // A shared object since moved to the Trash: that version is gone.
                let Some(meta) = targets[target].as_ref().filter(|m| m["trashed"] != true) else {
                    inv.other += 1;
                    continue;
                };
                let (Some(encrypted), Some(size)) =
                    (kind(&meta["appProperties"]), number(&meta["size"]))
                else {
                    inv.other += 1;
                    continue;
                };
                if number(&meta["appProperties"]["length"]) != Some(length) {
                    inv.other += 1;
                    continue;
                }
                Found {
                    object: target.to_owned(),
                    rel: rel.to_owned(),
                    encrypted,
                    repeatable: repeatable(&meta["appProperties"]),
                    length,
                    size,
                    checksum: meta["sha256Checksum"].as_str().map(String::from),
                    original: meta["appProperties"]["sha256"].as_str().map(String::from),
                    created,
                    run: number(&props["run"]).map(|r| r as i64),
                    moved: false,
                }
            } else {
                let Some(encrypted) = kind(props) else {
                    inv.other += 1;
                    continue;
                };
                let rel = if encrypted {
                    match rel.strip_suffix(".jtenc") {
                        Some(r) => r.to_owned(),
                        None => {
                            inv.other += 1;
                            continue;
                        }
                    }
                } else {
                    rel
                };
                let (Some(length), Some(size)) = (number(&props["length"]), number(&item["size"]))
                else {
                    inv.other += 1;
                    continue;
                };
                Found {
                    object: id.to_owned(),
                    rel,
                    encrypted,
                    repeatable: repeatable(props),
                    length,
                    size,
                    checksum: item["sha256Checksum"].as_str().map(String::from),
                    original: props["sha256"].as_str().map(String::from),
                    created,
                    run: number(&props["run"]).map(|r| r as i64),
                    moved: false,
                }
            };
            let mut found = found;
            if files::validate(&found.rel).is_err() {
                inv.other += 1;
                continue;
            }
            // Uploads since 0.8.2 record their path. Objects without it predate that.
            if let Some(tag) = props["path"].as_str() {
                let is = |path: &str| tag == hex::encode(Sha256::digest(path));
                found.moved = !is(&found.rel)
                    && !match pick.key {
                        Some(key) => is(&transfer::hide_path(key, &found.rel)?),
                        None => false,
                    };
            }
            if keep_all {
                inv.all.push((found.created, found.run, found.rel.clone()));
            }
            if pick.before.is_some_and(|b| found.created >= b) {
                inv.later += 1;
                continue;
            }
            // Each new version is a new object beside the old ones: keep the newest.
            match inv.newest.get(&found.rel) {
                Some(f) if (f.created, &f.object) >= (found.created, &found.object) => {
                    inv.older += 1
                }
                Some(_) => {
                    inv.older += 1;
                    inv.newest.insert(found.rel.clone(), found);
                }
                None => {
                    inv.newest.insert(found.rel.clone(), found);
                }
            }
        }
    }
    ensure!(
        inv.locked == 0 || !inv.newest.is_empty(),
        "{}",
        locked(&inv)
    );
    Ok(inv)
}

fn date(t: &DateTime<Utc>) -> String {
    t.with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

/// `--list`: what a restore would bring back, without downloading anything.
pub fn list(google: &google::Google, pick: &Pick) -> Result<String> {
    let inv = scan(google, pick, false)?;
    ensure!(
        !inv.newest.is_empty(),
        "no Jalantol backups found under {}",
        inv.top
    );
    let mut out = String::from("Uploaded          Encrypted        Size  Path\n");
    for f in inv.newest.values() {
        out.push_str(&format!(
            "{}  {:<9}  {:>10}  {}{}\n",
            date(&f.created),
            if f.encrypted { "yes" } else { "no" },
            crate::client::size(f.length),
            f.rel,
            if f.moved {
                "  (renamed or moved in Drive)"
            } else {
                ""
            }
        ));
    }
    out.push_str(&format!(
        "{} files, {}",
        inv.newest.len(),
        crate::client::size(inv.newest.values().map(|f| f.length).sum())
    ));
    out.push_str(&notes(&inv, pick));
    Ok(out)
}

fn locked(inv: &Inventory) -> String {
    format!(
        "{} files or folders have hidden names that only their backup key can read: set JALANTOL_BACKUP_KEY or run jalantol drive keys set backup",
        inv.locked
    )
}

fn notes(inv: &Inventory, pick: &Pick) -> String {
    let mut out = String::new();
    if inv.older > 0 {
        out.push_str(&format!(
            "\n{} older versions left on Drive: --before DATE or a recovery kit restores those",
            inv.older
        ));
    }
    if let Some(b) = pick.before.filter(|_| inv.later > 0) {
        out.push_str(&format!(
            "\n{} versions uploaded from {} on left out",
            inv.later,
            date(&b)
        ));
    }
    if inv.other > 0 {
        out.push_str(&format!("\n{} other items skipped", inv.other));
    }
    if inv.locked > 0 {
        out.push_str(&format!("\n{}", locked(inv)));
    }
    out
}

/// Uploads without a recorded run (before 0.8.4) that are this close belong
/// to the same backup run.
const RUN_GAP: i64 = 30 * 60;

/// `--before` for a run's start: local, with its offset, to the second, or to
/// the microsecond when the run before ended within that same second.
fn before_arg(t: &DateTime<Utc>, after: Option<&DateTime<Utc>>) -> String {
    let local = t.with_timezone(&chrono::Local);
    let second = t.timestamp();
    if after.is_some_and(|a| a.timestamp() == second) {
        local.format("%Y-%m-%dT%H:%M:%S%.6f%:z").to_string()
    } else {
        local.format("%Y-%m-%dT%H:%M:%S%:z").to_string()
    }
}

/// `--timeline`: what each backup run uploaded, and the `--before` value that
/// restores the files as they were before it. A run that changed most files
/// at once is marked: ransomware, or a big reorganisation.
pub fn timeline(google: &google::Google, pick: &Pick) -> Result<String> {
    let inv = scan(
        google,
        &Pick {
            device: pick.device,
            dest: pick.dest,
            before: None,
            key: pick.key,
        },
        true,
    )?;
    ensure!(
        !inv.all.is_empty(),
        "no Jalantol backups found under {}",
        inv.top
    );
    let mut items = inv.all;
    items.sort();
    // (start, end, paths)
    let mut runs: Vec<(DateTime<Utc>, DateTime<Utc>, BTreeSet<String>)> = vec![];
    let mut by_run: BTreeMap<i64, usize> = BTreeMap::new();
    let mut loose: Option<usize> = None;
    for (at, run, rel) in items {
        let i = match run {
            Some(r) => *by_run.entry(r).or_insert_with(|| {
                runs.push((at, at, BTreeSet::new()));
                runs.len() - 1
            }),
            None => match loose {
                Some(i) if (at - runs[i].1).num_seconds() <= RUN_GAP => i,
                _ => {
                    runs.push((at, at, BTreeSet::new()));
                    loose = Some(runs.len() - 1);
                    runs.len() - 1
                }
            },
        };
        let r = &mut runs[i];
        r.0 = r.0.min(at);
        r.1 = r.1.max(at);
        r.2.insert(rel);
    }
    runs.sort_by_key(|r| r.0);
    let mut out = String::from(
        "Run started        Files    New  Changed  Renamed  Restore as before this run\n",
    );
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut last_end: Option<DateTime<Utc>> = None;
    for (start, end, paths) in &runs {
        let changed = paths.iter().filter(|p| seen.contains(*p)).count() as u64;
        // An earlier file back under a longer name, as `a.docx` becomes
        // `a.docx.locked` when ransomware encrypts it into a new file.
        let renamed = paths
            .iter()
            .filter(|p| !seen.contains(*p))
            .filter(|p| {
                p.rsplit_once('.')
                    .is_some_and(|(stem, _)| seen.contains(stem))
            })
            .count() as u64;
        let known = seen.len() as u64;
        let hit = changed + renamed;
        let flag = if hit >= guard::MIN_FILES && hit * 2 >= known {
            format!(
                "  <- {hit} of {known} earlier files {} at once",
                match (changed, renamed) {
                    (_, 0) => "changed",
                    (0, _) => "renamed",
                    _ => "changed or renamed",
                }
            )
        } else {
            String::new()
        };
        out.push_str(&format!(
            "{}  {:>5}  {:>5}  {:>7}  {:>7}  --before {}{flag}\n",
            date(start),
            paths.len(),
            paths.len() as u64 - changed - renamed,
            changed,
            renamed,
            before_arg(start, last_end.as_ref())
        ));
        seen.extend(paths.iter().cloned());
        last_end = Some(last_end.map_or(*end, |l| l.max(*end)));
    }
    out.push_str(&format!(
        "{} runs, {} files. To see a run's files: --before VALUE --list; to compare them with a folder: --before VALUE --compare FOLDER",
        runs.len(),
        seen.len()
    ));
    Ok(out)
}

fn files_word(n: usize) -> String {
    if n == 1 {
        "1 file".into()
    } else {
        format!("{n} files")
    }
}

/// Feeds downloaded bytes to a hash instead of a file.
struct Hashing(Sha256);
impl Write for Hashing {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn file_hash(path: &Path) -> Result<String> {
    let mut f = fs::File::open(path)?;
    let mut h = Sha256::new();
    transfer::hash_reader(&mut f, &mut h)?;
    Ok(hex::encode(h.finalize()))
}

/// Files under `root`, as `/`-separated paths, at most `limit`.
fn local_files(root: &Path, limit: usize) -> Result<Vec<String>> {
    let mut out = vec![];
    let mut stack = vec![(root.to_owned(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        for e in fs::read_dir(&dir)? {
            let e = e?;
            let Some(name) = e.file_name().to_str().map(String::from) else {
                continue;
            };
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let kind = e.file_type()?;
            if kind.is_dir() {
                stack.push((e.path(), rel));
            } else if kind.is_file() {
                out.push(rel);
                if out.len() >= limit {
                    stack.clear();
                    break;
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

/// `--compare FOLDER`: which files in a folder differ from the backup, without
/// writing anything. Sizes are compared first; a plain file with a recorded
/// SHA-256 is hashed locally; anything else is downloaded into a hash. FOLDER
/// is the backed-up folder itself or a restore of it, with or without the
/// destination folder (Archive) at its top.
pub fn compare(
    google: &google::Google,
    pick: &Pick,
    folder: &Path,
    backup: Option<&[u8; 32]>,
    quick: bool,
) -> Result<String> {
    ensure!(folder.is_dir(), "{} is not a folder", folder.display());
    let root = folder.canonicalize()?;
    let inv = scan(google, pick, false)?;
    ensure!(
        !inv.newest.is_empty(),
        "no Jalantol backups found under {}",
        inv.top
    );
    // Where each backed-up path is in the folder: whole, or without its destination.
    let here = |rel: &str| -> Result<Option<(String, std::path::PathBuf)>> {
        let rest = rel.split_once('/').map(|(_, r)| r);
        for r in std::iter::once(rel).chain(rest) {
            let p = files::resolve(&root, r)?;
            if fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) {
                return Ok(Some((r.to_owned(), p)));
            }
        }
        Ok(None)
    };
    let todo: Vec<&Found> = inv.newest.values().collect();
    let results = std::sync::Mutex::new(vec![]);
    let next = AtomicUsize::new(0);
    // A large backup takes a while: show how far it got, on a terminal only.
    let progress = std::io::IsTerminal::is_terminal(&std::io::stderr());
    let done = AtomicUsize::new(0);
    let shown = std::sync::Mutex::new(std::time::Instant::now());
    std::thread::scope(|s| {
        for _ in 0..WORKERS.min(todo.len()) {
            s.spawn(|| {
                while let Some(f) = todo.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let verdict = (|| -> Result<(&'static str, Option<String>, String)> {
                        let Some((local, path)) = here(&f.rel)? else {
                            return Ok(("MISSING", None, String::new()));
                        };
                        let len = fs::metadata(&path)?.len();
                        if len != f.length {
                            let (a, b) = (crate::client::size(len), crate::client::size(f.length));
                            // Sizes that round alike are shown in bytes.
                            let (a, b) = if a == b {
                                (format!("{len} bytes"), format!("{} bytes", f.length))
                            } else {
                                (a, b)
                            };
                            return Ok((
                                "DIFFERENT",
                                Some(local),
                                format!("  ({a} here, {b} in the backup)"),
                            ));
                        }
                        if quick {
                            return Ok(("SAME", Some(local), String::new()));
                        }
                        let ours = file_hash(&path)?;
                        let theirs = match (&f.original, f.encrypted) {
                            (Some(h), false) => h.clone(),
                            _ => {
                                ensure!(!f.moved, "renamed or moved in Drive after upload");
                                let mut h = Hashing(Sha256::new());
                                fetch(google, f, backup, &mut h)?;
                                hex::encode(h.0.finalize())
                            }
                        };
                        Ok((
                            if ours == theirs { "SAME" } else { "DIFFERENT" },
                            Some(local),
                            String::new(),
                        ))
                    })();
                    results.lock().unwrap().push((f.rel.clone(), verdict));
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if progress {
                        let mut last = shown.lock().unwrap();
                        if last.elapsed() >= Duration::from_secs(1) || n == todo.len() {
                            eprint!("\rChecked {n} of {} files", todo.len());
                            if n == todo.len() {
                                eprintln!();
                            }
                            *last = std::time::Instant::now();
                        }
                    }
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = String::new();
    let (mut same, mut different, mut missing, mut failed) = (0, 0, 0, 0);
    let mut matched = BTreeSet::new();
    for (rel, verdict) in &results {
        match verdict {
            Ok((word, local, note)) => {
                if let Some(l) = local {
                    matched.insert(l.clone());
                }
                match *word {
                    "SAME" => same += 1,
                    "MISSING" => missing += 1,
                    _ => different += 1,
                }
                if *word != "SAME" {
                    out.push_str(&format!("{word:<10} {rel}{note}\n"));
                }
            }
            Err(e) => {
                failed += 1;
                out.push_str(&format!("UNCHECKED  {rel}  ({e:#})\n"));
            }
        }
    }
    let extra: Vec<String> = local_files(&root, 100_000)?
        .into_iter()
        .filter(|l| !matched.contains(l))
        .collect();
    for l in extra.iter().take(20) {
        out.push_str(&format!("NOT IN BACKUP  {l}\n"));
    }
    if extra.len() > 20 {
        out.push_str(&format!(
            "NOT IN BACKUP  ... and {} more\n",
            extra.len() - 20
        ));
    }
    out.push_str(&format!(
        "{} compared with {}{}: {same} same, {different} different, {missing} missing{}; {} here {} not in the backup",
        files_word(results.len()),
        crate::server::shown(&root),
        if quick { " by name and size" } else { "" },
        if failed > 0 { format!(", {failed} unchecked") } else { String::new() },
        files_word(extra.len()),
        if extra.len() == 1 { "is" } else { "are" }
    ));
    out.push_str(&notes(&inv, pick));
    Ok(out)
}

pub fn restore_drive(
    google: &google::Google,
    pick: &Pick,
    output: &Path,
    resume: bool,
    backup: Option<&[u8; 32]>,
) -> Result<String> {
    if output.try_exists()? {
        ensure!(
            resume,
            "choose a new output folder, or add --resume to continue an earlier restore into it"
        );
        ensure!(output.is_dir(), "{} is not a folder", output.display());
    }
    let inv = scan(google, pick, false)?;
    ensure!(
        !inv.newest.is_empty(),
        "no Jalantol backups found under {}",
        inv.top
    );
    let key = if inv.newest.values().any(|f| f.encrypted && !f.moved) {
        Some(backup.context(
            "these backups are encrypted: set JALANTOL_BACKUP_KEY or run jalantol drive keys set backup",
        )?)
    } else {
        None
    };
    fs::create_dir_all(output)?;
    let root = output.canonicalize()?;
    // Files are committed only once they are verified, so one already in
    // place with the recorded length came from an earlier, interrupted run.
    // It may have been edited since, so its contents are checked as well.
    let mut todo = vec![];
    let (mut there, mut size_only) = (0usize, 0usize);
    for f in inv.newest.values() {
        let path = files::resolve(&root, &f.rel)?;
        let kept = match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() && m.len() == f.length => {
                let known = unaltered(f, &path, key);
                size_only += usize::from(known.is_none());
                known.unwrap_or(true)
            }
            _ => false,
        };
        if kept {
            there += 1;
        } else {
            todo.push(f.clone());
        }
    }
    catalog::space(&root, todo.iter().map(|f| f.length).sum())?;
    let total = inv.newest.len();
    let failed = std::sync::Mutex::new(vec![]);
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|s| {
        for _ in 0..WORKERS.min(todo.len()) {
            s.spawn(|| {
                while let Some(f) = todo.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Err(e) = restore_one(google, &root, f, key) {
                        failed.lock().unwrap().push(format!("{}: {e:#}", f.rel));
                    }
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if n % 100 == 0 {
                        eprintln!("{} of {} files checked", n + there, total);
                    }
                }
            });
        }
    });
    let mut failed = failed.into_inner().unwrap();
    failed.sort();
    let missed = failed.len();
    if inv.locked > 0 {
        failed.push(locked(&inv));
    }
    let mut report = format!(
        "Restored and verified {} of {total} files into {}",
        total - missed - size_only,
        crate::server::shown(&root)
    );
    if there > 0 {
        report.push_str(&format!(
            " ({there} were already there from an earlier run)"
        ));
    }
    if size_only > 0 {
        report.push_str(&format!(
            "\n{} already there had the right size, but this older backup has nothing to check the contents with. Run `jalantol drive restore-drive --compare` on the folder to check them.",
            files_word(size_only)
        ));
    }
    report.push_str(&notes(&inv, pick));
    if !failed.is_empty() {
        bail!("{report}\nFailed:\n  {}", failed.join("\n  "));
    }
    Ok(report)
}

/// Whether a file an earlier run put in place still has the backed-up contents,
/// without downloading it. `None` when the backup records nothing to compare with.
fn unaltered(f: &Found, path: &Path, key: Option<&[u8; 32]>) -> Option<bool> {
    if let Some(want) = f.original.as_ref() {
        return Some(files::hash(path).ok().as_ref() == Some(want));
    }
    let want = f.checksum.as_ref()?;
    if !f.encrypted {
        return Some(files::hash(path).ok().as_ref() == Some(want));
    }
    let key = key.filter(|_| f.repeatable)?;
    // Encrypting it again gives the bytes on Drive, if nothing changed.
    let wire = (|| -> Result<String> {
        let mut file = fs::File::open(path)?;
        let mut hash = Sha256::new();
        let mut buf = vec![];
        let mut left = f.length;
        for i in 0..f.size.div_ceil(CHUNK) {
            let n = left.min(CHUNK - OVERHEAD);
            buf.resize(n as usize, 0);
            file.read_exact(&mut buf)?;
            hash.update(auth::seal_frame(key, &buf, &frame_tag(f, i))?);
            left -= n;
        }
        Ok(hex::encode(hash.finalize()))
    })();
    Some(wire.ok().as_ref() == Some(want))
}

/// Binds an encrypted frame to its object, position and file length.
fn frame_tag(f: &Found, i: u64) -> String {
    format!("jalantol-v1/{}/{i}/{}", f.object, f.length)
}

fn restore_one(
    google: &google::Google,
    root: &Path,
    f: &Found,
    key: Option<&[u8; 32]>,
) -> Result<()> {
    ensure!(
        !f.moved,
        "renamed or moved in Drive after upload; a recovery kit restores it by its recorded path"
    );
    let path = files::resolve(root, &f.rel)?;
    // Perhaps edited since an earlier run: that is not ours to overwrite.
    ensure!(
        fs::symlink_metadata(&path).is_err(),
        "the file already there differs from the backup and was kept; move it away and run the restore again with --resume"
    );
    let mut tmp = files::stage(&path)?;
    ensure!(
        tmp.path().canonicalize()?.starts_with(root),
        "unsafe restore folder"
    );
    fetch(google, f, key, &mut tmp)?;
    files::commit(tmp, &path, None)
}

/// Downloads one object and checks it without the catalog.
fn fetch(
    google: &google::Google,
    f: &Found,
    key: Option<&[u8; 32]>,
    mut out: impl Write,
) -> Result<()> {
    ensure!(
        f.size == stored(f.length, f.encrypted),
        "size on Drive does not match the recorded length"
    );
    if f.size == 0 {
        return Ok(());
    }
    let frames = f.size.div_ceil(CHUNK);
    let mut hash = Sha256::new();
    let mut written = 0u64;
    let mut buf = Vec::with_capacity(f.size.min(CHUNK) as usize);
    let mut first = 0;
    while first < frames {
        let last = (first + 16).min(frames);
        let mut stream =
            google.download_range(&f.object, first * CHUNK, (last * CHUNK).min(f.size), f.size)?;
        for i in first..last {
            buf.resize((f.size - i * CHUNK).min(CHUNK) as usize, 0);
            stream.read_exact(&mut buf)?;
            hash.update(&buf);
            if f.encrypted {
                let key = key.context("backup key required")?;
                let plain = auth::unseal(key, &buf, &frame_tag(f, i))
                    .context("wrong backup key, or the object was changed")?;
                written += plain.len() as u64;
                out.write_all(&plain)?;
            } else {
                written += buf.len() as u64;
                out.write_all(&buf)?;
            }
        }
        ensure!(stream.read(&mut [0])? == 0, "extra data after download");
        first = last;
    }
    ensure!(
        written == f.length,
        "restored size differs from the recorded length"
    );
    if !f.encrypted {
        let got = hex::encode(hash.finalize());
        ensure!(
            f.checksum.as_deref().is_none_or(|c| c == got),
            "download checksum failed"
        );
        // Older uploads carry no original hash: Drive's checksum is all there is.
        ensure!(
            f.original.as_deref().is_none_or(|c| c == got),
            "file on Drive differs from the one uploaded"
        );
        ensure!(
            f.checksum.is_some() || f.original.is_some(),
            "no checksum to verify against"
        );
    }
    Ok(())
}

/// The newest recovery kit each device keeps on Drive.
pub fn kits(google: &google::Google) -> Result<Vec<Value>> {
    // A device's kits may be split over copies of its folder: keep the newest.
    let mut newest: BTreeMap<String, Value> = BTreeMap::new();
    for folder in google.find_folders(KITS)? {
        for device in google.children(&folder)? {
            let (Some(name), Some(id)) = (device["name"].as_str(), device["id"].as_str()) else {
                continue;
            };
            if device["mimeType"] != FOLDER
                || validate_device(name).is_err()
                || !google::valid_id(id)
            {
                continue;
            }
            if let Some(kit) = newest_kit(google, &[id.to_owned()])?
                && newest
                    .get(name)
                    .is_none_or(|k| k["createdTime"].as_str() < kit["createdTime"].as_str())
            {
                newest.insert(name.to_owned(), kit);
            }
        }
    }
    Ok(newest
        .into_iter()
        .map(|(device, kit)| json!({"device":device,"name":kit["name"],"at":kit["createdTime"],"size":kit["size"]}))
        .collect())
}

fn kit_objects(google: &google::Google, folders: &[String]) -> Result<Vec<Value>> {
    let mut kits = vec![];
    for folder in folders {
        kits.extend(google.children(folder)?);
    }
    let mut kits: Vec<Value> = kits
        .into_iter()
        .filter(|k| {
            k["appProperties"]["jalantol"] == "kit-v1"
                && k["name"].as_str().is_some_and(|n| n.ends_with(".jtkit"))
                && k["id"].as_str().is_some_and(google::valid_id)
        })
        .collect();
    // Newest first.
    kits.sort_by(|a, b| {
        (b["createdTime"].as_str(), b["id"].as_str())
            .cmp(&(a["createdTime"].as_str(), a["id"].as_str()))
    });
    Ok(kits)
}

fn newest_kit(google: &google::Google, folders: &[String]) -> Result<Option<Value>> {
    Ok(kit_objects(google, folders)?.into_iter().next())
}

/// `drive fetch-kit`: downloads a device's newest kit from Drive to `output`,
/// checked against the SHA-256 recorded when it was uploaded.
pub fn fetch_kit(google: &google::Google, device: &str, output: &Path) -> Result<String> {
    validate_device(device)?;
    ensure!(!output.try_exists()?, "choose a new file name for the kit");
    let folders = google.find_folders(&format!("{KITS}/{device}"))?;
    ensure!(
        !folders.is_empty(),
        "no recovery kit of {device} on Drive. Turn on \"Keep a recovery kit on Drive\" on that device"
    );
    let kit = newest_kit(google, &folders)?
        .with_context(|| format!("no recovery kit of {device} on Drive"))?;
    let id = kit["id"].as_str().unwrap_or_default();
    let size = number(&kit["size"]).context("kit size unknown")?;
    let want = kit["appProperties"]["sha256"]
        .as_str()
        .context("kit checksum missing")?;
    let mut tmp = files::stage(output)?;
    let mut hash = Sha256::new();
    let mut start = 0;
    // Stream in 1 MiB reusable chunks instead of allocating 128 MiB per range.
    let mut buf = vec![0u8; 1 << 20];
    while start < size {
        let end = (start + 16 * CHUNK).min(size);
        let mut stream = google.download_range(id, start, end, size)?;
        let mut left = end - start;
        while left > 0 {
            let want = (left as usize).min(buf.len());
            let n = stream.read(&mut buf[..want])?;
            ensure!(n > 0, "unexpected end of kit download");
            hash.update(&buf[..n]);
            tmp.write_all(&buf[..n])?;
            left -= n as u64;
        }
        start = end;
    }
    ensure!(
        hex::encode(hash.finalize()) == want,
        "the kit on Drive differs from the one uploaded"
    );
    files::commit(tmp, output, None)?;
    Ok(format!(
        "Saved {} ({}, uploaded {}) as {}",
        kit["name"].as_str().unwrap_or_default(),
        crate::client::size(size),
        kit["createdTime"].as_str().unwrap_or_default(),
        output.display()
    ))
}

impl Hub {
    /// Copies an exported kit to `Jalantol/Recovery kits/<device>` and keeps the
    /// newest two there: the two kits whose objects retention keeps pinned.
    pub(super) fn upload_kit(&self, file: &Path) -> Result<()> {
        // Hashed first, then sent in frames: a large catalog never sits in memory.
        let mut source = fs::File::open(file)?;
        let mut hash = Sha256::new();
        let total = transfer::hash_reader(&mut source, &mut hash)?;
        let name = file
            .file_name()
            .context("kit name")?
            .to_string_lossy()
            .into_owned();
        let folder = self.google.folder(&format!("{KITS}/{}", self.device))?;
        let body = json!({"id":self.google.id()?,"name":name,"parents":[folder],
            "mimeType":"application/octet-stream","appProperties":{"catalog":self.catalog_tag()?,
            "jalantol":"kit-v1","sha256":hex::encode(hash.finalize())}});
        let read = |source: &mut fs::File, from: u64, len: u64| -> Result<Vec<u8>> {
            use std::io::{Seek, SeekFrom};
            source.seek(SeekFrom::Start(from))?;
            let mut buf = vec![0; len as usize];
            source.read_exact(&mut buf)?;
            Ok(buf)
        };
        let m = if total <= transfer::SMALL {
            self.google
                .upload_small(&body, read(&mut source, 0, total)?)?
        } else {
            let session = self.google.begin(&body, total)?;
            let mut offset = 0;
            loop {
                let end = (offset + CHUNK).min(total);
                match self.google.put(
                    &session,
                    offset,
                    total,
                    read(&mut source, offset, end - offset)?,
                )? {
                    google::Ack::Complete(m) => break m,
                    google::Ack::Offset(o) if o > offset => offset = o,
                    google::Ack::Offset(_) => bail!("Drive did not accept the kit"),
                    google::Ack::Expired => bail!("kit upload expired"),
                }
            }
        };
        ensure!(
            number(&m["size"]) == Some(total),
            "Drive did not store the whole kit"
        );
        for old in kit_objects(&self.google, std::slice::from_ref(&folder))?
            .iter()
            .skip(2)
        {
            if old["appProperties"]["catalog"] == self.catalog_tag()?.as_str() {
                self.google
                    .move_to_trash(old["id"].as_str().unwrap_or_default())?;
            }
        }
        let mut kit: Value = serde_json::from_str(&self.config("kit")?.unwrap_or_default())
            .unwrap_or_else(|_| json!({}));
        if kit["file"] == name.as_str() {
            kit["drive"] = json!(now());
            self.set("kit", &kit.to_string())?;
        }
        self.log("recovery", "Recovery kit copied to Drive");
        Ok(())
    }

    /// Runs `work` on its own thread unless a kit job is already running.
    pub(super) fn kit_in_background(self: &Arc<Self>, work: fn(&Hub) -> Result<()>) {
        use std::sync::atomic::Ordering::{AcqRel, Release};
        if self.runtime.kit_active.swap(true, AcqRel) {
            return;
        }
        let h = self.clone();
        std::thread::spawn(move || {
            if let Err(e) = work(&h) {
                h.log("recovery kit failed", &format!("{e:#}"));
            }
            h.runtime.kit_active.store(false, Release);
        });
    }

    /// An automatic kit is due when a snapshot is newer than the last kit,
    /// and the last one is at least an hour old.
    pub(super) fn kit_due(&self) -> Result<bool> {
        let kit: Value = serde_json::from_str(&self.config("kit")?.unwrap_or_default())
            .unwrap_or_else(|_| json!({}));
        let newest: i64 =
            self.db()
                .query_row("SELECT coalesce(max(id),0) FROM ready_snapshots", [], |r| {
                    r.get(0)
                })?;
        let covered = kit["snapshot"].as_i64().unwrap_or(0) >= newest;
        let copied = kit["drive"].as_i64().is_some();
        let hour = kit["at"].as_i64().unwrap_or(0) <= now() - 3600;
        Ok(newest > 0 && if covered { !copied } else { hour })
    }

    /// Exports a kit and copies it to Drive, with the recovery key this device has.
    pub(super) fn auto_kit(&self) -> Result<()> {
        let base = self.dir.parent().context("Missing data folder")?;
        let key = auth::key_or_stored(base, "JALANTOL_RECOVERY_KEY", || Ok(self.vault.clone()))?
            .context("Keeping a recovery kit on Drive needs the recovery key: run jalantol drive keys set recovery")?;
        self.kit_to_drive(&key)
    }

    /// Copies the current kit to Drive, exporting a new one first if a newer
    /// snapshot is not in it yet.
    pub(super) fn kit_to_drive(&self, key: &[u8; 32]) -> Result<()> {
        let kit: Value = serde_json::from_str(&self.config("kit")?.unwrap_or_default())
            .unwrap_or_else(|_| json!({}));
        let newest: i64 =
            self.db()
                .query_row("SELECT coalesce(max(id),0) FROM ready_snapshots", [], |r| {
                    r.get(0)
                })?;
        // The last kit is current but never reached Drive: copy that one.
        if let Some(file) = kit["file"]
            .as_str()
            .filter(|_| kit["snapshot"].as_i64() >= Some(newest))
        {
            let path = self.restore.join(file);
            if path.is_file() {
                return self.upload_kit(&path);
            }
        }
        let file = self.kit_automatic(key)?;
        self.upload_kit(&file)
    }
}
