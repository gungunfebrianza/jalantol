// Integration tests for the Drive agent.
use super::*;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use sha2::{Digest, Sha256};
use std::net::TcpListener;

#[derive(Default)]
struct Store {
    /// Drive objects created. A retry must never raise it a second time.
    id: usize,
    /// Next ID handed out by generateIds.
    next: usize,
    /// Requests that created or uploaded something, by kind.
    calls: BTreeMap<&'static str, usize>,
    files: BTreeMap<String, Vec<u8>>,
    finished: BTreeMap<String, bool>,
    interrupt: bool,
    expired: bool,
    lost: bool,
    corrupt: bool,
    corrupt_download: bool,
    /// The next download breaks off halfway.
    cut: bool,
    tags: BTreeMap<String, Value>,
    trashed: Vec<String>,
    /// Name, parents, kind and creation order of every file and folder.
    meta: BTreeMap<String, Value>,
    created: usize,
    /// Every upload request answers this status and Drive error reason.
    refuse: Option<(StatusCode, &'static str)>,
}
impl Store {
    fn record(&mut self, id: &str, m: &Value) {
        self.created += 1;
        // Fixed times keep tests repeatable; a documentation capture asks for
        // real ones, so `restore-drive --before` can be shown with a real time.
        let at = if std::env::var_os("JALANTOL_FIXTURE_REAL_TIME").is_some() {
            chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
        } else {
            format!("2026-01-01T00:00:00.{:06}Z", self.created)
        };
        self.meta.insert(
            id.to_owned(),
            json!({"name":m["name"],"parents":m["parents"],"mimeType":m["mimeType"],
                "appProperties":m["appProperties"],"createdTime":at}),
        );
    }
    /// Answers a files.list query: a tagged folder lookup or a folder listing.
    fn list(&self, q: &str, by_age: bool) -> Value {
        let parent = q.split('\'').nth(1).unwrap_or_default();
        let tag = q.split("value='").nth(1).and_then(|t| t.split('\'').next());
        let files: Vec<Value> = self
            .meta
            .iter()
            .filter(|(id, m)| {
                m["parents"].as_array().is_some_and(|p| p.iter().any(|x| x == parent))
                    && !self.trashed.contains(id)
                    && tag.is_none_or(|t| m["appProperties"]["jt"] == t)
            })
            .map(|(id, m)| {
                let size = self.files.get(id).map_or(0, |b| b.len());
                json!({"id":id,"name":m["name"],"mimeType":m["mimeType"],"appProperties":m["appProperties"],
                    "createdTime":m["createdTime"],"size":size.to_string(),
                    "sha256Checksum":hex::encode(Sha256::digest(self.files.get(id).map(|b| &b[..]).unwrap_or_default()))})
            })
            .collect();
        let mut files = files;
        // Drive's order is unspecified unless asked: newest first here, so a
        // lookup that forgets to ask for the oldest picks the wrong copy.
        files.sort_by(|a, b| a["createdTime"].as_str().cmp(&b["createdTime"].as_str()));
        if !by_age {
            files.reverse();
        }
        json!({ "files": files })
    }
}
type Data = Arc<Mutex<Store>>;

async fn simulate(
    State(store): State<Data>,
    uri: Uri,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let mut s = store.lock().unwrap();
    let url = uri.path();
    let id = url.rsplit('/').next().unwrap();
    if url == "/drive/v3/about" {
        return Json(account()).into_response();
    }
    if url.ends_with("startPageToken") {
        return Json(json!({"startPageToken":"first"})).into_response();
    }
    if url.ends_with("/changes") {
        return Json(json!({"newStartPageToken":"next","changes":[]})).into_response();
    }
    if url.ends_with("generateIds") {
        let count = uri
            .query()
            .and_then(|q| q.split('&').find_map(|p| p.strip_prefix("count=")))
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(1);
        let ids = (0..count)
            .map(|_| {
                s.next += 1;
                format!("item{}", s.next)
            })
            .collect::<Vec<_>>();
        return Json(json!({ "ids": ids })).into_response();
    }
    if url == "/drive/v3/files" {
        if method == Method::GET {
            let query: Vec<(String, String)> =
                url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
                    .into_owned()
                    .collect();
            let get = |k: &str| query.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
            return Json(s.list(
                get("q").unwrap_or_default(),
                get("orderBy") == Some("createdTime"),
            ))
            .into_response();
        }
        let m: Value = serde_json::from_slice(&body).unwrap();
        let key = m["id"].as_str().unwrap().to_owned();
        if s.files.contains_key(&key) {
            return StatusCode::CONFLICT.into_response();
        }
        // Folders are not backup objects: only files count as created.
        if m["mimeType"] != "application/vnd.google-apps.folder" {
            s.id += 1;
        }
        s.record(&key, &m);
        s.tags.insert(key.clone(), m["appProperties"].clone());
        s.files.insert(key.clone(), vec![]);
        s.finished.insert(key.clone(), true);
        return metadata(&s, &key);
    }
    if let Some((status, reason)) = s.refuse
        && url.starts_with("/upload/")
    {
        return (
            status,
            Json(json!({"error":{"errors":[{"reason":reason}]}})),
        )
            .into_response();
    }
    if url == "/upload/drive/v3/files" && uri.query().is_some_and(|q| q.contains("multipart")) {
        *s.calls.entry("multipart").or_default() += 1;
        if s.expired || s.interrupt {
            s.expired = false;
            s.interrupt = false;
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        let kind = headers["content-type"].to_str().unwrap();
        let boundary = kind.split("boundary=").nth(1).unwrap();
        let open = format!("--{boundary}\r\n");
        let parts = body.to_vec();
        let text_start = |from: usize, pat: &[u8]| {
            parts[from..]
                .windows(pat.len())
                .position(|w| w == pat)
                .map(|i| i + from)
        };
        // Part 1: JSON metadata. Part 2: the bytes, up to the closing boundary.
        let meta_at = text_start(0, b"\r\n\r\n").unwrap() + 4;
        let second = text_start(meta_at, open.as_bytes()).unwrap();
        let m: Value = serde_json::from_slice(&parts[meta_at..second - 2]).unwrap();
        let data_at = text_start(second, b"\r\n\r\n").unwrap() + 4;
        let close = format!("\r\n--{boundary}--");
        let end = text_start(data_at, close.as_bytes()).unwrap();
        let key = m["id"].as_str().unwrap().to_owned();
        if s.finished.contains_key(&key) {
            return StatusCode::CONFLICT.into_response();
        }
        s.id += 1;
        s.record(&key, &m);
        s.tags.insert(key.clone(), m["appProperties"].clone());
        s.files.insert(key.clone(), parts[data_at..end].to_vec());
        s.finished.insert(key.clone(), true);
        if s.lost {
            s.lost = false;
            return StatusCode::BAD_GATEWAY.into_response();
        }
        return metadata(&s, &key);
    }
    if url == "/upload/drive/v3/files" {
        *s.calls.entry("resumable").or_default() += 1;
        let m: Value = serde_json::from_slice(&body).unwrap();
        let key = m["id"].as_str().unwrap().to_owned();
        if !s.files.contains_key(&key) {
            s.id += 1;
            s.record(&key, &m);
        }
        s.tags.insert(key.clone(), m["appProperties"].clone());
        s.files.insert(key.clone(), vec![]);
        return (
            [(
                "location",
                format!(
                    "http://{}/upload/session/{key}",
                    headers["host"].to_str().unwrap()
                ),
            )],
            "",
        )
            .into_response();
    }
    if method == Method::PUT {
        if s.expired {
            s.expired = false;
            return StatusCode::NOT_FOUND.into_response();
        }
        let range = headers["content-range"].to_str().unwrap();
        let total = range
            .split('/')
            .next_back()
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let old = s.files[id].len();
        if !body.is_empty() {
            assert!(range.starts_with(&format!("bytes {old}-")));
            if s.interrupt {
                s.interrupt = false;
                s.files.get_mut(id).unwrap().extend(&body[..body.len() / 2]);
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            s.files.get_mut(id).unwrap().extend(&body);
        }
        let n = s.files[id].len();
        if n < total {
            if n == 0 {
                return StatusCode::PERMANENT_REDIRECT.into_response();
            }
            return (
                StatusCode::PERMANENT_REDIRECT,
                [("range", format!("bytes=0-{}", n - 1))],
                "",
            )
                .into_response();
        }
        s.finished.insert(id.into(), true);
        if s.lost {
            s.lost = false;
            return StatusCode::BAD_GATEWAY.into_response();
        }
        return metadata(&s, id);
    }
    if !s.finished.contains_key(id) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if method == Method::PATCH {
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"trashed":true})
        );
        s.trashed.push(id.into());
        return Json(json!({"id":id,"trashed":true})).into_response();
    }
    if uri.query() == Some("alt=media") {
        *s.calls.entry("download").or_default() += 1;
        if s.corrupt_download {
            return b"wrong".to_vec().into_response();
        }
        if std::mem::take(&mut s.cut) {
            let bytes = &s.files[id];
            let half = Bytes::from(bytes[..bytes.len() / 2].to_vec());
            let (send, parts) = tokio::sync::mpsc::channel(1);
            tokio::spawn(async move {
                let _ = send.send(Ok(half)).await;
                // Late enough for the headers and the first half to arrive.
                tokio::time::sleep(Duration::from_millis(200)).await;
                let _ = send.send(Err(std::io::Error::other("cut"))).await;
            });
            return Response::builder()
                .header("content-length", bytes.len())
                .body(axum::body::Body::from_stream(
                    tokio_stream::wrappers::ReceiverStream::new(parts),
                ))
                .unwrap();
        }
        let bytes = &s.files[id];
        if let Some(range) = headers.get("range") {
            let (a, b) = range.to_str().unwrap()["bytes=".len()..]
                .split_once('-')
                .unwrap();
            let (a, b) = (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap());
            return (
                StatusCode::PARTIAL_CONTENT,
                bytes[a..=b.min(bytes.len() - 1)].to_vec(),
            )
                .into_response();
        }
        return bytes.clone().into_response();
    }
    metadata(&s, id)
}
fn metadata(s: &Store, id: &str) -> Response {
    let bytes = &s.files[id];
    let parents = s
        .meta
        .get(id)
        .map_or(json!(["folder"]), |m| m["parents"].clone());
    Json(json!({"id":id,"appProperties":s.tags.get(id),"parents":parents,"trashed":s.trashed.iter().any(|t| t == id),"size":bytes.len().to_string(),"sha256Checksum":if s.corrupt{"bad".into()}else{hex::encode(Sha256::digest(bytes))}})).into_response()
}
fn account() -> Value {
    json!({"user":{"permissionId":"abc","emailAddress":"drive-test@example.invalid"},"storageQuota":{"limit":"20000000000000","usage":"6420000000000","usageInDrive":"6210000000000"}})
}
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}
fn listener() -> (TcpListener, String) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    (l, url)
}
fn fixture(encrypted: bool) -> (tempfile::TempDir, Arc<Hub>, Data) {
    fixture_with(encrypted, false)
}
fn fixture_with(encrypted: bool, hide_names: bool) -> (tempfile::TempDir, Arc<Hub>, Data) {
    let (l, base) = listener();
    let data = Data::default();
    let state = data.clone();
    std::thread::spawn(move || {
        runtime().block_on(async move {
            axum::serve(
                tokio::net::TcpListener::from_std(l).unwrap(),
                Router::new()
                    .fallback(simulate)
                    .layer(DefaultBodyLimit::disable())
                    .with_state(state),
            )
            .await
            .unwrap()
        })
    });
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    let root = dir.join("source");
    let restore = dir.join("restore");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&restore).unwrap();
    let h = Arc::new(Hub {
        db: Mutex::new(catalog::open(&dir, &[8; 32]).unwrap()),
        readers: catalog::Readers::new(&dir, &[8; 32]),
        google: google::Google::fake(base),
        account: Mutex::new(account()),
        root,
        restore,
        dir,
        device: "studio".into(),
        vault: zeroize::Zeroizing::new([8; 32]),
        backup: Some(zeroize::Zeroizing::new([9; 32])),
        encrypted,
        hide_names,
        peers: BTreeMap::new(),
        coordinator: None,
        pair: None,
        runtime: Default::default(),
        http: auth::http().unwrap(),
        pace: Mutex::new(Instant::now()),
        scanning: Mutex::new(()),
        preview: Mutex::new(None),
    });
    h.init().unwrap();
    (tmp, h, data)
}
fn job(h: &Hub) -> Result<(String, transfer::Job)> {
    let (s, d): (String, String) = h.db().query_row(
        "SELECT state,data FROM jobs ORDER BY id DESC LIMIT 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok((s, serde_json::from_str(&d)?))
}
#[test]
fn resume_after_partial_and_restore() -> Result<()> {
    let (_temp, h, data) = fixture(true);
    let file = vec![0xab; transfer::CHUNK as usize + 129];
    fs::write(h.root.join("dataset.bin"), &file)?;
    fs::write(h.root.join("test.partial"), "still writing")?;
    let v = h.scan("", "archive", "once", false, "")?;
    assert_eq!(v["count"], 1);
    assert_eq!(v["excluded"], 1);
    assert!(job(&h).is_err());
    assert!(h.scan("", "archive", "once", true, "wrong").is_err());
    h.scan("", "archive", "once", true, v["token"].as_str().unwrap())?;
    data.lock().unwrap().interrupt = true;
    h.work()?;
    let (state, j) = job(&h)?;
    assert_eq!(state, "queued");
    assert!(!j.session.contains("http"));
    assert!(h.usage()? > 0);
    h.db()
        .execute("UPDATE jobs SET state='uploading',next=0", [])?;
    h.init()?;
    h.work()?;
    let (state, j) = job(&h)?;
    assert_eq!(state, "done");
    assert_eq!(j.format, transfer::FORMAT);
    // Deterministic frames: the resumed upload was verified without downloading it.
    assert_eq!(data.lock().unwrap().calls.get("download"), None);
    let mut out = Vec::new();
    j.read_back(&h, &mut out)?;
    assert_eq!(out, file);
    // The object is fetched in byte ranges, never as one unbounded request.
    assert!(data.lock().unwrap().calls["download"] >= 1);
    assert_eq!(h.accounting()?["pending"], 0);
    assert_eq!(h.accounting()?["ack"], j.total());
    let v = h.scan("", "archive", "once", false, "")?;
    assert_eq!(v["identical"], 1);
    assert_eq!(data.lock().unwrap().id, 1);
    data.lock().unwrap().files.get_mut(&j.remote).unwrap()[77] ^= 1;
    assert!(j.read_back(&h, std::io::sink()).is_err());
    Ok(())
}
#[test]
fn stale_sessions_and_lost_responses_do_not_duplicate() -> Result<()> {
    let (_dir, h, data) = fixture(false);
    let path = h.root.join("sample.txt");
    fs::write(&path, "first")?;
    h.scan("", "archive", "once", true, "")?;
    data.lock().unwrap().expired = true;
    h.work()?;
    assert_eq!(job(&h)?.0, "queued");
    h.control(1, "resume")?;
    data.lock().unwrap().lost = true;
    h.work()?;
    h.control(1, "resume")?;
    h.work()?;
    assert_eq!(job(&h)?.0, "done");
    assert_eq!(data.lock().unwrap().id, 1);
    fs::write(&path, "second version")?;
    h.scan("", "archive", "once", true, "")?;
    h.work()?;
    assert_eq!(data.lock().unwrap().id, 2);
    h.restore(1, false)?;
    for _ in 0..100 {
        if h.db()
            .query_row("SELECT state FROM jobs WHERE id=1", [], |r| {
                r.get::<_, String>(0)
            })?
            == "done"
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let restored = fs::read_dir(&h.restore)?
        .next()
        .unwrap()?
        .path()
        .join("sample.txt");
    assert_eq!(fs::read_to_string(restored)?, "first");
    assert_eq!(fs::read_to_string(path)?, "second version");
    Ok(())
}
#[test]
fn queue_limits_and_integrity() -> Result<()> {
    let (_dir, h, data) = fixture(false);
    let path = h.root.join("input");
    fs::write(&path, "source")?;
    assert!(h.scan("..", "x", "once", false, "").is_err());
    assert!(h.scan("", "../x", "once", false, "").is_err());
    h.scan("", "studio", "once", true, "")?;
    h.control(1, "pause")?;
    assert!(!h.work()?);
    h.control(1, "resume")?;
    fs::write(&path, "edited")?;
    fs::write(&path, "new version")?;
    h.work()?;
    assert_eq!(job(&h)?.0, "review");
    h.control(1, "cancel")?;
    h.scan("", "studio", "once", true, "")?;
    data.lock().unwrap().corrupt = true;
    // A mismatched Drive copy is trashed and uploaded again, three times at most.
    h.work()?;
    let (state, j) = job(&h)?;
    assert_eq!(
        (state.as_str(), j.quarantined, j.remote.as_str()),
        ("queued", 1, "")
    );
    let first = data.lock().unwrap().trashed.clone();
    assert_eq!(first.len(), 1);
    for _ in 0..3 {
        h.db()
            .execute("UPDATE jobs SET next=0 WHERE state='queued'", [])?;
        h.work()?;
    }
    let (state, j) = job(&h)?;
    assert_eq!((state.as_str(), j.quarantined), ("review", 3));
    assert_eq!(data.lock().unwrap().trashed.len(), 3);
    data.lock().unwrap().corrupt = false;
    let mut p = h.prefs()?;
    p.budget = 1;
    h.set("prefs", &serde_json::to_string(&p)?)?;
    h.db().execute("UPDATE usage SET sent=999999999", [])?;
    assert!(h.reserve(2)?["hold"].is_string());
    assert_eq!(h.usage()?, 999999999);
    Ok(())
}
#[test]
fn transient_errors_give_up_only_while_the_link_works() -> Result<()> {
    let (_dir, h, data) = fixture(false);
    fs::write(h.root.join("sample.txt"), "payload")?;
    h.scan("", "archive", "once", true, "")?;
    let fail = |h: &Hub| -> Result<(String, String, transfer::Job)> {
        data.lock().unwrap().interrupt = true;
        h.db().execute("UPDATE jobs SET next=0", [])?;
        h.work()?;
        let (state, error, d): (String, String, String) =
            h.db()
                .query_row("SELECT state,error,data FROM jobs", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
        Ok((state, error, serde_json::from_str(&d)?))
    };
    let (state, error, j) = fail(&h)?;
    assert_eq!(state, "queued");
    assert!(error.starts_with("retry:"), "{error}");
    assert_eq!(j.retries, 1);
    assert!(now() - j.retry_since < 60);
    // A day of failures while nothing else verified: the link is down, keep trying.
    h.db().execute(
        "UPDATE jobs SET data=json_set(data,'$.retries',23,'$.retry_since',?)",
        [now() - 2 * 86_400],
    )?;
    let (state, _, j) = fail(&h)?;
    assert_eq!((state.as_str(), j.retries), ("queued", 24));
    // Other uploads verify in the meantime: this one is broken, not the link.
    h.runtime
        .last_ok
        .store(now(), std::sync::atomic::Ordering::Relaxed);
    let (state, error, _) = fail(&h)?;
    assert_eq!(state, "review");
    assert!(error.starts_with("Gave up after 25 attempts"), "{error}");
    Ok(())
}
#[test]
fn shutdown_stops_claiming_and_leaves_a_checkpointed_catalog() -> Result<()> {
    let (_dir, h, _data) = fixture(false);
    fs::write(h.root.join("sample.txt"), "payload")?;
    h.scan("", "archive", "once", true, "")?;
    let started = Instant::now();
    h.shutdown();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "nothing was uploading"
    );
    assert!(!h.work()?);
    assert_eq!(job(&h)?.0, "queued");
    let wal = h.dir.join("catalog.jtdb-wal");
    assert!(
        fs::metadata(&wal).map_or(0, |m| m.len()) == 0,
        "WAL not truncated"
    );
    Ok(())
}
#[test]
fn deterministic_frames_are_reproducible_and_authenticated() -> Result<()> {
    let key = [7u8; 32];
    let a = auth::seal_frame(&key, b"same bytes", "jalantol-v1/x/0/10")?;
    assert_eq!(
        a,
        auth::seal_frame(&key, b"same bytes", "jalantol-v1/x/0/10")?
    );
    assert_ne!(
        a,
        auth::seal_frame(&key, b"same bytes", "jalantol-v1/x/1/10")?
    );
    assert_ne!(
        a,
        auth::seal_frame(&key, b"other byte", "jalantol-v1/x/0/10")?
    );
    assert_ne!(
        a,
        auth::seal_frame(&[6u8; 32], b"same bytes", "jalantol-v1/x/0/10")?
    );
    // Same wire format as random-nonce frames: the old decoder opens it.
    assert_eq!(auth::unseal(&key, &a, "jalantol-v1/x/0/10")?, b"same bytes");
    assert!(auth::unseal(&key, &a, "jalantol-v1/x/1/10").is_err());
    Ok(())
}
#[test]
fn legacy_catalog_upgrades_in_place() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(schema::BASE)?;
    let job = |path: &str| {
        json!({"path":path,"dest":"archive","size":1,"hash":"h","encrypted":false,"fingerprint":"",
            "remote":format!("r-{path}"),"parent":"folder","session":"","done":1,"checksum":"c","retries":0,
            "modified":1,"created":1}).to_string()
    };
    for (id, path) in [(1, "a/one"), (2, "a/two"), (3, "b/three")] {
        db.execute(
            "INSERT INTO jobs(id,data,state,finished) VALUES(?,?,'done',1)",
            params![id, job(path)],
        )?;
    }
    db.execute_batch(
        "INSERT INTO snapshots VALUES(1,1,'','archive'),(2,2,'','archive');
         INSERT INTO members VALUES(1,1),(1,2),(1,3),(2,1),(2,2);
         INSERT INTO pinned VALUES('r-a/one');",
    )?;
    schema::migrate(&db)?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    assert_eq!(version, schema::VERSION);
    let count = |snap: i64| -> Result<i64> {
        Ok(
            db.query_row("SELECT count(*) FROM members WHERE snap=?", [snap], |r| {
                r.get(0)
            })?,
        )
    };
    assert_eq!((count(1)?, count(2)?), (3, 2));
    // Directory "a/" is identical in both snapshots, so its member set is stored once.
    let sets: i64 = db.query_row("SELECT count(*) FROM member_sets", [], |r| r.get(0))?;
    assert_eq!(sets, 2);
    let roots: Vec<Option<String>> = db
        .prepare("SELECT root FROM snapshots ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    assert!(
        roots
            .iter()
            .all(|r| r.as_ref().is_some_and(|r| r.len() == 64))
    );
    assert_ne!(roots[0], roots[1]);
    // Generated columns, the pin lease tag and the history index exist.
    let path: String = db.query_row("SELECT j_path FROM jobs WHERE id=3", [], |r| r.get(0))?;
    assert_eq!(path, "b/three");
    let kit: String = db.query_row("SELECT kit FROM pinned", [], |r| r.get(0))?;
    assert_eq!(kit, "legacy");
    // Migrating again is a no-op, and a newer catalog is refused.
    schema::migrate(&db)?;
    assert_eq!(count(1)?, 3);
    db.execute_batch(&format!("PRAGMA user_version={}", schema::VERSION + 1))?;
    assert!(schema::migrate(&db).is_err());
    Ok(())
}
#[test]
fn unchanged_directories_share_membership() -> Result<()> {
    let (_dir, h, _) = fixture(false);
    fs::create_dir_all(h.root.join("a"))?;
    fs::create_dir_all(h.root.join("b"))?;
    fs::write(h.root.join("a/one.txt"), "one")?;
    fs::write(h.root.join("a/two.txt"), "two")?;
    fs::write(h.root.join("b/three.txt"), "three")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    fs::write(h.root.join("b/three.txt"), "three, edited")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    let db = h.db();
    let snaps: Vec<i64> = db
        .prepare("SELECT id FROM snapshots ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    assert_eq!(snaps.len(), 2);
    let count = |snap: i64| -> Result<i64> {
        Ok(
            db.query_row("SELECT count(*) FROM members WHERE snap=?", [snap], |r| {
                r.get(0)
            })?,
        )
    };
    assert_eq!((count(snaps[0])?, count(snaps[1])?), (3, 3));
    let sets: i64 = db.query_row("SELECT count(*) FROM member_sets", [], |r| r.get(0))?;
    assert_eq!(sets, 3, "a/ shared, b/ stored twice");
    let ready: i64 = db.query_row("SELECT count(*) FROM ready_snapshots", [], |r| r.get(0))?;
    assert_eq!(ready, 2);
    // A root can be recomputed from the member list alone (as a recovery kit does).
    for snap in &snaps {
        let root: String = db.query_row("SELECT root FROM snapshots WHERE id=?", [snap], |r| {
            r.get(0)
        })?;
        let list: Vec<(i64, String)> = db
            .prepare("SELECT job,j_path FROM members JOIN jobs ON jobs.id=job WHERE snap=?")?
            .query_map([snap], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(
            members::root_of(list.iter().map(|(j, p)| (*j, p.as_str()))),
            root
        );
    }
    // The full catalog check notices a set that lost a member.
    members::verify(&db)?;
    catalog::integrity(&db, true)?;
    db.execute(
        "DELETE FROM member_items WHERE job=(SELECT max(job) FROM member_items)",
        [],
    )?;
    let damaged = catalog::integrity(&db, true).unwrap_err().to_string();
    assert!(damaged.contains("does not match its digest"), "{damaged}");
    Ok(())
}
#[test]
fn read_back_checks_or_backfills_the_drive_checksum() -> Result<()> {
    let (_dir, h, _) = fixture(false);
    fs::write(h.root.join("one.txt"), "one")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    let id: i64 = h
        .db()
        .query_row("SELECT id FROM jobs WHERE j_path='one.txt'", [], |r| {
            r.get(0)
        })?;
    let stored = h.version(id)?;
    assert_eq!(stored.checksum.len(), 64);
    h.read_back_matches(id, &stored, &stored.checksum)?;
    let other = "0".repeat(64);
    assert!(h.read_back_matches(id, &stored, &other).is_err());
    // A version from a release that stored no checksum gets the proven one.
    h.db().execute(
        "UPDATE jobs SET data=json_set(data,'$.checksum','') WHERE id=?",
        [id],
    )?;
    let old = h.version(id)?;
    h.read_back_matches(id, &old, &stored.checksum)?;
    assert_eq!(h.version(id)?.checksum, stored.checksum);
    Ok(())
}
#[test]
fn interrupted_archive_is_reconciled_at_startup() -> Result<()> {
    let (_dir, h, _) = fixture(false);
    fs::write(h.root.join("kept.txt"), "kept")?;
    fs::write(h.root.join("gone.txt"), "gone")?;
    fs::write(h.root.join("edited.txt"), "edited")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    let id = |path: &str| -> Result<i64> {
        Ok(h.db()
            .query_row("SELECT id FROM jobs WHERE j_path=?", [path], |r| r.get(0))?)
    };
    for path in ["kept.txt", "gone.txt", "edited.txt"] {
        let job = id(path)?;
        let j = h.version(job)?;
        h.db().execute(
            "INSERT INTO archiving VALUES(?,?,?,?,?)",
            params![job, j.path, j.size as i64, j.modified as i64, now()],
        )?;
    }
    // Crash after the move of gone.txt but before the catalog recorded it.
    fs::remove_file(h.root.join("gone.txt"))?;
    // A row whose path can never resolve is dropped, not retried forever.
    h.db().execute(
        "INSERT INTO archiving VALUES(?,?,?,?,?)",
        params![999_999, "../outside.txt", 1, 1, now()],
    )?;
    // Edited before the restart: still on disk, so it was not moved.
    fs::write(h.root.join("edited.txt"), "edited again, and longer")?;
    h.init()?;
    let archived = |path: &str| -> Result<bool> {
        let job = id(path)?;
        Ok(h.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM archived WHERE job=?)",
            [job],
            |r| r.get(0),
        )?)
    };
    assert!(archived("gone.txt")?);
    assert!(!archived("kept.txt")?);
    assert!(!archived("edited.txt")?);
    assert!(h.root.join("kept.txt").exists());
    let left: i64 = h
        .db()
        .query_row("SELECT count(*) FROM archiving", [], |r| r.get(0))?;
    assert_eq!(left, 0);
    Ok(())
}
#[test]
fn secrets_never_reach_helper_processes() {
    for name in [
        "JALANTOL_BACKUP_KEY",
        "JALANTOL_VAULT_KEY",
        "JALANTOL_RECOVERY_KEY",
        "JALANTOL_PAIR_KEY_STUDIO",
    ] {
        assert!(auth::secret_name(name), "{name}");
    }
    assert!(!auth::secret_name("JALANTOL_HOME"));
    assert!(!auth::secret_name("PATH"));
}
/// One backed-up file and a verified copy of the catalog, then a second file
/// that only the catalog itself knows.
fn with_copy() -> Result<(tempfile::TempDir, Arc<Hub>, Data)> {
    let (tmp, h, data) = fixture(false);
    for (name, copy) in [("one.txt", true), ("two.txt", false)] {
        fs::write(h.root.join(name), name)?;
        h.scan("", "archive", "once", true, "")?;
        while h.work()? {}
        if copy {
            assert!(h.backup_catalog()?.is_some());
        }
    }
    Ok((tmp, h, data))
}
fn files_named(dir: &std::path::Path, start: &str) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(start))
        .collect();
    all.sort();
    all
}
#[test]
fn a_damaged_catalog_stays_reported_until_a_full_check_passes() -> Result<()> {
    let (_tmp, h, _data) = with_copy()?;
    h.check_catalog(true)?;
    h.db().execute_batch(
        "CREATE TEMP TABLE lost AS SELECT * FROM member_items WHERE job=(SELECT max(job) FROM member_items);
         DELETE FROM main.member_items WHERE job=(SELECT max(job) FROM temp.lost);",
    )?;
    assert!(h.check_catalog(true).is_err());
    // A Drive check that works, and a quick check, know nothing about it.
    h.reconcile()?;
    h.check_catalog(false)?;
    assert_eq!(h.config("health")?.as_deref(), Some(""));
    let (text, todo) = status::status(&h.dir, &h.vault, "studio")?;
    assert_eq!(todo, 1, "{text}");
    assert!(text.contains("Catalog damaged: "), "{text}");
    assert!(
        text.contains("jalantol drive restore-catalog --device studio"),
        "{text}"
    );
    let (report, _) = status::status_with(&h.dir, &h.vault, "studio", None, None, true)?;
    let report: Value = serde_json::from_str(&report)?;
    assert!(report["catalog_damage"].is_string(), "{report}");
    assert_eq!(report["needs_attention"], true);
    for health in [
        &h.tray_summary()?["info"]["health"],
        &h.insights()?["health"],
    ] {
        let health = health.as_str().unwrap_or_default();
        assert!(health.starts_with("Catalog damaged: "), "{health}");
    }
    assert!(h.require_integrity().is_err());
    h.db()
        .execute_batch("INSERT INTO main.member_items SELECT * FROM temp.lost;")?;
    h.check_catalog(true)?;
    assert!(status::Attention::read(&h.db())?.damage.is_none());
    h.require_integrity()
}
#[test]
fn a_damaged_catalog_is_replaced_by_its_newest_good_copy() -> Result<()> {
    let (_tmp, h, _data) = with_copy()?;
    let (dir, vault) = (h.dir.clone(), *h.vault);
    let run = |copy, apply| reliability::restore_catalog_cli(&dir, &vault, "studio", copy, apply);
    let fails = |copy| run(copy, true).unwrap_err().to_string();
    drop(h);
    // A running agent holds the lock; looking is still fine.
    {
        let agent = fs::File::create(dir.join("agent.lock"))?;
        agent.try_lock()?;
        assert!(fails(None).contains("stop the running Drive agent"));
        let list = run(None, false)?;
        assert!(
            list.contains("0: passed the full check, 1 snapshot(s)"),
            "{list}"
        );
        assert!(list.contains("1: none yet"), "{list}");
    }
    // A catalog that is fine is not replaced by an older one unasked.
    assert!(fails(None).contains("passes its full check"));
    assert!(fails(Some(2)).contains("copy 2 cannot be used"));
    assert!(files_named(&dir, "catalog.damaged-").is_empty());
    // Damage in the middle of the file, and a log left from before a crash.
    let cat = dir.join("catalog.jtdb");
    let mut bytes = fs::read(&cat)?;
    let half = bytes.len() / 2;
    bytes[half..half + 8192].fill(0xA5);
    fs::write(&cat, &bytes)?;
    fs::write(dir.join("catalog.jtdb-wal"), b"old log")?;
    // A damaged copy is never chosen, even when it is the only newer one.
    fs::write(dir.join("catalog.bak-1.jtdb"), b"not a catalog")?;
    assert!(fails(Some(1)).contains("copy 1 cannot be used"));
    assert_eq!(fs::read(&cat)?, bytes, "a refusal changes nothing");
    let said = run(None, true)?;
    assert!(said.contains("Put catalog copy 0 of studio back"), "{said}");
    let kept = files_named(&dir, "catalog.damaged-");
    assert!(kept.iter().any(|n| n.ends_with(".jtdb-wal")), "{kept:?}");
    let old = kept.iter().find(|n| n.ends_with(".jtdb")).context("none")?;
    assert_eq!(fs::read(dir.join(old))?, bytes);
    assert!(!dir.join("catalog.jtdb-wal").exists());
    assert!(files_named(&dir, ".jalantol-").is_empty());
    // The first backup is there, the one made after the copy is not.
    let db = catalog::open(&dir, &vault)?;
    catalog::integrity(&db, true)?;
    let names = db
        .prepare("SELECT j_path FROM jobs WHERE state='done'")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(names, ["one.txt"]);
    Ok(())
}
#[test]
fn a_restored_catalog_uploads_what_it_misses_again() -> Result<()> {
    let (_tmp, mut h, data) = with_copy()?;
    let before = data.lock().unwrap().files.len();
    let (dir, vault) = (h.dir.clone(), *h.vault);
    // Close the catalog, put the copy back, and go on with the same Drive.
    {
        let hub = Arc::get_mut(&mut h).context("hub in use")?;
        hub.readers.clear();
        *hub.db.get_mut().unwrap() = Connection::open_in_memory()?;
    }
    fs::remove_file(dir.join("catalog.jtdb"))?;
    reliability::restore_catalog_cli(&dir, &vault, "studio", None, true)?;
    {
        let hub = Arc::get_mut(&mut h).context("hub in use")?;
        *hub.db.get_mut().unwrap() = catalog::open(&dir, &vault)?;
    }
    h.init()?;
    h.check_catalog(true)?;
    h.require_integrity()?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    assert_eq!(data.lock().unwrap().files.len(), before + 1);
    let newest: i64 = h
        .db()
        .query_row("SELECT max(id) FROM ready_snapshots", [], |r| r.get(0))?;
    let snapshot = h.snapshot_manifest(newest, 0)?;
    assert!(snapshot.to_string().contains("two.txt"), "{snapshot}");
    Ok(())
}
#[test]
fn compacting_waits_for_the_agent_and_keeps_the_catalog() -> Result<()> {
    let (_tmp, h, _data) = with_copy()?;
    let (dir, vault) = (h.dir.clone(), *h.vault);
    drop(h);
    let agent = fs::File::create(dir.join("agent.lock"))?;
    agent.try_lock()?;
    let refused = reliability::vacuum_cli(&dir, &vault, "studio").unwrap_err();
    assert!(refused.to_string().contains("stop the running Drive agent"));
    drop(agent);
    let said = reliability::vacuum_cli(&dir, &vault, "studio")?;
    assert!(said.contains("Vacuumed studio catalog"), "{said}");
    let db = catalog::open(&dir, &vault)?;
    catalog::integrity(&db, true)?;
    let n: i64 = db.query_row("SELECT count(*) FROM ready_snapshots", [], |r| r.get(0))?;
    assert_eq!(n, 2);
    Ok(())
}
#[test]
fn retention_from_the_command_line_trashes_only_old_unused_objects() -> Result<()> {
    let (_tmp, h, data) = fixture(false);
    let p = Prefs {
        keep_versions: 1,
        ..Default::default()
    };
    h.set("prefs", &serde_json::to_string(&p)?)?;
    for text in ["old", "new"] {
        fs::write(h.root.join("notes.txt"), text)?;
        h.scan("", "archive", "once", true, "")?;
        while h.work()? {}
    }
    h.db().execute("UPDATE snapshots SET at=1700000000", [])?;
    let old = h.version(1)?.remote;
    let run = |apply, google| -> Result<Value> {
        let out =
            reliability::retention_cli(&h.dir, &h.vault, "studio", apply, true, google, true)?;
        Ok(serde_json::from_str(&out)?)
    };
    assert!(run(false, None).is_err(), "needs the Google sign-in");
    // Pruned now, but an object stays for a day after nothing uses it.
    assert_eq!(run(true, Some(&h.google))?["trashed"], 0);
    assert!(data.lock().unwrap().trashed.is_empty());
    h.db().execute("UPDATE retired SET at=0", [])?;
    // A preview names it and moves nothing.
    let preview = run(false, Some(&h.google))?;
    assert_eq!(preview["trash_objects"][0]["remote"], old, "{preview}");
    assert!(data.lock().unwrap().trashed.is_empty());
    // One a recovery kit still needs stays.
    h.db()
        .execute("INSERT INTO pinned(remote) VALUES(?)", [&old])?;
    assert_eq!(run(true, Some(&h.google))?["trashed"], 0);
    h.db().execute("DELETE FROM pinned", [])?;
    assert_eq!(run(true, Some(&h.google))?["trashed"], 1);
    assert_eq!(data.lock().unwrap().trashed, vec![old]);
    Ok(())
}
#[test]
fn catalog_checks_gate_destructive_work_and_backups_verify() -> Result<()> {
    let (_dir, h, _) = fixture(false);
    fs::write(h.root.join("one.txt"), "one")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    h.require_integrity()?;
    h.set("integrity", &json!({"ok":false}).to_string())?;
    assert!(h.require_integrity().is_err());
    h.check_catalog(true)?;
    h.require_integrity()?;
    // A quick check (as at startup) does not clear a failed full check.
    h.set("integrity_full", &json!({"ok":false}).to_string())?;
    h.check_catalog(false)?;
    assert!(h.require_integrity().is_err());
    h.check_catalog(true)?;
    h.require_integrity()?;
    // A catalog with no full result on record (upgraded) runs one first.
    h.db()
        .execute("DELETE FROM meta WHERE k='integrity_full'", [])?;
    // While another full check runs (the startup one), the answer is pending.
    let running = |on: bool| {
        h.runtime
            .full_check
            .store(on, std::sync::atomic::Ordering::Release)
    };
    running(true);
    let pending = h.require_integrity().unwrap_err().to_string();
    assert!(pending.contains("pending"), "{pending}");
    running(false);
    h.require_integrity()?;
    assert!(h.config("integrity_full")?.is_some());
    let file = h.backup_catalog()?.expect("first backup");
    let copy = catalog::sealed_db(&file, &h.vault)?;
    let n: i64 = copy.query_row("SELECT count(*) FROM jobs", [], |r| r.get(0))?;
    assert_eq!(n, 1);
    // Nothing new since: no second copy within the hour.
    assert!(h.backup_catalog()?.is_none());
    Ok(())
}
#[test]
fn baper_watch_only_confirms_a_complete_verified_snapshot() -> Result<()> {
    let (_dir, h, _) = fixture(true);
    let channel = "Baper-0123456789abcdef01234567-0123456789abcdef";
    let root = h.root.join(channel);
    fs::create_dir_all(root.join("objects/ab"))?;
    fs::write(root.join("point.bapsnap"), b"point")?;
    fs::write(root.join("objects/ab/block.bin"), b"block")?;
    let plan = h.scan(channel, "backups", "watch", false, "")?;
    h.scan(
        channel,
        "backups",
        "watch",
        true,
        plan["token"].as_str().unwrap(),
    )?;
    let receipt = || -> Result<Value> {
        h.baper_receipts()?;
        Ok(serde_json::from_slice(&fs::read(
            h.dir.join("baper").join(format!("{channel}.json")),
        )?)?)
    };
    assert!(h.work()?);
    assert_eq!(receipt()?["finished"], 0);
    assert!(h.work()?);
    let proof = receipt()?;
    assert_eq!(
        proof["files"]["objects/ab/block.bin"],
        hex::encode(Sha256::digest(b"block"))
    );
    assert_eq!(
        proof["files"]["point.bapsnap"],
        hex::encode(Sha256::digest(b"point"))
    );
    h.db()
        .execute("INSERT INTO invalid SELECT min(id),'missing' FROM jobs", [])?;
    assert_eq!(receipt()?["finished"], 0);
    // Restart only exhausted, old transient errors on an active Baper watch.
    h.db().execute(
        "UPDATE jobs SET state='review',error='retry: timeout',next=?,hold=1",
        [now() - 3700],
    )?;
    receipt()?;
    assert_eq!(job(&h)?.0, "review");
    h.db()
        .execute("UPDATE jobs SET hold=0,error='checksum mismatch'", [])?;
    receipt()?;
    assert_eq!(job(&h)?.0, "review");
    h.db()
        .execute("UPDATE jobs SET error='Gave up after 25 attempts over 30 hours while other uploads verified. Last error: retry: timeout'", [])?;
    receipt()?;
    assert_eq!(job(&h)?.0, "queued");
    Ok(())
}
#[test]
fn empty_file_and_watch() -> Result<()> {
    let (_dir, h, _data) = fixture(false);
    fs::write(h.root.join("empty"), "")?;
    let plan = h.scan("", "photos", "watch", false, "")?;
    h.scan("", "photos", "watch", true, plan["token"].as_str().unwrap())?;
    h.work()?;
    assert_eq!(job(&h)?.0, "done");
    let n: i64 = h
        .db()
        .query_row("SELECT count(*) FROM schedules", [], |r| r.get(0))?;
    assert_eq!(n, 1);
    Ok(())
}
#[test]
fn paired_agent_uses_shared_budget_and_keeps_files_local() -> Result<()> {
    let (_source, mut satellite, data) = fixture(false);
    let (_other, mut coordinator, other_data) = fixture(false);
    let (l1, url1) = listener();
    let (l2, url2) = listener();
    let key = "a".repeat(64);
    let a = Arc::get_mut(&mut satellite).unwrap();
    a.coordinator = Some(url1.clone());
    a.pair = Some(key.clone().into());
    let c = Arc::get_mut(&mut coordinator).unwrap();
    c.device = "master".into();
    c.peers.insert("studio".into(), url2.clone());
    c.runtime.keys.insert("studio".into(), key.into());
    let local = coordinator.clone();
    let agent = satellite.clone();
    let rt = runtime();
    let _coordinator = rt.spawn(web::serve(l1, "owner".into(), local));
    let _satellite = rt.spawn(web::serve(l2, "other".into(), agent));
    fs::write(satellite.root.join("run.txt"), "abc")?;
    let url = format!("{url1}/api");
    let call = |v: &Value| -> Result<Value> {
        Ok(coordinator
            .http
            .post(&url)
            .bearer_auth("owner")
            .json(v)
            .send()?
            .json()?)
    };
    assert_eq!(
        coordinator
            .http
            .post(&url)
            .bearer_auth("share")
            .json(&json!({"op":"overview"}))
            .send()?
            .status(),
        401
    );
    let mut v =
        json!({"op":"preview","device":"studio","source":"","rule":"once","dest":"training"});
    let plan = call(&v)?;
    assert_eq!(plan["count"], 1, "{plan}");
    v["op"] = json!("queue");
    v["token"] = plan["token"].clone();
    assert_eq!(call(&v)?["queued"], true);
    satellite.work()?;
    assert_eq!(coordinator.usage()?, 3);
    assert_eq!(satellite.usage()?, 0);
    assert_eq!(data.lock().unwrap().id, 1);
    assert_eq!(other_data.lock().unwrap().id, 0);
    let snapshot = call(&json!({"op":"status","device":"studio"}))?;
    assert_eq!(snapshot["history"][0]["path"], "run.txt");
    assert_eq!(snapshot["folders"][0]["bytes"], 3);
    assert!(snapshot["history"][0].get("session").is_none());
    // Both fake endpoints represent the same account for a cross-device restore.
    other_data.lock().unwrap().files = data.lock().unwrap().files.clone();
    other_data.lock().unwrap().finished = data.lock().unwrap().finished.clone();
    other_data.lock().unwrap().meta = data.lock().unwrap().meta.clone();
    let result = call(
        &json!({"op":"restore_group","device":"studio","target":"master","id":1,"folder":true}),
    )?;
    let path = coordinator
        .restore
        .join(result["run"].as_str().context("missing run")?)
        .join("run.txt");
    for _ in 0..200 {
        if path.is_file() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::read(path)?, b"abc");
    // Non-participating devices do not share their content index.
    let enabled = serde_json::to_string(&Prefs {
        dedup: true,
        ..Default::default()
    })?;
    coordinator.set("prefs", &enabled)?;
    fs::write(coordinator.root.join("other.txt"), "abc")?;
    assert_eq!(
        coordinator.scan("", "archive", "once", false, "")?["reused"],
        0
    );
    satellite.set("prefs", &enabled)?;
    let plan = coordinator.scan("", "archive", "once", false, "")?;
    assert_eq!(plan["reused"], 1, "{plan}");
    coordinator.scan("", "archive", "once", true, plan["token"].as_str().unwrap())?;
    coordinator.work()?;
    let shared = satellite.version(1)?.remote;
    assert_eq!(coordinator.version(1)?.remote, shared);
    // The owner keeps a shared object while the other device's backups use it:
    // that device asks again every day, before the 30 days are over.
    let held = || -> Result<i64> {
        Ok(satellite.db().query_row(
            "SELECT count(*) FROM live_pins WHERE remote=?",
            [&shared],
            |r| r.get(0),
        )?)
    };
    assert_eq!(held()?, 1);
    satellite
        .db()
        .execute("UPDATE pinned SET expires=1 WHERE remote=?", [&shared])?;
    assert_eq!(held()?, 0);
    coordinator.renew_pins()?;
    assert_eq!(held()?, 1);
    assert_eq!(other_data.lock().unwrap().id, 0);
    assert_eq!(coordinator.usage()?, 3);
    assert!(call(&json!({"op":"receive","device":"master","job":{}}))?["error"].is_string());
    call(&json!({"op":"revoke","device":"studio"}))?;
    assert!(call(&json!({"op":"status","device":"studio"}))?["error"].is_string());
    assert!(
        satellite
            .call(&url1, &json!({"op":"reserve","bytes":10}))
            .is_err()
    );
    Ok(())
}

