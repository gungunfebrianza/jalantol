//! `jalantol trash`: what `sync --two-way --delete` moved into a folder's
//! `.jalantol-trash`, by day. Finder hides the folder (its name starts with a
//! dot); this lists it, puts a file back, or empties it. Day folders empty
//! themselves after `files::TRASH_DAYS` days.

use crate::files::{self, TRASH};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Every file in the trash of `root`: (day, path inside that day), newest day first.
fn contents(root: &Path) -> Result<Vec<(String, String, u64)>> {
    let trash = root.join(TRASH);
    let mut found = vec![];
    let Ok(days) = fs::read_dir(&trash) else {
        return Ok(found);
    };
    for day in days.flatten() {
        if !day.file_type()?.is_dir() {
            continue;
        }
        let name = day.file_name().to_string_lossy().into_owned();
        let mut stack = vec![day.path()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir)?.flatten() {
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    stack.push(entry.path());
                } else if kind.is_file() {
                    let rel = entry.path();
                    let rel = rel.strip_prefix(day.path()).unwrap_or(&rel);
                    let rel = rel.to_string_lossy().replace('\\', "/");
                    found.push((name.clone(), rel, entry.metadata()?.len()));
                }
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    Ok(found)
}

fn root(folder: &Path) -> Result<PathBuf> {
    let root = folder.canonicalize().context("select an existing folder")?;
    ensure!(root.is_dir(), "select a folder");
    Ok(root)
}

pub fn list(folder: &Path) -> Result<()> {
    let root = root(folder)?;
    let found = contents(&root)?;
    if found.is_empty() {
        println!(
            "The trash of {} is empty. `sync --two-way --delete` moves files it removes here.",
            folder.display()
        );
        return Ok(());
    }
    for (day, path, size) in &found {
        println!("{day}  {path}  ({})", crate::client::size(*size));
    }
    println!(
        "{} in {}. Days older than {} empty on their own. Put one back with: jalantol trash restore FOLDER PATH (or --day YYYY-MM-DD / --all)",
        crate::client::count(found.len(), "file", "files"),
        crate::server::shown(&root.join(TRASH)),
        files::TRASH_DAYS
    );
    Ok(())
}

/// Removes empty parent directories inside `.jalantol-trash` after restoring
/// a file, stopping before `.jalantol-trash` itself.
fn prune_empty_trash_parents(trash_root: &Path, restored_from: &Path) {
    let mut dir = restored_from.parent();
    while let Some(d) = dir {
        if d == trash_root || !d.starts_with(trash_root) {
            break;
        }
        if fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

/// Puts `path` back from the newest day that has it. Never replaces a file:
/// move the current one away first, or restore a numbered copy (`name (2).ext`).
pub fn restore(folder: &Path, path: &str) -> Result<()> {
    let root = root(folder)?;
    let rel = crate::keep_paths(&root, vec![path.to_owned()])?.remove(0);
    ensure!(
        !rel.is_empty(),
        "name the file to put back, such as Desain/logo.png"
    );
    let found = contents(&root)?;
    let Some((day, _, _)) = found.iter().find(|(_, p, _)| *p == rel) else {
        bail!(
            "{rel} is not in the trash of {}. See what is with `jalantol trash list`",
            folder.display()
        );
    };
    // The trash numbers a copy (`name (2).ext`) only when that day already
    // has `name.ext`; such a copy goes back under its own name.
    let target = numbered_original(&rel)
        .filter(|original| found.iter().any(|(d, p, _)| d == day && p == original))
        .unwrap_or_else(|| rel.clone());
    let to = files::resolve(&root, &target)?;
    ensure!(
        to.symlink_metadata().is_err(),
        "{target} exists again in {}. Move it away first, then restore",
        folder.display()
    );
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    let from = root.join(TRASH).join(day).join(&rel);
    fs::rename(&from, &to)?;
    files::sync_parent(&to)?;
    prune_empty_trash_parents(&root.join(TRASH), &from);
    println!("Restored {target} from the trash of {day}.");
    Ok(())
}

/// Restores every non-conflicting file from one trash day (`--day YYYY-MM-DD`)
/// or from all days (`day == None`, newest day first). Existing files are never
/// overwritten; they are counted and left untouched.
pub fn restore_many(folder: &Path, day: Option<&str>) -> Result<()> {
    let root = root(folder)?;
    if let Some(d) = day {
        let b = d.as_bytes();
        ensure!(
            b.len() == 10
                && b[4] == b'-'
                && b[7] == b'-'
                && b.iter()
                    .enumerate()
                    .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit()),
            "give a day like 2026-12-25"
        );
    }
    let found = contents(&root)?;
    let mut matching: Vec<&(String, String, u64)> = found
        .iter()
        .filter(|(d, _, _)| day.is_none_or(|want| d == want))
        .collect();
    if matching.is_empty() {
        match day {
            Some(d) => bail!("no files in the trash of {} for {d}", folder.display()),
            None => bail!("the trash of {} is empty", folder.display()),
        }
    }
    // Index (day, path) once so bulk restore stays O(N log N) even for thousands of files.
    let present: std::collections::HashSet<(&str, &str)> = found
        .iter()
        .map(|(d, p, _)| (d.as_str(), p.as_str()))
        .collect();
    // Restore original names before numbered copies (`name (2).ext`) on the same day.
    matching.sort_by(|a, b| {
        let a_num = numbered_original(&a.1)
            .is_some_and(|orig| present.contains(&(a.0.as_str(), orig.as_str())));
        let b_num = numbered_original(&b.1)
            .is_some_and(|orig| present.contains(&(b.0.as_str(), orig.as_str())));
        b.0.cmp(&a.0).then(a_num.cmp(&b_num)).then(a.1.cmp(&b.1))
    });
    let mut restored = 0usize;
    let mut skipped = 0usize;
    for (d, rel, _) in matching {
        let target = numbered_original(rel)
            .filter(|original| present.contains(&(d.as_str(), original.as_str())))
            .unwrap_or_else(|| rel.clone());
        let to = files::resolve(&root, &target)?;
        if to.symlink_metadata().is_ok() {
            skipped += 1;
            continue;
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        let from = root.join(TRASH).join(d).join(rel);
        fs::rename(&from, &to)?;
        files::sync_parent(&to)?;
        prune_empty_trash_parents(&root.join(TRASH), &from);
        restored += 1;
    }
    let scope = match day {
        Some(d) => format!("the trash of {d}"),
        None => "the trash".into(),
    };
    if skipped > 0 {
        println!(
            "Restored {} from {scope} ({skipped} skipped because they already exist).",
            crate::client::count(restored, "file", "files")
        );
    } else {
        println!(
            "Restored {} from {scope}.",
            crate::client::count(restored, "file", "files")
        );
    }
    Ok(())
}

/// `notes (2).md` came from `notes.md`: the trash numbers a second copy.
fn numbered_original(rel: &str) -> Option<String> {
    let (dir, name) = match rel.rsplit_once('/') {
        Some((d, n)) => (Some(d), n),
        None => (None, rel),
    };
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    let open = stem.rfind(" (")?;
    let number = stem[open + 2..].strip_suffix(')')?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let original = format!("{}{ext}", &stem[..open]);
    Some(match dir {
        Some(d) => format!("{d}/{original}"),
        None => original,
    })
}

pub fn empty(folder: &Path, older_than: Option<i64>) -> Result<()> {
    let root = root(folder)?;
    let removed = files::empty_trash_ambient(&root, older_than.unwrap_or(0))?;
    match older_than {
        Some(days) => println!(
            "Removed {} older than {days} days from the trash.",
            crate::client::count(removed, "day", "days")
        ),
        None => println!("Emptied the trash of {}.", folder.display()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_copies_go_back_to_their_name() {
        assert_eq!(
            numbered_original("a/notes (2).md").as_deref(),
            Some("a/notes.md")
        );
        assert_eq!(numbered_original("logo (12)").as_deref(), Some("logo"));
        assert_eq!(numbered_original("plan (draft).md"), None);
        assert_eq!(numbered_original("notes.md"), None);
    }

    #[test]
    fn days_expire_by_their_name() {
        assert!(files::trash_expired("2000-01-01", 30));
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        assert!(!files::trash_expired(&today, 30));
        assert!(files::trash_expired(&today, 0));
        assert!(!files::trash_expired("not-a-day", 0));
    }

    #[test]
    fn bulk_restore_recovers_day_and_skips_existing() {
        let dir = tempfile::tempdir().unwrap();
        let d1 = dir.path().join(TRASH).join("2026-12-25");
        let d2 = dir.path().join(TRASH).join("2026-12-24");
        fs::create_dir_all(d1.join("sub")).unwrap();
        fs::create_dir_all(&d2).unwrap();
        fs::write(d1.join("sub/a.txt"), b"from-25").unwrap();
        fs::write(d1.join("keep.txt"), b"old-copy").unwrap();
        fs::write(d2.join("older.txt"), b"from-24").unwrap();
        // Existing file must never be overwritten.
        fs::write(dir.path().join("keep.txt"), b"live-copy").unwrap();

        restore_many(dir.path(), Some("2026-12-25")).unwrap();
        assert_eq!(fs::read(dir.path().join("sub/a.txt")).unwrap(), b"from-25");
        assert_eq!(fs::read(dir.path().join("keep.txt")).unwrap(), b"live-copy");
        assert!(
            !d1.join("sub").exists(),
            "empty trash subdir should be pruned"
        );
        assert!(d1.exists(), "day dir with skipped file stays");
        assert!(!dir.path().join("older.txt").exists());
        assert!(restore_many(dir.path(), Some("../bad")).is_err());

        // --all restores the remaining day too and prunes its now-empty day dir.
        restore_many(dir.path(), None).unwrap();
        assert_eq!(fs::read(dir.path().join("older.txt")).unwrap(), b"from-24");
        assert!(!d2.exists(), "empty restored day dir should be pruned");
    }
}
