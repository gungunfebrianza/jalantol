use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata},
    io,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

#[derive(Serialize, Deserialize, Debug)]
pub struct Entry {
    #[serde(default)]
    pub modified: Option<u64>,
    pub path: String,
    pub dir: bool,
    pub size: u64,
    pub hash: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Listing {
    #[serde(default)]
    pub share_id: Option<String>,
    pub folder: String,
    pub write: bool,
    pub entries: Vec<Entry>,
    pub skipped: usize,
}

// Apply the same portable name policy on both ends, even when pulling from a peer.
fn portable(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
        })
}

pub fn validate(rel: &str) -> Result<()> {
    ensure!(
        rel.split('/').all(portable),
        "invalid or hidden path: {rel:?}"
    );
    Ok(())
}

pub(crate) fn regular(m: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return false;
        } // includes junctions
    }
    m.is_file() || m.is_dir()
}

pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf> {
    validate(rel)?;
    let mut path = root.to_owned();
    for part in rel.split('/') {
        path.push(part);
        match path.symlink_metadata() {
            Ok(m) => {
                ensure!(
                    regular(&m) && path.canonicalize()?.starts_with(root),
                    "unsafe path"
                );
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(path)
}

pub fn hash(path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hasher)?;
    Ok(hex::encode(hasher.finalize()))
}

pub fn list(root: &Path, sub: &str, recursive: bool, write: bool) -> Result<Listing> {
    let mut entries = vec![];
    let mut skipped = 0;
    let mut folders = vec![sub.to_owned()];
    while let Some(prefix) = folders.pop() {
        let dir = if prefix.is_empty() {
            root.to_owned()
        } else {
            resolve(root, &prefix)?
        };
        for item in fs::read_dir(dir)? {
            let item = item?;
            let Ok(name) = item.file_name().into_string() else {
                skipped += 1;
                continue;
            };
            if !portable(&name) {
                skipped += 1;
                continue;
            }
            let m = item.metadata()?;
            if !regular(&m) {
                skipped += 1;
                continue;
            }
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let dir = m.is_dir();
            if recursive && dir {
                folders.push(path);
            } else {
                let hash = if recursive {
                    Some(hash(&item.path())?)
                } else {
                    None
                };
                entries.push(Entry {
                    modified: m
                        .modified()
                        .ok()
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|duration| duration.as_secs()),
                    path,
                    dir,
                    size: m.len(),
                    hash,
                });
            }
        }
    }
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then(a.path.cmp(&b.path)));
    Ok(Listing {
        share_id: Some(hex::encode(Sha256::digest(
            root.as_os_str().as_encoded_bytes(),
        ))),
        folder: root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        write,
        entries,
        skipped,
    })
}

pub fn stage(dest: &Path) -> Result<NamedTempFile> {
    let dir = dest.parent().unwrap_or(Path::new(""));
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    fs::create_dir_all(dir)?;
    Ok(tempfile::Builder::new()
        .prefix(".jalantol-")
        .tempfile_in(dir)?)
}

// Never expose a partial file. Replacement needs the destination hash from the plan.
pub fn commit(tmp: NamedTempFile, dest: &Path, old: Option<&str>) -> Result<()> {
    tmp.as_file().sync_all()?;
    if let Some(old) = old {
        ensure!(hash(dest)? == old, "destination changed since scan");
        tmp.persist(dest)?;
    } else if let Err(e) = tmp.persist_noclobber(dest) {
        if e.error.kind() == io::ErrorKind::AlreadyExists {
            bail!("destination already exists")
        }
        return Err(e.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_paths() {
        for bad in [
            "",
            ".",
            "..",
            ".git/config",
            "/x",
            "x/../y",
            "D:/file",
            "a//b",
            "x\\y",
            "file:stream",
            "NUL.txt",
            "com1",
            "lpt².txt",
            "x.",
            "x ",
            "a\nb",
        ] {
            assert!(validate(bad).is_err(), "{bad}");
        }
        validate("folder/冬 & summer #1.txt").unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn rejects_links() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path().canonicalize()?;
        std::os::unix::fs::symlink("/", root.join("escape"))?;
        assert!(resolve(&root, "escape/etc/passwd").is_err());
        assert!(list(&root, "", true, false)?.entries.is_empty());
        Ok(())
    }
}