#[test]
fn a_copy_another_device_uses_survives_cleanup_on_its_owner() -> Result<()> {
    // Two satellites that know only the coordinator: `spark` reuses a file of `mac`.
    let (_a, mut owner, data) = fixture(false);
    let (_b, mut borrower, theirs) = fixture(false);
    let (_c, mut coordinator, _) = fixture(false);
    let (l1, url1) = listener();
    let (l2, url2) = listener();
    let (l3, url3) = listener();
    let prefs = serde_json::to_string(&Prefs {
        dedup: true,
        keep_versions: 1,
        ..Default::default()
    })?;
    let c = Arc::get_mut(&mut coordinator).unwrap();
    c.device = "pc".into();
    for (hub, name, url, key) in [
        (&mut owner, "mac", &url2, "a"),
        (&mut borrower, "spark", &url3, "b"),
    ] {
        let s = Arc::get_mut(hub).unwrap();
        s.device = name.into();
        s.coordinator = Some(url1.clone());
        s.pair = Some(key.repeat(64).into());
        s.set("prefs", &prefs)?;
        c.peers.insert(name.into(), url.clone());
        c.runtime.keys.insert(name.into(), key.repeat(64).into());
    }
    c.set("prefs", &prefs)?;
    let rt = runtime();
    for (l, hub) in [(l1, &coordinator), (l2, &owner), (l3, &borrower)] {
        rt.spawn(web::serve(l, "owner".into(), hub.clone()));
    }
    fs::write(owner.root.join("model.bin"), "abc")?;
    owner.scan("", "archive", "once", true, "")?;
    while owner.work()? {}
    let shared = owner.version(1)?.remote;
    // Both simulators stand for the same Drive account.
    {
        let (from, mut to) = (data.lock().unwrap(), theirs.lock().unwrap());
        to.files = from.files.clone();
        to.finished = from.finished.clone();
        to.meta = from.meta.clone();
        to.tags = from.tags.clone();
        to.next = 100;
    }
    fs::write(borrower.root.join("copy.bin"), "abc")?;
    borrower.scan("", "archive", "once", true, "")?;
    while borrower.work()? {}
    assert_eq!(borrower.version(1)?.remote, shared);
    let held = || -> Result<bool> {
        Ok(owner.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM live_pins WHERE remote=?)",
            [&shared],
            |r| r.get(0),
        )?)
    };
    assert!(held()?);
    // Recovery kits come and go without ending what the other device asked for.
    for _ in 0..2 {
        owner.kit(&[3; 32])?;
    }
    fs::write(owner.root.join("model.bin"), "newer")?;
    owner.scan("", "archive", "once", true, "")?;
    while owner.work()? {}
    owner
        .db()
        .execute("UPDATE jobs SET state='review' WHERE j_remote=?", [&shared])?;
    for _ in 0..2 {
        owner.kit(&[3; 32])?;
    }
    owner
        .db()
        .execute("UPDATE jobs SET state='done' WHERE j_remote=?", [&shared])?;
    assert!(held()?, "a newer kit ended the other device's claim");
    // The claim ran out, and the owner pruned its own history meanwhile.
    owner.db().execute("DELETE FROM pinned", [])?;
    owner
        .db()
        .execute("UPDATE snapshots SET at=1700000000", [])?;
    let clean = || -> Result<Value> {
        Ok(serde_json::from_str(&reliability::retention_cli(
            &owner.dir,
            &owner.vault,
            "mac",
            true,
            true,
            Some(&owner.google),
            true,
        )?)?)
    };
    assert_eq!(clean()?["versions"][0]["path"], "model.bin");
    owner.db().execute("UPDATE retired SET at=0", [])?;
    // The daily request reaches the owner through the coordinator, in time.
    borrower.renew_pins()?;
    assert!(held()?);
    assert_eq!(clean()?["trashed"], 0);
    assert!(data.lock().unwrap().trashed.is_empty());
    // Without it the object would have gone.
    owner.db().execute("DELETE FROM pinned", [])?;
    assert_eq!(clean()?["trashed"], 1);
    assert_eq!(data.lock().unwrap().trashed, vec![shared]);
    Ok(())
}

