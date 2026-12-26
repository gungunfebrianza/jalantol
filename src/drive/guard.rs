//! Holds an upload that looks like ransomware at work: most of a folder
//! changed at once or within a day, files whose contents no longer match
//! their type or now look encrypted, or the same ransom note in several
//! folders. The last good snapshot stays the newest until someone looks and
//! lets it go.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// A folder smaller than this is never held for changing all at once.
pub const MIN_FILES: u64 = 5;
/// Files whose start no longer matches their type that hold an upload alone.
pub const MISMATCHED: u64 = 3;
/// How long "Upload anyway" lets a held folder through.
const ALLOW_SECONDS: i64 = 3600;
/// Changes are added up over a day, so ransomware that encrypts a little each
/// night is still seen; files that stopped looking like their type, over a week.
const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;
/// Changed paths remembered per folder; past this the folder is all but
/// rewritten anyway.
const REMEMBERED: usize = 20_000;
/// Bytes read from the start of a changed file of an unknown type, and the
/// fewest worth judging.
pub const SAMPLE: usize = 4096;
pub const SAMPLE_MIN: u64 = 1024;

/// How closely a folder is watched, chosen per upload folder.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Normal,
    Strict,
    Off,
}

impl Mode {
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "normal" | "" => Mode::Normal,
            "strict" => Mode::Strict,
            "off" => Mode::Off,
            _ => bail!("the ransomware guard is normal, strict or off"),
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Mode::Normal => "normal",
            Mode::Strict => "strict",
            Mode::Off => "off",
        }
    }
    /// (smallest folder, share of it as 1/n, files of the wrong type,
    /// folders with the same note, smallest folder for the day's total)
    fn limits(self) -> (u64, u64, u64, usize, u64) {
        match self {
            Mode::Strict => (3, 4, 1, 1, 5),
            _ => (MIN_FILES, 2, MISMATCHED, 3, 20),
        }
    }
}

/// "1 file looks", "3 files look".
fn says(n: u64, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 file {one}")
    } else {
        format!("{n} files {many}")
    }
}

fn path_key(path: &str) -> String {
    hex::encode(&Sha256::digest(path.as_bytes())[..8])
}

/// Words ransom notes are named with, in English and Indonesian.
const NOTE_WORDS: &[&str] = &[
    "decrypt", "encrypt", "ransom", "recover", "restore", "unlock", "readme", "read_me", "read-me",
    "how_to", "how-to", "howto", "baca-ini", "baca_ini", "pulihkan", "tebusan",
];

/// Whether a new file is named like a ransom note.
fn note_like(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    ["txt", "html", "htm", "hta", "rtf", "url"].contains(&ext)
        && NOTE_WORDS.iter().any(|w| stem.contains(w))
}

/// What a scan saw, for the guard.
#[derive(Default, Clone, Debug)]
pub struct Signals {
    /// Files with an earlier version whose contents changed.
    pub changed: u64,
    /// Files with no earlier version.
    pub added: u64,
    /// Files whose contents are the same as their last copy.
    pub identical: u64,
    /// Changed files whose contents are an earlier version's again: restored.
    pub reverted: u64,
    /// Changed files whose first bytes no longer match their extension.
    pub mismatched: u64,
    /// Changed files of other types whose first bytes now look random, as
    /// encrypted data does.
    pub scrambled: u64,
    /// Files backed up before that the scan left out this time (excluded,
    /// busy, still being written).
    pub skipped: u64,
    /// Backed-up files a watch delta found missing.
    pub gone: u64,
    /// Only some paths were scanned (a watch delta): removals are unknown.
    pub partial: bool,
    typed: Vec<String>,
    edited: Vec<String>,
    /// Keys of every changed path, and of those that look wrong, for the
    /// day's and the week's totals.
    changed_keys: Vec<String>,
    typed_keys: Vec<String>,
    /// Keys of new paths: as many of them as files vanished are renames.
    added_keys: Vec<String>,
    /// New files named like ransom notes: name -> folders.
    notes: BTreeMap<String, BTreeSet<String>>,
}

