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
    id: usize,
    files: BTreeMap<String, Vec<u8>>,
    finished: BTreeMap<String, bool>,
    interrupt: bool,
    expired: bool,
    lost: bool,
    corrupt: bool,
    corrupt_download: bool,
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
        s.id += 1;
        return Json(json!({"ids":[format!("item{}",s.id)]})).into_response();
    }
    if url == "/drive/v3/files" {
        if method == Method::GET {
            return Json(json!({"files":[{"id":"folder"}]})).into_response();
        }
        let m: Value = serde_json::from_slice(&body).unwrap();
        let key = m["id"].as_str().unwrap().to_owned();
        s.files.insert(key.clone(), vec![]);
        s.finished.insert(key.clone(), true);
        return metadata(&s, &key);
    }
    if url == "/upload/drive/v3/files" {
        let m: Value = serde_json::from_slice(&body).unwrap();
        let key = m["id"].as_str().unwrap().to_owned();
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
    if uri.query() == Some("alt=media") {
        if s.corrupt_download {
            return b"wrong".to_vec().into_response();
        }
        return s.files[id].clone().into_response();
    }
    metadata(&s, id)
}
fn metadata(s: &Store, id: &str) -> Response {
    let bytes = &s.files[id];
    Json(json!({"id":id,"parents":["folder"],"size":bytes.len().to_string(),"sha256Checksum":if s.corrupt{"bad".into()}else{hex::encode(Sha256::digest(bytes))}})).into_response()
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
        google: google::Google::fake(base),
        account: Mutex::new(account()),
        root,
        restore,
        dir,
        device: "studio".into(),
        vault: [8; 32],
        backup: Some([9; 32]),
        encrypted,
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
    let mut out = Vec::new();
    j.read_back(&h, &mut out)?;
    assert_eq!(out, file);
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
    h.work()?;
    assert_eq!(job(&h)?.0, "review");
    let mut p = h.prefs()?;
    p.budget = 1;
    h.set("prefs", &serde_json::to_string(&p)?)?;
    h.db().execute("UPDATE usage SET sent=999999999", [])?;
    assert!(h.reserve(2)?["hold"].is_string());
    assert_eq!(h.usage()?, 999999999);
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
        .execute("UPDATE jobs SET error='retry: timeout'", [])?;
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
    a.pair = Some(key.clone());
    let c = Arc::get_mut(&mut coordinator).unwrap();
    c.device = "master".into();
    c.peers.insert("studio".into(), url2.clone());
    c.runtime.keys.insert("studio".into(), key);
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
    assert_eq!(coordinator.version(1)?.remote, satellite.version(1)?.remote);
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
        assert_eq!(data.lock().unwrap().id, 1);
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
    let (_dir, h, _data) = fixture(false);
    fs::create_dir(h.root.join("Footage")).unwrap();
    fs::write(
        h.root.join("Footage").join("Sunrise.mov"),
        vec![9; 9_000_000],
    )
    .unwrap();
    fs::write(h.root.join("Notes.txt"), b"example").unwrap();
    let (l, url) = listener();
    println!("Test dashboard {url}");
    h.start();
    runtime().block_on(async {
        let _ =
            tokio::time::timeout(Duration::from_secs(90), web::serve(l, "demo".into(), h)).await;
    });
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
    catalog::restore_kit(
        &kit,
        &dest,
        &key,
        h.backup.as_ref(),
        &h.google,
        Some(1),
        None,
    )?;
    assert_eq!(fs::read(dest.join("model.onnx"))?, b"first");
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
    let dest = h
        .restore
        .join(result["run"].as_str().unwrap())
        .join("model.onnx");
    for _ in 0..200 {
        if dest.is_file() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::read(dest)?, b"first");
    assert_eq!(fs::read(h.root.join("model.onnx"))?, b"new");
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
    agent.google = google::Google::new(auth::Credentials::load(&base, &auth::vault(false)?)?)?;
    agent.account = Mutex::new(agent.google.account()?);
    agent.device = format!("test-{}", hex::encode(auth::random::<5>()?));
    agent.backup = Some(auth::random()?);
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
    assert!(legacy.exists());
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
