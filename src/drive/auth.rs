use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    time::{Duration, Instant},
};
use url::Url;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// Key material taken out of the process environment by `capture_env`.
static CAPTURED: std::sync::OnceLock<std::collections::BTreeMap<String, Zeroizing<String>>> =
    std::sync::OnceLock::new();

pub(super) fn secret_name(name: &str) -> bool {
    crate::child::secret(name)
}

/// Moves every `JALANTOL_*_KEY*` variable into process memory and removes it from
/// the environment, so no child process (PowerShell, nvidia-smi, a browser) inherits it.
pub fn capture_env() {
    CAPTURED.get_or_init(|| {
        let mut keys = std::collections::BTreeMap::new();
        for (name, value) in std::env::vars_os() {
            let Some(name) = name.to_str().filter(|n| secret_name(n)).map(String::from) else {
                continue;
            };
            if let Ok(v) = value.into_string() {
                keys.insert(name.clone(), Zeroizing::new(v));
            }
            // SAFETY: called at the start of `drive::run`, before this process
            // starts any thread that could read the environment concurrently.
            unsafe { std::env::remove_var(&name) };
        }
        keys
    });
}

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0; N];
    getrandom::fill(&mut b).map_err(|_| anyhow::anyhow!("system randomness unavailable"))?;
    Ok(b)
}

fn parse_key(name: &str, text: &str) -> Result<Zeroizing<[u8; 32]>> {
    // Recovery codes are printed in dash-separated groups. Accept either form.
    let clean = Zeroizing::new(
        text.chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .collect::<String>(),
    );
    let bytes = Zeroizing::new(hex::decode(clean.as_str())?);
    let mut key = Zeroizing::new([0u8; 32]);
    ensure!(bytes.len() == 32, "{name} must be 64 hex characters");
    key.copy_from_slice(&bytes);
    Ok(key)
}