impl Signals {
    /// Counts a file that will be uploaded: `changed` if it has an earlier
    /// version, `reverted` if its contents match one of its earlier versions;
    /// `mismatched` if it no longer looks like its type, `scrambled` if a file
    /// of another type now looks encrypted.
    pub fn note(
        &mut self,
        path: &str,
        changed: bool,
        mismatched: bool,
        scrambled: bool,
        reverted: bool,
    ) {
        if !changed {
            self.added += 1;
            if self.added_keys.len() < REMEMBERED {
                self.added_keys.push(path_key(path));
            }
            let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
            if note_like(name) && (self.notes.len() < 64 || self.notes.contains_key(name)) {
                self.notes
                    .entry(name.to_owned())
                    .or_default()
                    .insert(folder.to_owned());
            }
            return;
        }
        if reverted {
            self.reverted += 1;
            return;
        }
        self.changed += 1;
        if self.changed_keys.len() < REMEMBERED {
            self.changed_keys.push(path_key(path));
        }
        if mismatched || scrambled {
            if mismatched {
                self.mismatched += 1;
            } else {
                self.scrambled += 1;
            }
            self.typed_keys.push(path_key(path));
            if self.typed.len() < 5 {
                self.typed.push(path.to_owned());
            }
        } else if self.edited.len() < 5 {
            self.edited.push(path.to_owned());
        }
    }
    /// Records a newly added file whose name appends an extension onto a
    /// removed backed-up file and whose bytes look encrypted (slow
    /// rename-encrypt ransomware such as `doc.pdf` -> `doc.pdf.locked`).
    pub fn note_renamed_encrypted(&mut self, path: &str) {
        self.scrambled += 1;
        if self.typed_keys.len() < REMEMBERED {
            self.typed_keys.push(path_key(path));
        }
        if self.typed.len() < 5 {
            self.typed.push(path.to_owned());
        }
    }
    /// A new path whose contents were backed up before: nothing was damaged,
    /// only its earlier copy on Drive is gone.
    pub fn unchanged(&mut self) {
        self.identical += 1;
    }
    /// Files of the previous snapshot that are no longer there.
    fn removed(&self, previous: u64) -> u64 {
        if self.partial {
            self.gone
        } else {
            previous.saturating_sub(self.identical + self.changed + self.reverted + self.skipped)
        }
    }
    /// A rename shows as one file removed and one added.
    fn renamed(&self, previous: u64) -> impl Iterator<Item = &String> {
        let n = self.removed(previous).min(self.added);
        self.added_keys.iter().take(n as usize)
    }
    /// A few changed files, those that no longer look like their type first.
    pub fn examples(&self) -> Vec<String> {
        self.typed
            .iter()
            .chain(&self.edited)
            .take(5)
            .cloned()
            .collect()
    }
}

/// Magic numbers of common document, picture, archive and video formats.
fn magic(ext: &str) -> Option<&'static [&'static [u8]]> {
    const ZIP: &[&[u8]] = &[b"PK\x03\x04", b"PK\x05\x06"];
    const OLE: &[&[u8]] = &[b"\xD0\xCF\x11\xE0"];
    const OOXML: &[&[u8]] = &[b"PK\x03\x04", b"PK\x05\x06", b"\xD0\xCF\x11\xE0"];
    Some(match ext {
        "pdf" => &[b"%PDF"],
        // A password-protected Office file is an OLE container, not a ZIP.
        "docx" | "xlsx" | "pptx" | "docm" | "xlsm" | "pptm" => OOXML,
        "odt" | "ods" | "odp" | "zip" | "epub" | "jar" | "apk" => ZIP,
        "parquet" => &[b"PAR1"],
        "doc" | "xls" | "ppt" | "msg" => OLE,
        "jpg" | "jpeg" => &[b"\xFF\xD8\xFF"],
        "png" => &[b"\x89PNG"],
        "gif" => &[b"GIF8"],
        "bmp" => &[b"BM"],
        "tif" | "tiff" => &[b"II*\0", b"MM\0*"],
        "webp" | "wav" | "avi" => &[b"RIFF"],
        "7z" => &[b"7z\xBC\xAF\x27\x1C"],
        "rar" => &[b"Rar!"],
        "gz" | "tgz" => &[b"\x1F\x8B"],
        "sqlite" | "sqlite3" => &[b"SQLite format 3\0"],
        // ISO base media: the box type sits after a 4-byte length.
        "mp4" | "mov" | "m4a" | "m4v" | "heic" | "heif" | "3gp" => &[b"ftyp"],
        _ => return None,
    })
}

