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
    /// Held while a folder missing from the cache is looked up and created, so
    /// two upload workers never both create it: Drive allows two folders of
    /// one name, and files split between them.
    creating: Mutex<()>,
    /// Pre-generated file IDs, so most uploads skip the generateIds round trip.
    ids: Mutex<Vec<String>>,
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

/// Seconds a `retry:` error asks the scheduler to wait, from Drive's Retry-After.
pub fn retry_after(reason: &str) -> Option<i64> {
    reason
        .split_once("[after=")
        .and_then(|(_, rest)| rest.split_once(']'))
        .and_then(|(n, _)| n.parse().ok())
}

fn valid(res: Response) -> Result<Response> {
    let status = res.status();
    if status.is_success() {
        return Ok(res);
    }
    let after = res
        .headers()
        .get(header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|n| (1..=86400).contains(n))
        .map(|n| format!(" [after={n}]"))
        .unwrap_or_default();
    let v = res.json::<Value>().unwrap_or(Value::Null);
    let reason = v["error"]["errors"][0]["reason"]
        .as_str()
        .unwrap_or("unknown");
    match status.as_u16() {
        429 | 500..=599 | 408 => bail!("retry: Drive HTTP {status} ({reason}){after}"),
        403 if matches!(
            reason,
            "userRateLimitExceeded" | "rateLimitExceeded" | "backendError"
        ) =>
        {
            bail!("retry: Drive rate limit{after}")
        }
        409 => bail!("Drive HTTP 409 (exists)"),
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
            creating: Mutex::default(),
            ids: Mutex::default(),
        })
    }
    /// A client for a local fake Drive: unit tests, and end-to-end tests of
    /// debug builds. Release builds never contain it.
    #[cfg(any(test, debug_assertions))]
    pub fn fake(base: String) -> Self {
        Self {
            http: auth::http().unwrap(),
            creds: Mutex::new(None),
            token: Mutex::new(("test".into(), Instant::now() + Duration::from_secs(3600))),
            base,
            folders: Mutex::default(),
            creating: Mutex::default(),
            ids: Mutex::default(),
        }
    }
    /// The fake Drive's address, so a documentation fixture can point the CLI
    /// (JALANTOL_TEST_GOOGLE) at the same simulated Drive.
    #[cfg(test)]
    pub fn base(&self) -> &str {
        &self.base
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
    /// A fresh Drive file ID. IDs are fetched 32 at a time and handed out in order.
    pub fn id(&self) -> Result<String> {
        if let Some(id) = self.ids.lock().unwrap().pop() {
            return Ok(id);
        }
        let v = self.json(
            self.http
                .get(self.url("files/generateIds?count=32&space=drive")),
        )?;
        let mut ids = v["ids"]
            .as_array()
            .context("invalid Drive id")?
            .iter()
            .filter_map(|v| v.as_str().filter(|s| valid_id(s)).map(String::from))
            .collect::<Vec<_>>();
        ensure!(!ids.is_empty(), "invalid Drive id");
        ids.reverse();
        let first = ids.pop().unwrap();
        self.ids.lock().unwrap().extend(ids);
        Ok(first)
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
    /// Folders made for `name` in `parent`, oldest first.
    fn tagged(&self, parent: &str, tag: &str) -> Result<Vec<String>> {
        let q = format!(
            "'{parent}' in parents and trashed=false and mimeType='application/vnd.google-apps.folder' and appProperties has {{ key='jt' and value='{tag}' }}"
        );
        let v = self.json(self.http.get(self.url("files")).query(&[
            ("q", &q[..]),
            ("fields", "files(id)"),
            ("spaces", "drive"),
            ("orderBy", "createdTime"),
        ]))?;
        let mut out: Vec<String> = vec![];
        for f in v["files"].as_array().into_iter().flatten() {
            if let Some(id) = f["id"].as_str().filter(|id| valid_id(id))
                && !out.iter().any(|o| o == id)
            {
                out.push(id.to_owned());
            }
        }
        Ok(out)
    }
    pub fn folder(&self, path: &str) -> Result<String> {
        let mut parent = "root".to_string();
        for name in path.split('/') {
            let tag = hex::encode(Sha256::digest(format!("{parent}/{name}")));
            // Never hold the cache lock across a network call.
            if let Some(id) = self.folders.lock().unwrap().get(&tag) {
                parent = id.clone();
                continue;
            }
            let _creating = self.creating.lock().unwrap();
            // Another worker may have made it while this one waited.
            if let Some(id) = self.folders.lock().unwrap().get(&tag) {
                parent = id.clone();
                continue;
            }
            // The oldest copy: where earlier uploads went, if an older agent
            // ever made the folder twice.
            let id = match self.tagged(&parent, &tag)?.into_iter().next() {
                Some(id) => id,
                None => {
                    // Create with a pre-assigned ID: a retry after a lost response
                    // hits 409 for the same folder instead of making a duplicate.
                    let id = self.id()?;
                    let body = json!({"id":id,"name":name,"parents":[parent],"mimeType":"application/vnd.google-apps.folder","appProperties":{"jt":tag}});
                    match self.json(self.http.post(self.url("files")).json(&body)) {
                        Ok(_) => {}
                        Err(e) if e.to_string().contains("409") => {}
                        Err(e) => return Err(e),
                    }
                    // Another program (the desktop app beside the CLI, or a
                    // second device with this name) may have made it at the
                    // same moment: everyone settles on the oldest copy.
                    self.tagged(&parent, &tag)?.into_iter().next().unwrap_or(id)
                }
            };
            ensure!(valid_id(&id), "bad folder id");
            self.folders.lock().unwrap().insert(tag, id.clone());
            parent = id;
        }
        Ok(parent)
    }
    /// Every folder `folder` made for `path`, oldest first, without creating
    /// anything. Usually one; agents before 0.8.4 could make a folder twice
    /// when two uploads started at once, and each copy holds some of the files.
    pub fn find_folders(&self, path: &str) -> Result<Vec<String>> {
        let mut parents = vec!["root".to_string()];
        for name in path.split('/') {
            let mut next: Vec<String> = vec![];
            for parent in &parents {
                // A folder's tag names the parent it was made in.
                let tag = hex::encode(Sha256::digest(format!("{parent}/{name}")));
                for id in self.tagged(parent, &tag)? {
                    if !next.contains(&id) {
                        next.push(id);
                    }
                }
            }
            if next.is_empty() {
                return Ok(vec![]);
            }
            parents = next;
        }
        Ok(parents)
    }
    /// Everything directly inside a folder that is not in the Trash.
    pub fn children(&self, parent: &str) -> Result<Vec<Value>> {
        ensure!(valid_id(parent), "invalid id");
        let q = format!("'{parent}' in parents and trashed=false");
        let mut out = vec![];
        let mut token = String::new();
        loop {
            let mut query = vec![
                ("q", q.clone()),
                (
                    "fields",
                    "nextPageToken,files(id,name,mimeType,size,sha256Checksum,appProperties,createdTime)"
                        .into(),
                ),
                ("spaces", "drive".into()),
                ("pageSize", "1000".into()),
            ];
            if !token.is_empty() {
                query.push(("pageToken", token.clone()));
            }
            let v = self.json(self.http.get(self.url("files")).query(&query))?;
            out.extend(v["files"].as_array().cloned().unwrap_or_default());
            match v["nextPageToken"].as_str() {
                Some(t) if !t.is_empty() && t != token => token = t.to_owned(),
                _ => break,
            }
        }
        Ok(out)
    }
    pub fn create_empty(&self, body: &Value) -> Result<Value> {
        self.json(
            self.http
                .post(self.url("files"))
                .query(&[("fields", FIELDS)])
                .json(body),
        )
    }
    /// Uploads a small object's metadata and bytes in one multipart request.
    /// A 409 means an earlier attempt with this pre-assigned ID already landed.
    pub fn upload_small(&self, body: &Value, bytes: Vec<u8>) -> Result<Value> {
        let id = body["id"].as_str().context("missing file id")?.to_owned();
        let boundary = format!("jalantol-{}", hex::encode(auth::random::<12>()?));
        let mut payload = Vec::with_capacity(bytes.len() + 512);
        payload.extend_from_slice(
            format!("--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n")
                .as_bytes(),
        );
        payload.extend_from_slice(body.to_string().as_bytes());
        payload.extend_from_slice(
            format!("\r\n--{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n")
                .as_bytes(),
        );
        payload.extend_from_slice(&bytes);
        payload.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let res = self.request(
            self.http
                .post(format!("{}/upload/drive/v3/files", self.base))
                .query(&[("uploadType", "multipart"), ("fields", FIELDS)])
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/related; boundary={boundary}"),
                )
                .body(payload),
        )?;
        if res.status() == StatusCode::CONFLICT {
            return self.meta(&id)?.context("retry: Drive copy not visible yet");
        }
        valid(res)?.json().map_err(io_error)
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
    /// Bytes `start..end` of an object of `total` bytes. Each range is a bounded
    /// request, so a stalled link fails within minutes and the caller can retry.
    pub fn download_range(&self, id: &str, start: u64, end: u64, total: u64) -> Result<Response> {
        ensure!(valid_id(id), "invalid id");
        ensure!(start < end && end <= total, "invalid range");
        let mut req = self
            .http
            .get(self.url(&format!("files/{id}?alt=media")))
            .timeout(Duration::from_secs(600));
        if start > 0 || end < total {
            req = req.header(header::RANGE, format!("bytes={start}-{}", end - 1));
        }
        let res = valid(self.request(req)?)?;
        if start > 0 || end < total {
            ensure!(
                res.status() == StatusCode::PARTIAL_CONTENT,
                "retry: Drive ignored the byte range"
            );
        }
        ensure!(
            res.content_length().is_none_or(|n| n == end - start),
            "retry: unexpected download length"
        );
        Ok(res)
    }
}