#[test]
fn only_automatic_kits_of_this_device_are_rotated() -> Result<()> {
    let (_tmp, h, _) = fixture(false);
    fs::write(h.root.join("a.txt"), "one")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    let key = [3u8; 32];
    let mine = h.kit(&key)?;
    let others = [
        "jalantol-studio-2-2026-01-01-000000-auto.jtkit",
        "jalantol-studio-backup-2026-01-01-000000-auto.jtkit",
        "jalantol-studio-2026-01-01-000000.jtkit",
        "jalantol-studio-before-the-move.jtkit",
    ];
    for name in others {
        fs::write(h.restore.join(name), "kept")?;
    }
    let mut made = vec![];
    for _ in 0..4 {
        made.push(h.kit_automatic(&key)?);
    }
    assert!(mine.is_file());
    for name in others {
        assert!(h.restore.join(name).is_file(), "{name}");
    }
    let left = files_named(&h.restore, "jalantol-studio-20")
        .into_iter()
        .filter(|n| n.ends_with("-auto.jtkit"))
        .count();
    assert_eq!(left, 2);
    assert!(made[3].is_file());
    Ok(())
}

#[test]
fn the_agent_waits_for_the_network_but_not_for_a_sign_in() -> Result<()> {
    // An address where nothing listens until later.
    let (l, url) = listener();
    let at = l.local_addr()?;
    drop(l);
    let answer = |status: StatusCode| {
        let l = TcpListener::bind(at).unwrap();
        l.set_nonblocking(true).unwrap();
        let rt = runtime();
        rt.spawn(async move {
            let app = Router::new().fallback(move || async move { (status, Json(account())) });
            axum::serve(tokio::net::TcpListener::from_std(l).unwrap(), app)
                .await
                .unwrap()
        });
        rt
    };
    let google = google::Google::fake(url.clone());
    let waiting = std::thread::spawn(move || wait_for_account(&google, Duration::from_millis(100)));
    std::thread::sleep(Duration::from_millis(500));
    assert!(!waiting.is_finished());
    let online = answer(StatusCode::OK);
    assert_eq!(waiting.join().unwrap()?["user"]["permissionId"], "abc");
    drop(online);
    let _refused = answer(StatusCode::FORBIDDEN);
    assert!(wait_for_account(&google::Google::fake(url), Duration::ZERO).is_err());
    Ok(())
}

#[test]
fn housekeeping_gives_freed_catalog_pages_back() -> Result<()> {
    let (_tmp, h, _) = fixture(false);
    let free = || -> Result<i64> {
        Ok(h.db()
            .query_row("PRAGMA freelist_count", [], |r| r.get(0))?)
    };
    h.db().execute_batch(
        "CREATE TABLE filler(x); WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<100)
         INSERT INTO filler SELECT randomblob(8000) FROM n; DROP TABLE filler;",
    )?;
    let before = free()?;
    assert!(before > 100, "{before}");
    h.collect(&Prefs::default())?;
    assert!(free()? <= before - 100, "{before} to {}", free()?);
    Ok(())
}

/// Saves as many editors do: a new file moved over the old one.
fn replace(path: &std::path::Path, text: &str) -> Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)?;
    Ok(())
}

#[test]
fn a_replaced_file_can_be_repaired_and_uploaded_again() -> Result<()> {
    let (_tmp, h, data) = fixture(false);
    let path = h.root.join("letter.txt");
    fs::write(&path, "hello")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    let old = h.version(1)?.remote;
    data.lock().unwrap().corrupt_download = true;
    assert_eq!(h.scrub(4)?["bad"], 1);
    data.lock().unwrap().corrupt_download = false;
    replace(&path, "hello")?;
    assert_eq!(h.repair()?["queued"], 1);
    while h.work()? {}
    assert_ne!(h.version(1)?.remote, old);
    replace(&path, "changed")?;
    h.on_device(&json!({"op":"new_version","id":1}))?;
    while h.work()? {}
    let (state, j) = job(&h)?;
    assert_eq!((state.as_str(), j.size), ("done", 7));
    Ok(())
}

#[test]
fn a_broken_connection_while_reading_back_is_tried_again() -> Result<()> {
    let (_tmp, h, data) = fixture(true);
    h.set(
        "prefs",
        &serde_json::to_string(&Prefs {
            dedup: true,
            ..Default::default()
        })?,
    )?;
    fs::write(h.root.join("one.txt"), "hello")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // A second path for the same content is read back before it counts.
    fs::write(h.root.join("two.txt"), "hello")?;
    h.scan("", "archive", "once", true, "")?;
    data.lock().unwrap().cut = true;
    h.work()?;
    let error: String = h
        .db()
        .query_row("SELECT error FROM jobs WHERE id=2", [], |r| r.get(0))?;
    assert!(error.starts_with("retry: the connection"), "{error}");
    assert_eq!(job(&h)?.0, "queued");
    h.db().execute("UPDATE jobs SET next=0", [])?;
    while h.work()? {}
    assert_eq!(job(&h)?.0, "done");
    // It is no evidence of damage either.
    data.lock().unwrap().cut = true;
    assert!(h.scrub(4).is_err());
    assert_eq!(h.scrub(4)?["bad"], 0);
    Ok(())
}

#[test]
fn a_resumed_restore_notices_a_file_changed_since() -> Result<()> {
    for encrypted in [true, false] {
        let (tmp, h, data) = fixture(encrypted);
        fs::write(h.root.join("notes.txt"), "backup")?;
        // More than one encrypted frame.
        let big = vec![7u8; transfer::CHUNK as usize + 99];
        fs::write(h.root.join("big.bin"), &big)?;
        h.scan("", "archive", "once", true, "")?;
        while h.work()? {}
        let out = tmp.path().join("rescued");
        let run = |resume| {
            let key = h.backup.as_deref();
            rescue::restore_drive(&h.google, &pick("studio", None), &out, resume, key)
        };
        run(false)?;
        let report = run(true)?;
        assert!(
            report.contains("verified 2 of 2") && report.contains("2 were already there"),
            "{report}"
        );
        // Same length, other contents.
        fs::write(out.join("archive/notes.txt"), "edited")?;
        let mut other = big.clone();
        *other.last_mut().unwrap() = 8;
        fs::write(out.join("archive/big.bin"), other)?;
        let report = run(true).unwrap_err().to_string();
        assert!(
            report.contains("verified 0 of 2") && report.matches("was kept").count() == 2,
            "{report}"
        );
        // Kept as it was, and restored once it is out of the way.
        assert_eq!(fs::read(out.join("archive/notes.txt"))?, b"edited");
        for name in ["notes.txt", "big.bin"] {
            fs::remove_file(out.join("archive").join(name))?;
        }
        run(true)?;
        assert!(fs::read(out.join("archive/big.bin"))? == big);
        if encrypted {
            // Frames of the first format cannot be made again: say what was not checked.
            for m in data.lock().unwrap().meta.values_mut() {
                if m["appProperties"]["jalantol"] == "encrypted-v2" {
                    m["appProperties"]["jalantol"] = json!("encrypted-v1");
                }
            }
            let report = run(true)?;
            assert!(
                report.contains("verified 0 of 2") && report.contains("2 files already there"),
                "{report}"
            );
        }
    }
    Ok(())
}

#[test]
fn unreadable_retention_settings_stop_pruning() -> Result<()> {
    let (_tmp, h, _) = fixture(false);
    for text in ["a", "b", "c", "d", "e"] {
        fs::write(h.root.join("doc.txt"), text)?;
        h.scan("", "archive", "once", true, "")?;
        while h.work()? {}
    }
    h.db().execute("UPDATE snapshots SET at=1700000000", [])?;
    h.db()
        .execute("INSERT OR REPLACE INTO meta VALUES('prefs','{broken')", [])?;
    let run = reliability::retention_cli(&h.dir, &h.vault, "studio", true, false, None, true);
    assert!(run.unwrap_err().to_string().contains("nothing was pruned"));
    let n: i64 = h
        .db()
        .query_row("SELECT count(*) FROM jobs", [], |r| r.get(0))?;
    assert_eq!(n, 5);
    Ok(())
}

#[test]
fn verified_reuse_preserves_each_recovery_path() -> Result<()> {
    for encrypted in [false, true] {
        let (_temp, h, data) = fixture(encrypted);
        let enabled = serde_json::to_string(&Prefs {
            dedup: true,
            ..Default::default()
        })?;
        h.set("prefs", &enabled)?;
        fs::write(h.root.join("one.txt"), "hello")?;
        h.scan("", "archive", "once", true, "")?;
        h.work()?;
        let original = h.version(1)?;
        fs::write(h.root.join("two.txt"), "hello")?;
        let plan = h.scan("", "archive", "once", false, "")?;
        assert_eq!(plan["identical"], 1);
        assert_eq!(plan["reused"], 1, "{plan}");
        assert_eq!(plan["avoided"], original.total());
        assert_eq!(plan["bytes"], 0);
        h.set("prefs", "{}")?;
        assert!(
            h.scan("", "archive", "once", true, plan["token"].as_str().unwrap())
                .is_err()
        );
        h.set("prefs", &enabled)?;
        h.scan("", "archive", "once", true, plan["token"].as_str().unwrap())?;
        h.work()?;
        let alias = h.version(2)?;
        assert_eq!(alias.path, "two.txt");
        assert_eq!(alias.remote, original.remote);
        let mut out = Vec::new();
        alias.read_back(&h, &mut out)?;
        assert_eq!(out, b"hello");
        // The original object, plus a zero-byte marker for `drive restore-drive`.
        assert_eq!(data.lock().unwrap().id, 2);
        assert!(data.lock().unwrap().files[&alias.marker].is_empty());
        assert_eq!(h.inventory(0)?["items"].as_array().unwrap().len(), 2);
        assert_eq!(h.inventory(1)?["items"][0]["alias"], true);
        data.lock().unwrap().corrupt = true;
        fs::write(h.root.join("three.txt"), "hello")?;
        assert_eq!(h.scan("", "archive", "once", false, "")?["reused"], 0);
    }
    Ok(())
}