/// Whether a file's first bytes contradict its extension, as when its
/// contents were replaced with encrypted ones. Unknown types never do.
pub fn looks_wrong(path: &str, head: &[u8]) -> bool {
    let Some((_, ext)) = path.rsplit('/').next().unwrap_or(path).rsplit_once('.') else {
        return false;
    };
    let Some(wanted) = magic(&ext.to_ascii_lowercase()) else {
        return false;
    };
    let start = if wanted == [b"ftyp"] { 4 } else { 0 };
    head.len() >= start + 4 && !wanted.iter().any(|m| head[start..].starts_with(m))
}

/// Bytes `looks_wrong` reads from the start of a file.
pub const HEAD: usize = 16;

/// Types whose contents look random when healthy: compressed or already
/// encrypted. A changed file of one of these is never judged by its bytes.
const DENSE: &[&str] = &[
    "zip", "7z", "rar", "gz", "tgz", "xz", "bz2", "zst", "lz4", "br", "cab", "iso", "dmg", "jpg",
    "jpeg", "png", "gif", "webp", "avif", "heic", "heif", "jxl", "mp3", "m4a", "aac", "ogg",
    "opus", "flac", "wma", "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "flv", "3gp", "docx",
    "xlsx", "pptx", "odt", "ods", "odp", "epub", "jar", "apk", "ipa", "whl", "pdf", "gpg", "pgp",
    "age", "enc", "kdbx", "jtkit", "aes", "vc", "hc", "tc", "bin", "dat", "pak", "npz", "pt",
    "pth", "ckpt", "msi", "docm", "xlsm", "pptm", "xlsb", "parquet", "orc", "pack", "idx", "crypt",
    "p12", "pfx",
];

/// Whether a changed file of this type is worth judging by `looks_random`.
pub fn sampled_type(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .and_then(|n| n.rsplit_once('.'))
        .is_some_and(|(stem, e)| {
            let e = e.to_ascii_lowercase();
            !stem.is_empty() && magic(&e).is_none() && !DENSE.contains(&e.as_str())
        })
}

/// Whether bytes look like random data, as encrypted contents do: every byte
/// value about equally common (chi-square against uniform). Text, tables and
/// the headers of structured formats are far from uniform.
pub fn looks_random(bytes: &[u8]) -> bool {
    if (bytes.len() as u64) < SAMPLE_MIN {
        return false;
    }
    let mut counts = [0u32; 256];
    for &b in bytes {
        counts[b as usize] += 1;
    }
    let expected = bytes.len() as f64 / 256.0;
    let chi: f64 = counts
        .iter()
        .map(|&c| (c as f64 - expected).powi(2) / expected)
        .sum();
    // Uniform data scores about 255, give or take 23.
    chi < 400.0
}

/// Legitimate outer extensions commonly appended to another file's name
/// (compression, user encryption, checksums, backups, code build artifacts)
/// that must not be mistaken for ransomware rename suffixes.
const BENIGN_OUTER: &[&str] = &[
    "xz", "bz2", "zst", "lz4", "br", "cab", "gpg", "pgp", "age", "kdbx", "jtkit", "sig", "asc",
    "sha256", "sha512", "md5", "bak", "orig", "tmp", "part", "js", "ts", "map", "css", "json",
    "yaml", "yml", "toml", "xml", "md", "txt",
];

