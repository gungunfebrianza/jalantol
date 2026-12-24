//! Access keys for shares, kept in the operating system's credential store
//! (Windows Credential Manager, the macOS Keychain or the Secret Service), so
//! scheduled syncs need no key in the environment or in a script.

use anyhow::Result;
use sha2::{Digest, Sha256};
use std::net::SocketAddrV4;

/// A short, safe-to-show fingerprint of an access key, so two places can be
/// compared without showing the key itself.
pub fn fingerprint(key: &str) -> String {
    hex::encode(&Sha256::digest(key.as_bytes())[..6])
}

/// Where stored keys live, for messages.
pub fn place() -> &'static str {
    if cfg!(windows) {
        "Windows Credential Manager"
    } else if cfg!(target_os = "macos") {
        "the macOS Keychain"
    } else {
        "the Secret Service keyring"
    }
}

#[cfg(feature = "keystore")]
mod store {
    use super::*;
    use anyhow::Context;

    const SERVICE: &str = "jalantol-share";

    fn entry(host: &SocketAddrV4) -> Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, &host.to_string()).with_context(|| format!("open {}", place()))
    }

    pub fn lookup(host: &SocketAddrV4) -> Option<String> {
        entry(host).ok()?.get_password().ok()
    }

    pub fn save(host: &SocketAddrV4, key: &str) -> Result<()> {
        entry(host)?.set_password(key).with_context(|| {
            format!(
                "could not store the key in {}. Without a credential store, set JALANTOL_TOKEN instead",
                place()
            )
        })
    }

    pub fn forget(host: &SocketAddrV4) -> Result<bool> {
        match entry(host)?.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(e) => Err(e).with_context(|| format!("remove the key from {}", place())),
        }
    }
}

#[cfg(not(feature = "keystore"))]
mod store {
    use super::*;

    pub fn lookup(_: &SocketAddrV4) -> Option<String> {
        None
    }
    pub fn save(_: &SocketAddrV4, _: &str) -> Result<()> {
        anyhow::bail!("this build has no key store; set JALANTOL_TOKEN instead")
    }
    pub fn forget(_: &SocketAddrV4) -> Result<bool> {
        Ok(false)
    }
}

pub use store::{forget, lookup, save};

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
}
