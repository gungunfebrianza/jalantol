//! Holds an upload that looks like ransomware at work: most of a folder
//! changed at once, or files whose contents no longer match their type. The
//! last good snapshot stays the newest until someone looks and lets it go.
use super::*;

/// A folder smaller than this is never held for changing all at once.
pub const MIN_FILES: u64 = 5;
/// Files whose start no longer matches their type that hold an upload alone.
pub const MISMATCHED: u64 = 3;
/// How long "Upload anyway" lets a held folder through.
const ALLOW_SECONDS: i64 = 3600;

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
    /// Files the scan left out this time (excluded, busy, still being written).
    pub skipped: u64,
    /// Only some paths were scanned (a watch delta): removals are unknown.
    pub partial: bool,
    typed: Vec<String>,
    edited: Vec<String>,
}

impl Signals {
    /// Counts a file that will be uploaded: `changed` if it has an earlier
    /// version, `reverted` if its contents match one of its earlier versions.
    pub fn note(&mut self, path: &str, changed: bool, mismatched: bool, reverted: bool) {
        if !changed {
            self.added += 1;
            return;
        }
        if reverted {
            self.reverted += 1;
            return;
        }
        self.changed += 1;
        if mismatched {
            self.mismatched += 1;
            if self.typed.len() < 5 {
                self.typed.push(path.to_owned());
            }
        } else if self.edited.len() < 5 {
            self.edited.push(path.to_owned());
        }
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
    Some(match ext {
        "pdf" => &[b"%PDF"],
        "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "zip" | "epub" | "jar" | "apk" => ZIP,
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

    /// Why this upload should wait for a person, or None.
    pub(super) fn guard(&self, source: &str, dest: &str, s: &Signals) -> Result<Option<Value>> {
        let previous = self.previous_files(source, dest)?;
        // Files of the last snapshot that are gone: renamed by ransomware to
        // `.locked` and the like, or deleted.
        let removed = if s.partial {
            0
        } else {
            previous.saturating_sub(s.identical + s.changed + s.reverted + s.skipped)
        };
        // A rename shows as one file removed and one added.
        let disturbed = s.changed + removed.min(s.added);
        let mass = previous >= MIN_FILES && disturbed >= MIN_FILES && disturbed * 2 >= previous;
        let typed = s.mismatched >= MISMATCHED;
        if !(mass || typed) {
            return Ok(None);
        }
        let mut why = vec![];
        if mass {
            why.push(format!(
                "{disturbed} of the {previous} files in the last backup changed or were renamed at once"
            ));
        }
        if typed {
            why.push(format!(
                "{} files no longer look like their type",
                s.mismatched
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

    /// Records a held upload so the dashboard and the alerts show it. A
    /// schedule retries every few minutes: it is logged once, not each time.
    pub(super) fn hold(&self, hold: &Value) -> Result<()> {
        let mut all = self.holds()?;
        let again = all
            .iter()
            .any(|h| h["source"] == hold["source"] && h["dest"] == hold["dest"]);
        all.retain(|h| h["source"] != hold["source"] || h["dest"] != hold["dest"]);
        all.push(hold.clone());
        self.set("guard", &Value::Array(all).to_string())?;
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

    /// Holds a plan that looks like ransomware, unless someone chose Upload
    /// anyway for it; clears an earlier hold once the folder looks normal.
    pub(super) fn check_guard(&self, p: &scan::Preview) -> Result<()> {
        let (source, dest, rule) = &p.selection;
        if rule != "once" && rule != "watch" {
            return Ok(());
        }
        match self.guard(source, dest, &p.signals)? {
            Some(hold) if !self.take_allowance(source, dest)? => {
                self.hold(&hold)?;
                bail!(Self::held_text(&hold))
            }
            _ => self.release(source, dest),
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
        let mut all = self.holds()?;
        let before = all.len();
        all.retain(|h| h["source"] != source || h["dest"] != dest);
        if all.len() != before {
            self.set("guard", &Value::Array(all).to_string())?;
        }
        Ok(())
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
    }
}