/// If `path` looks like a backed-up file with a suspicious extra extension
/// appended (e.g. `Kerja/Laporan.docx.locked` -> `Kerja/Laporan.docx`),
/// returns the original path before that outer extension. Known legitimate
/// archive/media/user-crypto extensions (`.gz`, `.zip`, `.gpg`, `.age`, etc.)
/// return `None` to avoid false positives and extra catalog lookups.
pub fn renamed_original(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() || ext.is_empty() || !stem.contains('.') {
        return None;
    }
    let ext_lower = ext.to_ascii_lowercase();
    if magic(&ext_lower).is_some() || BENIGN_OUTER.contains(&ext_lower.as_str()) {
        return None;
    }
    Some(&path[..path.len() - ext.len() - 1])
}

/// Whether `looks_wrong` can say anything about this path.
pub fn checked_type(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .and_then(|n| n.rsplit_once('.'))
        .is_some_and(|(_, e)| magic(&e.to_ascii_lowercase()).is_some())
}

fn key(source: &str, dest: &str) -> String {
    format!("guard_allow:{}", serde_json::json!([source, dest]))
}

impl Hub {
    /// Files in the last complete snapshot of this folder.
    fn previous_files(&self, source: &str, dest: &str) -> Result<u64> {
        Ok(self
            .db()
            .query_row(
                "SELECT coalesce(files,(SELECT count(*) FROM members WHERE snap=id)) FROM ready_snapshots LEFT JOIN snap_summary ON snap=id WHERE source=? AND dest=? ORDER BY id DESC LIMIT 1",
                params![source, dest],
                |r| r.get::<_, u64>(0),
            )
            .optional()?
            .unwrap_or(0))
    }

    /// How closely this folder is watched.
    pub(super) fn guard_mode(&self, source: &str, dest: &str) -> Result<Mode> {
        Mode::parse(
            &self
                .config(&format!("guard_mode:{}", json!([source, dest])))?
                .unwrap_or_default(),
        )
    }

    pub(super) fn set_guard_mode(&self, source: &str, dest: &str, mode: Mode) -> Result<()> {
        if mode == self.guard_mode(source, dest)? {
            return Ok(());
        }
        let k = format!("guard_mode:{}", json!([source, dest]));
        if mode == Mode::Normal {
            self.db().execute("DELETE FROM meta WHERE k=?", [&k])?;
        } else {
            self.set(&k, mode.name())?;
        }
        if mode == Mode::Off {
            self.release(source, dest)?;
        }
        self.log(
            "guard",
            &format!("Ransomware guard {} for {dest} {source}", mode.name()),
        );
        Ok(())
    }