pub fn env_key(name: &str) -> Result<Option<Zeroizing<[u8; 32]>>> {
    if let Some(keys) = CAPTURED.get() {
        return keys.get(name).map(|v| parse_key(name, v)).transpose();
    }
    match std::env::var(name) {
        Ok(s) => Ok(Some(parse_key(name, &Zeroizing::new(s))?)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Keys `drive keys set` can keep on this computer, sealed with the vault key
/// (like the Google sign-in), and the file each one is kept in.
pub const STORED_KEYS: [(&str, &str); 3] = [
    ("JALANTOL_BACKUP_KEY", "backup-key.bin"),
    ("JALANTOL_RECOVERY_KEY", "recovery-key.bin"),
    ("JALANTOL_PAIR_KEY", "pair-key.bin"),
];

fn valid_peer_key_suffix(peer: &str) -> bool {
    !peer.is_empty()
        && peer.len() <= 50
        && !peer.starts_with('-')
        && peer
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn stored_file(base: &Path, env: &str) -> Result<std::path::PathBuf> {
    if let Some((_, file)) = STORED_KEYS.iter().find(|(name, _)| *name == env) {
        return Ok(base.join(file));
    }
    if let Some(peer) = env.strip_prefix("JALANTOL_PAIR_KEY_")
        && valid_peer_key_suffix(peer)
    {
        return Ok(base.join(format!("pair-key-{peer}.bin")));
    }
    bail!("this key cannot be stored")
}

/// Peers that have an individual pairing key sealed in `base`.
pub fn list_stored_peer_keys(base: &Path) -> Vec<String> {
    let mut peers: Vec<String> = fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            if !e.file_type().ok()?.is_file() {
                return None;
            }
            let name = e.file_name().into_string().ok()?;
            let peer = name.strip_prefix("pair-key-")?.strip_suffix(".bin")?;
            valid_peer_key_suffix(peer).then(|| peer.to_owned())
        })
        .collect();
    peers.sort();
    peers
}

/// Peers that have `JALANTOL_PAIR_KEY_<peer>` set in the process environment.
pub fn env_peer_keys() -> Vec<String> {
    let mut peers: Vec<String> = if let Some(keys) = CAPTURED.get() {
        keys.keys()
            .filter_map(|k| {
                let peer = k.strip_prefix("JALANTOL_PAIR_KEY_")?;
                valid_peer_key_suffix(peer).then(|| peer.to_owned())
            })
            .collect()
    } else {
        std::env::vars_os()
            .filter_map(|(k, _)| {
                let k = k.into_string().ok()?;
                let peer = k.strip_prefix("JALANTOL_PAIR_KEY_")?;
                valid_peer_key_suffix(peer).then(|| peer.to_owned())
            })
            .collect()
    };
    peers.sort();
    peers
}

/// Whether `drive keys set` stored this key on this computer.
pub fn key_stored(base: &Path, env: &str) -> Result<bool> {
    Ok(stored_file(base, env)?.is_file())
}

/// A key from the environment or, when it is not set there, the copy sealed
/// on this computer. The environment wins, so a one-off command can still use
/// another key. `vault` opens the stored copy; it is only read when needed.
pub fn key_or_stored(
    base: &Path,
    env: &str,
    vault: impl FnOnce() -> Result<Zeroizing<[u8; 32]>>,
) -> Result<Option<Zeroizing<[u8; 32]>>> {
    if let Some(key) = env_key(env)? {
        return Ok(Some(key));
    }
    if !key_stored(base, env)? {
        return Ok(None);
    }
    stored_key(base, env, &*vault()?)
}

/// The copy of a key stored on this computer, ignoring the environment.
pub fn stored_key(base: &Path, env: &str, vault: &[u8; 32]) -> Result<Option<Zeroizing<[u8; 32]>>> {
    let path = stored_file(base, env)?;
    let sealed = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let plain = Zeroizing::new(
        unseal(vault, &sealed, &format!("key/{env}")).with_context(|| {
            format!("stored {env} unreadable: run jalantol drive keys set again")
        })?,
    );
    Ok(Some(parse_key(env, std::str::from_utf8(&plain)?)?))
}

/// Seals `key` with the vault key and keeps it on this computer.
pub fn store_key(base: &Path, vault: &[u8; 32], env: &str, key: &[u8; 32]) -> Result<()> {
    let dest = stored_file(base, env)?;
    let plain = Zeroizing::new(hex::encode(key));
    let mut temp = crate::files::stage(&dest)?;
    temp.write_all(&seal(vault, plain.as_bytes(), &format!("key/{env}"))?)?;
    super::catalog::persist_durable(temp, &dest)
}

/// Removes the stored copy of a key. Returns whether there was one.
pub fn forget_key(base: &Path, env: &str) -> Result<bool> {
    match fs::remove_file(stored_file(base, env)?) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Reads a key typed or pasted at a hidden prompt (or piped on standard input).
pub fn read_key(label: &str, env: &str) -> Result<Zeroizing<[u8; 32]>> {
    eprint!("{label} (input hidden): ");
    let line = Zeroizing::new(crate::prompt::hidden()?);
    parse_key(env, line.trim())
}

/// Groups a key as XXXX-XXXX-... for writing down.
pub fn recovery_code(key: &[u8; 32]) -> Zeroizing<String> {
    let hex = Zeroizing::new(hex::encode(key));
    Zeroizing::new(
        hex.as_bytes()
            .chunks(8)
            .map(|c| std::str::from_utf8(c).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("-"),
    )
}

pub fn vault(create: bool) -> Result<Zeroizing<[u8; 32]>> {
    if let Some(key) = env_key("JALANTOL_VAULT_KEY")? {
        return Ok(key);
    }
    let entry = keyring::Entry::new("jalantol-drive", "vault-v1")?;
    match entry.get_password().map(Zeroizing::new) {
        Ok(s) => parse_key("vault key", &s),
        Err(keyring::Error::NoEntry) if create => {
            let key = Zeroizing::new(random::<32>()?);
            entry.set_password(&Zeroizing::new(hex::encode(*key)))?;
            // The OS keyring can be lost with a profile reset. This code is the
            // only other way to reopen this computer's catalog and sign-in.
            eprintln!(
                "\nVault recovery code (shown once; store it offline):\n  {}\nIf this computer's keyring is reset, set JALANTOL_VAULT_KEY to this code.\n",
                recovery_code(&key).as_str()
            );
            Ok(key)
        }
        Err(e) => Err(e)
            .context("Unlock the OS keyring or supply JALANTOL_VAULT_KEY on a headless device"),
    }
}

// Each encrypted record has its own 192-bit random nonce. AAD binds the
// purpose and, for backups, the Drive file ID, frame number and original size.
pub fn seal(key: &[u8; 32], data: &[u8], aad: &str) -> Result<Vec<u8>> {
    let nonce = random::<24>()?;
    let mut out = nonce.to_vec();
    out.extend(
        XChaCha20Poly1305::new(key.into())
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: data,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("encryption failed"))?,
    );
    Ok(out)
}
/// Deterministic authenticated encryption for backup frames (format 2).
///
/// SIV construction: the 192-bit nonce is a PRF (HMAC-SHA256 under a key derived
/// from the backup key) of the associated data and the plaintext. Equal frames of
/// the same object and position therefore encrypt to equal bytes, so an
/// interrupted upload can be recomputed instead of stored, and the uploaded
/// object's checksum can be verified locally after a resume. The AAD binds the
/// Drive file ID and frame index, so equality never leaks across objects or
/// positions. The output is a normal `seal` record: `unseal` decrypts it.
pub fn seal_frame(key: &[u8; 32], data: &[u8], aad: &str) -> Result<Vec<u8>> {
    use hmac::{Hmac, Mac};
    let mut derive = <Hmac<Sha256> as Mac>::new_from_slice(key)
        .map_err(|_| anyhow::anyhow!("bad key length"))?;
    derive.update(b"jalantol/frame-nonce/v2");
    let mut nonce_key = Zeroizing::new([0u8; 32]);
    nonce_key.copy_from_slice(&derive.finalize().into_bytes());
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&nonce_key[..])
        .map_err(|_| anyhow::anyhow!("bad key length"))?;
    mac.update(&(aad.len() as u64).to_be_bytes());
    mac.update(aad.as_bytes());
    mac.update(data);
    let tag = mac.finalize().into_bytes();
    let nonce = &tag[..24];
    let mut out = nonce.to_vec();
    out.extend(
        XChaCha20Poly1305::new(key.into())
            .encrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: data,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("encryption failed"))?,
    );
    Ok(out)
}
pub fn unseal(key: &[u8; 32], data: &[u8], aad: &str) -> Result<Vec<u8>> {
    ensure!(data.len() >= 40, "truncated encrypted record");
    XChaCha20Poly1305::new(key.into())
        .decrypt(
            XNonce::from_slice(&data[..24]),
            Payload {
                msg: &data[24..],
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| anyhow::anyhow!("wrong key or damaged encrypted record"))
}

#[derive(Deserialize, Serialize, Zeroize, ZeroizeOnDrop)]
pub struct Credentials {
    client_id: String,
    client_secret: String,
    refresh_token: String,
}

pub fn http() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(180))
        .build()?)
}