#[test]
fn retention_preserves_recent_models_and_recovery_sets() -> Result<()> {
    let (_temp, h, _data) = fixture(false);
    let p = Prefs {
        keep_models: 1,
        ..Default::default()
    };
    h.set("prefs", &serde_json::to_string(&p)?)?;
    for (i, path) in ["old.pt", "new.pt", "model-1-of-2.pt", "Baper-copy.bapsnap"]
        .iter()
        .enumerate()
    {
        let file = h.root.join(path);
        fs::write(&file, b"hello")?;
        fs::File::options()
            .write(true)
            .open(file)?
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_600_000_000 + i as u64))?;
    }
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    assert_eq!(h.retention_review(&p)?, (1, 5));
    for item in h.inventory(0)?["items"].as_array().unwrap() {
        let review = h.archive(&json!({"op":"review_archive","device":"studio","id":item["id"]}));
        assert_eq!(review.is_ok(), item["path"] == "old.pt");
    }
    Ok(())
}

#[test]
fn archive_requires_review_and_intact_copies() -> Result<()> {
    let (_temp, h, data) = fixture(true);
    let source = h.root.join("sample.txt");
    let write = |content: &str| -> Result<()> {
        fs::write(&source, content)?;
        fs::File::options()
            .write(true)
            .open(&source)?
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_600_000_000))?;
        Ok(())
    };
    write("hello")?;
    h.scan("", "archive", "once", true, "")?;
    h.work()?;
    let review = || h.archive(&json!({"op":"review_archive","device":"studio","id":1}));
    let apply = |v: Value| {
        h.archive(&json!({"op":"archive_local","device":"studio","id":1,"token":v["token"]}))
    };
    assert!(apply(json!({})).is_err());
    let first = review()?;
    data.lock().unwrap().corrupt_download = true;
    assert!(apply(first.clone()).is_err());
    data.lock().unwrap().corrupt_download = false;
    assert!(apply(first).is_err());
    let next = review()?;
    write("world")?;
    assert!(apply(next).is_err());
    assert_eq!(fs::read(&source)?, b"world");
    write("hello")?;
    assert_eq!(apply(review()?)?["archived"], true);
    assert!(!source.exists());
    assert_eq!(h.inventory(0)?["items"][0]["archived"], true);
    let mut out = Vec::new();
    h.version(1)?.read_back(&h, &mut out)?;
    assert_eq!(out, b"hello");
    Ok(())
}

#[test]
fn offline_recovery_authenticates_before_publishing() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let bytes = auth::seal(&[11; 32], b"data", "jalantol-v1/abc/0/4")?;
    let input = tmp.path().join("test.jtenc");
    let output = tmp.path().join("original");
    fs::write(&input, bytes)?;
    assert!(transfer::recover("wrong", &input, &output, &[11; 32]).is_err());
    assert!(!output.exists());
    transfer::recover("abc", &input, &output, &[11; 32])?;
    assert_eq!(fs::read(&output)?, b"data");
    assert!(transfer::recover("abc", &input, &output, &[11; 32]).is_err());
    Ok(())
}

#[test]
fn test_restore_records_proof_on_demand() -> Result<()> {
    let (_tmp, h, _data) = fixture(true);
    assert!(h.extras(&json!({"op":"prove"})).is_err());
    fs::write(h.root.join("small.txt"), b"proof")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    h.extras(&json!({"op":"prove"}))?;
    let mut proof = None;
    for _ in 0..500 {
        proof = h.config("proven")?;
        if proof.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let proof: Value = serde_json::from_str(&proof.context("no proof recorded")?)?;
    assert_eq!(proof["ok"], true, "{proof}");
    assert_eq!(proof["path"], "small.txt");
    assert_eq!(proof["test"], true);
    assert!(
        proof["detail"]
            .as_str()
            .unwrap()
            .starts_with("Restored to restore-test-1-"),
        "{proof}"
    );
    // A paired device may run it with restore access only.
    assert!(security::allowed("restore", "prove"));
    assert!(!security::allowed("browse,upload", "prove"));
    Ok(())
}

fn pick<'a>(device: &'a str, dest: Option<&'a str>) -> rescue::Pick<'a> {
    rescue::Pick {
        device,
        dest,
        before: None,
        key: None,
    }
}

#[test]
fn restore_drive_without_catalog_or_kit() -> Result<()> {
    for encrypted in [true, false] {
        let (tmp, h, data) = fixture(encrypted);
        fs::create_dir_all(h.root.join("Kerja"))?;
        fs::write(h.root.join("notes.txt"), b"first")?;
        fs::write(
            h.root.join("Kerja/report.docx"),
            vec![7u8; transfer::CHUNK as usize + 99],
        )?;
        fs::write(h.root.join("empty.txt"), b"")?;
        h.scan("", "archive", "once", true, "")?;
        while h.work()? {}
        fs::write(h.root.join("notes.txt"), b"second")?;
        h.scan("", "archive", "once", true, "")?;
        while h.work()? {}
        let key = h.backup.as_deref();
        let studio = pick("studio", None);
        let out = tmp.path().join(format!("rescued-{encrypted}"));
        let report = rescue::restore_drive(&h.google, &studio, &out, false, key)?;
        assert!(
            report.contains("3 of 3 files") && report.contains("1 older versions"),
            "{report}"
        );
        assert_eq!(fs::read(out.join("archive/notes.txt"))?, b"second");
        assert_eq!(
            fs::read(out.join("archive/Kerja/report.docx"))?.len(),
            transfer::CHUNK as usize + 99
        );
        assert_eq!(fs::read(out.join("archive/empty.txt"))?, b"");
        // The list shows the same files without downloading.
        let list = rescue::list(&h.google, &studio)?;
        assert!(
            list.contains("archive/Kerja/report.docx") && list.contains("3 files"),
            "{list}"
        );
        // A destination folder alone.
        let only = tmp.path().join(format!("only-{encrypted}"));
        rescue::restore_drive(
            &h.google,
            &pick("studio", Some("archive")),
            &only,
            false,
            key,
        )?;
        assert!(only.join("archive/notes.txt").is_file());
        // Nothing is written twice, unless an interrupted restore continues.
        let again = rescue::restore_drive(&h.google, &studio, &out, false, key);
        assert!(again.unwrap_err().to_string().contains("--resume"));
        fs::remove_file(out.join("archive/notes.txt"))?;
        let resumed = rescue::restore_drive(&h.google, &studio, &out, true, key)?;
        assert!(resumed.contains("2 were already there"), "{resumed}");
        assert_eq!(fs::read(out.join("archive/notes.txt"))?, b"second");
        assert!(
            rescue::restore_drive(
                &h.google,
                &pick("other", None),
                &tmp.path().join("x"),
                false,
                None
            )
            .is_err()
        );
        if encrypted {
            let wrong = rescue::restore_drive(
                &h.google,
                &studio,
                &tmp.path().join("wrong"),
                false,
                Some(&[1; 32]),
            );
            assert!(wrong.unwrap_err().to_string().contains("wrong backup key"));
            assert!(
                rescue::restore_drive(&h.google, &studio, &tmp.path().join("nokey"), false, None)
                    .is_err()
            );
        } else {
            // A changed object on Drive is caught by its checksum.
            let job: i64 = h.db().query_row(
                "SELECT id FROM jobs WHERE j_path='Kerja/report.docx'",
                [],
                |r| r.get(0),
            )?;
            let id = h.version(job)?.remote;
            data.lock().unwrap().files.get_mut(&id).unwrap()[0] ^= 1;
            let bad =
                rescue::restore_drive(&h.google, &studio, &tmp.path().join("bad"), false, None);
            assert!(bad.unwrap_err().to_string().contains("Failed"));
        }
    }
    Ok(())
}

#[test]
fn restore_drive_follows_reuse_dates_and_renames() -> Result<()> {
    for encrypted in [false, true] {
        let (tmp, h, data) = fixture(encrypted);
        let key = h.backup.as_deref();
        h.set(
            "prefs",
            &serde_json::to_string(&Prefs {
                dedup: true,
                ..Default::default()
            })?,
        )?;
        fs::write(h.root.join("one.txt"), "hello")?;
        h.scan("", "archive", "once", true, "")?;
        while h.work()? {}
        // Same content at a second path: no new object, only a marker.
        fs::write(h.root.join("two.txt"), "hello")?;
        let plan = h.scan("", "archive", "once", false, "")?;
        assert_eq!(plan["reused"], 1, "{plan}");
        h.scan("", "archive", "once", true, plan["token"].as_str().unwrap())?;
        while h.work()? {}
        let marker = h.version(2)?.marker;
        assert!(!marker.is_empty());
        let out = tmp.path().join(format!("reuse-{encrypted}"));
        let report = rescue::restore_drive(&h.google, &pick("studio", None), &out, false, key)?;
        assert!(report.contains("2 of 2 files"), "{report}");
        assert_eq!(fs::read(out.join("archive/two.txt"))?, b"hello");
        // A retry of the same upload never leaves a second marker.
        let markers = || {
            data.lock()
                .unwrap()
                .meta
                .values()
                .filter(|m| m["appProperties"]["jalantol"] == "ref-v1")
                .count()
        };
        assert_eq!(markers(), 1);

        // Files as they were before a change.
        h.set("prefs", "{}")?;
        let cutoff = data
            .lock()
            .unwrap()
            .meta
            .values()
            .filter_map(|m| m["createdTime"].as_str().map(String::from))
            .max()
            .unwrap();
        fs::write(h.root.join("one.txt"), "changed")?;
        h.scan("", "archive", "once", true, "")?;
        while h.work()? {}
        let mut before = pick("studio", None);
        before.before = Some(rescue::parse_before(&format!(
            "{}Z",
            cutoff.trim_end_matches('Z').to_owned() + "1"
        ))?);
        let old = tmp.path().join(format!("before-{encrypted}"));
        let report = rescue::restore_drive(&h.google, &before, &old, false, key)?;
        assert!(report.contains("versions uploaded from"), "{report}");
        assert_eq!(fs::read(old.join("archive/one.txt"))?, b"hello");
        let now = tmp.path().join(format!("now-{encrypted}"));
        rescue::restore_drive(&h.google, &pick("studio", None), &now, false, key)?;
        assert_eq!(fs::read(now.join("archive/one.txt"))?, b"changed");

        // An object renamed in Drive is reported, never restored under its new name.
        let newest = h.version(3)?.remote;
        {
            let mut s = data.lock().unwrap();
            let m = s.meta.get_mut(&newest).unwrap();
            m["name"] = json!(if encrypted {
                "three.txt.jtenc"
            } else {
                "three.txt"
            });
        }
        let renamed = rescue::restore_drive(
            &h.google,
            &pick("studio", None),
            &tmp.path().join(format!("renamed-{encrypted}")),
            false,
            key,
        );
        let text = renamed.unwrap_err().to_string();
        assert!(
            text.contains("archive/three.txt: renamed or moved"),
            "{text}"
        );
        assert!(
            rescue::list(&h.google, &pick("studio", None))?.contains("(renamed or moved in Drive)")
        );
    }
    assert!(rescue::parse_before("2026-12-20").is_ok());
    assert!(rescue::parse_before("2026-12-20 08:00").is_ok());
    assert!(rescue::parse_before("2026-12-20 08:00:15").is_ok());
    assert!(rescue::parse_before("2026-12-20T08:00").is_ok());
    assert!(rescue::parse_before("2026-12-20T08:00:00+07:00").is_ok());
    assert!(rescue::parse_before("yesterday").is_err());
    Ok(())
}

#[test]
fn recovery_kits_are_kept_on_drive() -> Result<()> {
    let (tmp, h, data) = fixture(true);
    let key = [3u8; 32];
    assert!(!h.kit_due()?);
    fs::write(h.root.join("a.txt"), "one")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    assert!(h.kit_due()?);
    h.kit_to_drive(&key)?;
    assert!(!h.kit_due()?);
    let status: Value = serde_json::from_str(&h.config("kit")?.unwrap())?;
    assert!(status["drive"].is_i64(), "{status}");
    let kits = rescue::kits(&h.google)?;
    assert_eq!(kits.len(), 1);
    assert_eq!(kits[0]["device"], "studio");
    let local = h.restore.join(status["file"].as_str().unwrap());
    let fetched = tmp.path().join("fetched.jtkit");
    rescue::fetch_kit(&h.google, "studio", &fetched)?;
    assert_eq!(fs::read(&fetched)?, fs::read(&local)?);
    assert!(catalog::kit_summary(&fetched, &key)?["snapshots"][0]["files"] == 1);
    assert!(rescue::fetch_kit(&h.google, "studio", &fetched).is_err());
    assert!(rescue::fetch_kit(&h.google, "laptop", &tmp.path().join("x")).is_err());
    // A kit exported by hand reaches Drive on the next pass.
    h.kit(&key)?;
    assert!(h.kit_due()?);
    h.kit_to_drive(&key)?;
    // Only the newest two stay: the two whose objects retention keeps.
    for n in 0..2 {
        fs::write(h.root.join(format!("more{n}.txt")), "x")?;
        h.scan("", "archive", "once", true, "")?;
        while h.work()? {}
        h.kit_to_drive(&key)?;
    }
    let live = data
        .lock()
        .map(|s| {
            s.meta
                .iter()
                .filter(|(id, m)| {
                    m["appProperties"]["jalantol"] == "kit-v1" && !s.trashed.contains(id)
                })
                .count()
        })
        .unwrap();
    assert_eq!(live, 2);
    // A tampered kit on Drive is refused.
    let newest = rescue::kits(&h.google)?;
    let id = data
        .lock()
        .unwrap()
        .meta
        .iter()
        .find(|(_, m)| m["name"] == newest[0]["name"])
        .map(|(id, _)| id.clone())
        .unwrap();
    data.lock().unwrap().files.get_mut(&id).unwrap()[10] ^= 1;
    let err = rescue::fetch_kit(&h.google, "studio", &tmp.path().join("bad.jtkit"));
    assert!(err.unwrap_err().to_string().contains("differs"));
    Ok(())
}

#[test]
fn devices_remember_their_backup_key_fingerprint() -> Result<()> {
    let (_tmp, h, _data) = fixture(true);
    let id = fs::read_to_string(h.dir.join("backup-key-id"))?;
    assert_eq!(id, transfer::fingerprint(h.backup.as_deref().unwrap()));
    let base = tempfile::tempdir()?;
    fs::create_dir(base.path().join("studio"))?;
    fs::write(base.path().join("studio/backup-key-id"), &id)?;
    fs::create_dir(base.path().join("plain"))?;
    fs::write(base.path().join("plain/backup-key-id"), "")?;
    assert_eq!(super::device_keys(base.path()), vec![("studio".into(), id)]);
    Ok(())
}

#[test]
fn keys_are_sealed_with_the_vault() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let base = tmp.path();
    let env = "JALANTOL_RECOVERY_KEY";
    assert!(auth::stored_key(base, env, &[8; 32])?.is_none());
    auth::store_key(base, &[8; 32], env, &[5; 32])?;
    assert!(auth::key_stored(base, env)?);
    assert_eq!(*auth::stored_key(base, env, &[8; 32])?.unwrap(), [5; 32]);
    let sealed = fs::read(base.join("recovery-key.bin"))?;
    assert!(!String::from_utf8_lossy(&sealed).contains(&hex::encode([5; 32])));
    // Another vault cannot open it, and the copy names its purpose.
    assert!(auth::stored_key(base, env, &[9; 32]).is_err());
    fs::copy(base.join("recovery-key.bin"), base.join("backup-key.bin"))?;
    assert!(auth::stored_key(base, "JALANTOL_BACKUP_KEY", &[8; 32]).is_err());
    assert!(auth::store_key(base, &[8; 32], "JALANTOL_VAULT_KEY", &[5; 32]).is_err());
    assert!(auth::forget_key(base, env)?);
    assert!(!auth::forget_key(base, env)?);
    assert!(auth::stored_key(base, env, &[8; 32])?.is_none());
    // Shared and per-peer pairing keys are sealed in the vault too.
    auth::store_key(base, &[8; 32], "JALANTOL_PAIR_KEY", &[3; 32])?;
    auth::store_key(base, &[8; 32], "JALANTOL_PAIR_KEY_spark", &[4; 32])?;
    assert_eq!(
        *auth::stored_key(base, "JALANTOL_PAIR_KEY", &[8; 32])?.unwrap(),
        [3; 32]
    );
    assert_eq!(
        *auth::stored_key(base, "JALANTOL_PAIR_KEY_spark", &[8; 32])?.unwrap(),
        [4; 32]
    );
    assert_eq!(auth::list_stored_peer_keys(base), vec!["spark".to_owned()]);
    assert!(auth::store_key(base, &[8; 32], "JALANTOL_PAIR_KEY_-bad", &[4; 32]).is_err());
    assert!(auth::forget_key(base, "JALANTOL_PAIR_KEY_spark")?);
    assert!(auth::list_stored_peer_keys(base).is_empty());
    Ok(())
}

#[test]
fn restore_folders_say_what_and_when() -> Result<()> {
    let name = transfer::run_name("snapshot", 12)?;
    let parts: Vec<&str> = name.split('-').collect();
    assert_eq!(&parts[..3], ["restore", "snapshot", "12"], "{name}");
    assert!(
        google::valid_id(&name) && name.len() == "restore-snapshot-12-2026-12-24-204700-ab12".len()
    );
    assert_ne!(name, transfer::run_name("snapshot", 12)?);
    Ok(())
}

