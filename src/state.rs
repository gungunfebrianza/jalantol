//! What Jalantol remembers between runs, kept outside the folders it syncs:
//! for each local folder, the versions both sides of a two-way pair last
//! agreed on, the hash cache and the lock that keeps two syncs apart; and an
//! ID for this computer. Inside a synced folder, cloud drives and backups
//! would copy that state, and a copied folder would bring history that is not
//! its own.

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

/// Jalantol's data folder: `JALANTOL_STATE_DIR` if set, otherwise
/// `%LOCALAPPDATA%\.jalantol`, `~/Library/Application Support/jalantol` or
/// `~/.local/share/jalantol`.
pub fn base() -> Option<PathBuf> {
    std::env::var_os("JALANTOL_STATE_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            // Unit tests never write to the real data folder.
            if cfg!(test) {
                return Some(std::env::temp_dir().join("jalantol-unit-tests"));
            }
            let app = if cfg!(windows) {
                ".jalantol"
            } else {
                "jalantol"
            };
            dirs::data_local_dir().map(|d| d.join(app))
        })
}

/// Refuses to share a folder through which visitors could reach Jalantol's own
/// data: service keys, saved access and the Drive sign-in. Names that start
/// with a dot are never served, which hides that data on Windows and Linux. On
/// macOS it is in `~/Library/Application Support/jalantol`, so the home folder
/// cannot be shared there.
pub fn check_share(root: &Path) -> Result<()> {
    let own = [base(), dirs::config_dir().map(|d| d.join("jalantol"))];
    for dir in own.into_iter().flatten() {
        ensure!(
            !exposes(root, &real(&dir)),
            "this folder holds Jalantol's own keys and sign-in ({}), which visitors could then read. Share a folder inside it instead, such as Documents",
            dir.display()
        );
    }
    Ok(())
}

/// `dir` with links resolved, also when its last folders do not exist yet.
fn real(dir: &Path) -> PathBuf {
    for known in dir.ancestors() {
        if let Ok(path) = known.canonicalize() {
            return match dir.strip_prefix(known) {
                Ok(rest) if !rest.as_os_str().is_empty() => path.join(rest),
                _ => path,
            };
        }
    }
    dir.to_owned()
}

/// Whether a share of `root` serves `private` or anything in it.
fn exposes(root: &Path, private: &Path) -> bool {
    root.starts_with(private)
        || private.strip_prefix(root).is_ok_and(|rest| {
            rest.components()
                .all(|c| crate::files::validate(&c.as_os_str().to_string_lossy()).is_ok())
        })
}

/// Where the state of the local folder `root` (a canonical path) lives; a
/// dry run only reads it, so [`create`] makes it before the first write.
/// Without a data folder, the folder itself, as before.
pub fn folder(root: &Path) -> PathBuf {
    let Some(base) = base() else {
        return root.to_owned();
    };
    let id = hex::encode(Sha256::digest(root.as_os_str().as_encoded_bytes()));
    base.join("sync").join(&id[..32])
}

/// [`folder`], made if it does not exist yet.
pub fn create(root: &Path) -> Result<PathBuf> {
    let dir = folder(root);
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    Ok(dir)
}

/// Moves a state file an older version kept inside the synced folder to its
/// new place, unless one is already there. Best effort: a file that cannot
/// move stays where it is, and the next run tries again.
pub fn adopt(old: &Path, new: &Path) {
    if old == new || !old.is_file() {
        return;
    }
    if !new.exists() && fs::rename(old, new).is_ok() {
        return;
    }
    if !new.exists() && fs::copy(old, new).is_err() {
        return;
    }
    let _ = fs::remove_file(old);
}

/// A random ID made once for this computer. A share's identity mixes it with
/// the shared folder, so two computers that both share `D:\Proyek` are still
/// two different shares to a client. `None` without a data folder.
pub fn host_id() -> Option<String> {
    let path = base()?.join("host-id");
    let read = || {
        fs::read_to_string(&path)
            .ok()
            .map(|t| t.trim().to_owned())
            .filter(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    if let Some(id) = read() {
        return Some(id);
    }
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).ok()?;
    let id = hex::encode(bytes);
    let dir = path.parent()?;
    fs::create_dir_all(dir).ok()?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".host-id-")
        .tempfile_in(dir)
        .ok()?;
    tmp.write_all(id.as_bytes()).ok()?;
    tmp.as_file().sync_all().ok()?;
    // Two shares starting at once keep whichever ID was written first.
    match tmp.persist_noclobber(&path) {
        Ok(_) => Some(id),
        Err(_) => read(),
    }
}

/// The identity of the share of `root` on this computer, as clients see it.
pub fn share_uid(root: &Path) -> Option<String> {
    let host = host_id()?;
    let mut digest = Sha256::new();
    digest.update(b"jalantol-share\0");
    digest.update(host.as_bytes());
    digest.update(b"\0");
    digest.update(root.as_os_str().as_encoded_bytes());
    Some(hex::encode(digest.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_never_reaches_jalantols_own_data() {
        let home = Path::new("/home/me");
        // macOS: nothing on the way is hidden.
        let mac = home.join("Library/Application Support/jalantol");
        for root in [home, &home.join("Library"), &mac, &mac.join("services")] {
            assert!(exposes(root, &mac), "{}", root.display());
        }
        assert!(!exposes(&home.join("Documents"), &mac));
        // Linux: hidden below the home folder, but not from inside .local.
        let linux = home.join(".local/share/jalantol");
        assert!(!exposes(home, &linux));
        assert!(exposes(&home.join(".local/share"), &linux));
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        assert_eq!(real(&tmp.path().join("new/state")), root.join("new/state"));
        assert_eq!(real(tmp.path()), root);
    }

    #[test]
    fn state_lives_outside_the_folder_and_ids_last() {
        let base = tempfile::tempdir().unwrap();
        // SAFETY: this test alone reads JALANTOL_STATE_DIR in this process.
        unsafe { std::env::set_var("JALANTOL_STATE_DIR", base.path()) };
        let root = tempfile::tempdir().unwrap();
        let dir = folder(root.path());
        assert!(dir.starts_with(base.path()) && !dir.exists());
        assert_eq!(create(root.path()).unwrap(), dir);
        assert!(dir.is_dir());
        let id = host_id().unwrap();
        assert_eq!(host_id().unwrap(), id);
        let a = share_uid(Path::new("/srv/a")).unwrap();
        assert_ne!(a, share_uid(Path::new("/srv/b")).unwrap());
        assert_eq!(a, share_uid(Path::new("/srv/a")).unwrap());
        // Another computer's ID makes the same folder another share.
        fs::write(base.path().join("host-id"), "ab".repeat(32)).unwrap();
        assert_ne!(a, share_uid(Path::new("/srv/a")).unwrap());
        let (old, new) = (root.path().join(".old.json"), dir.join("new.json"));
        fs::write(&old, "history").unwrap();
        adopt(&old, &new);
        assert!(!old.exists());
        assert_eq!(fs::read_to_string(&new).unwrap(), "history");
        // SAFETY: as above.
        unsafe { std::env::remove_var("JALANTOL_STATE_DIR") };
    }
}
