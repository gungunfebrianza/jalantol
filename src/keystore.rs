//! Access keys for shares, kept in the operating system's credential store
//! (Windows Credential Manager, the macOS Keychain or the Secret Service), or
//! on Linux without one in files only the account can read, so scheduled syncs
//! need no key in the environment or in a script.

use anyhow::Result;
use sha2::{Digest, Sha256};
use std::net::SocketAddrV4;

/// A short, safe-to-show fingerprint of an access key, so two places can be
/// compared without showing the key itself.
pub fn fingerprint(key: &str) -> String {
    hex::encode(&Sha256::digest(key.as_bytes())[..6])
}

/// Where the operating system's credential store keeps keys, for messages.
fn os_place() -> &'static str {
    if cfg!(windows) {
        "Windows Credential Manager"
    } else if cfg!(target_os = "macos") {
        "the macOS Keychain"
    } else {
        "the Secret Service keyring"
    }
}

/// A stored key and where it was found.
pub struct Stored {
    pub key: String,
    pub place: String,
}

#[cfg(feature = "keystore")]
mod os {
    use super::*;
    use anyhow::Context;

    const SERVICE: &str = "jalantol-share";

    fn entry(host: &SocketAddrV4) -> Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, &host.to_string())
            .with_context(|| format!("open {}", os_place()))
    }

    pub fn lookup(host: &SocketAddrV4) -> Option<String> {
        entry(host).ok()?.get_password().ok()
    }

    pub fn save(host: &SocketAddrV4, key: &str) -> Result<()> {
        entry(host)?
            .set_password(key)
            .with_context(|| format!("could not store the key in {}", os_place()))
    }

    pub fn forget(host: &SocketAddrV4) -> Result<bool> {
        match entry(host)?.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(e) => Err(e).with_context(|| format!("remove the key from {}", os_place())),
        }
    }
}

#[cfg(not(feature = "keystore"))]
mod os {
    use super::*;

    pub fn lookup(_: &SocketAddrV4) -> Option<String> {
        None
    }
    pub fn save(_: &SocketAddrV4, _: &str) -> Result<()> {
        anyhow::bail!("this build has no credential store")
    }
    pub fn forget(_: &SocketAddrV4) -> Result<bool> {
        Ok(false)
    }
}

/// On Linux without a desktop session (a DGX Spark, a server) there is no
/// Secret Service: keys go to files only your account can read instead.
#[cfg(target_os = "linux")]
pub(crate) mod file {
    use super::*;
    use anyhow::Context;
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, PermissionsExt},
        path::{Path, PathBuf},
    };

    pub fn dir() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("jalantol").join("keys"))
    }

    fn path(dir: &Path, host: &SocketAddrV4) -> PathBuf {
        dir.join(host.to_string().replace(':', "_"))
    }

    pub fn place(dir: &Path) -> String {
        format!("{} (readable only by you)", dir.display())
    }

    pub fn lookup(dir: &Path, host: &SocketAddrV4) -> Option<String> {
        let key = fs::read_to_string(path(dir, host)).ok()?;
        Some(key.trim().to_owned()).filter(|k| !k.is_empty())
    }

    pub fn save(dir: &Path, host: &SocketAddrV4, key: &str) -> Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .with_context(|| format!("create {}", dir.display()))?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        crate::service::write_private(&path(dir, host), &format!("{key}\n"))
            .with_context(|| format!("store the key in {}", dir.display()))
    }

    pub fn forget(dir: &Path, host: &SocketAddrV4) -> Result<bool> {
        match fs::remove_file(path(dir, host)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e).context("remove the stored key file"),
        }
    }
}

/// The hosts with a stored key, so `key list` can show them: credential
/// stores have no portable way to list their entries. Addresses only.
fn index_path() -> Option<std::path::PathBuf> {
    Some(dirs::config_dir()?.join("jalantol").join("keys.json"))
}

