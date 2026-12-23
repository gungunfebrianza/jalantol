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

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0; N];
    getrandom::fill(&mut b).map_err(|_| anyhow::anyhow!("system randomness unavailable"))?;
    Ok(b)
}

pub fn env_key(name: &str) -> Result<Option<[u8; 32]>> {
    match std::env::var(name) {
        Ok(s) => {
            Ok(Some(hex::decode(s.trim())?.try_into().map_err(|_| {
                anyhow::anyhow!("{name} must be 64 hex characters")
            })?))
        }
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn vault(create: bool) -> Result<[u8; 32]> {
    if let Some(key) = env_key("JALANTOL_VAULT_KEY")? {
        return Ok(key);
    }
    let entry = keyring::Entry::new("jalantol-drive", "vault-v1")?;
    match entry.get_password() {
        Ok(s) => hex::decode(s)?
            .try_into()
            .map_err(|_| anyhow::anyhow!("invalid vault key")),
        Err(keyring::Error::NoEntry) if create => {
            let key = random()?;
            entry.set_password(&hex::encode(key))?;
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

#[derive(Deserialize, Serialize)]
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
    ensure!(
        response.status().is_success(),
        "Google token exchange failed ({}). Check your Desktop OAuth client and repeat drive login.",
        response.status()
    );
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
        Ok(serde_json::from_slice(&unseal(
            key,
            &fs::read(path.join("oauth.bin")).context("run jalantol drive login first")?,
            "oauth",
        )?)?)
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
        let saved = Credentials::load(path, &vault(false)?)?;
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
        temp.write_all(&seal(&key, &serde_json::to_vec(&credentials)?, "oauth")?)?;
        temp.as_file().sync_all()?;
        temp.persist(dest)?;
        println!("Drive connected. Start the dashboard with jalantol drive run --help.");
        return Ok(());
    }
}
