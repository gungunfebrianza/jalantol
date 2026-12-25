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
        "{} in {}. Days older than {} empty on their own. Put one back with: jalantol trash restore FOLDER PATH",
        crate::client::count(found.len(), "file", "files"),
        root.join(TRASH).display(),
        files::TRASH_DAYS
    );
    Ok(())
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
    fs::rename(root.join(TRASH).join(day).join(&rel), &to)?;
    files::sync_parent(&to)?;
    println!("Restored {target} from the trash of {day}.");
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
}