    /// Changed paths of earlier uploads of this folder: (changed within a
    /// day, wrong type within a week), as path key -> when.
    fn seen(
        &self,
        source: &str,
        dest: &str,
    ) -> Result<(BTreeMap<String, i64>, BTreeMap<String, i64>)> {
        let v: Value = self
            .config(&format!("guard_seen:{}", json!([source, dest])))?
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default();
        let read = |field: &str, age: i64| -> BTreeMap<String, i64> {
            v[field]
                .as_object()
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, t)| Some((k.clone(), t.as_i64()?)))
                        .filter(|(_, t)| now() - t < age)
                        .collect()
                })
                .unwrap_or_default()
        };
        Ok((read("changed", DAY), read("typed", WEEK)))
    }

    /// Folders that received a note-like file within a day: name -> folder -> when.
    fn seen_notes(
        &self,
        source: &str,
        dest: &str,
    ) -> Result<BTreeMap<String, BTreeMap<String, i64>>> {
        let v: Value = self
            .config(&format!("guard_seen:{}", json!([source, dest])))?
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default();
        let mut notes: BTreeMap<String, BTreeMap<String, i64>> =
            serde_json::from_value(v["notes"].clone()).unwrap_or_default();
        notes.retain(|_, folders| {
            folders.retain(|_, t| now() - *t < DAY);
            !folders.is_empty()
        });
        Ok(notes)
    }

    /// Adds an upload that went through to the day's and the week's totals,
    /// or forgets them after Upload anyway.
    fn remember(&self, source: &str, dest: &str, s: &Signals, forget: bool) -> Result<()> {
        let k = format!("guard_seen:{}", json!([source, dest]));
        if forget {
            self.db().execute("DELETE FROM meta WHERE k=?", [&k])?;
            return Ok(());
        }
        let previous = self.previous_files(source, dest)?;
        let renamed: Vec<&String> = s.renamed(previous).collect();
        if s.changed_keys.is_empty()
            && s.typed_keys.is_empty()
            && renamed.is_empty()
            && s.notes.is_empty()
        {
            return Ok(());
        }
        let (mut changed, mut typed) = self.seen(source, dest)?;
        let t = now();
        for key in s.changed_keys.iter().chain(renamed) {
            if changed.len() < REMEMBERED {
                changed.insert(key.clone(), t);
            }
        }
        for key in &s.typed_keys {
            if typed.len() < REMEMBERED {
                typed.insert(key.clone(), t);
            }
        }
        let mut notes = self.seen_notes(source, dest)?;
        for (name, folders) in &s.notes {
            if notes.len() < 64 || notes.contains_key(name) {
                notes
                    .entry(name.clone())
                    .or_default()
                    .extend(folders.iter().map(|f| (f.clone(), t)));
            }
        }
        self.set(
            &k,
            &json!({"changed": changed, "typed": typed, "notes": notes}).to_string(),
        )
    }

    /// Why this upload should wait for a person, or None.
    pub(super) fn guard(&self, source: &str, dest: &str, s: &Signals) -> Result<Option<Value>> {
        let mode = self.guard_mode(source, dest)?;
        if mode == Mode::Off {
            return Ok(None);
        }
        let (least, share, wrong_files, note_folders, day_least) = mode.limits();
        let previous = self.previous_files(source, dest)?;
        // Files of the last snapshot that are gone: renamed by ransomware to
        // `.locked` and the like, or deleted.
        let removed = s.removed(previous);
        let disturbed = s.changed + removed.min(s.added);
        let mass = previous >= least && disturbed >= least && disturbed * share >= previous;
        // The day's and the week's totals, this upload included.
        let (mut day, mut week) = self.seen(source, dest)?;
        day.extend(
            s.changed_keys
                .iter()
                .chain(s.renamed(previous))
                .map(|k| (k.clone(), 0)),
        );
        week.extend(s.typed_keys.iter().map(|k| (k.clone(), 0)));
        let (day, week) = (day.len() as u64, week.len() as u64);
        let daily = !mass
            && day > s.changed
            && previous >= day_least
            && day >= day_least
            && day * share >= previous;
        let wrong_now = s.mismatched + s.scrambled;
        let typed = wrong_now >= wrong_files || (week > wrong_now && week >= wrong_files);
        // The note name found in the most folders, over the last day. Only a
        // scan that adds one can be held for it.
        let mut notes = self.seen_notes(source, dest)?;
        let note = s
            .notes
            .iter()
            .map(|(name, folders)| {
                let all = notes.entry(name.clone()).or_default();
                all.extend(folders.iter().map(|f| (f.clone(), 0)));
                (name.as_str(), all.len())
            })
            .max_by_key(|(_, n)| *n)
            .filter(|(_, n)| *n >= note_folders);
        if !(mass || daily || typed || note.is_some()) {
            return Ok(None);
        }
        let mut why = vec![];
        if mass {
            why.push(format!(
                "{disturbed} of the {previous} files in the last backup changed or were renamed at once"
            ));
        }
        if daily {
            why.push(format!(
                "{day} of the {previous} files in the last backup changed within a day"
            ));
        }
        if typed {
            if s.mismatched > 0 {
                why.push(says(
                    s.mismatched,
                    "no longer looks like its type",
                    "no longer look like their type",
                ));
            }
            if s.scrambled > 0 {
                why.push(says(
                    s.scrambled,
                    "now looks encrypted",
                    "now look encrypted",
                ));
            }
            if week > wrong_now {
                why.push(says(
                    week,
                    "stopped looking like its type this week",
                    "stopped looking like their type this week",
                ));
            }
        }
        if let Some((name, folders)) = note {
            why.push(format!(
                "a new file named {name} appeared in {folders} folder{}",
                if folders == 1 { "" } else { "s" }
            ));
        }
        Ok(Some(json!({
            "source": source,
            "dest": dest,
            "at": now(),
            "previous": previous,
            "changed": s.changed,
            "added": s.added,
            "removed": removed,
            "mismatched": s.mismatched,
            "scrambled": s.scrambled,
            "examples": s.examples(),
            "reason": why.join("; "),
        })))
    }

    /// The text of a held upload, for errors and the activity log.
    pub(super) fn held_text(hold: &Value) -> String {
        let place = match hold["source"].as_str().unwrap_or_default() {
            "" => hold["dest"].as_str().unwrap_or_default().to_owned(),
            s => format!("{} / {s}", hold["dest"].as_str().unwrap_or_default()),
        };
        let examples = hold["examples"]
            .as_array()
            .map(|e| {
                e.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        format!(
            "Upload of {place} held: {}, as ransomware does (e.g. {examples}). The last backup is unchanged. Open a few of these files: if the change is yours, choose Upload anyway",
            hold["reason"].as_str().unwrap_or_default()
        )
    }

    /// The warning an upload preview shows before anything is held.
    pub(super) fn warning_text(hold: &Value) -> String {
        let examples = hold["examples"]
            .as_array()
            .map(|e| {
                e.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        format!(
            "Careful: {}, as ransomware does (e.g. {examples}). Open a few of these files. If the change is yours, choose Upload anyway; if they are damaged, close this and restore the last snapshot",
            hold["reason"].as_str().unwrap_or_default()
        )
    }

    /// Lets the next upload of this folder through the guard, once, within an hour.
    pub(super) fn allow_changes(&self, source: &str, dest: &str) -> Result<()> {
        self.set(&key(source, dest), &now().to_string())?;
        self.log(
            "guard",
            &format!("Upload anyway chosen for {dest} {source}"),
        );
        Ok(())
    }

    /// Takes a fresh "Upload anyway" for this folder, if there is one.
    pub(super) fn take_allowance(&self, source: &str, dest: &str) -> Result<bool> {
        let k = key(source, dest);
        let fresh = self
            .config(&k)?
            .and_then(|v| v.parse::<i64>().ok())
            .is_some_and(|t| now() - t < ALLOW_SECONDS);
        self.db().execute("DELETE FROM meta WHERE k=?", [&k])?;
        Ok(fresh)
    }

    /// Changes the list of held uploads under one lock of the catalog, so two
    /// folders held or released at the same moment both keep their change.
    fn update_holds<T>(&self, f: impl FnOnce(&mut Vec<Value>) -> (bool, T)) -> Result<T> {
        let db = self.db();
        let mut all = db
            .query_row("SELECT v FROM meta WHERE k='guard'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .and_then(|v| serde_json::from_str::<Vec<Value>>(&v).ok())
            .unwrap_or_default();
        let (changed, out) = f(&mut all);
        if changed {
            db.execute(
                "INSERT OR REPLACE INTO meta VALUES('guard',?)",
                [Value::Array(all).to_string()],
            )?;
        }
        Ok(out)
    }

    /// Records a held upload so the dashboard and the alerts show it. A
    /// schedule retries every few minutes: it is logged once, not each time.
    pub(super) fn hold(&self, hold: &Value) -> Result<()> {
        let again = self.update_holds(|all| {
            let again = all
                .iter()
                .any(|h| h["source"] == hold["source"] && h["dest"] == hold["dest"]);
            all.retain(|h| h["source"] != hold["source"] || h["dest"] != hold["dest"]);
            all.push(hold.clone());
            (true, again)
        })?;
        if !again {
            self.log("guard", &Self::held_text(hold));
        }
        Ok(())
    }

    /// Whether this exact content was backed up for this path before.
    pub(super) fn earlier_version(&self, path: &str, dest: &str, hash: &str) -> Result<bool> {
        Ok(self.reader()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE json_extract(data,'$.path')=? AND json_extract(data,'$.dest')=? AND json_extract(data,'$.hash')=? AND state IN ('done','restoring'))",
            params![path, dest, hash],
            |r| r.get(0),
        )?)
    }

    /// Whether any version of this path was ever backed up.
    pub(super) fn backed_up(&self, path: &str, dest: &str) -> Result<bool> {
        Ok(self.reader()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE json_extract(data,'$.path')=? AND json_extract(data,'$.dest')=? AND state IN ('done','restoring'))",
            params![path, dest],
            |r| r.get(0),
        )?)
    }

    /// Holds a plan that looks like ransomware, unless someone chose Upload
    /// anyway for it; clears an earlier hold once the folder looks normal.
    pub(super) fn check_guard(&self, p: &scan::Preview) -> Result<()> {
        let (source, dest, rule) = &p.selection;
        if rule != "once" && rule != "watch" {
            return Ok(());
        }
        match self.guard(source, dest, &p.signals)? {
            Some(hold) => {
                if !self.take_allowance(source, dest)? {
                    self.hold(&hold)?;
                    bail!(Self::held_text(&hold))
                }
                // Someone looked: today's changes no longer count against it.
                self.remember(source, dest, &p.signals, true)?;
                self.release(source, dest)
            }
            None => {
                // An unused Upload anyway must not cover a later change. A
                // watch delta sees too little to say the folder is fine.
                if !p.signals.partial {
                    self.take_allowance(source, dest)?;
                }
                self.remember(source, dest, &p.signals, false)?;
                self.release(source, dest)
            }
        }
    }

    /// Uploads held now.
    pub(super) fn holds(&self) -> Result<Vec<Value>> {
        Ok(self
            .config("guard")?
            .and_then(|v| serde_json::from_str::<Vec<Value>>(&v).ok())
            .unwrap_or_default())
    }

    /// A folder that uploads normally again is no longer held.
    pub(super) fn release(&self, source: &str, dest: &str) -> Result<()> {
        self.update_holds(|all| {
            let before = all.len();
            all.retain(|h| h["source"] != source || h["dest"] != dest);
            (all.len() != before, ())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrambled_files_no_longer_look_like_their_type() {
        assert!(!looks_wrong(
            "Kerja/Laporan.docx",
            b"PK\x03\x04\x14\0\x06\0rest of zip"
        ));
        assert!(looks_wrong(
            "Kerja/Laporan.docx",
            b";4\xF8\xD2\\\xE8\xE1X\xE5\xBC\xE9\xCE"
        ));
        assert!(!looks_wrong("Foto/a.JPG", b"\xFF\xD8\xFF\xE0\0\x10JFIF\0"));
        assert!(looks_wrong("Foto/a.jpg", b"\x00\x11\x22\x33\x44\x55"));
        assert!(!looks_wrong("v/clip.mp4", b"\0\0\0\x18ftypmp42"));
        assert!(looks_wrong("v/clip.mp4", b"\0\0\0\x18garbage!"));
        assert!(!looks_wrong("Pajak/SPT.pdf", b"%PDF-1.7\n"));
        // Unknown types, files without an extension, and files too short to
        // tell are never flagged.
        assert!(!looks_wrong("notes.txt", b"\x00\x01\x02\x03\x04"));
        assert!(!looks_wrong("Makefile", b"\x00\x01\x02\x03\x04"));
        assert!(!looks_wrong("a.pdf", b"%P"));
        assert!(!looks_wrong(
            "Kerja/Laporan.docx.locked",
            b"\x00\x01\x02\x03\x04"
        ));
        assert!(checked_type("x/y.PDF") && !checked_type("x/y.txt"));
        assert_eq!(
            renamed_original("Kerja/Laporan.docx.locked"),
            Some("Kerja/Laporan.docx")
        );
        assert_eq!(renamed_original("notes.txt.crypt"), Some("notes.txt"));
        assert_eq!(renamed_original("Kerja/Laporan.docx"), None);
        assert_eq!(renamed_original("Makefile"), None);
        assert_eq!(renamed_original("report.csv.gz"), None);
        assert_eq!(renamed_original("notes.txt.gpg"), None);
        assert_eq!(renamed_original("secret.pdf.age"), None);
        assert_eq!(renamed_original("bundle.min.js"), None);
    }
}