#[test]
fn vault_authentication() -> Result<()> {
    let c = auth::seal(&[3; 32], b"test", "a")?;
    assert!(auth::unseal(&[3; 32], &c, "b").is_err());
    assert!(auth::unseal(&[4; 32], &c, "a").is_err());
    assert_eq!(auth::unseal(&[3; 32], &c, "a")?, b"test");
    Ok(())
}
#[test]
#[ignore = "local browser acceptance fixture with an isolated fake Drive"]
fn dashboard_fixture() {
    // Documentation captures can ask for an encrypted catalog and more time.
    let encrypted = std::env::var_os("JALANTOL_FIXTURE_ENCRYPTED").is_some();
    let seconds = std::env::var("JALANTOL_FIXTURE_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(90);
    let (_dir, h, _data) = fixture(encrypted);
    fs::create_dir(h.root.join("Footage")).unwrap();
    fs::write(
        h.root.join("Footage").join("Sunrise.mov"),
        vec![9; 9_000_000],
    )
    .unwrap();
    fs::write(h.root.join("Notes.txt"), b"example").unwrap();
    let (l, url) = listener();
    println!("Test source {}", h.root.display());
    println!("Test restore {}", h.restore.display());
    println!("Test dashboard {url}");
    println!("Test google {}", h.google.base());
    h.start();
    runtime().block_on(async {
        let _ = tokio::time::timeout(
            Duration::from_secs(seconds),
            web::serve(l, "demo".into(), h),
        )
        .await;
    });
}

/// The rest is backed up, and what was backed up of the unreadable ones before
/// stays in the new snapshot.
#[cfg(unix)]
#[test]
fn an_unreadable_file_does_not_stop_a_backup() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let (_tmp, h, _data) = fixture(false);
    let mode = |name: &str, mode| {
        fs::set_permissions(h.root.join(name), fs::Permissions::from_mode(mode)).unwrap();
    };
    fs::create_dir(h.root.join("private"))?;
    for name in ["a.txt", "b.txt", "private/c.txt"] {
        fs::write(h.root.join(name), name)?;
    }
    h.scan("", "archive", "once", true, "")?;
    for _ in 0..3 {
        h.work()?;
    }
    let members = |h: &Hub| -> Result<(i64, i64)> {
        Ok(h.db().query_row(
            "SELECT snap,count(*) FROM members WHERE snap=(SELECT max(id) FROM ready_snapshots) GROUP BY snap",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    };
    let (first, files) = members(&h)?;
    assert_eq!(files, 3);
    fs::write(h.root.join("a.txt"), "a changed file")?;
    fs::write(h.root.join("new.txt"), "new")?;
    mode("b.txt", 0o000);
    mode("private", 0o000);
    if fs::read(h.root.join("b.txt")).is_ok() {
        return Ok(()); // Run as root, which reads everything.
    }
    let plan = h.scan("", "archive", "once", false, "")?;
    assert_eq!(plan["count"], 2, "{plan}");
    assert_eq!(plan["unreadable"], json!(["b.txt", "private"]), "{plan}");
    assert_eq!(plan["guard"], json!(null), "{plan}");
    // Queued from the preview, as from the dashboard.
    let done = h.scan("", "archive", "once", true, plan["token"].as_str().unwrap())?;
    assert_eq!(done["unreadable"], json!(["b.txt", "private"]));
    for _ in 0..3 {
        h.work()?;
    }
    let (second, files) = members(&h)?;
    assert!(second > first);
    assert_eq!(files, 4);
    // A schedule says so, and goes on.
    h.db().execute(
        "INSERT INTO schedules(source,dest,rule,next) VALUES ('','archive',?,1)",
        [(chrono::Local::now() + chrono::Duration::hours(12))
            .format("daily@%H:%M")
            .to_string()],
    )?;
    h.schedules()?;
    let (next, error): (i64, String) =
        h.db()
            .query_row("SELECT next,error FROM schedules", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
    assert!(next > now() + 300, "{next}");
    assert!(
        error.starts_with("2 files or folders could not be read"),
        "{error}"
    );
    mode("private", 0o755);
    mode("b.txt", 0o644);
    Ok(())
}

#[test]
fn catalog_roundtrip_and_snapshot_restore() -> Result<()> {
    let (_tmp, h, _data) = fixture(true);
    fs::write(h.root.join("model.onnx"), b"first")?;
    h.scan("", "archive", "once", true, "")?;
    h.work()?;
    fs::write(h.root.join("model.onnx"), b"new")?;
    h.scan("", "archive", "once", true, "")?;
    h.work()?;
    assert_eq!(h.diff(1, 2)?[0]["change"], "Changed");
    h.audit()?;
    assert_eq!(h.insights()?["invalid"], 0);
    let key = [6u8; 32];
    let kit = h.kit(&key)?;
    let dest = h.restore.join("after-loss");
    let pick = |snapshot, path: Option<&str>, version| catalog::Selection {
        snapshot,
        path: path.map(String::from),
        version,
    };
    catalog::restore_kit(
        &kit,
        &dest,
        &key,
        h.backup.as_deref(),
        &h.google,
        pick(Some(1), None, None),
    )?;
    assert_eq!(fs::read(dest.join("model.onnx"))?, b"first");
    // One file by path: the newest version, or the one in a given snapshot.
    let newest = h.restore.join("by-path");
    catalog::restore_kit(
        &kit,
        &newest,
        &key,
        h.backup.as_deref(),
        &h.google,
        pick(None, Some("model.onnx"), None),
    )?;
    assert_eq!(fs::read(newest.join("model.onnx"))?, b"new");
    let older = h.restore.join("by-path-in-1");
    catalog::restore_kit(
        &kit,
        &older,
        &key,
        h.backup.as_deref(),
        &h.google,
        pick(Some(1), Some("model.onnx"), None),
    )?;
    assert_eq!(fs::read(older.join("model.onnx"))?, b"first");
    let missing = catalog::restore_kit(
        &kit,
        &h.restore.join("none"),
        &key,
        h.backup.as_deref(),
        &h.google,
        pick(None, Some("other.bin"), None),
    );
    assert!(missing.unwrap_err().to_string().contains("missing"));
    assert!(
        catalog::restore_kit(
            &kit,
            &h.restore.join("both"),
            &key,
            None,
            &h.google,
            pick(Some(1), None, Some(1))
        )
        .is_err()
    );
    // The summary lists snapshots, newest first, without writing anything.
    let summary = catalog::kit_summary(&kit, &key)?;
    assert_eq!(summary["device"], "studio");
    assert_eq!(summary["versions"], 2);
    assert_eq!(summary["snapshots"][0]["snapshot"], 2);
    assert_eq!(summary["snapshots"][1]["files"], 1);
    assert_eq!(summary["snapshots"][1]["bytes"], 5);
    let table = catalog::summary_table(&summary);
    assert!(
        table.contains("Recovery kit for studio") && table.contains("archive"),
        "{table}"
    );
    // Columns line up: numbers are padded like the headings.
    let rows: Vec<&str> = table.lines().skip(3).collect();
    assert!(
        rows[0].starts_with("Snapshot") && rows[1].starts_with("       2  "),
        "{table}"
    );
    assert_eq!(rows[1].len(), rows[2].len(), "{table}");
    assert!(catalog::kit_summary(&kit, &[0; 32]).is_err());
    let name = kit.file_name().unwrap().to_str().unwrap();
    assert!(
        name.starts_with("jalantol-studio-20")
            && name.len() == "jalantol-studio-2026-12-24-204700.jtkit".len(),
        "{name}"
    );
    // The dashboard can say the kit is current, and stream it for download.
    let status = h.snapshot(&json!({}))?;
    assert_eq!(status["kit"]["newer"], 0);
    assert_eq!(status["kit"]["file"], name);
    assert_eq!(h.kit_file(name)?.2, fs::metadata(&kit)?.len());
    for bad in [
        "../oauth.bin",
        "catalog.jtdb",
        "jalantol-x/../../y.jtkit",
        "jalantol-missing.jtkit",
    ] {
        assert!(h.kit_file(bad).is_err(), "{bad}");
    }
    let output = h.restore.join("catalog.jsonl");
    assert!(catalog::unpack(&kit, &output, &[0; 32]).is_err());
    assert!(!output.exists());
    catalog::unpack(&kit, &output, &key)?;
    let text = fs::read_to_string(output)?;
    assert!(text.contains("model.onnx") && !text.contains("oauth"));
    let mut bytes = fs::read(&kit)?;
    bytes.pop();
    fs::write(&kit, bytes)?;
    assert!(catalog::unpack(&kit, &h.restore.join("damaged"), &key).is_err());
    let result = h.recover_group("studio".into(), "studio".into(), 1, true)?;
    let run = result["run"].as_str().unwrap();
    assert!(run.starts_with("restore-snapshot-1-20"), "{run}");
    let dest = h.restore.join(run).join("model.onnx");
    for _ in 0..200 {
        if dest.is_file() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::read(dest)?, b"first");
    assert_eq!(fs::read(h.root.join("model.onnx"))?, b"new");
    // A whole snapshot restored and verified counts as a proven restore.
    let mut proof = Value::Null;
    for _ in 0..200 {
        proof = serde_json::from_str(&h.config("proven")?.unwrap_or_else(|| "null".into()))?;
        if proof["ok"] == true {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(proof["path"], "snapshot 1 · 1 file", "{proof}");
    assert_eq!(proof["test"], false);
    Ok(())
}
#[test]
fn watch_rehashes_and_reconciles() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let file = h.root.join("x.txt");
    fs::write(&file, b"alpha")?;
    let t = file.metadata()?.modified()?;
    h.scan("", "data", "watch", true, "")?;
    h.work()?;
    fs::write(&file, b"bravo")?;
    fs::OpenOptions::new()
        .write(true)
        .open(file)?
        .set_modified(t)?;
    h.db()
        .execute("DELETE FROM meta WHERE k LIKE 'audit:%'", [])?;
    h.scan("", "data", "watch", true, "")?;
    assert!(h.work()?);
    let j = h.version(2)?;
    h.changes_page(
        &json!({"newStartPageToken":"b","changes":[{"fileId":j.remote,"removed":true}]}),
    )?;
    assert_eq!(h.insights()?["invalid"], 1);
    assert!(h.snapshot_manifest(2, 0).is_err());
    assert_eq!(h.scan("", "data", "watch", false, "")?["count"], 1);
    h.audit()?;
    assert_eq!(h.insights()?["invalid"], 0);
    Ok(())
}
#[test]
fn reservations_refunds_and_checkpoints() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let held = h.book("spark", 320, false)?;
    let ticket = held["ticket"].as_str().unwrap();
    assert!(h.settle("mac", ticket, 0, true).is_err());
    h.settle("spark", ticket, 0, true)?;
    assert!(h.settle("spark", ticket, 0, true).is_err());
    assert_eq!(h.usage()?, 0);
    let second = h.book("spark", 128, true)?;
    h.settle("spark", second["ticket"].as_str().unwrap(), 64, false)?;
    assert_eq!(h.accounting()?["ack"], 64);
    assert_eq!(h.accounting()?["retry"], 128);
    let tmp = h.dir.join("item123-0.part");
    fs::write(&tmp, b"old")?;
    h.cleanup()?;
    assert!(!tmp.exists());
    assert!(catalog::space(&h.restore, u64::MAX).is_err());
    Ok(())
}
#[test]
fn shard_completion_and_small_archive() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    fs::write(h.root.join("model-00001-of-00002.safetensors"), b"shard1")?;
    assert_eq!(h.scan("", "training", "once", false, "")?["count"], 0);
    fs::write(h.root.join("model-00002-of-00002.safetensors"), b"shard2")?;
    assert_eq!(h.scan("", "training", "once", false, "")?["count"], 2);
    let out = h.restore.join("small.tar");
    catalog::bundle(&h.root, &out, 1024)?;
    assert_eq!(
        tar::Archive::new(fs::File::open(out)?).entries()?.count(),
        2
    );
    Ok(())
}

#[test]
#[ignore = "requires an authorized test Google account and creates a small encrypted Drive file"]
fn live_drive_round_trip() -> Result<()> {
    ensure!(
        std::env::var("JALANTOL_LIVE_TEST").as_deref() == Ok("create-test-file"),
        "set JALANTOL_LIVE_TEST=create-test-file"
    );
    let (_tmp, mut h, _) = fixture(true);
    let agent = Arc::get_mut(&mut h).unwrap();
    let base = data_path()?;
    agent.google = google::Google::new(auth::Credentials::load(&base, &*auth::vault(false)?)?)?;
    agent.account = Mutex::new(agent.google.account()?);
    agent.device = format!("test-{}", hex::encode(auth::random::<5>()?));
    agent.backup = Some(auth::random::<32>()?.into());
    agent.db().execute("DELETE FROM meta", [])?;
    h.init()?;
    h.reconcile()?;
    fs::write(
        h.root.join("probe.txt"),
        b"Jalantol synthetic recovery check",
    )?;
    h.scan("", "Disposable", "once", true, "")?;
    h.work()?;
    let j = h.version(1)?;
    h.materialize(&j, "verified.txt")?;
    assert_eq!(
        fs::read(h.restore.join("verified.txt"))?,
        b"Jalantol synthetic recovery check"
    );
    h.reconcile()?;
    println!(
        "Remove the synthetic Jalantol/{} folder in Google Drive after testing",
        h.device
    );
    Ok(())
}
#[test]
fn encrypts_and_migrates_catalog() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let legacy = tmp.path().join("catalog.sqlite3");
    let db = Connection::open(&legacy)?;
    db.execute_batch("CREATE TABLE jobs(id INTEGER PRIMARY KEY,data TEXT);INSERT INTO jobs VALUES(1,'sensitive file path')")?;
    drop(db);
    let db = catalog::open(tmp.path(), &[2; 32])?;
    assert_eq!(
        db.query_row("SELECT data FROM jobs", [], |r| r.get::<_, String>(0))?,
        "sensitive file path"
    );
    drop(db);
    // The plaintext original is moved aside, never left under its old name.
    assert!(!legacy.exists());
    assert!(tmp.path().join("catalog.sqlite3.migrated").exists());
    let bytes = fs::read(tmp.path().join("catalog.jtdb"))?;
    assert!(!String::from_utf8_lossy(&bytes).contains("sensitive file path"));
    assert!(catalog::open(tmp.path(), &[1; 32]).is_err());
    Ok(())
}
#[test]
fn file_selection_respects_updated_exclusions() -> Result<()> {
    let (_temp, h, _) = fixture(false);
    fs::write(h.root.join("a.gguf"), b"version")?;
    fs::write(h.root.join("b.bin"), b"other")?;
    assert_eq!(h.browse("", 0, "gguf")?["files"], json!(["a.gguf"]));
    let plan = h.scan("a.gguf", "models", "once", false, "")?;
    assert_eq!(plan["count"], 1);
    let mut p = h.prefs()?;
    p.excludes.push("gguf".into());
    h.set("prefs", &serde_json::to_string(&p)?)?;
    assert!(
        h.scan(
            "a.gguf",
            "models",
            "once",
            true,
            plan["token"].as_str().unwrap()
        )
        .is_err()
    );
    assert!(h.scan("a.gguf", "models", "once", false, "").is_err());
    Ok(())
}

#[test]
#[ignore = "synthetic million-row catalog benchmark, requires 4 GB of free temporary space"]
fn large_catalog() -> Result<()> {
    let (_temp, h, _) = fixture(false);
    catalog::space(&h.dir, 4_000_000_000)?;
    let started = Instant::now();
    let n = 1_000_000u64;
    let step = 5000;
    let sample = json!({"size":1234,"hash":"a".repeat(64),"dest":"training","encrypted":false,"fingerprint":"","remote":"","parent":"","session":"","done":0,"checksum":"","retries":0,"modified":0,"created":now()});
    for first in (0..n).step_by(step) {
        h.db().execute("WITH RECURSIVE batch(i) AS (SELECT ?1 UNION ALL SELECT i+1 FROM batch WHERE i+1<?2)
            INSERT INTO jobs(data,state) SELECT json_set(?3,'$.path',printf('file-%08d.bin',i)),'queued' FROM batch",
            params![first,first+step as u64,sample.to_string()])?;
    }
    let elapsed = started.elapsed();
    let refresh = Instant::now();
    let status = h.on_device(&json!({"op":"status"}))?;
    assert_eq!(status["count"], n);
    assert_eq!(status["jobs"].as_array().unwrap().len(), 100);
    assert_eq!(status["info"]["remaining"], n * 1234);
    println!(
        "Synthetic {n} queued rows in {elapsed:?}. First status {:?}",
        refresh.elapsed()
    );
    Ok(())
}

#[test]
fn targeted_watch_keeps_unchanged_members_and_hides_partial_snapshot() -> Result<()> {
    let (_t, h, _data) = fixture(false);
    for file in ["a.txt", "b.txt"] {
        fs::write(h.root.join(file), "data")?;
    }
    h.scan("", "archive", "watch", true, "")?;
    assert_eq!(h.insights()?["snapshots"], json!([]));
    h.work()?;
    assert!(h.snapshot_manifest(1, 0).is_err());
    h.work()?;
    assert_eq!(h.snapshot_manifest(1, 0)?["count"], 2);
    h.db().execute(
        "INSERT INTO schedules VALUES(1,'','archive','watch',9999999999,'')",
        [],
    )?;
    h.db().execute(
        "INSERT INTO schedules VALUES(2,'other','ignored','watch',9999999999,'')",
        [],
    )?;
    fs::write(h.root.join("a.txt"), "next")?;
    let mut changes = tuning::Changes::default();
    changes.add(Some("a.txt".into()));
    h.wake_changes(changes)?;
    let next: i64 = h
        .db()
        .query_row("SELECT next FROM schedules WHERE id=2", [], |r| r.get(0))?;
    assert_eq!(next, 9999999999);
    h.scan("", "archive", "watch", true, "")?;
    assert_eq!(h.insights()?["scanned"], 1);
    assert_eq!(h.insights()?["snapshots"].as_array().unwrap().len(), 1);
    h.init()?;
    h.work()?;
    assert_eq!(h.snapshot_manifest(2, 0)?["count"], 2);
    Ok(())
}
#[test]
fn scrub_and_repair_preserve_snapshot_after_network_failure() -> Result<()> {
    let (_t, h, data) = fixture(false);
    let path = h.root.join("one.txt");
    fs::write(&path, "hello")?;
    h.scan("", "archive", "once", true, "")?;
    h.work()?;
    let old = h.version(1)?.remote;
    data.lock().unwrap().corrupt_download = true;
    assert_eq!(h.scrub(4)?["bad"], 1);
    data.lock().unwrap().corrupt_download = false;
    h.audit()?;
    assert!(h.version(1).is_err());
    fs::write(&path, "other")?;
    assert_eq!(h.repair()?["queued"], 0);
    fs::write(&path, "hello")?;
    assert_eq!(h.repair()?["queued"], 1);
    data.lock().unwrap().interrupt = true;
    h.work()?;
    assert!(h.snapshot_manifest(1, 0).is_err());
    h.init()?;
    h.control(2, "resume")?;
    h.work()?;
    assert_ne!(h.version(1)?.remote, old);
    assert_eq!(h.snapshot_manifest(1, 0)?["count"], 1);
    assert_eq!(h.scrub(4)?["bad"], 0);
    Ok(())
}
#[test]
fn retention_gc_is_reviewed_and_protects_references() -> Result<()> {
    let (_t, h, data) = fixture(false);
    let p = Prefs {
        keep_versions: 1,
        ..Default::default()
    };
    h.set("prefs", &serde_json::to_string(&p)?)?;
    for s in ["old", "new"] {
        fs::write(h.root.join("notes.txt"), s)?;
        h.scan("", "archive", "once", true, "")?;
        h.work()?;
    }
    h.db().execute("UPDATE snapshots SET at=1700000000", [])?;
    let old = h.version(1)?.remote;
    let review = |op: &str| h.review_storage(&json!({"device":"studio","op":op}));
    let apply = |op: &str, token: &Value| {
        h.review_storage(&json!({"device":"studio","op":op,"token":token}))
    };
    let v = review("review_retention")?;
    assert_eq!(v["plan"]["versions"][0]["id"], 1, "{v}");
    apply("apply_retention", &v["token"])?;
    assert!(apply("apply_retention", &v["token"]).is_err());
    assert!(h.version(1).is_err());
    h.version(2)?;
    assert_eq!(review("review_cleanup")?["plan"]["objects"], json!([]));
    h.db().execute("UPDATE retired SET at=0", [])?;
    let preview = review("review_cleanup")?;
    assert_eq!(preview["plan"]["objects"][0]["remote"], old, "{preview}");
    h.db()
        .execute("INSERT INTO pinned(remote) VALUES(?)", [&old])?;
    apply("apply_cleanup", &preview["token"])?;
    assert!(data.lock().unwrap().trashed.is_empty());
    h.db().execute("DELETE FROM pinned", [])?;
    let token = review("review_cleanup")?;
    apply("apply_cleanup", &token["token"])?;
    assert_eq!(data.lock().unwrap().trashed, vec![old]);
    Ok(())
}
#[test]
fn temp_cleanup_and_adaptive_limits_are_bounded() -> Result<()> {
    let (_t, h, _data) = fixture(true);
    let p = h.prefs()?;
    for name in ["old-1.part", "active-0.part", ".plan-ABC123", "keep.txt"] {
        let f = fs::File::create(h.dir.join(name))?;
        f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1700000000))?;
    }
    h.db().execute("INSERT INTO jobs(data,state) VALUES('{\"remote\":\"active\",\"size\":0,\"done\":0}', 'review')",[])?;
    assert_eq!(h.collect(&p)?, 2);
    assert_eq!(h.collect(&p)?, 0);
    assert!(h.dir.join("active-0.part").exists() && h.dir.join("keep.txt").exists());
    let initial = h.limits(&p);
    h.runtime.tuning.lock().unwrap().report(true);
    assert!(h.limits(&p).2 < initial.2);
    for _ in 0..8 {
        h.runtime.tuning.lock().unwrap().report(false);
    }
    assert_eq!(h.limits(&p), initial);
    h.runtime.tuning.lock().unwrap().low_memory = true;
    assert_eq!(h.limits(&p).0, 1);
    Ok(())
}
#[test]
fn mutual_tls_authenticates_pinned_devices_and_enforces_grants() -> Result<()> {
    let (_t, mut h, _) = fixture(false);
    let (_t2, mut s, _) = fixture(false);
    let (l, host) = listener();
    let (_unused, back) = listener();
    let a = h.dir.join("identity");
    let b = s.dir.join("identity");
    for path in [&a, &b] {
        peer_tls::generate(path, "127.0.0.1".parse()?, None)?;
    }
    fs::copy(a.join("public.pem"), b.join("peers/coordinator.pem"))?;
    fs::copy(b.join("public.pem"), a.join("peers/studio.pem"))?;
    let key = "f".repeat(64);
    let co = Arc::get_mut(&mut h).unwrap();
    co.device = "master".into();
    co.peers.insert("studio".into(), host.clone());
    co.runtime.tls = Some(peer_tls::Identity::load(&a, &["studio".into()])?);
    co.runtime.keys.insert("studio".into(), key.clone().into());
    let satellite = Arc::get_mut(&mut s).unwrap();
    satellite.coordinator = Some(back);
    satellite.pair = Some(key.clone().into());
    satellite.runtime.tls = Some(peer_tls::Identity::load(&b, &["coordinator".into()])?);
    satellite.runtime.grants = Some("browse".into());
    let rt = runtime();
    let _server = rt.spawn(web::serve(l, "".into(), s));
    let call = |op: &str| h.call(&host, &json!({"device":"studio","op":op,"source":""}));
    assert_eq!(call("status")?["device"], "studio");
    call("browse")?;
    assert!(
        call("preview")
            .unwrap_err()
            .to_string()
            .contains("Permission denied")
    );
    assert!(
        h.http
            .post(format!("{host}/peer"))
            .bearer_auth(key)
            .json(&json!({"op":"status"}))
            .send()
            .is_err()
    );
    h.set("grant:studio", "status")?;
    assert!(call("browse").is_err());
    assert_eq!(call("status")?["info"]["readonly"], true);
    h.set("revoked:studio", "1")?;
    assert!(call("status").is_err());
    Ok(())
}