fn read_index(path: &std::path::Path) -> Vec<String> {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn update_index(path: &std::path::Path, host: &SocketAddrV4, keep: bool) -> Result<()> {
    let mut hosts = read_index(path);
    hosts.retain(|h| *h != host.to_string());
    if keep {
        hosts.push(host.to_string());
        hosts.sort();
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_vec_pretty(&hosts)?)?;
    Ok(())
}

fn remember(host: &SocketAddrV4, keep: bool) {
    if let Some(path) = index_path() {
        // The index only helps `key list`; a stored key works without it.
        let _ = update_index(&path, host, keep);
    }
}

/// Every host with a stored key, and where each is kept.
pub fn list() -> Vec<(SocketAddrV4, Stored)> {
    let mut hosts: Vec<String> = index_path().map(|p| read_index(&p)).unwrap_or_default();
    #[cfg(target_os = "linux")]
    if let Some(dir) = file::dir()
        && let Ok(entries) = std::fs::read_dir(&dir)
    {
        hosts.extend(
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().replace('_', ":")),
        );
    }
    hosts.sort();
    hosts.dedup();
    hosts
        .iter()
        .filter_map(|h| h.parse().ok())
        .filter_map(|h| find(&h).map(|stored| (h, stored)))
        .collect()
}

/// On Linux, also keeps `key` in the key file: a desktop keyring is locked
/// while its owner is logged out, when a scheduled sync may still run.
/// Returns where it went, or None when the file already held it.
#[cfg(target_os = "linux")]
pub fn save_file(host: &SocketAddrV4, key: &str) -> Result<Option<String>> {
    use anyhow::Context;
    let dir = file::dir().context("no home folder to keep the key in")?;
    if file::lookup(&dir, host).as_deref() == Some(key) {
        return Ok(None);
    }
    file::save(&dir, host, key)?;
    Ok(Some(file::place(&dir)))
}

/// The key stored for `host`, and where.
pub fn find(host: &SocketAddrV4) -> Option<Stored> {
    if let Some(key) = os::lookup(host) {
        return Some(Stored {
            key,
            place: os_place().to_owned(),
        });
    }
    #[cfg(target_os = "linux")]
    if let Some(dir) = file::dir()
        && let Some(key) = file::lookup(&dir, host)
    {
        return Some(Stored {
            key,
            place: file::place(&dir),
        });
    }
    None
}

/// The key stored for `host`.
pub fn lookup(host: &SocketAddrV4) -> Option<String> {
    find(host).map(|s| s.key)
}

/// Stores `key` for `host`; returns where it went.
pub fn save(host: &SocketAddrV4, key: &str) -> Result<String> {
    remember(host, true);
    let stored = os::save(host, key);
    #[cfg(target_os = "linux")]
    if stored.is_err() {
        use anyhow::Context;
        let dir = file::dir().context("no home folder to keep the key in")?;
        file::save(&dir, host, key)?;
        return Ok(file::place(&dir));
    }
    stored.map_err(|e| e.context("set JALANTOL_TOKEN instead"))?;
    Ok(os_place().to_owned())
}

/// Removes the key stored for `host`, wherever it is. True if there was one.
pub fn forget(host: &SocketAddrV4) -> Result<bool> {
    remember(host, false);
    let removed = os::forget(host).unwrap_or(false);
    #[cfg(target_os = "linux")]
    let removed = match file::dir() {
        Some(dir) => file::forget(&dir, host)? || removed,
        None => removed,
    };
    Ok(removed)
}

#[cfg(test)]
mod tests {
    #[test]
    fn fingerprints_are_short_and_stable() {
        let f = super::fingerprint("0123456789abcdef0123456789abcdef0123456789abcdef");
        assert_eq!(f.len(), 12);
        assert_eq!(
            f,
            super::fingerprint("0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_ne!(f, super::fingerprint("another-key"));
    }

    #[test]
    fn the_index_holds_addresses_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jalantol").join("keys.json");
        let a = "100.64.0.10:7433".parse().unwrap();
        let b = "100.64.0.11:7433".parse().unwrap();
        super::update_index(&path, &b, true).unwrap();
        super::update_index(&path, &a, true).unwrap();
        super::update_index(&path, &a, true).unwrap();
        assert_eq!(
            super::read_index(&path),
            ["100.64.0.10:7433", "100.64.0.11:7433"]
        );
        super::update_index(&path, &b, false).unwrap();
        assert_eq!(super::read_index(&path), ["100.64.0.10:7433"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn key_files_are_private_and_round_trip() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("keys");
        let host = "100.64.0.10:7433".parse().unwrap();
        assert_eq!(super::file::lookup(&dir, &host), None);
        super::file::save(&dir, &host, "fedcba0987654321fedcba0987654321").unwrap();
        assert_eq!(
            super::file::lookup(&dir, &host).as_deref(),
            Some("fedcba0987654321fedcba0987654321")
        );
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("100.64.0.10_7433")), 0o600);
        assert!(super::file::forget(&dir, &host).unwrap());
        assert!(!super::file::forget(&dir, &host).unwrap());
    }
}
