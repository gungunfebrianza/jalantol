use super::auth;
use anyhow::{Context, Result, bail, ensure};
use reqwest::{
    StatusCode,
    blocking::{Client, RequestBuilder, Response},
    header,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

pub const FIELDS: &str = "id,size,sha256Checksum,trashed,parents,name,appProperties";
pub enum Ack {
    Offset(u64),
    Complete(Value),
    Expired,
}
pub struct Google {
    http: Client,
    creds: Mutex<Option<auth::Credentials>>,
    token: Mutex<(String, Instant)>,
    base: String,
    folders: Mutex<std::collections::HashMap<String, String>>,
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub fn io_error(e: reqwest::Error) -> anyhow::Error {
    anyhow::anyhow!("retry: {}", e.without_url())
}

fn valid(res: Response) -> Result<Response> {
    let status = res.status();
    if status.is_success() {
        return Ok(res);
    }
    let v = res.json::<Value>().unwrap_or(Value::Null);
    let reason = v["error"]["errors"][0]["reason"]
        .as_str()
        .unwrap_or("unknown");
    match status.as_u16() {
        429 | 500..=599 | 408 => bail!("retry: Drive HTTP {status} ({reason})"),
        403 if matches!(
            reason,
            "userRateLimitExceeded" | "rateLimitExceeded" | "backendError"
        ) =>
        {
            bail!("retry: Drive rate limit")
        }
        401 => bail!("Google authorization expired. Run drive login, then use Reconnect"),
        _ => bail!("Drive HTTP {status} ({reason})"),
    }
}

impl Google {
    pub fn new(creds: auth::Credentials) -> Result<Self> {
        Ok(Self {
            http: auth::http()?,
            creds: Mutex::new(Some(creds)),
            token: Mutex::new((String::new(), Instant::now())),
            base: "https://www.googleapis.com".into(),
            folders: Mutex::default(),
        })
    }
    #[cfg(test)]
    pub fn fake(base: String) -> Self {
        Self {
            http: auth::http().unwrap(),
            creds: Mutex::new(None),
            token: Mutex::new(("test".into(), Instant::now() + Duration::from_secs(3600))),
            base,
            folders: Mutex::default(),
        }
    }
    pub fn reconnect(&self, base: &std::path::Path, vault: &[u8; 32], account: &str) -> Result<()> {
        if self.creds.lock().unwrap().is_none() {
            return Ok(());
        }
        let replacement = Self::new(auth::Credentials::load(base, vault)?)?;
        ensure!(
            replacement.account()?["user"]["permissionId"] == account,
            "Select the original Google account to reconnect"
        );
        let mut token = self.token.lock().unwrap();
        *token = replacement.token.into_inner().unwrap();
        *self.creds.lock().unwrap() = replacement.creds.into_inner().unwrap();
        drop(token);
        self.forget_folders();
        Ok(())
    }
    fn request(&self, req: RequestBuilder) -> Result<Response> {
        let mut cache = self.token.lock().unwrap();
        if Instant::now() >= cache.1 {
            cache.0 = self
                .creds
                .lock()
                .unwrap()
                .as_ref()
                .context("missing account")?
                .refresh()?;
            cache.1 = Instant::now() + Duration::from_secs(3200);
        }
        let req = req.bearer_auth(&cache.0);
        drop(cache);
        let res = req.send().map_err(io_error)?;
        if res.status() == StatusCode::UNAUTHORIZED {
            self.token.lock().unwrap().1 = Instant::now()
        }
        Ok(res)
    }
    fn url(&self, path: &str) -> String {
        format!("{}/drive/v3/{path}", self.base)
    }
    fn json(&self, r: RequestBuilder) -> Result<Value> {
        Ok(valid(self.request(r)?)?.json()?)
    }
    pub fn account(&self) -> Result<Value> {
        self.json(self.http.get(self.url("about")).query(&[(
            "fields",
            "user(permissionId,emailAddress),storageQuota(limit,usage,usageInDrive)",
        )]))
    }
    pub fn cursor(&self) -> Result<String> {
        let v = self.json(self.http.get(self.url("changes/startPageToken")))?;
        Ok(v["startPageToken"]
            .as_str()
            .context("missing Drive cursor")?
            .into())
    }
    pub fn changes(&self, cursor: &str) -> Result<Value> {
        self.json(self.http.get(self.url("changes")).query(&[("pageToken",cursor),("spaces","drive"),("includeRemoved","true"),("pageSize","500"),("fields","nextPageToken,newStartPageToken,changes(fileId,removed,file(id,size,sha256Checksum,trashed,parents,name,mimeType))")]))
    }
    pub fn forget_folders(&self) {
        self.folders.lock().unwrap().clear();
    }
    pub fn id(&self) -> Result<String> {
        let v = self.json(
            self.http
                .get(self.url("files/generateIds?count=1&space=drive")),
        )?;
        Ok(v["ids"][0]
            .as_str()
            .filter(|s| valid_id(s))
            .context("invalid Drive id")?
            .into())
    }
    pub fn meta(&self, id: &str) -> Result<Option<Value>> {
        ensure!(valid_id(id), "invalid id");
        let res = self.request(
            self.http
                .get(self.url(&format!("files/{id}")))
                .query(&[("fields", FIELDS)]),
        )?;
        if res.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let v = valid(res)?.json::<Value>()?;
        Ok(Some(v))
    }
    pub fn folder(&self, path: &str) -> Result<String> {
        let mut cache = self.folders.lock().unwrap();
        let mut parent = "root".to_string();
        for name in path.split('/') {
            let tag = hex::encode(Sha256::digest(format!("{parent}/{name}")));
            if let Some(id) = cache.get(&tag) {
                parent = id.clone();
                continue;
            }
            let q = format!(
                "'{parent}' in parents and trashed=false and mimeType='application/vnd.google-apps.folder' and appProperties has {{ key='jt' and value='{tag}' }}"
            );
            let v = self.json(self.http.get(self.url("files")).query(&[
                ("q", &q[..]),
                ("fields", "files(id)"),
                ("spaces", "drive"),
            ]))?;
            let id = match v["files"][0]["id"].as_str() {
                Some(id) => id.to_string(),
                None => {
                    let v=self.json(self.http.post(self.url("files")).json(&json!({"name":name,"parents":[parent],"mimeType":"application/vnd.google-apps.folder","appProperties":{"jt":tag}})))?;
                    v["id"]
                        .as_str()
                        .context("folder creation failed")?
                        .to_string()
                }
            };
            ensure!(valid_id(&id), "bad folder id");
            cache.insert(tag, id.clone());
            parent = id;
        }
        Ok(parent)
    }
    pub fn create_empty(&self, body: &Value) -> Result<Value> {
        self.json(
            self.http
                .post(self.url("files"))
                .query(&[("fields", FIELDS)])
                .json(body),
        )
    }
    fn check_session(&self, session: &str) -> Result<()> {
        ensure!(
            session.starts_with(&format!("{}/upload/", self.base)),
            "unexpected session origin"
        );
        Ok(())
    }
    pub fn begin(&self, body: &Value, total: u64) -> Result<String> {
        let res = valid(
            self.request(
                self.http
                    .post(format!("{}/upload/drive/v3/files", self.base))
                    .query(&[("uploadType", "resumable"), ("fields", FIELDS)])
                    .header("X-Upload-Content-Length", total)
                    .header("X-Upload-Content-Type", "application/octet-stream")
                    .json(body),
            )?,
        )?;
        let session = res
            .headers()
            .get(header::LOCATION)
            .context("Drive omitted upload URL")?
            .to_str()?;
        self.check_session(session)?;
        Ok(session.to_string())
    }
    pub fn put(&self, session: &str, offset: u64, total: u64, bytes: Vec<u8>) -> Result<Ack> {
        self.check_session(session)?;
        let range = if bytes.is_empty() {
            format!("bytes */{total}")
        } else {
            format!("bytes {offset}-{}/{total}", offset + bytes.len() as u64 - 1)
        };
        let res = self.request(
            self.http
                .put(session)
                .header(header::CONTENT_RANGE, range)
                .header(header::CONTENT_LENGTH, bytes.len())
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(bytes),
        )?;
        match res.status().as_u16() {
            308 => {
                let next = match res.headers().get(header::RANGE) {
                    None => 0,
                    Some(s) => s
                        .to_str()?
                        .strip_prefix("bytes=0-")
                        .context("bad Drive range")?
                        .parse::<u64>()?
                        .checked_add(1)
                        .context("overflow")?,
                };
                ensure!(next <= total, "Drive offset past end");
                Ok(Ack::Offset(next))
            }
            404 | 410 => Ok(Ack::Expired),
            _ => Ok(Ack::Complete(valid(res)?.json().map_err(io_error)?)),
        }
    }
    pub(super) fn move_to_trash(&self, id: &str) -> Result<()> {
        ensure!(valid_id(id), "Bad Drive ID");
        let result = self.json(
            self.http
                .patch(self.url(&format!("files/{id}")))
                .query(&[("fields", "id,trashed")])
                .json(&json!({"trashed":true})),
        )?;
        ensure!(
            result["id"] == id && result["trashed"] == true,
            "Drive did not confirm Trash"
        );
        Ok(())
    }
    pub fn download(&self, id: &str) -> Result<Response> {
        ensure!(valid_id(id), "invalid id");
        valid(
            self.request(
                self.http
                    .get(self.url(&format!("files/{id}?alt=media")))
                    .timeout(Duration::from_secs(24 * 3600)),
            )?,
        )
    }
}