#[test]
fn idle_session_cannot_be_extended_by_polling_or_replayed_after_lock() -> Result<()> {
    let (_t, h, _) = fixture(false);
    let (listener, addr) = listener();
    let rt = runtime();
    let _server = rt.spawn(web::serve(listener, "test-owner".into(), h.clone()));
    let request = |key: &str, op: &str| {
        h.http
            .post(format!("{addr}/api"))
            .bearer_auth(key)
            .json(&json!({"op":op}))
            .send()
    };
    let session = request("test-owner", "login")?.json::<Value>()?["session"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(request(&session, "activity")?.status(), 200);
    h.runtime
        .idle
        .store(0, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(request(&session, "overview")?.status(), 401);
    h.runtime
        .idle
        .store(900, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(request(&session, "activity")?.status(), 401);
    let session = request("test-owner", "login")?.json::<Value>()?["session"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(request(&session, "lock")?.status(), 200);
    assert_eq!(request(&session, "overview")?.status(), 401);
    Ok(())
}
#[test]
fn recovery_kit_pins_content_and_partial_snapshots_never_export() -> Result<()> {
    let (_t, h, _) = fixture(false);
    for path in ["first.txt", "second.txt"] {
        fs::write(h.root.join(path), path)?;
    }
    h.scan("", "archive", "once", true, "")?;
    h.work()?;
    let key = [42; 32];
    let kit = h.kit(&key)?;
    let out = h.restore.join("kit.jsonl");
    catalog::unpack(&kit, &out, &key)?;
    assert!(!fs::read_to_string(out)?.contains("job_id"));
    let n: i64 = h
        .db()
        .query_row("SELECT count(*) FROM pinned", [], |r| r.get(0))?;
    assert_eq!(n, 1);
    h.work()?;
    h.init()?;
    assert_eq!(h.snapshot_manifest(1, 0)?["count"], 2);
    Ok(())
}

#[test]
fn local_bridge_scopes_watch_and_retries() -> Result<()> {
    let (_dir, h, data) = fixture(false);
    let channel = "Baper-0123456789abcdef01234567-0123456789abcdef";
    let key = "a".repeat(64);
    let call = |op: &str| h.project_api(channel, op, &key, &Value::Null);
    assert!(call("retry").is_err());
    assert!(call("watch").is_err());
    assert!(h.project_api("../", "watch", &key, &Value::Null).is_err());
    fs::create_dir(h.root.join(channel))?;
    fs::write(h.root.join(channel).join("point.bapsnap"), b"hello")?;
    assert_eq!(call("watch")?["watch"], true);
    h.scan(channel, "Baper", "watch", true, "")?;
    assert_eq!(call("status")?["files"], 1);
    assert!(
        h.project_api(channel, "retry", &"b".repeat(64), &Value::Null)
            .is_err()
    );
    h.db()
        .execute("UPDATE jobs SET state='review',error='checksum failed'", [])?;
    call("retry")?;
    assert_eq!(call("progress")?["blocked"], 1);
    // Reach review as the worker does: a day of failures while others work.
    h.db().execute(
        "UPDATE jobs SET state='queued',error='',next=0,data=json_set(data,'$.retries',24,'$.retry_since',?)",
        [now() - 2 * 86_400],
    )?;
    h.runtime
        .last_ok
        .store(now(), std::sync::atomic::Ordering::Relaxed);
    data.lock().unwrap().interrupt = true;
    h.work()?;
    assert_eq!(job(&h)?.0, "review");
    let stuck = call("status")?;
    assert_eq!(
        (&stuck["blocked"], &stuck["retryable"]),
        (&json!(1), &json!(1))
    );
    call("retry")?;
    assert_eq!(call("events")?["blocked"], 0);
    assert_eq!(call("pause")?["paused"], true);
    assert!(!h.work()?);
    assert_eq!(call("resume")?["paused"], false);
    assert!(h.work()?);
    assert_eq!(call("status")?["sent"], 5);
    call("unpair")?;
    assert!(call("retry").is_err());
    Ok(())
}

#[test]
fn bridge_http_requires_local_instance_and_rejects_browser_origins() -> Result<()> {
    let (_tmp, h, _) = fixture(false);
    let (l, url) = listener();
    let port = l.local_addr()?.port();
    let server = h.clone();
    let rt = runtime();
    rt.spawn(async move {
        web::serve(l, "unrelated-owner".into(), server)
            .await
            .unwrap()
    });
    let proof: Value = h.http.get(format!("{url}/api/v1/health")).send()?.json()?;
    let record: Value = serde_json::from_slice(&fs::read(h.dir.join("baper-agent.json"))?)?;
    assert_eq!(record["port"], port);
    let secret = record["secret"].as_str().unwrap();
    assert_eq!(
        proof["instance"],
        hex::encode(Sha256::digest(secret.as_bytes()))
    );
    let req = || {
        h.http
            .post(format!(
                "{url}/api/v1/projects/Baper-0123456789abcdef01234567-0123456789abcdef/events"
            ))
            .header("x-baper-grant", "a".repeat(64))
            .json(&json!({}))
    };
    assert_eq!(req().send()?.status(), 401);
    assert_eq!(
        req()
            .bearer_auth(secret)
            .header("origin", "null")
            .send()?
            .status(),
        401
    );
    assert_eq!(
        req().bearer_auth(secret).send()?.json::<Value>()?["paired"],
        false
    );
    Ok(())
}

#[test]
fn project_restore_requires_ready_snapshot_and_checks_drive_bytes() -> Result<()> {
    let (_tmp, h, data) = fixture(true);
    let channel = "Baper-0123456789abcdef01234567-0123456789abcdef";
    let key = "a".repeat(64);
    let name = "00000000000000000001-0123456789abcdef.bapsnap";
    let path = format!("objects/ab/{}.bin", "ab".repeat(32));
    fs::create_dir_all(h.root.join(channel).join("objects/ab"))?;
    fs::write(h.root.join(channel).join(&path), b"object")?;
    fs::write(h.root.join(channel).join(name), b"manifest")?;
    h.project_api(channel, "watch", &key, &Value::Null)?;
    h.scan(channel, "Baper", "watch", true, "")?;
    let start = || h.project_api(channel, "restore", &key, &json!({"manifest":name}));
    assert!(start().is_err());
    assert!(h.work()? && h.work()?);
    assert_eq!(
        h.project_api(channel, "points", &key, &Value::Null)?["points"],
        json!([name])
    );
    assert_eq!(
        h.project_api(channel, "stop", &key, &Value::Null)?["watch"],
        false
    );
    assert_eq!(
        h.project_api(channel, "points", &key, &Value::Null)?["points"],
        json!([name])
    );
    let mut request = start()?;
    let get = |req: &Value| -> Result<Vec<u8>> {
        let mut bytes = vec![];
        h.recovery_part(channel, &key, req, &mut bytes)?;
        Ok(bytes)
    };
    request["path"] = json!("../file");
    assert!(get(&request).is_err());
    request["path"] = json!(name);
    assert_eq!(get(&request)?, b"manifest");
    request["path"] = json!(path);
    assert_eq!(get(&request)?, b"object");
    data.lock().unwrap().corrupt_download = true;
    assert!(get(&request).is_err());
    h.project_api(channel, "finish", &key, &request)?;
    data.lock().unwrap().corrupt_download = false;
    assert!(get(&request).is_err());
    Ok(())
}

#[test]
fn project_retention_requires_exact_inventory_protects_pins_and_never_trashes() -> Result<()> {
    let (_tmp, h, data) = fixture(false);
    let channel = "Baper-0123456789abcdef01234567-0123456789abcdef";
    let key = "b".repeat(64);
    let old = "00000000000000000001-0123456789abcdef.bapsnap";
    let new = "00000000000000000002-0123456789abcdef.bapsnap";
    let block = format!("objects/ab/{}.bin", "ab".repeat(32));
    let dir = h.root.join(channel);
    fs::create_dir_all(dir.join("objects/ab"))?;
    let call = |op: &str, v: &Value| h.project_api(channel, op, &key, v);
    let mut hash = Sha256::new();
    for rel in [old, new, &block] {
        fs::write(dir.join(rel), rel)?;
        hash.update(format!("{rel}\0{}\n", hex::encode(Sha256::digest(rel))));
    }
    call("watch", &Value::Null)?;
    h.scan(channel, "Baper", "watch", true, "")?;
    for _ in 0..3 {
        assert!(h.work()?)
    }
    let mut request = json!({"inventory":"mismatch","remove":[old]});
    assert!(call("review_storage", &request).is_err());
    request["inventory"] = json!(hex::encode(hash.finalize()));
    request["remove"] = json!([new]);
    assert!(call("review_storage", &request).is_err());
    request["remove"] = json!([old]);
    let preview = call("review_storage", &request)?;
    assert_eq!(preview["summary"]["versions"], 1);
    h.db().execute(
        "INSERT INTO pinned(remote) SELECT json_extract(data,'$.remote') FROM jobs",
        [],
    )?;
    assert!(call("apply_storage", &preview).is_err());
    let pinned = call("review_storage", &request)?;
    assert_eq!(pinned["summary"]["versions"], 0);
    h.db().execute("DELETE FROM pinned", [])?;
    let approved = call("review_storage", &request)?;
    call("apply_storage", &approved)?;
    assert!(call("apply_storage", &approved).is_err());
    assert_eq!(call("points", &Value::Null)?["points"], json!([new]));
    assert!(data.lock().unwrap().trashed.is_empty());
    assert_eq!(
        h.db()
            .query_row("SELECT count(*) FROM retired", [], |r| r.get::<_, i64>(0))?,
        1
    );
    Ok(())
}

/// Launched by the ignored Baper integration test. All state lives in a fresh fixture.
#[test]
#[ignore]
fn baper_round_trip_server() -> Result<()> {
    let (_dir, h, _) = fixture(true);
    let (l, _) = listener();
    let rt = runtime();
    let server = h.clone();
    rt.spawn(async move { web::serve(l, "demo".into(), server).await.unwrap() });
    let start = Instant::now();
    let wait = |path: PathBuf| -> Result<()> {
        while !path.exists() {
            ensure!(
                start.elapsed() < Duration::from_secs(100),
                "Baper fixture timed out"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    };
    let record = h.dir.join("baper-agent.json");
    wait(record.clone())?;
    println!("BAPER_FIXTURE={}", record.display());
    std::io::stdout().flush()?;
    wait(h.dir.join("begin"))?;
    let channel = "Baper-0123456789abcdef01234567-0123456789abcdef";
    h.scan(channel, "Baper", "watch", true, "")?;
    while h.work()? {}
    h.baper_receipts()?;
    fs::write(h.dir.join("ready"), "")?;
    wait(h.dir.join("stop"))?;
    Ok(())
}

#[test]
fn companion_dashboard_launch_requires_a_fresh_single_use_local_approval() -> Result<()> {
    let (_tmp, mut h, _) = fixture(false);
    Arc::get_mut(&mut h).unwrap().runtime.companion = true;
    let (l, url) = listener();
    let server = h.clone();
    let rt = runtime();
    rt.spawn(async move {
        web::serve(l, "different-owner".into(), server)
            .await
            .unwrap()
    });
    let launch = "e".repeat(64);
    let login = |origin: &str| {
        h.http
            .post(format!("{url}/api"))
            .header("origin", origin)
            .bearer_auth(&launch)
            .json(&json!({"op":"login"}))
            .send()
    };
    *h.runtime.bridge.dashboard.lock().unwrap() =
        Some((launch.clone(), Instant::now() - Duration::from_secs(31)));
    assert_eq!(login(&url)?.status(), 401);
    *h.runtime.bridge.dashboard.lock().unwrap() = Some((launch.clone(), Instant::now()));
    assert_eq!(login("null")?.status(), 401);
    assert!(login(&url)?.json::<Value>()?["session"].is_string());
    assert_eq!(login(&url)?.status(), 401);
    Ok(())
}

#[test]
fn parallel_uploads_make_each_folder_once() {
    let (_tmp, h, _data) = fixture(false);
    let ids: Vec<String> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..8)
            .map(|_| s.spawn(|| h.google.folder("Jalantol/studio/archive/Kerja").unwrap()))
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).collect()
    });
    assert!(ids.iter().all(|id| *id == ids[0]), "{ids:?}");
    assert_eq!(
        h.google
            .find_folders("Jalantol/studio/archive/Kerja")
            .unwrap(),
        [ids[0].clone()]
    );
}

#[test]
fn restore_drive_reads_every_copy_of_a_folder() -> Result<()> {
    // Agents before 0.8.4 could make a folder twice when two uploads began at
    // once; each copy holds some of the files.
    let (tmp, h, _data) = fixture(false);
    fs::write(h.root.join("a.txt"), b"first copy")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    let studio = h.google.find_folders("Jalantol/studio")?;
    let parent = &studio[0];
    let tag = hex::encode(Sha256::digest(format!("{parent}/archive")));
    let copy = h.google.create_empty(
        &json!({"id":h.google.id()?,"name":"archive","parents":[parent],
        "mimeType":"application/vnd.google-apps.folder","appProperties":{"jt":tag}}),
    )?;
    let copy = copy["id"].as_str().unwrap().to_owned();
    h.google.create_empty(&json!({"id":h.google.id()?,"name":"b.txt","parents":[copy],
        "appProperties":{"jalantol":"plain-v1","length":"0","sha256":hex::encode(Sha256::digest(b""))}}))?;
    assert_eq!(h.google.find_folders("Jalantol/studio/archive")?.len(), 2);
    let list = rescue::list(&h.google, &pick("studio", None))?;
    assert!(
        list.contains("archive/a.txt") && list.contains("archive/b.txt"),
        "{list}"
    );
    let out = tmp.path().join("both");
    let report = rescue::restore_drive(&h.google, &pick("studio", None), &out, false, None)?;
    assert!(report.contains("2 of 2 files"), "{report}");
    assert_eq!(fs::read(out.join("archive/a.txt"))?, b"first copy");
    Ok(())
}

/// Six files of types the guard knows, as a person keeps them.
fn documents(root: &std::path::Path) -> Result<Vec<(String, Vec<u8>)>> {
    let files: Vec<(String, Vec<u8>)> = vec![
        (
            "Pajak/SPT.pdf".into(),
            [b"%PDF-1.7\n".as_slice(), &[1; 200]].concat(),
        ),
        (
            "Kerja/Laporan.docx".into(),
            [b"PK\x03\x04".as_slice(), &[2; 200]].concat(),
        ),
        (
            "Kerja/Anggaran.xlsx".into(),
            [b"PK\x03\x04".as_slice(), &[3; 200]].concat(),
        ),
        (
            "Foto/a.jpg".into(),
            [b"\xFF\xD8\xFF\xE0".as_slice(), &[4; 200]].concat(),
        ),
        (
            "Foto/b.png".into(),
            [b"\x89PNG\r\n".as_slice(), &[5; 200]].concat(),
        ),
        (
            "catatan.txt".into(),
            b"belanja: beras, telur, minyak".to_vec(),
        ),
    ];
    for (rel, bytes) in &files {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap())?;
        fs::write(p, bytes)?;
    }
    Ok(files)
}

/// What a ransomware run leaves: every file's contents replaced.
fn scramble(root: &std::path::Path, files: &[(String, Vec<u8>)]) -> Result<()> {
    for (i, (rel, bytes)) in files.iter().enumerate() {
        let noise: Vec<u8> = (0..bytes.len() + 16)
            .map(|n| ((n * 31 + i * 7) % 251) as u8)
            .collect();
        fs::write(root.join(rel), noise)?;
    }
    Ok(())
}

#[test]
fn an_upload_that_looks_like_ransomware_is_held_until_allowed() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let files = documents(&h.root)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    scramble(&h.root, &files)?;
    // The preview says so before anything is queued.
    let preview = h.scan("", "archive", "once", false, "")?;
    let warning = preview["guard"].as_str().unwrap_or_default();
    assert!(
        warning.contains("6 of the 6 files")
            && warning.contains("5 files no longer look like their type"),
        "{warning}"
    );
    let held = h
        .scan("", "archive", "once", true, "")
        .unwrap_err()
        .to_string();
    assert!(
        held.contains("held") && held.contains("Upload anyway"),
        "{held}"
    );
    assert_eq!(h.insights()?["held"].as_array().unwrap().len(), 1);
    assert_eq!(
        h.insights()?["snapshots"].as_array().unwrap().len(),
        1,
        "nothing new was recorded"
    );
    // A schedule retrying logs it once.
    assert!(h.scan("", "archive", "once", true, "").is_err());
    let logged = h.insights()?["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["op"] == "guard")
        .count();
    assert_eq!(logged, 1);
    // Upload anyway lets one upload through and clears the alert.
    h.allow_changes("", "archive")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    assert!(h.insights()?["held"].as_array().unwrap().is_empty());
    // Putting the good files back is not held: they are earlier versions.
    for (rel, bytes) in &files {
        fs::write(h.root.join(rel), bytes)?;
    }
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    Ok(())
}

#[test]
fn ordinary_edits_additions_and_deletions_are_not_held() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let files = documents(&h.root)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // One document edited, its type intact.
    fs::write(
        h.root.join(&files[1].0),
        [b"PK\x03\x04".as_slice(), &[9; 300]].concat(),
    )?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // Many new files: an import, not damage.
    for n in 0..12 {
        fs::write(
            h.root.join(format!("Foto/new-{n}.jpg")),
            [b"\xFF\xD8\xFF\xE0".as_slice(), &[n; 50]].concat(),
        )?;
    }
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // Most files deleted, nothing added.
    for n in 0..12 {
        fs::remove_file(h.root.join(format!("Foto/new-{n}.jpg")))?;
    }
    for (rel, _) in &files[..4] {
        fs::remove_file(h.root.join(rel))?;
    }
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    assert!(h.insights()?["held"].as_array().unwrap().is_empty());
    Ok(())
}

#[test]
fn renamed_or_retyped_files_are_held() -> Result<()> {
    // Renamed to .locked: the originals are gone and new names appeared.
    let (_tmp, h, _data) = fixture(false);
    let files = documents(&h.root)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    for (rel, bytes) in &files {
        fs::remove_file(h.root.join(rel))?;
        fs::write(
            h.root.join(format!("{rel}.locked")),
            bytes.iter().rev().copied().collect::<Vec<_>>(),
        )?;
    }
    let held = h
        .scan("", "archive", "once", true, "")
        .unwrap_err()
        .to_string();
    assert!(held.contains("changed or were renamed"), "{held}");
    // A few files that stopped looking like their type, in a big folder.
    let (_tmp, h, _data) = fixture(false);
    let files = documents(&h.root)?;
    for n in 0..20 {
        fs::write(h.root.join(format!("note-{n}.txt")), format!("note {n}"))?;
    }
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    scramble(&h.root, &files[..3])?;
    let held = h
        .scan("", "archive", "once", true, "")
        .unwrap_err()
        .to_string();
    assert!(
        held.contains("3 files no longer look like their type") && !held.contains("at once"),
        "{held}"
    );
    Ok(())
}