fn exchange(form: &[(&str, &str)]) -> Result<Value> {
    let response = http()?
        .post("https://oauth2.googleapis.com/token")
        .form(form)
        .send()
        .map_err(super::google::io_error)?;
    if response.status().is_server_error() || response.status().as_u16() == 429 {
        bail!("retry: Google token service unavailable")
    }
    let status = response.status();
    if !status.is_success() {
        let body = response.json::<Value>().unwrap_or(Value::Null);
        if body["error"].as_str() == Some("invalid_grant") {
            bail!(
                "Google sign-in expired or was revoked (invalid_grant). Apps in Google Cloud Testing mode expire after 7 days: click Reconnect in the desktop app, or run `jalantol drive login`."
            );
        }
        bail!(
            "Google token exchange failed ({status}). Check your Desktop OAuth client and repeat drive login."
        );
    }
    Ok(response.json()?)
}
impl Credentials {
    pub fn refresh(&self) -> Result<String> {
        let v = exchange(&[
            ("client_id", &self.client_id),
            ("client_secret", &self.client_secret),
            ("refresh_token", &self.refresh_token),
            ("grant_type", "refresh_token"),
        ])?;
        Ok(v["access_token"]
            .as_str()
            .context("no Google access token")?
            .into())
    }
    pub fn load(path: &Path, key: &[u8; 32]) -> Result<Self> {
        let plain = Zeroizing::new(unseal(
            key,
            &fs::read(path.join("oauth.bin")).context("run jalantol drive login first")?,
            "oauth",
        )?);
        Ok(serde_json::from_slice(&plain)?)
    }
    /// Invalidates the refresh token at Google. An already invalid token counts as revoked.
    pub fn revoke(&self) -> Result<()> {
        let response = http()?
            .post("https://oauth2.googleapis.com/revoke")
            .form(&[("token", self.refresh_token.as_str())])
            .send()
            .map_err(super::google::io_error)?;
        ensure!(
            response.status().is_success() || response.status().as_u16() == 400,
            "Google revocation failed ({})",
            response.status()
        );
        Ok(())
    }
}

