//! Child processes (PowerShell, tailscale, a browser, power checks) start with
//! an environment free of Jalantol secrets.
use std::{
    ffi::{OsStr, OsString},
    process::Command,
};

/// Environment variables that hold a secret: the share access key and every
/// `JALANTOL_*_KEY*`. Names are compared case-insensitively, as Windows does.
pub fn secret(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name == "JALANTOL_TOKEN"
        || (name.starts_with("JALANTOL_") && (name.ends_with("_KEY") || name.contains("_KEY_")))
}

/// A command for `program` that inherits the environment minus every secret.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut c = Command::new(program);
    scrub(&mut c, std::env::vars_os().map(|(name, _)| name));
    c
}

/// Removes every secret among `names` from the environment `c` passes on,
/// whether inherited or set on the command itself.
fn scrub(c: &mut Command, names: impl IntoIterator<Item = OsString>) {
    for name in names {
        if name.to_str().is_some_and(secret) {
            c.env_remove(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for name in [
            "JALANTOL_TOKEN",
            "JALANTOL_BACKUP_KEY",
            "JALANTOL_VAULT_KEY",
            "JALANTOL_RECOVERY_KEY",
            "JALANTOL_PAIR_KEY_STUDIO",
            "jalantol_vault_key",
        ] {
            assert!(secret(name), "{name}");
        }
        for name in ["JALANTOL_HOME", "JALANTOL_CACHE_DIR", "PATH", "KEY"] {
            assert!(!secret(name), "{name}");
        }
    }

    /// A real child process reports its environment: secrets set on the
    /// command are gone, everything else arrives.
    #[test]
    fn child_environment_has_no_secrets() {
        let mut c = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/C", "set"]);
            c
        } else {
            Command::new("env")
        };
        c.env("JALANTOL_VAULT_KEY", "vault-secret")
            .env("JALANTOL_PAIR_KEY_STUDIO", "pair-secret")
            .env("JALANTOL_TOKEN", "token-secret")
            .env("JALANTOL_HOME", "kept-value");
        let names: Vec<OsString> = c.get_envs().map(|(k, _)| k.to_owned()).collect();
        scrub(&mut c, names);
        let out = c.output().expect("start the environment printer");
        assert!(out.status.success());
        let env = String::from_utf8_lossy(&out.stdout);
        assert!(env.contains("JALANTOL_HOME=kept-value"), "{env}");
        assert!(!env.contains("-secret"), "{env}");
    }
}