#[test]
fn uploads_go_to_the_oldest_copy_of_a_folder() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    fs::write(h.root.join("a.txt"), b"first")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // A copy an agent before 0.8.4 might have made.
    let parent = h.google.find_folders("Jalantol/studio")?[0].clone();
    let tag = hex::encode(Sha256::digest(format!("{parent}/archive")));
    h.google.create_empty(
        &json!({"id":h.google.id()?,"name":"archive","parents":[parent],
        "mimeType":"application/vnd.google-apps.folder","appProperties":{"jt":tag}}),
    )?;
    let copies = h.google.find_folders("Jalantol/studio/archive")?;
    assert_eq!(copies.len(), 2);
    for round in 0..3 {
        h.google.forget_folders();
        fs::write(
            h.root.join(format!("new-{round}.txt")),
            format!("round {round}"),
        )?;
        h.scan("", "archive", "once", true, "")?;
        while h.work()? {}
    }
    let names = |id: &str| -> Result<Vec<String>> {
        Ok(h.google
            .children(id)?
            .iter()
            .filter_map(|c| c["name"].as_str().map(String::from))
            .collect())
    };
    let oldest = names(&copies[0])?;
    assert!(
        (0..3).all(|r| oldest.contains(&format!("new-{r}.txt"))),
        "{oldest:?}"
    );
    assert!(names(&copies[1])?.is_empty());
    Ok(())
}

#[test]
fn two_programs_creating_a_folder_settle_on_one() {
    let (_tmp, h, _data) = fixture(false);
    let other = google::Google::fake(h.google.base().to_owned());
    let ids: Vec<String> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..8)
            .map(|n| {
                let g = if n % 2 == 0 { &h.google } else { &other };
                s.spawn(move || g.folder("Jalantol/studio/archive/Kerja").unwrap())
            })
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).collect()
    });
    assert!(ids.iter().all(|id| *id == ids[0]), "{ids:?}");
}

#[test]
fn the_timeline_finds_the_run_that_changed_everything_and_compare_proves_it() -> Result<()> {
    for encrypted in [true, false] {
        let (tmp, h, _data) = fixture(encrypted);
        let files = documents(&h.root)?;
        h.scan("", "archive", "once", true, "")?;
        while h.work()? {}
        // Ransomware, and someone chose Upload anyway.
        scramble(&h.root, &files)?;
        fs::write(h.root.join("BACA-INI.txt"), b"bayar tebusan")?;
        h.allow_changes("", "archive")?;
        h.scan("", "archive", "once", true, "")?;
        while h.work()? {}
        let studio = pick("studio", None);
        let timeline = rescue::timeline(&h.google, &studio)?;
        let rows: Vec<&str> = timeline.lines().skip(1).take(2).collect();
        assert!(timeline.contains("2 runs, 7 files"), "{timeline}");
        assert!(
            !rows[0].contains("changed at once")
                && rows[1].contains("6 of 6 earlier files changed at once"),
            "{timeline}"
        );
        let before = rows[1]
            .split("--before ")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap();
        let clean = rescue::Pick {
            device: "studio",
            dest: None,
            before: Some(rescue::parse_before(before)?),
            key: None,
        };
        // The damaged folder, against the backup before the attack.
        let key = h.backup.as_deref();
        let report = rescue::compare(&h.google, &clean, &h.root, key, false)?;
        assert!(
            report.contains("6 files compared")
                && report.contains("0 same, 6 different, 0 missing"),
            "{report}"
        );
        assert!(
            report.contains("NOT IN BACKUP  BACA-INI.txt")
                && report.contains("1 file here is not in the backup"),
            "{report}"
        );
        // Restored from before the attack, it is the same as the files were.
        let out = tmp.path().join(format!("pulihan-{encrypted}"));
        rescue::restore_drive(&h.google, &clean, &out, false, key)?;
        for (rel, bytes) in &files {
            assert_eq!(&fs::read(out.join("archive").join(rel))?, bytes);
        }
        let report = rescue::compare(&h.google, &clean, &out, key, false)?;
        assert!(
            report.contains("6 same, 0 different, 0 missing"),
            "{report}"
        );
        // Same size, different bytes: only a hash tells.
        fs::write(
            out.join("archive/catatan.txt"),
            b"belanja: beras, telur, MINYAK",
        )?;
        let report = rescue::compare(&h.google, &clean, &out, key, false)?;
        assert!(
            report.contains("DIFFERENT  archive/catatan.txt\n")
                && report.contains("5 same, 1 different"),
            "{report}"
        );
        // --quick looks at names and sizes only, and says so.
        let report = rescue::compare(&h.google, &clean, &out, None, true)?;
        assert!(
            report.contains("by name and size: 6 same, 0 different"),
            "{report}"
        );
    }
    Ok(())
}

#[test]
fn backups_trashed_outside_jalantol_are_reported_until_restored() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    fs::write(h.root.join("a.txt"), b"alpha")?;
    h.scan("", "data", "once", true, "")?;
    while h.work()? {}
    let j = h.version(1)?;
    // Someone, or something, trashes the backup in Drive.
    h.google.move_to_trash(&j.remote)?;
    let mut m = h.google.meta(&j.remote)?.unwrap();
    assert_eq!(m["trashed"], true);
    let page = json!({"newStartPageToken":"b","changes":[{"fileId":j.remote,"file":m}]});
    h.changes_page(&page)?;
    h.changes_page(&page)?;
    let info = h.insights()?;
    assert_eq!(
        (info["trashed"].as_u64(), info["invalid"].as_u64()),
        (Some(1), Some(1))
    );
    let alerts: Vec<String> = info["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["op"] == "trash")
        .map(|e| e["detail"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(alerts.len(), 1, "reported once: {alerts:?}");
    assert!(
        alerts[0].contains(
            "1 backup copy was moved to the Drive Trash outside Jalantol (e.g. a.txt). Restore it from"
        ),
        "{alerts:?}"
    );
    // A check of every copy keeps the reason.
    h.audit()?;
    assert_eq!(h.insights()?["trashed"], 1);
    // Restored from the Trash: the alert goes away.
    m["trashed"] = json!(false);
    h.changes_page(&json!({"newStartPageToken":"c","changes":[{"fileId":j.remote,"file":m}]}))?;
    let info = h.insights()?;
    assert_eq!(
        (info["trashed"].as_u64(), info["invalid"].as_u64()),
        (Some(0), Some(0))
    );
    Ok(())
}

/// Text files of a type the guard cannot check by its header.
fn tables(root: &std::path::Path, n: usize) -> Result<Vec<(String, Vec<u8>)>> {
    let mut files = vec![];
    for i in 0..n {
        let rel = format!("Data/tabel-{i:02}.csv");
        let bytes: Vec<u8> = (0..80)
            .flat_map(|r| format!("{i},{r},barang-{r},{}\n", r * 7 % 13).into_bytes())
            .collect();
        fs::create_dir_all(root.join("Data"))?;
        fs::write(root.join(&rel), &bytes)?;
        files.push((rel, bytes));
    }
    Ok(files)
}

/// Bytes that look like encrypted data.
fn noise(len: usize, seed: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    let mut block = Sha256::digest([seed]);
    while out.len() < len {
        out.extend_from_slice(&block);
        block = Sha256::digest(block);
    }
    out.truncate(len);
    out
}

#[test]
fn ransomware_that_encrypts_a_little_each_night_is_held() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let files = tables(&h.root, 40)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // A fifth of the files each night: never half at once.
    let edit = |range: std::ops::Range<usize>| -> Result<()> {
        for (rel, bytes) in &files[range] {
            fs::write(
                h.root.join(rel),
                [bytes.as_slice(), b"9,9,ubah,9\n"].concat(),
            )?;
        }
        Ok(())
    };
    edit(0..8)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    edit(8..16)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    edit(16..24)?;
    let held = h
        .scan("", "archive", "once", true, "")
        .unwrap_err()
        .to_string();
    assert!(
        held.contains("24 of the 40 files in the last backup changed within a day"),
        "{held}"
    );
    // Upload anyway: what was looked at no longer counts.
    h.allow_changes("", "archive")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    edit(24..32)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    Ok(())
}

#[test]
fn files_of_any_type_that_now_look_encrypted_are_held() -> Result<()> {
    assert!(guard::looks_random(&noise(4096, 1)));
    assert!(!guard::looks_random(&tables_bytes()));
    assert!(!guard::looks_random(&noise(500, 1)), "too short to judge");
    assert!(guard::sampled_type("Data/a.csv") && guard::sampled_type("x/model.safetensors"));
    assert!(
        !guard::sampled_type("a.zip")
            && !guard::sampled_type("a.pdf")
            && !guard::sampled_type("Makefile")
    );

    let (_tmp, h, _data) = fixture(false);
    let files = tables(&h.root, 10)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // Three at once.
    for (i, (rel, bytes)) in files[..3].iter().enumerate() {
        fs::write(h.root.join(rel), noise(bytes.len(), i as u8))?;
    }
    let held = h
        .scan("", "archive", "once", true, "")
        .unwrap_err()
        .to_string();
    assert!(held.contains("3 files now look encrypted"), "{held}");
    h.allow_changes("", "archive")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // One a night: held on the third within a week.
    for (n, (rel, bytes)) in files[3..6].iter().enumerate() {
        fs::write(h.root.join(rel), noise(bytes.len(), 10 + n as u8))?;
        let result = h.scan("", "archive", "once", true, "");
        if n < 2 {
            result?;
            while h.work()? {}
        } else {
            let held = result.unwrap_err().to_string();
            assert!(
                held.contains("1 file now looks encrypted")
                    && held.contains("3 files stopped looking like their type this week"),
                "{held}"
            );
        }
    }
    Ok(())
}

fn tables_bytes() -> Vec<u8> {
    (0..200)
        .flat_map(|r| format!("{r},barang-{r},{}\n", r * 7 % 13).into_bytes())
        .collect()
}

#[test]
fn the_same_ransom_note_in_several_folders_holds_an_upload() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    documents(&h.root)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // A readme in one folder, and Markdown readmes anywhere, are ordinary.
    fs::write(h.root.join("Kerja/README.txt"), b"catatan proyek")?;
    for d in ["Pajak", "Kerja", "Foto"] {
        fs::write(h.root.join(d).join("README.md"), b"# folder")?;
    }
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    for d in ["Pajak", "Kerja", "Foto"] {
        fs::write(h.root.join(d).join("HOW_TO_DECRYPT.txt"), b"pay")?;
    }
    let held = h
        .scan("", "archive", "once", true, "")
        .unwrap_err()
        .to_string();
    assert!(
        held.contains("a new file named HOW_TO_DECRYPT.txt appeared in 3 folders"),
        "{held}"
    );
    Ok(())
}

#[test]
fn the_guard_can_be_strict_or_off_per_folder() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let files = documents(&h.root)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    let touch = |range: std::ops::Range<usize>, n: u8| -> Result<()> {
        for (rel, bytes) in &files[range] {
            fs::write(h.root.join(rel), [bytes.as_slice(), &[n; 8]].concat())?;
        }
        Ok(())
    };
    // Normal: three of six edited documents are ordinary work.
    assert_eq!(h.guard_mode("", "archive")?, guard::Mode::Normal);
    touch(0..3, 1)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // Strict: the same is held.
    h.set_guard_mode("", "archive", guard::Mode::Strict)?;
    touch(3..6, 2)?;
    let preview = h.scan("", "archive", "once", false, "")?;
    assert_eq!(preview["guard_mode"], "strict");
    assert!(preview["guard"].is_string(), "{preview}");
    assert!(h.scan("", "archive", "once", true, "").is_err());
    assert_eq!(h.insights()?["held"].as_array().unwrap().len(), 1);
    // Off: nothing is held, and turning it off clears the hold.
    h.set_guard_mode("", "archive", guard::Mode::Off)?;
    assert!(h.insights()?["held"].as_array().unwrap().is_empty());
    scramble(&h.root, &files)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    assert!(guard::Mode::parse("loose").is_err());
    Ok(())
}

#[test]
fn folders_held_at_the_same_moment_all_stay_held() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    std::thread::scope(|s| {
        for n in 0..16 {
            let h = &h;
            s.spawn(move || {
                h.hold(&json!({"source": "", "dest": format!("folder-{n}"), "reason": "test"}))
                    .unwrap()
            });
        }
    });
    assert_eq!(h.holds()?.len(), 16);
    std::thread::scope(|s| {
        for n in (0..16).step_by(2) {
            let h = &h;
            s.spawn(move || h.release("", &format!("folder-{n}")).unwrap());
        }
    });
    assert_eq!(h.holds()?.len(), 8);
    Ok(())
}

#[test]
fn releasing_a_held_upload_needs_approval() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let files = documents(&h.root)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    scramble(&h.root, &files)?;
    assert!(h.scan("", "archive", "once", true, "").is_err());
    let vault = [8u8; 32];
    let release = || status::holds_command(&h.dir, &vault, "studio", Some("archive"), "");
    let ask = |v: Value| h.dashboard(&v);
    let upload = json!({"op":"queue","device":"studio","source":"","dest":"archive","rule":"once","token":"none"});
    let with = |k: &str, value: Value| {
        let mut v = upload.clone();
        v[k] = value;
        v
    };
    // Nobody approves: every way past the guard is closed, and nothing changes.
    security::PERSON.set((false, true));
    let allow = json!({"op":"allow","device":"studio","source":"","dest":"archive"});
    for v in [
        allow.clone(),
        with("allow", json!(true)),
        with("guard", json!("off")),
    ] {
        let e = ask(v).unwrap_err().to_string();
        assert!(e.starts_with("refused to "), "{e}");
    }
    assert!(release().is_err());
    assert_eq!(h.guard_mode("", "archive")?, guard::Mode::Normal);
    assert_eq!(h.holds()?.len(), 1);
    assert!(!h.take_allowance("", "archive")?);
    // An ordinary upload, or a stricter guard, asks nothing.
    for v in [upload.clone(), with("guard", json!("strict"))] {
        let e = ask(v).unwrap_err().to_string();
        assert!(!e.starts_with("refused to "), "{e}");
    }
    // Nobody to ask: a server can still be released, and the log says how.
    security::PERSON.set((false, false));
    release()?;
    assert!(h.take_allowance("", "archive")?);
    ask(allow.clone())?;
    assert!(h.take_allowance("", "archive")?);
    h.flush_log();
    let logged: i64 = h.db().query_row(
        "SELECT count(*) FROM events WHERE detail LIKE '%nobody is signed in at the screen%'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(logged, 2);
    // Other sensitive actions have no such exception.
    assert!(h.step_up("kit").is_err());
    security::PERSON.set((true, true));
    ask(allow)?;
    assert!(h.take_allowance("", "archive")?);
    Ok(())
}

#[test]
fn run_ids_never_repeat_and_keep_their_program_salt() {
    let ids: Vec<i64> = (0..2000).map(|_| scan::run_id()).collect();
    assert!(ids.windows(2).all(|w| w[1] > w[0]));
    assert!(ids.iter().all(|i| i % 1000 == ids[0] % 1000));
    let ms = ids[0] / 1000;
    assert!((ms - chrono::Utc::now().timestamp_millis()).abs() < 60_000);
}

#[test]
fn status_and_holds_work_from_the_command_line() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let files = documents(&h.root)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    let vault = [8u8; 32];
    let (text, todo) = status::status(&h.dir, &vault, "studio")?;
    assert_eq!(todo, 0, "{text}");
    assert!(text.contains("Nothing needs attention."), "{text}");
    scramble(&h.root, &files)?;
    assert!(h.scan("", "archive", "once", true, "").is_err());
    let (text, todo) = status::status(&h.dir, &vault, "studio")?;
    assert_eq!(todo, 1, "{text}");
    assert!(
        text.contains("Held uploads: 1") && text.contains("archive: 6 of the 6 files"),
        "{text}"
    );
    let list = status::holds_command(&h.dir, &vault, "studio", None, "")?;
    assert!(list.starts_with("archive: 6 of the 6 files"), "{list}");
    assert!(status::holds_command(&h.dir, &vault, "studio", Some("other"), "").is_err());
    let allowed = status::holds_command(&h.dir, &vault, "studio", Some("archive"), "")?;
    assert!(allowed.contains("allowed once"), "{allowed}");
    // The agent takes the allowance like the dashboard's Upload anyway.
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    let (text, todo) = status::status(&h.dir, &vault, "studio")?;
    assert_eq!(todo, 0, "{text}");
    let (json_text, todo) = status::status_with(&h.dir, &vault, "studio", None, None, true)?;
    assert_eq!(todo, 0, "{json_text}");
    let parsed: Value = serde_json::from_str(&json_text)?;
    assert_eq!(parsed["device"], "studio");
    assert_eq!(parsed["needs_attention"], false);
    assert_eq!(parsed["stale"], false);
    // Backdate snapshots and confirm --max-age flags a stale backup without overflowing on huge durations.
    h.db().execute("UPDATE snapshots SET at=at-7200", [])?;
    let (stale_json, stale_todo) = status::status_with(
        &h.dir,
        &vault,
        "studio",
        Some(std::time::Duration::from_secs(3600)),
        None,
        true,
    )?;
    assert_eq!(stale_todo, 1, "{stale_json}");
    let stale_val: Value = serde_json::from_str(&stale_json)?;
    assert_eq!(stale_val["stale"], true);
    assert_eq!(stale_val["needs_attention"], true);
    let (_, huge_todo) = status::status_with(
        &h.dir,
        &vault,
        "studio",
        Some(std::time::Duration::from_secs(u64::MAX)),
        None,
        false,
    )?;
    assert_eq!(huge_todo, 0);
    let holds_json = status::holds_command_with(&h.dir, &vault, "studio", None, "", true)?;
    assert_eq!(holds_json, "[]");
    Ok(())
}

#[test]
fn peer_tls_restricts_key_and_flags_expiring_certs() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let vault = *h.vault;
    let tls_dir = h.dir.join("identity");
    let peer_dir = h.dir.join("peer-id");
    // Short-lived 15-day cert triggers the < 30 day warning.
    peer_tls::generate(&tls_dir, "127.0.0.1".parse()?, Some(15))?;
    peer_tls::generate(&peer_dir, "127.0.0.1".parse()?, None)?;
    fs::copy(peer_dir.join("public.pem"), tls_dir.join("peers/spark.pem"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(tls_dir.join("key.pem"))?.permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "key.pem must be owner-only (0600)");
    }
    let certs = peer_tls::inspect_dir(&tls_dir)?;
    assert_eq!(certs.len(), 2);
    assert_eq!(certs[0].name, "local");
    assert!(certs[0].expiring_soon);
    assert!(!certs[0].expired);
    assert_eq!(certs[1].name, "spark");
    assert!(!certs[1].expiring_soon);

    let (json_text, todo) =
        status::status_with(&h.dir, &vault, "studio", None, Some(&tls_dir), true)?;
    assert!(todo >= 1, "{json_text}");
    let v: Value = serde_json::from_str(&json_text)?;
    assert_eq!(v["needs_attention"], true);
    assert_eq!(v["tls_certs"].as_array().unwrap().len(), 2);
    assert_eq!(v["tls_certs"][0]["expiring_soon"], true);
    let todo_msg = v["todo"][0].as_str().unwrap_or_default();
    assert!(
        todo_msg.contains("peers/studio.next.pem") && !todo_msg.contains("peers/local.next.pem"),
        "{todo_msg}"
    );
    // Identity evaluates expiry dynamically against the current clock, not only at load time.
    let loaded = peer_tls::Identity::load(&tls_dir, &["spark".into()])?;
    let now_ts = now();
    let far_future = now_ts + 40 * 86400;
    let at_now = loaded.cert_summaries_at(now_ts);
    let at_future = loaded.cert_summaries_at(far_future);
    assert!(at_now[0].expiring_soon && !at_now[0].expired);
    assert!(at_future[0].expired && !at_future[0].expiring_soon);
    Ok(())
}