// Installed-app OAuth clients are public. Never bundle refresh tokens.
const DESKTOP: Option<&str> = option_env!("JALANTOL_DESKTOP_OAUTH_JSON");
pub fn managed() -> bool {
    DESKTOP.is_some_and(|s| !s.is_empty())
}
pub fn login(path: &Path, json: Option<&Path>, no_browser: bool) -> Result<()> {
    let file: Value = if let Some(json) = json {
        serde_json::from_slice(&fs::read(json)?)?
    } else if path.join("oauth.bin").is_file() {
        let saved = Credentials::load(path, &*vault(false)?)?;
        serde_json::json!({"installed":{"client_id":saved.client_id,"client_secret":saved.client_secret}})
    } else {
        serde_json::from_str(DESKTOP.context("Choose your Google Desktop OAuth client JSON")?)?
    };
    let app = &file["installed"];
    let id = app["client_id"]
        .as_str()
        .context("select a Google Desktop app OAuth client JSON")?;
    let secret = app["client_secret"]
        .as_str()
        .context("missing client secret")?;
    let key = vault(!path.join("oauth.bin").exists())?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let redirect = format!("http://{}/", listener.local_addr()?);
    let state = hex::encode(random::<32>()?);
    let verifier = B64.encode(random::<48>()?);
    let challenge = B64.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = Url::parse("https://accounts.google.com/o/oauth2/v2/auth")?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", id),
        ("redirect_uri", &redirect),
        ("response_type", "code"),
        ("scope", "https://www.googleapis.com/auth/drive.file"),
        ("access_type", "offline"),
        ("prompt", "consent"),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    println!("Open this URL on this machine within five minutes:\n{url}");
    if !no_browser {
        let _ = open::that(url.as_str());
    }
    listener.set_nonblocking(true)?;
    let start = Instant::now();
    loop {
        ensure!(
            start.elapsed() < Duration::from_secs(300),
            "OAuth timed out"
        );
        let mut stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut line = String::new();
        use std::io::Read;
        if BufReader::new(&stream)
            .take(16384)
            .read_line(&mut line)
            .is_err()
        {
            continue;
        }
        let Some(target) = line
            .strip_prefix("GET /?")
            .and_then(|s| s.split_once(' '))
            .map(|p| p.0)
        else {
            continue;
        };
        let params = url::form_urlencoded::parse(target.as_bytes())
            .collect::<std::collections::HashMap<_, _>>();
        if params.get("state").is_none_or(|v| v != &state) {
            continue;
        }
        let _=stream.write_all(b"HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nReturn to Jalantol to check the sign-in result.");
        drop(stream);
        let Some(code) = params.get("code") else {
            bail!("Google sign-in declined")
        };
        let v = exchange(&[
            ("client_id", id),
            ("client_secret", secret),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &redirect),
            ("code_verifier", &verifier),
        ])?;
        let credentials = Credentials {
            client_id: id.into(),
            client_secret: secret.into(),
            refresh_token: v["refresh_token"]
                .as_str()
                .context("no offline token returned")?
                .into(),
        };
        let dest = path.join("oauth.bin");
        let mut temp = crate::files::stage(&dest)?;
        let plain = Zeroizing::new(serde_json::to_vec(&credentials)?);
        temp.write_all(&seal(&key, &plain, "oauth")?)?;
        super::catalog::persist_durable(temp, &dest)?;
        println!("Drive connected. Start the dashboard with jalantol drive run --help.");
        return Ok(());
    }
}