#[test]
fn retention_cli_previews_and_applies_pruning() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let vault = *h.vault;
    let p = Prefs {
        keep_daily: 1,
        keep_weekly: 1,
        keep_monthly: 1,
        keep_versions: 1,
        ..Default::default()
    };
    h.set("prefs", &serde_json::to_string(&p)?)?;
    // Create three snapshots on distinct months so retention keeps 1 and prunes 2.
    for (i, ts) in [1_700_000_000i64, 1_705_000_000, 1_710_000_000]
        .into_iter()
        .enumerate()
    {
        fs::write(h.root.join("doc.txt"), format!("version-{i}"))?;
        h.scan("", "Archive", "once", true, "")?;
        while h.work()? {}
        let snap: i64 = h
            .db()
            .query_row("SELECT max(id) FROM snapshots", [], |r| r.get(0))?;
        h.db()
            .execute("UPDATE snapshots SET at=? WHERE id=?", params![ts, snap])?;
    }
    let preview = reliability::retention_cli(&h.dir, &vault, "studio", false, false, None, true)?;
    let pv: Value = serde_json::from_str(&preview)?;
    assert_eq!(pv["applied"], false);
    assert_eq!(pv["snapshots"].as_array().unwrap().len(), 2);
    assert_eq!(pv["versions"].as_array().unwrap().len(), 2);

    let applied = reliability::retention_cli(&h.dir, &vault, "studio", true, false, None, true)?;
    let av: Value = serde_json::from_str(&applied)?;
    assert_eq!(av["applied"], true);
    assert_eq!(av["snapshots"].as_array().unwrap().len(), 2);
    assert_eq!(av["versions"].as_array().unwrap().len(), 2);

    let after = reliability::retention_cli(&h.dir, &vault, "studio", false, false, None, true)?;
    let after_v: Value = serde_json::from_str(&after)?;
    assert_eq!(after_v["snapshots"].as_array().unwrap().len(), 0);
    assert_eq!(after_v["versions"].as_array().unwrap().len(), 0);
    Ok(())
}

#[test]
fn the_timeline_shows_files_renamed_by_ransomware() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let files = documents(&h.root)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // Each file encrypted into a new name, the original deleted.
    for (i, (rel, bytes)) in files.iter().enumerate() {
        fs::write(
            h.root.join(format!("{rel}.locked")),
            noise(bytes.len(), i as u8),
        )?;
        fs::remove_file(h.root.join(rel))?;
    }
    let held = h
        .scan("", "archive", "once", true, "")
        .unwrap_err()
        .to_string();
    assert!(held.contains("6 of the 6 files"), "{held}");
    h.allow_changes("", "archive")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    let timeline = rescue::timeline(&h.google, &pick("studio", None))?;
    let row = timeline.lines().nth(2).unwrap();
    assert!(
        timeline.starts_with("Run started        Files    New  Changed  Renamed")
            && row.contains("      6      0        0        6  --before")
            && row.contains("<- 6 of 6 earlier files renamed at once"),
        "{timeline}"
    );
    Ok(())
}

#[test]
fn hidden_names_reveal_nothing_and_restore_with_the_key() -> Result<()> {
    let (tmp, h, data) = fixture_with(true, true);
    let key = *h.backup.as_deref().unwrap();
    fs::create_dir_all(h.root.join("Klien Rahasia/2026"))?;
    fs::write(h.root.join("Klien Rahasia/2026/kontrak.pdf"), "isi kontrak")?;
    fs::write(h.root.join("Klien Rahasia/catatan.txt"), "catatan")?;
    // The same contents under another path become a `.jtref` marker.
    fs::write(h.root.join("Klien Rahasia/salinan.txt"), "catatan")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // Nothing Drive stores names a file, a folder or a guessable path.
    {
        let s = data.lock().unwrap();
        let mut hidden = 0;
        for m in s.meta.values() {
            let text = m.to_string();
            for word in [
                "Rahasia",
                "2026/",
                "kontrak",
                "catatan",
                "salinan",
                "\"archive",
            ] {
                assert!(!text.contains(word), "{word}: {text}");
            }
            for path in [
                "archive/Klien Rahasia/catatan.txt",
                "archive/Klien Rahasia/salinan.txt",
            ] {
                assert!(!text.contains(&hex::encode(Sha256::digest(path))), "{text}");
            }
            hidden += usize::from(m["name"].as_str().is_some_and(|n| n.starts_with("jt1~")));
        }
        // Three folders and three objects.
        assert_eq!(hidden, 6);
    }
    // A second run finds its folders again and uploads nothing twice.
    let before = data.lock().unwrap().meta.len();
    fs::write(h.root.join("Klien Rahasia/baru.txt"), "baru")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    assert_eq!(data.lock().unwrap().meta.len(), before + 1);

    let locked = rescue::list(&h.google, &pick("studio", None)).unwrap_err();
    assert!(locked.to_string().contains("hidden names"), "{locked}");
    let with = |dest, key| rescue::Pick {
        key: Some(key),
        ..pick("studio", dest)
    };
    assert!(rescue::list(&h.google, &with(None, &[1; 32])).is_err());
    for dest in [None, Some("archive")] {
        let out = tmp.path().join(format!("out-{}", dest.is_some()));
        let report = rescue::restore_drive(&h.google, &with(dest, &key), &out, false, Some(&key))?;
        assert!(report.contains("4 of 4 files"), "{report}");
        let folder = out.join("archive/Klien Rahasia");
        assert_eq!(fs::read(folder.join("2026/kontrak.pdf"))?, b"isi kontrak");
        assert_eq!(fs::read(folder.join("salinan.txt"))?, b"catatan");
    }
    // An object somebody renamed in Drive is still noticed.
    let object = h.version(1)?;
    let meta = h.google.meta(&object.remote)?.unwrap();
    assert!(object.same(&meta));
    let mut renamed = meta.clone();
    renamed["name"] = json!("lain.jtenc");
    assert!(!object.same(&renamed));
    Ok(())
}

/// Turning the option on later leaves earlier uploads where they are, and one
/// restore brings back both.
#[test]
fn hidden_and_plain_names_restore_together() -> Result<()> {
    let (tmp, h, _data) = fixture(true);
    let key = *h.backup.as_deref().unwrap();
    fs::write(h.root.join("lama.txt"), "lama")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    let google = &h.google;
    let hidden = transfer::hide_path(&key, "archive/baru.txt")?;
    let (folder, name) = hidden.split_once('/').unwrap();
    let parent = google.folder(&format!("Jalantol/studio/{folder}"))?;
    google.create_empty(&json!({"id":google.id()?,"name":format!("{name}.jtenc"),
        "parents":[parent],"mimeType":"application/octet-stream","appProperties":{
        "jalantol":"encrypted-v2","length":"0",
        "path":hex::encode(Sha256::digest(&hidden))}}))?;
    let list = rescue::list(
        google,
        &rescue::Pick {
            key: Some(&key),
            ..pick("studio", None)
        },
    )?;
    assert!(
        list.contains("archive/lama.txt") && list.contains("archive/baru.txt"),
        "{list}"
    );
    assert!(!list.contains("renamed"), "{list}");
    // A file that only looks like a hidden name keeps it.
    for name in ["jt1~notes.txt", "jt1~", "jt1~YWJj"] {
        assert!(matches!(
            transfer::show_name(Some(&key), "", name),
            transfer::Name::Plain
        ));
    }
    let _ = tmp;
    Ok(())
}

#[test]
fn upload_anyway_is_allowed_to_paired_devices_that_may_upload() {
    assert!(security::allowed("browse,upload", "allow"));
    assert!(!security::allowed("browse", "allow"));
    assert!(!security::allowed("status", "allow"));
}

#[test]
fn losing_the_drive_copies_does_not_look_like_ransomware() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    documents(&h.root)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    h.db()
        .execute("INSERT INTO invalid SELECT id,'trashed' FROM jobs", [])?;
    h.scan("", "archive", "once", true, "")?;
    assert!(h.holds()?.is_empty());
    Ok(())
}

#[test]
fn an_unused_upload_anyway_does_not_cover_a_later_change() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let files = documents(&h.root)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    h.allow_changes("", "archive")?;
    h.scan("", "archive", "once", true, "")?;
    scramble(&h.root, &files)?;
    assert!(h.scan("", "archive", "once", true, "").is_err());
    Ok(())
}

#[test]
fn excluded_files_do_not_hide_renamed_ones() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let files = documents(&h.root)?;
    for n in 0..10 {
        fs::write(h.root.join(format!("Kerja/scratch-{n}.tmp")), b"x")?;
    }
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    for (rel, _) in &files {
        fs::rename(h.root.join(rel), h.root.join(format!("{rel}.locked")))?;
        fs::write(h.root.join(format!("{rel}.locked")), format!("x{rel}"))?;
    }
    let held = h
        .scan("", "archive", "once", true, "")
        .unwrap_err()
        .to_string();
    assert!(held.contains("changed or were renamed"), "{held}");
    Ok(())
}

#[test]
fn ransomware_that_renames_a_few_files_at_a_time_is_held() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let files = tables(&h.root, 40)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    let mut held = None;
    for (pass, batch) in files.chunks(8).enumerate() {
        for (rel, bytes) in batch {
            fs::remove_file(h.root.join(rel))?;
            fs::write(
                h.root.join(format!("{rel}.locked")),
                [bytes.as_slice(), rel.as_bytes()].concat(),
            )?;
        }
        if let Err(e) = h.scan("", "archive", "once", true, "") {
            held = Some((pass, e.to_string()));
            break;
        }
        while h.work()? {}
    }
    let (pass, why) = held.context("never held")?;
    assert!(pass <= 2 && why.contains("within a day"), "{pass}: {why}");
    Ok(())
}

#[test]
fn files_that_never_matched_their_type_can_be_edited() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    documents(&h.root)?;
    let exports = ["Kerja/a.xls", "Kerja/b.xls", "Kerja/c.xls"];
    for (n, rel) in exports.iter().enumerate() {
        fs::write(h.root.join(rel), format!("<html><table>{n}</table></html>"))?;
    }
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    for (n, rel) in exports.iter().enumerate() {
        fs::write(
            h.root.join(rel),
            format!("<html><table>{n} edited</table></html>"),
        )?;
    }
    h.scan("", "archive", "once", true, "")?;
    assert!(h.holds()?.is_empty());
    Ok(())
}

#[test]
fn slow_rename_encrypt_is_held_while_benign_archives_are_not() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    let files = tables(&h.root, 40)?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // Compressing or encrypting 3 files with legitimate outer extensions is not held.
    for (i, ext) in ["gz", "gpg", "age"].iter().enumerate() {
        let rel = &files[i].0;
        fs::remove_file(h.root.join(rel))?;
        let mut bytes = noise(4096, (i + 1) as u8);
        if *ext == "gz" {
            bytes[0] = 0x1F;
            bytes[1] = 0x8B;
        }
        fs::write(h.root.join(format!("{rel}.{ext}")), bytes)?;
    }
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    assert!(h.holds()?.is_empty());
    // Slowly renaming 3 files to .locked with encrypted bytes (1 per scan) is held on the 3rd.
    let mut held = None;
    for (i, (rel, _)) in files.iter().enumerate().take(6).skip(3) {
        fs::remove_file(h.root.join(rel))?;
        fs::write(
            h.root.join(format!("{rel}.locked")),
            noise(4096, (i + 10) as u8),
        )?;
        if let Err(e) = h.scan("", "archive", "once", true, "") {
            held = Some((i, e.to_string()));
            break;
        }
        while h.work()? {}
    }
    let (at, why) = held.context("slow rename-encrypt was never held")?;
    assert_eq!(at, 5, "expected hold on 3rd file: {why}");
    assert!(
        why.contains("looks encrypted") || why.contains("stopped looking like their type"),
        "{why}"
    );
    Ok(())
}

#[test]
fn drive_faults_are_sorted_by_what_they_mean_for_the_queue() {
    use google::{Fault, fault};
    assert_eq!(
        fault("retry: Drive HTTP 503 (backendError)"),
        Fault::Transient
    );
    assert_eq!(fault("hold: Paused"), Fault::Hold);
    assert_eq!(
        fault("Google authorization expired. Run drive login, then use Reconnect"),
        Fault::SignIn
    );
    assert_eq!(
        fault("Google sign-in expired or was revoked (invalid_grant). Apps …"),
        Fault::SignIn
    );
    assert_eq!(
        fault("Drive is full (storageQuotaExceeded). Free space in Google Drive"),
        Fault::Full
    );
    assert_eq!(fault("Drive HTTP 404 Not Found (notFound)"), Fault::File);
    // A scrub only calls what the bytes prove "damaged".
    let damaged = |s: &str| reliability::damaged_copy(&anyhow::anyhow!("{s}"));
    assert!(damaged("download checksum failed"));
    assert!(damaged("wrong key or damaged encrypted record"));
    assert!(!damaged("Drive HTTP 403 Forbidden (downloadQuotaExceeded)"));
    assert!(!damaged(
        "Google authorization expired. Run drive login, then use Reconnect"
    ));
    assert!(!damaged("original backup key required"));
}

#[test]
fn a_full_drive_or_expired_sign_in_holds_the_queue_instead_of_failing_it() -> Result<()> {
    use std::sync::atomic::Ordering::Relaxed;
    let states = |h: &Hub| -> Result<Vec<String>> {
        Ok(h.db()
            .prepare("SELECT state FROM jobs ORDER BY id")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    };
    for (status, reason) in [
        (StatusCode::FORBIDDEN, "storageQuotaExceeded"),
        (StatusCode::UNAUTHORIZED, "authError"),
    ] {
        let (_tmp, h, data) = fixture(false);
        for name in ["a.txt", "b.txt", "c.txt"] {
            fs::write(h.root.join(name), name)?;
        }
        h.scan("", "archive", "once", true, "")?;
        data.lock().unwrap().refuse = Some((status, reason));
        assert!(h.work()?);
        // One try, then every worker waits: nothing goes to review.
        assert!(!h.work()?, "{reason}: the queue must be held");
        assert_eq!(states(&h)?, ["queued", "queued", "queued"], "{reason}");
        assert!(!h.config("health")?.unwrap_or_default().is_empty());
        // A working check proves the sign-in, not free space.
        h.reconcile()?;
        assert_eq!(
            h.runtime.account_hold.load(Relaxed) > now(),
            status == StatusCode::FORBIDDEN,
            "{reason}"
        );
        // Time passes, the cause is gone, the held jobs go on.
        data.lock().unwrap().refuse = None;
        h.runtime.account_hold.store(1, Relaxed);
        h.db().execute("UPDATE jobs SET next=0", [])?;
        while h.work()? {}
        assert_eq!(h.runtime.account_hold.load(Relaxed), 0);
        assert_eq!(states(&h)?, ["done", "done", "done"], "{reason}");
    }
    // Jobs that went to review for a sign-in before this release come back
    // after a working check (Reconnect runs one).
    let (_tmp, h, _data) = fixture(false);
    fs::write(h.root.join("a.txt"), "a")?;
    h.scan("", "archive", "once", true, "")?;
    h.db().execute(
        "UPDATE jobs SET state='review',error='Google authorization expired. Run drive login, then use Reconnect'",
        [],
    )?;
    h.reconcile()?;
    assert_eq!(states(&h)?, ["queued"]);
    while h.work()? {}
    assert_eq!(states(&h)?, ["done"]);
    Ok(())
}

#[test]
fn a_failing_test_restore_never_stops_scheduled_backups() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    fs::write(h.root.join("small.txt"), b"proof")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // The restore folder is on a disk that was unplugged.
    fs::remove_dir_all(&h.restore)?;
    h.db().execute(
        "INSERT INTO schedules(source,dest,rule,next) VALUES ('','archive','daily@03:00',1)",
        [],
    )?;
    // The scheduler's order: the test restore first, the schedules after it.
    h.periodic("test restore", || h.monthly_test_restore());
    h.periodic("schedules", || h.schedules());
    let next: i64 = h
        .db()
        .query_row("SELECT next FROM schedules", [], |r| r.get(0))?;
    assert!(next > now(), "the schedule ran: {next}");
    // The failure is on record, for the tray and `drive status --check`.
    let tasks = status::Attention::read(&h.db())?.tasks;
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    assert_eq!(tasks[0].0, "test restore");
    let proof: Value = serde_json::from_str(&h.config("proven")?.context("no proof")?)?;
    assert_eq!(proof["ok"], false, "{proof}");
    assert!(h.tray_summary()?["attention"].as_u64() >= Some(1));
    // It is tried again a day later, not every ten seconds, and keeps saying so.
    let retry: i64 = h.config("sample_retry")?.context("no retry")?.parse()?;
    assert!(retry > now() + 3600);
    assert!(h.monthly_test_restore().is_err());
    h.periodic("test restore", || h.monthly_test_restore());
    assert_eq!(status::Attention::read(&h.db())?.tasks.len(), 1);
    // Back on a plugged-in disk, the next try passes and the alert clears.
    fs::create_dir(&h.restore)?;
    h.set("sample_retry", "1")?;
    h.periodic("test restore", || h.monthly_test_restore());
    assert!(status::Attention::read(&h.db())?.tasks.is_empty());
    Ok(())
}

#[test]
fn a_file_waiting_in_review_does_not_hold_every_snapshot_open() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    fs::write(h.root.join("a.txt"), "a")?;
    fs::write(h.root.join("b.txt"), "b")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    // a.txt changed and its upload ended in review.
    fs::write(h.root.join("a.txt"), "a, changed")?;
    h.scan("", "archive", "once", true, "")?;
    h.db()
        .execute("UPDATE jobs SET state='review' WHERE state='queued'", [])?;
    fs::write(h.root.join("b.txt"), "b, changed")?;
    h.scan("", "archive", "once", true, "")?;
    while h.work()? {}
    let (snap, files, unfinished): (i64, i64, bool) = h.db().query_row(
        "SELECT s.id,(SELECT count(*) FROM members WHERE snap=s.id),
                EXISTS(SELECT 1 FROM unfinished WHERE snap=s.id)
         FROM snapshots s ORDER BY id DESC LIMIT 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    assert!(!unfinished);
    assert_eq!(files, 2, "a.txt keeps its last backed-up version");
    let ready: Option<i64> = h
        .db()
        .query_row("SELECT max(id) FROM ready_snapshots", [], |r| r.get(0))?;
    assert_eq!(ready, Some(snap));
    Ok(())
}

#[test]
fn hashes_are_cached_only_for_files_that_held_still() -> Result<()> {
    let (_tmp, h, _data) = fixture(false);
    fs::write(h.root.join("doc.txt"), "the final text")?;
    h.scan("", "archive", "once", false, "")?;
    let f = fs::File::open(h.root.join("doc.txt"))?;
    let st = scan::stamp(&f)?;
    let cached: Vec<(i64, i64, String)> = h
        .db()
        .prepare("SELECT size,modified,hash FROM hash_cache WHERE path='doc.txt'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    if st.change == 0 || st.file_id.is_empty() {
        assert!(cached.is_empty());
        return Ok(());
    }
    assert_eq!(
        cached,
        [(
            st.size as i64,
            st.modified as i64,
            hex::encode(Sha256::digest(b"the final text"))
        )]
    );
    // The cache is only written when the stamps before and after the read agree.
    let mut moved = scan::stamp(&f)?;
    assert!(scan::same_stamp(&st, &moved));
    moved.modified += 1;
    assert!(!scan::same_stamp(&st, &moved));
    Ok(())
}

#[test]
fn a_cancelled_upload_gives_back_its_budget() -> Result<()> {
    let (_tmp, h, data) = fixture(true);
    fs::write(
        h.root.join("big.bin"),
        vec![7u8; transfer::CHUNK as usize * 2 + 5],
    )?;
    h.scan("", "archive", "once", true, "")?;
    data.lock().unwrap().interrupt = true;
    h.work()?;
    let (state, j) = job(&h)?;
    assert_eq!(state, "queued");
    let id: i64 = h
        .db()
        .query_row("SELECT max(id) FROM jobs", [], |r| r.get(0))?;
    let reserved = j.reservation.is_some();
    h.control(id, "cancel")?;
    assert_eq!(h.accounting()?["pending"], 0, "{}", h.accounting()?);
    if reserved {
        assert!(job(&h)?.1.reservation.is_none());
    }
    Ok(())
}

#[test]
fn a_restore_resumes_only_into_a_folder_a_restore_made() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let live = tmp.path().join("Documents");
    fs::create_dir(&live)?;
    fs::write(live.join("report.txt"), "newer local edit")?;
    assert!(catalog::begin_restore(&live, true).is_err());
    // A new restore leaves its mark; an interrupted one can go on.
    let out = tmp.path().join("Restored");
    fs::create_dir(&out)?;
    catalog::begin_restore(&out, false)?;
    fs::write(out.join("a.txt"), "restored")?;
    catalog::begin_restore(&out, true)?;
    catalog::end_restore(&out);
    assert!(catalog::begin_restore(&out, true).is_err());
    Ok(())
}
