use reqwest::blocking::Client;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant, SystemTime},
};
use tempfile::{TempDir, tempdir};

const BIN: &str = env!("CARGO_BIN_EXE_jalantol");
const KEY: &str = "1234567890abcdef1234567890abcdef";

/// Jalantol's data folder for every process these tests start, so sync
/// state and host IDs never land in the real one.
fn state() -> &'static Path {
    static DIR: std::sync::OnceLock<TempDir> = std::sync::OnceLock::new();
    DIR.get_or_init(|| tempdir().unwrap()).path()
}

/// Where a sync keeps the state of the local folder `folder`.
fn folder_state(folder: &Path) -> std::path::PathBuf {
    let id = sha(folder
        .canonicalize()
        .unwrap()
        .as_os_str()
        .as_encoded_bytes());
    state().join("sync").join(&id[..32])
}

struct Server(Child, String, #[allow(dead_code)] TempDir);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Server {
    fn start_args(root: &Path, extra: &[&str]) -> Self {
        let cache = tempdir().unwrap();
        let mut command = Command::new(BIN);
        command
            .env("JALANTOL_TOKEN", KEY)
            .env("JALANTOL_CACHE_DIR", cache.path())
            .env("JALANTOL_STATE_DIR", state())
            .arg("serve")
            .arg(root)
            .args(["--port", "0"])
            .args(extra);
        let mut server = Server(
            command.stdout(Stdio::piped()).spawn().unwrap(),
            String::new(),
            cache,
        );
        let lines = BufReader::new(server.0.stdout.take().unwrap()).lines();
        for line in lines {
            let line = line.unwrap();
            if let Some(url) = line.strip_prefix("Open: ") {
                server.1 = url.trim_end_matches('/').to_owned();
            }
            if line.starts_with("Press Ctrl") {
                break;
            }
        }
        assert!(server.1.starts_with("http://127.0.0.1:"));
        server
    }
    fn start(root: &Path, write: bool) -> Self {
        Self::start_with(root, write, &[])
    }
    fn start_with(root: &Path, write: bool, env: &[(&str, &str)]) -> Self {
        let cache = tempdir().unwrap();
        let mut command = Command::new(BIN);
        command
            .env("JALANTOL_TOKEN", KEY)
            .env("JALANTOL_CACHE_DIR", cache.path())
            .env("JALANTOL_STATE_DIR", cache.path().join("state"))
            .envs(env.iter().copied())
            .arg("serve")
            .arg(root)
            .args(["--port", "0"]);
        if write {
            command.arg("--write");
        }
        let mut server = Server(
            command.stdout(Stdio::piped()).spawn().unwrap(),
            String::new(),
            cache,
        );
        let lines = BufReader::new(server.0.stdout.take().unwrap()).lines();
        for line in lines {
            let line = line.unwrap();
            if let Some(url) = line.strip_prefix("Open: ") {
                server.1 = url.trim_end_matches('/').to_owned();
            }
            if line.starts_with("Press Ctrl") {
                break;
            }
        }
        assert!(server.1.starts_with("http://127.0.0.1:"));
        server
    }
    fn command(&self, cwd: &Path, action: &str, args: &[&str]) -> Command {
        let mut command = Command::new(BIN);
        command
            .env("JALANTOL_TOKEN", KEY)
            .env("JALANTOL_STATE_DIR", state())
            .current_dir(cwd)
            .args([action, &self.1[7..]])
            .args(args);
        command
    }
    fn run(&self, cwd: &Path, action: &str, args: &[&str], success: bool) -> String {
        self.run_env(cwd, action, args, &[], success)
    }
    fn run_env(
        &self,
        cwd: &Path,
        action: &str,
        args: &[&str],
        env: &[(&str, &str)],
        success: bool,
    ) -> String {
        let out = self
            .command(cwd, action, args)
            .envs(env.iter().copied())
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success, "{action} {args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }
    fn addr(&self) -> &str {
        &self.1[7..]
    }
}

fn client() -> Client {
    Client::builder().no_proxy().build().unwrap()
}

fn noise(len: usize, mut state: u64) -> Vec<u8> {
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect()
}

fn sha(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn temps(dir: &Path) -> Vec<String> {
    let mut found = vec![];
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let name = entry.file_name().into_string().unwrap();
        if entry.file_type().unwrap().is_dir() {
            found.extend(temps(&entry.path()));
        } else if name.starts_with(".jalantol-") && (name.ends_with(".part") || name.len() == 16) {
            found.push(name);
        }
    }
    found
}

fn set_age(path: &Path, secs: u64) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(secs))
        .unwrap();
}

/// Send a request head and part of a body, then hang up.
fn partial_put(addr: &str, query: &str, declared: usize, body: &[u8]) {
    let mut socket = TcpStream::connect(addr).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(socket, "PUT /file?{query} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {KEY}\r\nContent-Length: {declared}\r\nConnection: close\r\n\r\n").unwrap();
    socket.write_all(body).unwrap();
    socket.shutdown(Shutdown::Write).unwrap();
    let _ = socket.read_to_end(&mut vec![]);
}

/// `/stats` once `count` downloads are in it, or after five seconds. A client
/// has the last byte just before the share counts the download.
fn stats_after_downloads(c: &Client, url: &str, count: u64) -> serde_json::Value {
    let asked = Instant::now();
    loop {
        let request = c.get(format!("{url}/stats")).bearer_auth(KEY);
        let stats: serde_json::Value = request.send().unwrap().json().unwrap();
        if stats["downloads"].as_u64() >= Some(count) || asked.elapsed() > Duration::from_secs(5) {
            return stats;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn two_way_sync_handles_new_edits_and_conflicts() {
    let client = tempdir().unwrap();
    let cwd = client.path();
    let folder = cwd.join("pair");
    let host = tempdir().unwrap();
    let remote = host.path();
    let server = Server::start(remote, true);
    fs::write(remote.join("hello"), "first").unwrap();
    let args = ["pair", "--two-way"];
    server.run(cwd, "sync", &["pair", "--two-way", "--dry-run"], true);
    assert!(!folder.exists());
    server.run(cwd, "sync", &args, true);
    assert_eq!(fs::read_to_string(folder.join("hello")).unwrap(), "first");
    fs::write(folder.join("hello"), "local").unwrap();
    fs::write(folder.join("new"), "from client").unwrap();
    server.run(cwd, "sync", &args, true);
    assert_eq!(fs::read_to_string(remote.join("hello")).unwrap(), "local");
    assert_eq!(
        fs::read_to_string(remote.join("new")).unwrap(),
        "from client"
    );
    fs::write(remote.join("hello"), "remote").unwrap();
    fs::remove_file(folder.join("new")).unwrap();
    server.run(cwd, "sync", &args, true);
    assert!(folder.join("new").exists());
    assert_eq!(fs::read_to_string(folder.join("hello")).unwrap(), "remote");
    fs::write(remote.join("hello"), "their edit").unwrap();
    fs::write(folder.join("hello"), "my edit").unwrap();
    for _ in 0..2 {
        assert!(server.run(cwd, "sync", &args, false).contains("CONFLICT"));
        assert_eq!(
            fs::read_to_string(remote.join("hello")).unwrap(),
            "their edit"
        );
        assert_eq!(fs::read_to_string(folder.join("hello")).unwrap(), "my edit");
    }
    fs::write(folder.join("hello"), "their edit").unwrap();
    server.run(cwd, "sync", &args, true);
    assert_eq!(fs::read_dir(remote).unwrap().count(), 2);
    server.run(cwd, "sync", &["pair", "--two-way", "--replace"], false);
}

#[test]
fn two_way_first_run_preserves_both_versions() {
    let local = tempdir().unwrap();
    let host = tempdir().unwrap();
    fs::write(local.path().join("sample"), "here").unwrap();
    fs::write(host.path().join("sample"), "there").unwrap();
    let s = Server::start(host.path(), true);
    s.run(local.path(), "sync", &[".", "--two-way"], false);
    assert_eq!(
        fs::read_to_string(local.path().join("sample")).unwrap(),
        "here"
    );
    assert_eq!(
        fs::read_to_string(host.path().join("sample")).unwrap(),
        "there"
    );
}

#[test]
fn browser_and_read_only() {
    let tmp = tempdir().unwrap();
    fs::write(tmp.path().join("Hi there.txt"), "example").unwrap();
    fs::write(tmp.path().join(".env"), "hidden").unwrap();
    let s = Server::start(tmp.path(), false);
    let c = client();
    for resource in ["/", "/app.js", "/style.css"] {
        assert!(
            c.get(format!("{}{resource}", s.1))
                .send()
                .unwrap()
                .text()
                .unwrap()
                .len()
                > 100
        );
    }
    for resource in ["/list", "/file?path=Hi%20there.txt"] {
        assert_eq!(
            c.get(format!("{}{resource}", s.1)).send().unwrap().status(),
            401
        );
    }
    // A folder that is gone is 404, so the page can go up a level; a path
    // that is not allowed stays 400.
    for (query, status) in [
        ("path=Gone", 404),
        ("path=Gone&limit=50", 404),
        ("path=../up", 400),
        ("path=Hi%20there.txt&limit=50", 400),
    ] {
        let res = c
            .get(format!("{}/list?{query}", s.1))
            .bearer_auth(KEY)
            .send()
            .unwrap();
        assert_eq!(res.status(), status, "{query}");
    }
    let url = format!("{}/download", s.1);
    for (key, status) in [("bad", 401), (KEY, 200)] {
        let res = c
            .post(&url)
            .form(&[("key", key), ("path", "Hi there.txt")])
            .send()
            .unwrap();
        assert_eq!(res.status(), status);
        if status == 200 {
            assert!(
                res.headers()["content-disposition"]
                    .to_str()
                    .unwrap()
                    .contains("attachment")
            );
            assert_eq!(res.text().unwrap(), "example");
        }
    }
    for path in ["../secret", ".env", "a\\b", "C:/data", "../"] {
        assert_eq!(
            c.get(format!("{}/file", s.1))
                .bearer_auth(KEY)
                .query(&[("path", path)])
                .send()
                .unwrap()
                .status(),
            400
        );
    }
    assert!(!s.run(tmp.path(), "ls", &[], true).contains(".env"));
    s.run(tmp.path(), "send", &["Hi there.txt", "test.txt"], false);
    assert!(!tmp.path().join("test.txt").exists());
}

#[test]
fn copy_and_sync() {
    let local = tempdir().unwrap();
    let host = tempdir().unwrap();
    let s = Server::start(host.path(), true);
    let dir = local.path();
    let data = vec![0xba; 2_100_000];
    fs::write(dir.join("sample.bin"), &data).unwrap();
    fs::write(dir.join("empty"), "").unwrap();
    s.run(dir, "send", &["sample.bin", "sub/冬 & #.bin"], true);
    s.run(dir, "send", &["empty", "sub/zero"], true);
    s.run(dir, "send", &["empty", "sub/冬 & #.bin"], false);
    s.run(dir, "get", &["sub/冬 & #.bin", "saved"], true);
    assert_eq!(fs::read(dir.join("saved")).unwrap(), data);
    s.run(dir, "get", &["sub/zero", "saved"], false);
    s.run(dir, "sync", &["copy", "--dry-run"], true);
    assert!(!dir.join("copy").exists());
    s.run(dir, "sync", &["copy"], true);
    assert!(s.run(dir, "sync", &["copy"], true).contains("2 identical"));
    let changed = dir.join("copy/sub/zero");
    fs::write(&changed, "local changes").unwrap();
    fs::write(dir.join("copy/extra"), "extra").unwrap();
    s.run(dir, "sync", &["copy"], true);
    assert_eq!(fs::read_to_string(&changed).unwrap(), "local changes");
    s.run(dir, "sync", &["copy", "--replace"], true);
    assert_eq!(fs::read_to_string(&changed).unwrap(), "");
    assert!(dir.join("copy/extra").exists());
    fs::write(changed, "push").unwrap();
    s.run(dir, "sync", &["copy", "--push", "--replace"], true);
    assert_eq!(
        fs::read_to_string(host.path().join("sub/zero")).unwrap(),
        "push"
    );
    assert!(host.path().join("extra").exists());
}

#[test]
fn upload_preconditions() {
    let host = tempdir().unwrap();
    let s = Server::start(host.path(), true);
    let url = format!("{}/file", s.1);
    let c = client();
    for (query, code) in [
        ("path=a&hash=bad", 422),
        ("path=../x", 400),
        ("path=a", 201),
        ("path=a", 409),
        ("path=a&old=stale", 409),
    ] {
        let res = c
            .put(format!("{url}?{query}"))
            .bearer_auth(KEY)
            .body(query.to_owned())
            .send()
            .unwrap();
        assert_eq!(res.status(), code);
    }
    assert_eq!(fs::read_to_string(host.path().join("a")).unwrap(), "path=a");
    assert_eq!(fs::read_dir(host.path()).unwrap().count(), 1);
}

#[test]
fn incomplete_upload_is_not_published() {
    let dir = tempdir().unwrap();
    let server = Server::start(dir.path(), true);
    let addr = &server.1[7..];
    let mut socket = TcpStream::connect(addr).unwrap();
    socket
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    write!(socket, "PUT /file?path=partial HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {KEY}\r\nContent-Length: 1000\r\nConnection: close\r\n\r\nshort").unwrap();
    socket.shutdown(Shutdown::Write).unwrap();
    let _ = socket.read_to_end(&mut vec![]);
    assert!(!dir.path().join("partial").exists());
    server.run(dir.path(), "ls", &[], true);
}

#[test]
fn copy_and_sync_with_an_older_host_protocol() {
    // The same flows must keep working against hosts without the new features.
    let local = tempdir().unwrap();
    let host = tempdir().unwrap();
    let s = Server::start(host.path(), true);
    let dir = local.path();
    let legacy = [("JALANTOL_FEATURES", "")];
    let data = noise(5_000_000, 7);
    fs::write(dir.join("big"), &data).unwrap();
    s.run_env(dir, "send", &["big", "sub/big"], &legacy, true);
    s.run_env(dir, "get", &["sub/big", "saved"], &legacy, true);
    assert_eq!(fs::read(dir.join("saved")).unwrap(), data);
    s.run_env(dir, "sync", &["copy"], &legacy, true);
    let out = s.run_env(dir, "sync", &["copy"], &legacy, true);
    assert!(out.contains("1 identical"), "{out}");
    fs::write(dir.join("copy/sub/big"), "edit").unwrap();
    s.run_env(dir, "sync", &["copy", "--push", "--replace"], &legacy, true);
    assert_eq!(fs::read(host.path().join("sub/big")).unwrap(), b"edit");
    assert!(temps(host.path()).is_empty() && temps(dir).is_empty());
}

#[test]
fn merkle_sync_skips_identical_subtrees() {
    let local = tempdir().unwrap();
    let host = tempdir().unwrap();
    let h = host.path();
    for i in 0..12 {
        let dir = h.join(format!("d{}/e{}", i % 3, i % 2));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("f{i}")), format!("file {i}")).unwrap();
    }
    let s = Server::start(h, true);
    let res = client()
        .get(format!("{}/list?tree=true", s.1))
        .bearer_auth(KEY)
        .send()
        .unwrap();
    assert!(
        res.headers()["x-jalantol-features"]
            .to_str()
            .unwrap()
            .contains("tree")
    );
    let tree: serde_json::Value = res.json().unwrap();
    assert_eq!(tree["tree"].as_str().unwrap().len(), 64);
    assert!(
        tree["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["dir"] == true && e["hash"].is_string())
    );
    let cwd = local.path();
    s.run(cwd, "sync", &["copy"], true);
    // Files written in the last moments are never cached (their mtime could
    // still change unnoticed), so age the copies before the next scan.
    for i in 0..12 {
        set_age(&cwd.join(format!("copy/d{}/e{}/f{i}", i % 3, i % 2)), 60);
    }
    assert_eq!(
        fs::read_to_string(cwd.join("copy/d1/e0/f4")).unwrap(),
        "file 4"
    );
    let requests = |args: &[&str]| {
        let out = s
            .command(cwd, "sync", args)
            .env("JALANTOL_DEBUG", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let (stdout, stderr) = (
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        );
        (stdout, stderr)
    };
    let (out, debug) = requests(&["copy"]);
    assert!(out.contains("12 identical"), "{out}");
    // Nothing changed: the root hash alone settles it.
    assert!(
        debug.contains("Merkle comparison: 1 listing requests"),
        "{debug}"
    );
    // The cache lives with the folder's state, not in the folder.
    assert!(!cwd.join("copy/.jalantol-hashes.json").exists());
    let cache = fs::read_to_string(folder_state(&cwd.join("copy")).join("hashes.json")).unwrap();
    assert!(cache.contains("d1/e0/f4") && cache.contains(&sha(b"file 4")));
    fs::write(h.join("d2/e1/f5"), "changed").unwrap();
    let (out, debug) = requests(&["copy", "--replace"]);
    // Root, d2 and d2/e1 only.
    assert!(
        debug.contains("Merkle comparison: 3 listing requests"),
        "{debug}"
    );
    assert!(out.contains("UPDATE  d2/e1/f5"), "{out}");
    assert!(out.contains("11 identical"), "{out}");
    assert_eq!(
        fs::read_to_string(cwd.join("copy/d2/e1/f5")).unwrap(),
        "changed"
    );
    fs::write(cwd.join("copy/d0/new"), "mine").unwrap();
    s.run(cwd, "sync", &["copy", "--two-way"], true);
    assert_eq!(fs::read_to_string(h.join("d0/new")).unwrap(), "mine");
    let out = s.run(cwd, "sync", &["copy", "--two-way"], true);
    assert!(out.contains("0 sent, 0 received, 0 conflicts"), "{out}");
}

#[test]
fn downloads_carry_digests_and_ranges() {
    let host = tempdir().unwrap();
    fs::write(host.path().join("data"), "0123456789").unwrap();
    let s = Server::start(host.path(), false);
    let c = client();
    let get = |headers: &[(&str, &str)]| {
        let mut req = c.get(format!("{}/file?path=data", s.1)).bearer_auth(KEY);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        req.send().unwrap()
    };
    let hash = sha(b"0123456789");
    let etag = format!("\"sha256-{hash}\"");
    let res = get(&[]);
    assert_eq!(res.headers()["x-jalantol-sha256"], hash.as_str());
    assert_eq!(res.headers()["etag"], etag.as_str());
    assert_eq!(res.headers()["accept-ranges"], "bytes");
    assert!(
        res.headers()["repr-digest"]
            .to_str()
            .unwrap()
            .starts_with("sha-256=:")
    );
    assert_eq!(res.text().unwrap(), "0123456789");
    let res = get(&[("range", "bytes=2-4"), ("if-range", &etag)]);
    assert_eq!(res.status(), 206);
    assert_eq!(res.headers()["content-range"], "bytes 2-4/10");
    assert_eq!(res.text().unwrap(), "234");
    let res = get(&[("range", "bytes=2-4"), ("if-range", "\"sha256-stale\"")]);
    assert_eq!(res.status(), 200);
    assert_eq!(get(&[("if-match", "\"sha256-stale\"")]).status(), 412);
    assert_eq!(get(&[("range", "bytes=20-")]).status(), 416);
    let head = c
        .head(format!("{}/file?path=data", s.1))
        .bearer_auth(KEY)
        .send()
        .unwrap();
    assert_eq!(head.headers()["content-length"], "10");
    assert_eq!(head.headers()["x-jalantol-sha256"], hash.as_str());
}

/// A host file too large to read twice, by the limit the tests set.
fn large_file(host: &Path) -> Vec<u8> {
    let data = noise(3_000_000, 11);
    fs::write(host.join("big.bin"), &data).unwrap();
    // A hash is only remembered for a file that has settled.
    fs::File::options()
        .write(true)
        .open(host.join("big.bin"))
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(60))
        .unwrap();
    data
}

#[test]
fn large_downloads_are_hashed_on_the_way_and_checked() {
    let host = tempdir().unwrap();
    let out = tempdir().unwrap();
    let data = large_file(host.path());
    let s = Server::start_with(host.path(), false, &[("JALANTOL_HASH_FIRST_MAX", "1000")]);
    let c = client();
    let url = format!("{}/file?path=big.bin", s.1);
    let hash_now = || {
        let head = c.head(&url).bearer_auth(KEY).send().unwrap();
        head.headers()
            .get("x-jalantol-sha256")
            .map(|v| v.to_str().unwrap().to_owned())
    };
    // Not hashed first, and a part of it says nothing about the whole.
    assert_eq!(hash_now(), None);
    let part = c
        .get(&url)
        .bearer_auth(KEY)
        .header("range", "bytes=0-99")
        .send()
        .unwrap();
    assert_eq!(part.bytes().unwrap().len(), 100);
    assert_eq!(hash_now(), None);
    let done = s.command(out.path(), "get", &["big.bin"]).output().unwrap();
    let said = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "{said}");
    assert!(!said.contains("only the size"), "{said}");
    assert_eq!(fs::read(out.path().join("big.bin")).unwrap(), data);
    // The next download starts with the hash, so it can also resume.
    assert_eq!(hash_now(), Some(sha(&data)));
}

/// A host that sends "hello" without a hash and answers `after` when asked
/// for the hash once the file went out.
fn host_without_a_hash(after: &'static str) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        let mut sent = false;
        for socket in listener.incoming() {
            let mut socket = socket.unwrap();
            let mut first = String::new();
            let mut lines = BufReader::new(socket.try_clone().unwrap());
            lines.read_line(&mut first).unwrap();
            let mut line = String::new();
            while lines.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            let file = first.contains(" /file");
            let (status, extra, body) = if first.starts_with("GET") && file {
                sent = true;
                ("200 OK", "Content-Length: 5\r\n", "hello")
            } else if file && sent {
                (
                    after.split_once('|').unwrap().0,
                    after.split_once('|').unwrap().1,
                    "",
                )
            } else if file {
                ("200 OK", "Content-Length: 5\r\n", "")
            } else {
                ("404 Not Found", "Content-Length: 0\r\n", "")
            };
            let _ = write!(
                socket,
                "HTTP/1.1 {status}\r\n{extra}Connection: close\r\n\r\n{body}"
            );
        }
    });
    addr
}

#[test]
fn a_download_without_a_hash_is_checked_afterwards() {
    let get = |addr: &str, dir: &Path| {
        Command::new(BIN)
            .env("JALANTOL_TOKEN", KEY)
            .env("JALANTOL_STATE_DIR", state())
            .env("JALANTOL_PATIENCE", "1")
            .current_dir(dir)
            .args(["get", addr, "big.bin"])
            .output()
            .unwrap()
    };
    // Other bytes than the host has: refused, and nothing is left behind.
    let wrong = "200 OK|Content-Length: 5\r\nx-jalantol-sha256: 00000000000000000000000000000000\
                 00000000000000000000000000000000\r\n";
    let out = tempdir().unwrap();
    let done = get(&host_without_a_hash(wrong), out.path());
    let said = String::from_utf8_lossy(&done.stderr).into_owned();
    assert!(!done.status.success(), "{said}");
    assert!(said.contains("source changed during transfer"), "{said}");
    assert!(!out.path().join("big.bin").exists());
    // A host that cannot say keeps the download, and says what was checked.
    let gone = "403 Forbidden|Content-Length: 0\r\n";
    let done = get(&host_without_a_hash(gone), out.path());
    let said = String::from_utf8_lossy(&done.stderr).into_owned();
    assert!(done.status.success(), "{said}");
    assert!(
        said.contains("only the size of big.bin was checked"),
        "{said}"
    );
    assert_eq!(fs::read(out.path().join("big.bin")).unwrap(), b"hello");
}

#[test]
fn interrupted_downloads_resume_from_part_files() {
    let host = tempdir().unwrap();
    let local = tempdir().unwrap();
    let data = noise(5_000_000, 11);
    fs::write(host.path().join("big"), &data).unwrap();
    let s = Server::start(host.path(), false);
    let part = local
        .path()
        .join(format!(".jalantol-{}.part", &sha(&data)[..16]));
    fs::write(&part, &data[..1_000_000]).unwrap();
    s.run(local.path(), "get", &["big", "out"], true);
    assert_eq!(fs::read(local.path().join("out")).unwrap(), data);
    assert!(!part.exists());
    // A corrupt prefix is detected by the final hash and discarded.
    fs::write(&part, vec![0; 1_000_000]).unwrap();
    s.run(local.path(), "get", &["big", "again"], false);
    assert!(!part.exists() && !local.path().join("again").exists());
    s.run(local.path(), "get", &["big", "again"], true);
    assert_eq!(fs::read(local.path().join("again")).unwrap(), data);
}

#[test]
fn a_part_file_in_use_elsewhere_is_left_alone() {
    let host = tempdir().unwrap();
    let local = tempdir().unwrap();
    let data = noise(2_000_000, 12);
    fs::write(host.path().join("big"), &data).unwrap();
    let s = Server::start(host.path(), false);
    // Another download of the same content holds the shared part file.
    let shared = local
        .path()
        .join(format!(".jalantol-{}.part", &sha(&data)[..16]));
    let busy = fs::File::create(&shared).unwrap();
    busy.try_lock().unwrap();
    std::io::Write::write_all(&mut &busy, b"someone else's bytes").unwrap();
    s.run(local.path(), "get", &["big", "out"], true);
    assert_eq!(fs::read(local.path().join("out")).unwrap(), data);
    drop(busy);
    assert_eq!(fs::read(&shared).unwrap(), b"someone else's bytes");
}

#[test]
fn interrupted_uploads_resume() {
    let host = tempdir().unwrap();
    let s = Server::start(host.path(), true);
    let data = noise(3_000_000, 5);
    let hash = sha(&data);
    let c = client();
    let offset = || -> u64 {
        let v: serde_json::Value = c
            .get(format!("{}/resume?path=up&hash={hash}", s.1))
            .bearer_auth(KEY)
            .send()
            .unwrap()
            .json()
            .unwrap();
        v["offset"].as_u64().unwrap()
    };
    assert_eq!(offset(), 0);
    let query = format!("path=up&hash={hash}&size={}&offset=0", data.len());
    partial_put(s.addr(), &query, data.len(), &data[..1_200_000]);
    let start = Instant::now();
    while offset() == 0 && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let have = offset();
    assert!(have > 0 && have <= 1_200_000, "{have}");
    assert!(!host.path().join("up").exists());
    // The host refuses an offset ahead of it from the headers alone and closes
    // the connection, so a client still writing the body may only see a broken
    // pipe. Send the headers and a first byte, then read the answer.
    let ahead = have + 10;
    let mut socket = TcpStream::connect(s.addr()).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        socket,
        "PUT /file?path=up&hash={hash}&size={}&offset={ahead} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {KEY}\r\nContent-Length: {}\r\n\r\nx",
        data.len(),
        s.addr(),
        data.len() as u64 - ahead
    )
    .unwrap();
    let mut answer = String::new();
    let _ = socket.read_to_string(&mut answer);
    assert!(answer.starts_with("HTTP/1.1 416"), "{answer}");
    drop(socket);
    // All of it arrives, but the file it replaces is not what the sender
    // expected: the part stays, so the retry only has to commit it.
    fs::write(host.path().join("up"), "before").unwrap();
    let wrong = sha(b"something else");
    let refused = c
        .put(format!(
            "{}/file?path=up&hash={hash}&size={}&offset={have}&old={wrong}",
            s.1,
            data.len()
        ))
        .bearer_auth(KEY)
        .body(data[have as usize..].to_vec())
        .send()
        .unwrap();
    assert_eq!(refused.status(), 409);
    assert_eq!(offset(), data.len() as u64);
    let commit = c
        .put(format!(
            "{}/file?path=up&hash={hash}&size={}&offset={}&old={}",
            s.1,
            data.len(),
            data.len(),
            sha(b"before")
        ))
        .bearer_auth(KEY)
        .header("Content-Length", "0")
        .body(Vec::new())
        .send()
        .unwrap();
    assert_eq!(commit.status(), 201);
    assert_eq!(fs::read(host.path().join("up")).unwrap(), data);
    assert!(temps(host.path()).is_empty());
}

#[test]
fn large_edits_move_only_changed_chunks() {
    let local = tempdir().unwrap();
    let host = tempdir().unwrap();
    let s = Server::start(host.path(), true);
    let cwd = local.path();
    let work = cwd.join("work");
    fs::create_dir(&work).unwrap();
    let mut data = noise(10_000_000, 3);
    fs::write(work.join("big"), &data).unwrap();
    s.run(cwd, "sync", &["work", "--push"], true);
    data.splice(4_000_000..4_000_100, *b"local edit");
    fs::write(work.join("big"), &data).unwrap();
    let out = s.run(cwd, "sync", &["work", "--push", "--replace"], true);
    assert!(out.contains("DELTA  big"), "{out}");
    assert_eq!(fs::read(host.path().join("big")).unwrap(), data);
    data.splice(8_000_000..8_000_000, *b"remote insert");
    fs::write(host.path().join("big"), &data).unwrap();
    let out = s.run(cwd, "sync", &["work", "--replace"], true);
    assert!(out.contains("DELTA  big"), "{out}");
    assert_eq!(fs::read(work.join("big")).unwrap(), data);
    assert!(temps(host.path()).is_empty() && temps(cwd).is_empty());
}

#[test]
fn case_and_unicode_collisions_are_conflicts() {
    let local = tempdir().unwrap();
    let host = tempdir().unwrap();
    fs::write(host.path().join("Photo.txt"), "remote").unwrap();
    fs::write(host.path().join("cafe\u{301}"), "remote").unwrap();
    fs::write(local.path().join("photo.txt"), "local").unwrap();
    fs::write(local.path().join("café"), "local").unwrap();
    let s = Server::start(host.path(), true);
    let out = s.run(local.path(), "sync", &[".", "--two-way"], false);
    for name in ["Photo.txt", "photo.txt", "café"] {
        assert!(out.contains(&format!("CONFLICT  {name}")), "{out}");
    }
    assert_eq!(
        fs::read_to_string(host.path().join("Photo.txt")).unwrap(),
        "remote"
    );
    assert_eq!(
        fs::read_to_string(local.path().join("photo.txt")).unwrap(),
        "local"
    );
    let names = |dir: &Path| {
        fs::read_dir(dir)
            .unwrap()
            .filter(|e| {
                !e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with('.')
            })
            .count()
    };
    assert_eq!((names(host.path()), names(local.path())), (2, 2));
}

#[test]
fn one_failed_transfer_does_not_stop_the_rest() {
    let local = tempdir().unwrap();
    let host = tempdir().unwrap();
    fs::write(host.path().join("blocked"), "x").unwrap();
    fs::write(host.path().join("fine"), "y").unwrap();
    let cwd = local.path();
    // A folder where the file would go makes that one download fail.
    fs::create_dir_all(cwd.join("pair/blocked")).unwrap();
    let s = Server::start(host.path(), true);
    let out = s.run(cwd, "sync", &["pair", "--two-way"], false);
    assert!(out.contains("1 failed"), "{out}");
    assert_eq!(fs::read_to_string(cwd.join("pair/fine")).unwrap(), "y");
    // The success was recorded: only the failed path is attempted again.
    let out = s.run(cwd, "sync", &["pair", "--two-way"], false);
    assert!(
        out.contains("GET  blocked") && !out.contains("GET  fine"),
        "{out}"
    );
}

#[test]
fn second_sync_of_a_folder_fails_fast() {
    let local = tempdir().unwrap();
    let host = tempdir().unwrap();
    fs::write(host.path().join("a"), "x").unwrap();
    let s = Server::start(host.path(), true);
    let cwd = local.path();
    let mut first = s
        .command(cwd, "sync", &["pair", "--every", "60"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(first.stdout.take().unwrap()).lines();
    assert!(lines.any(|l| l.unwrap().contains("identical")));
    let out = s.command(cwd, "sync", &["pair"]).output().unwrap();
    let _ = first.kill();
    let _ = first.wait();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("already running"));
    s.run(cwd, "sync", &["pair"], true);
}

#[test]
fn stalled_uploads_time_out_and_leave_nothing() {
    let host = tempdir().unwrap();
    let s = Server::start_with(host.path(), true, &[("JALANTOL_UPLOAD_IDLE_SECS", "1")]);
    let addr = s.addr();
    let mut socket = TcpStream::connect(addr).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    write!(socket, "PUT /file?path=slow HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {KEY}\r\nContent-Length: 100\r\n\r\nonly ten b").unwrap();
    let mut response = String::new();
    let _ = socket.read_to_string(&mut response);
    assert!(response.starts_with("HTTP/1.1 408"), "{response}");
    assert_eq!(fs::read_dir(host.path()).unwrap().count(), 0);
}

#[test]
fn startup_sweeps_abandoned_temp_files() {
    let host = tempdir().unwrap();
    let h = host.path();
    fs::create_dir(h.join("sub")).unwrap();
    let old = [".jalantol-abc123", "sub/.jalantol-up-0123456789abcdef.part"];
    let keep = [".jalantol-fresh1", ".jalantol-hashes.json", "sub/data"];
    for name in old.iter().chain(&keep) {
        fs::write(h.join(name), "").unwrap();
    }
    for name in old.iter().chain(&keep[1..]) {
        set_age(&h.join(name), 7200);
    }
    // Part files are kept for a week, so an interrupted upload can resume.
    set_age(&h.join(old[1]), 8 * 86_400);
    let _s = Server::start(h, false);
    let start = Instant::now();
    while old.iter().any(|n| h.join(n).exists()) && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(old.iter().all(|n| !h.join(n).exists()));
    assert!(keep.iter().all(|n| h.join(n).exists()));
}

/// Open an upload that sends one byte and then waits, holding an upload slot.
fn held_upload(addr: &str, path: &str) -> TcpStream {
    let mut socket = TcpStream::connect(addr).unwrap();
    write!(socket, "PUT /file?path={path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {KEY}\r\nContent-Length: 1000000\r\n\r\nx").unwrap();
    socket
}

#[test]
fn busy_and_full_hosts_answer_before_reading_the_body() {
    let host = tempdir().unwrap();
    let s = Server::start_with(host.path(), true, &[("JALANTOL_UPLOAD_IDLE_SECS", "30")]);
    let url = format!("{}/file", s.1);
    let c = client();
    let put = |path: &str| {
        c.put(format!("{url}?path={path}"))
            .bearer_auth(KEY)
            .body("data")
            .send()
            .unwrap()
    };
    // Four large uploads take every slot: the fifth is told to retry, however small.
    let mut held: Vec<_> = (0..4)
        .map(|i| held_upload(s.addr(), &format!("held{i}")))
        .collect();
    // Until all four have reached the handler, a probe may still get a slot,
    // and a held upload arriving while that probe runs is itself refused. A
    // held upload the host already answered is replaced before probing again.
    let start = Instant::now();
    let busy = (0..).find_map(|n| {
        for (i, h) in held.iter_mut().enumerate() {
            h.set_nonblocking(true).unwrap();
            let answered = h.peek(&mut [0]).is_ok();
            h.set_nonblocking(false).unwrap();
            if answered {
                *h = held_upload(s.addr(), &format!("held{i}-{n}"));
            }
        }
        let res = put(&format!("probe{n}"));
        if res.status() == 429 || start.elapsed() > Duration::from_secs(10) {
            return Some(res);
        }
        std::thread::sleep(Duration::from_millis(100));
        None
    });
    let busy = busy.unwrap();
    assert_eq!(busy.status(), 429);
    assert!(busy.text().unwrap().contains("retry shortly"));
    // Hanging up frees the slots and leaves no staging files behind.
    drop(held);
    let start = Instant::now();
    while put("fifth").status() != 201 {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "slots never freed"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(
        fs::read_to_string(host.path().join("fifth")).unwrap(),
        "data"
    );
    let start = Instant::now();
    while !temps(host.path()).is_empty() && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(temps(host.path()), Vec::<String>::new());

    // More than the disk can hold is refused from the declared size alone.
    let addr = s.addr();
    let mut socket = TcpStream::connect(addr).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(socket, "PUT /file?path=huge HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {KEY}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", 1u64 << 60).unwrap();
    let mut response = vec![0; 512];
    let n = socket.read(&mut response).unwrap();
    let response = String::from_utf8_lossy(&response[..n]);
    assert!(response.starts_with("HTTP/1.1 507"), "{response}");
    assert!(!host.path().join("huge").exists());
}

/// Uploads in flight leave their unused slots to small files.
#[test]
fn small_uploads_run_beside_large_ones() {
    let host = tempdir().unwrap();
    let s = Server::start_with(host.path(), true, &[("JALANTOL_UPLOAD_IDLE_SECS", "30")]);
    let _held: Vec<_> = (0..3)
        .map(|i| held_upload(s.addr(), &format!("held{i}")))
        .collect();
    std::thread::sleep(Duration::from_millis(500));
    let url = format!("{}/file", s.1);
    let put = |path: &str, len: usize| {
        client()
            .put(format!("{url}?path={path}"))
            .bearer_auth(KEY)
            .body(vec![b'x'; len])
            .send()
            .unwrap()
            .status()
    };
    assert_eq!(put("small", 4), 201);
    assert_eq!(put("large", 300 * 1024), 201);
}

/// Ctrl+C (SIGINT) stops the host cleanly: it exits with success and removes
/// the staging file of an upload that was still open.
#[cfg(unix)]
#[test]
fn interrupt_stops_the_host_cleanly() {
    let host = tempdir().unwrap();
    let mut s = Server::start_with(host.path(), true, &[("JALANTOL_UPLOAD_IDLE_SECS", "60")]);
    let open = held_upload(s.addr(), "open");
    let start = Instant::now();
    while temps(host.path()).is_empty() && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!temps(host.path()).is_empty(), "upload never started");
    let pid = s.0.id().to_string();
    assert!(
        Command::new("kill")
            .args(["-INT", &pid])
            .status()
            .unwrap()
            .success()
    );
    let start = Instant::now();
    let status = loop {
        if let Some(status) = s.0.try_wait().unwrap() {
            break status;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "host did not stop"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    drop(open);
    assert!(status.success(), "{status}");
    assert_eq!(temps(host.path()), Vec::<String>::new());
    assert!(!host.path().join("open").exists());
}

#[test]
fn browser_listings_page_sort_and_search() {
    let host = tempdir().unwrap();
    fs::create_dir_all(host.path().join("shots/old")).unwrap();
    for name in ["a10", "a2", "b"] {
        fs::write(host.path().join(name), name).unwrap();
    }
    fs::write(host.path().join("shots/old/A-final"), "x").unwrap();
    let s = Server::start(host.path(), false);
    let get = |query: &str| -> serde_json::Value {
        client()
            .get(format!("{}/list?{query}", s.1))
            .bearer_auth(KEY)
            .send()
            .unwrap()
            .json()
            .unwrap()
    };
    let paths = |v: &serde_json::Value| -> Vec<String> {
        v["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["path"].as_str().unwrap().to_owned())
            .collect()
    };
    let first = get("limit=2");
    assert_eq!(paths(&first), ["shots", "a2"]);
    assert_eq!(first["total"], 4);
    assert_eq!(paths(&get("limit=2&offset=2")), ["a10", "b"]);
    assert_eq!(paths(&get("limit=9&q=A")), ["a2", "a10"]);
    assert_eq!(
        paths(&get("limit=9&q=a&deep=true")),
        ["shots/old/A-final", "a2", "a10"]
    );
    // Older clients ask without a limit and see what they always did.
    assert!(get("").get("total").is_none());
}

#[test]
fn chosen_files_and_folders_download_as_one_zip() {
    let host = tempdir().unwrap();
    fs::create_dir_all(host.path().join("in/sub")).unwrap();
    fs::write(host.path().join("in/sub/deep.txt"), "deep content").unwrap();
    fs::write(host.path().join("in/top.txt"), "top content").unwrap();
    let s = Server::start(host.path(), false);
    let post = |key: &str, paths: &str| {
        client()
            .post(format!("{}/archive", s.1))
            .form(&[("key", key), ("paths", paths)])
            .send()
            .unwrap()
    };
    let response = post(KEY, r#"["in/sub","in/top.txt"]"#);
    assert_eq!(response.status(), 200);
    let body = response.bytes().unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(body)).unwrap();
    let mut read = |name: &str| {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut zip.by_name(name).unwrap(), &mut text).unwrap();
        text
    };
    assert_eq!(read("sub/deep.txt"), "deep content");
    assert_eq!(read("top.txt"), "top content");
    assert_eq!(post("wrong", r#"["in"]"#).status(), 401);
    assert_eq!(post(KEY, r#"["../x"]"#).status(), 400);
    assert_eq!(post(KEY, "[]").status(), 400);
}

#[test]
fn assets_revalidate_and_text_is_compressed() {
    let host = tempdir().unwrap();
    fs::write(host.path().join("f"), vec![b'a'; 4096]).unwrap();
    let s = Server::start(host.path(), false);
    let c = client();
    let first = c.get(format!("{}/app.js", s.1)).send().unwrap();
    assert_eq!(first.headers()["cache-control"], "no-cache");
    let tag = first.headers()["etag"].clone();
    let again = c
        .get(format!("{}/app.js", s.1))
        .header("if-none-match", tag)
        .send()
        .unwrap();
    assert_eq!(again.status(), 304);
    let gzip = |path: &str| {
        c.get(format!("{}{path}", s.1))
            .header("accept-encoding", "gzip")
            .bearer_auth(KEY)
            .send()
            .unwrap()
    };
    assert_eq!(gzip("/app.js").headers()["content-encoding"], "gzip");
    let file = gzip("/file?path=f");
    assert!(!file.headers().contains_key("content-encoding"));
    assert_eq!(file.headers()["content-length"], "4096");
}

/// The desktop app stops a share by closing its stdin, since Windows cannot
/// send Ctrl+C to a windowless child.
#[test]
fn closing_stdin_stops_a_desktop_share() {
    let host = tempdir().unwrap();
    fs::write(host.path().join("a.txt"), "a").unwrap();
    let cache = tempdir().unwrap();
    let mut child = Command::new(BIN)
        .env_remove("JALANTOL_TOKEN")
        .env("JALANTOL_CACHE_DIR", cache.path())
        .env("JALANTOL_STATE_DIR", cache.path().join("state"))
        .args(["serve", "--port", "0", "--write", "--desktop-child"])
        .arg(host.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let (mut url, mut key) = (String::new(), String::new());
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        if let Some(u) = line.strip_prefix("Open: ") {
            url = u.trim_end_matches('/').to_owned();
        }
        if let Some(k) = line.strip_prefix("Access key: ") {
            key = k.to_owned();
        }
        if line.starts_with("Press Ctrl") {
            break;
        }
    }
    // A fresh key is generated for every desktop share.
    assert_eq!(key.len(), 48);
    let listed = client()
        .get(format!("{url}/list?path="))
        .bearer_auth(&key)
        .send()
        .unwrap();
    assert!(listed.status().is_success());
    drop(child.stdin.take());
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "share did not stop"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "{status}");
    assert!(TcpStream::connect(&url[7..]).is_err());
}

#[test]
fn max_change_stops_a_sync_that_would_spread_damage() {
    let local = tempdir().unwrap();
    let host = tempdir().unwrap();
    for n in 0..4 {
        fs::write(
            host.path().join(format!("doc-{n}.txt")),
            format!("good {n}"),
        )
        .unwrap();
    }
    let s = Server::start(host.path(), true);
    let dir = local.path();
    // Two-way, so the later two-way run has an agreement to compare with.
    s.run(
        dir,
        "sync",
        &["copy", "--two-way", "--max-change", "30"],
        true,
    );
    // Three of four files scrambled on the host.
    for n in 0..3 {
        fs::write(
            host.path().join(format!("doc-{n}.txt")),
            format!("scrambled {n}"),
        )
        .unwrap();
    }
    let stopped = |args: &[&str]| {
        let out = s.command(dir, "sync", args).output().unwrap();
        assert_eq!(out.status.code(), Some(5), "{out:?}");
        String::from_utf8(out.stderr).unwrap()
    };
    let err = stopped(&["copy", "--replace", "--max-change", "30"]);
    assert!(
        err.contains("overwrite or delete 3 of the 4 files in this folder (75%)"),
        "{err}"
    );
    assert_eq!(
        fs::read_to_string(dir.join("copy/doc-0.txt")).unwrap(),
        "good 0"
    );
    // Two-way sees the same: the share changed, this folder did not.
    stopped(&["copy", "--two-way", "--max-change", "30"]);
    // Pushing scrambled local files is stopped too.
    for n in 0..3 {
        fs::write(dir.join(format!("copy/doc-{n}.txt")), format!("bad {n}")).unwrap();
    }
    let err = stopped(&["copy", "--push", "--replace", "--max-change", "50"]);
    assert!(err.contains("files on the share"), "{err}");
    assert_eq!(
        fs::read_to_string(host.path().join("doc-3.txt")).unwrap(),
        "good 3"
    );
    // A limit the change fits under lets it through.
    s.run(
        dir,
        "sync",
        &["copy", "--replace", "--max-change", "80"],
        true,
    );
    assert_eq!(
        fs::read_to_string(dir.join("copy/doc-0.txt")).unwrap(),
        "scrambled 0"
    );
}

/// Files in `dir`'s trash, relative to the day's folder.
fn trashed(dir: &Path) -> Vec<String> {
    let mut found = vec![];
    let Ok(days) = fs::read_dir(dir.join(".jalantol-trash")) else {
        return found;
    };
    for day in days.flatten() {
        let mut stack = vec![day.path()];
        while let Some(at) = stack.pop() {
            for entry in fs::read_dir(&at).unwrap().flatten() {
                if entry.file_type().unwrap().is_dir() {
                    stack.push(entry.path());
                } else {
                    let rel = entry.path().strip_prefix(day.path()).unwrap().to_owned();
                    found.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    found.sort();
    found
}

#[test]
fn two_way_delete_moves_deletions_to_the_trash() {
    let client = tempdir().unwrap();
    let cwd = client.path();
    let host = tempdir().unwrap();
    let remote = host.path();
    for name in ["gone-here", "gone-there", "edited-there", "sub/kept"] {
        fs::create_dir_all(remote.join(name).parent().unwrap()).unwrap();
        fs::write(remote.join(name), name).unwrap();
    }
    let server = Server::start(remote, true);
    server.run(cwd, "sync", &["pair", "--two-way"], true);
    let folder = cwd.join("pair");
    // Without --delete a deletion is restored, and the output says why.
    fs::remove_file(folder.join("gone-here")).unwrap();
    let out = server.run(cwd, "sync", &["pair", "--two-way"], true);
    assert!(
        out.contains("GET  gone-here  (deleted here; deletions are not synced without --delete)"),
        "{out}"
    );
    fs::remove_file(folder.join("gone-here")).unwrap();
    fs::remove_file(remote.join("gone-there")).unwrap();
    // Deleted here but edited on the share: the edit wins.
    fs::remove_file(folder.join("edited-there")).unwrap();
    fs::write(remote.join("edited-there"), "newer").unwrap();
    let args = ["pair", "--two-way", "--delete"];
    let plan = server.run(cwd, "sync", &[&args[..], &["--dry-run"]].concat(), true);
    assert!(
        plan.contains("Plan: 0 to send, 1 to receive, 2 to delete, 0 conflicts"),
        "{plan}"
    );
    assert!(remote.join("gone-here").exists() && folder.join("gone-there").exists());
    let out = server.run(cwd, "sync", &args, true);
    assert!(
        out.contains("DELETE  gone-here  (deleted here; moved to the trash on the share)"),
        "{out}"
    );
    assert!(
        out.contains("DELETE  gone-there  (deleted on the share; moved to the trash here)"),
        "{out}"
    );
    assert!(
        out.contains("GET  edited-there  (deleted here, edited on the other side: kept)"),
        "{out}"
    );
    assert!(
        out.contains("Sync: 0 sent, 1 received, 2 deleted, 0 conflicts"),
        "{out}"
    );
    assert!(!remote.join("gone-here").exists() && !folder.join("gone-there").exists());
    assert_eq!(trashed(remote), ["gone-here"]);
    assert_eq!(trashed(&folder), ["gone-there"]);
    assert_eq!(
        fs::read_to_string(folder.join("edited-there")).unwrap(),
        "newer"
    );
    // The trash is never synced, and nothing comes back.
    let out = server.run(cwd, "sync", &args, true);
    assert!(
        out.contains("Sync: 0 sent, 0 received, 0 conflicts"),
        "{out}"
    );
    // A file deleted again under the same name gets a numbered place.
    fs::write(folder.join("gone-here"), "again").unwrap();
    server.run(cwd, "sync", &args, true);
    fs::remove_file(folder.join("gone-here")).unwrap();
    server.run(cwd, "sync", &args, true);
    assert_eq!(trashed(remote), ["gone-here", "gone-here (deleted 2)"]);
}

/// What cannot be read, or became a link, is not a deletion: neither side may
/// lose its copy.
#[cfg(unix)]
#[test]
fn unreadable_files_never_count_as_deleted() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    let (client, host) = (tempdir().unwrap(), tempdir().unwrap());
    let (cwd, remote) = (client.path(), host.path());
    let folder = cwd.join("pair");
    for name in ["dir/a", "dir/b", "linked/c", "top"] {
        fs::create_dir_all(remote.join(name).parent().unwrap()).unwrap();
        fs::write(remote.join(name), name).unwrap();
    }
    let server = Server::start(remote, true);
    let args = ["pair", "--two-way", "--delete"];
    server.run(cwd, "sync", &args, true);
    mode(&folder.join("dir"), 0o000);
    mode(&folder.join("top"), 0o000);
    if fs::read(folder.join("top")).is_ok() {
        return; // Run as root, which reads everything.
    }
    fs::rename(folder.join("linked"), cwd.join("away")).unwrap();
    std::os::unix::fs::symlink(cwd.join("away"), folder.join("linked")).unwrap();
    for _ in 0..2 {
        let out = server.run(cwd, "sync", &args, true);
        assert!(!out.contains("DELETE") && !out.contains("GET"), "{out}");
        assert!(out.contains("0 conflicts, 2 could not be read"), "{out}");
    }
    assert!(trashed(remote).is_empty());
    mode(&folder.join("dir"), 0o755);
    mode(&folder.join("top"), 0o644);
    // The other way around.
    mode(&remote.join("dir"), 0o000);
    let out = server.run(cwd, "sync", &args, true);
    assert!(!out.contains("DELETE"), "{out}");
    mode(&remote.join("dir"), 0o755);
    assert!(folder.join("dir/a").exists() && trashed(&folder).is_empty());
    // Readable again, a real deletion still goes through.
    fs::remove_file(folder.join("dir/a")).unwrap();
    let out = server.run(cwd, "sync", &args, true);
    assert!(out.contains("1 deleted"), "{out}");
    assert_eq!(trashed(remote), ["dir/a"]);
}

#[test]
fn a_folder_that_lost_everything_does_not_empty_the_other_side() {
    let (client, host) = (tempdir().unwrap(), tempdir().unwrap());
    let (cwd, remote) = (client.path(), host.path());
    let folder = cwd.join("pair");
    for name in ["a", "b", "c"] {
        fs::write(remote.join(name), name).unwrap();
    }
    let server = Server::start(remote, true);
    let args = ["pair", "--two-way", "--delete"];
    server.run(cwd, "sync", &args, true);
    // As when the disk is not connected.
    fs::rename(&folder, cwd.join("away")).unwrap();
    fs::create_dir(&folder).unwrap();
    let out = server.command(cwd, "sync", &args).output().unwrap();
    assert_eq!(out.status.code(), Some(5), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("3 of the 3 files on the share would be deleted"),
        "{err}"
    );
    assert!(remote.join("a").exists() && trashed(remote).is_empty());
    // Meant that way, it goes through.
    let meant = [&args[..], &["--max-change", "100"]].concat();
    let out = server.run(cwd, "sync", &meant, true);
    assert!(out.contains("3 deleted"), "{out}");
}

#[test]
fn empty_folders_are_synced_and_deleted_ones_stay_away() {
    let (client, host) = (tempdir().unwrap(), tempdir().unwrap());
    let (cwd, remote) = (client.path(), host.path());
    let folder = cwd.join("pair");
    fs::create_dir_all(remote.join("there/deep")).unwrap();
    fs::create_dir_all(folder.join("here")).unwrap();
    fs::create_dir_all(folder.join("old")).unwrap();
    fs::write(folder.join("old/file"), "x").unwrap();
    let server = Server::start(remote, true);
    let args = ["pair", "--two-way", "--delete"];
    let again = || {
        let out = server.run(cwd, "sync", &args, true);
        assert!(!out.contains("empty folder"), "{out}");
    };
    server.run(cwd, "sync", &args, true);
    assert!(remote.join("here").is_dir() && folder.join("there/deep").is_dir());
    again();
    // Folders deleted on one side go on the other, and do not come back.
    fs::remove_dir_all(folder.join("old")).unwrap();
    fs::remove_dir_all(remote.join("here")).unwrap();
    server.run(cwd, "sync", &args, true);
    assert!(!remote.join("old").exists() && !folder.join("here").exists());
    again();
    // Without --delete they stay as they are on each side.
    fs::remove_dir_all(folder.join("there")).unwrap();
    server.run(cwd, "sync", &["pair", "--two-way"], true);
    assert!(remote.join("there/deep").is_dir() && !folder.join("there").exists());
    // One way, and `get`.
    fs::create_dir(folder.join("sent")).unwrap();
    server.run(cwd, "sync", &["pair", "--push"], true);
    assert!(remote.join("sent").is_dir());
    server.run(cwd, "sync", &["copy"], true);
    assert!(cwd.join("copy/there/deep").is_dir() && cwd.join("copy/sent").is_dir());
    server.run(cwd, "get", &["there"], true);
    assert!(cwd.join("there/deep").is_dir());
}

#[test]
fn watching_syncs_soon_after_a_change_on_either_side() {
    let (client, host) = (tempdir().unwrap(), tempdir().unwrap());
    let (cwd, remote) = (client.path(), host.path());
    let folder = cwd.join("pair");
    fs::write(remote.join("first"), "1").unwrap();
    let server = Server::start(remote, true);
    let mut watching = server.command(cwd, "sync", &["pair", "--two-way", "--watch"]);
    let mut child = watching
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let arrives = |path: &Path| {
        let began = std::time::Instant::now();
        while !path.exists() {
            if began.elapsed() > Duration::from_secs(60) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    };
    let started = arrives(&folder.join("first"));
    // Changes made during the first run or before the watch is ready count too.
    std::thread::sleep(Duration::from_secs(2));
    fs::write(folder.join("mine"), "2").unwrap();
    let sent = arrives(&remote.join("mine"));
    fs::write(cwd.join("theirs"), "3").unwrap();
    server.run(cwd, "send", &["theirs"], true);
    let received = arrives(&folder.join("theirs"));
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(started && sent && received, "{started} {sent} {received}");
}

#[test]
fn conflicts_are_settled_with_keep_and_exit_with_their_own_code() {
    let client = tempdir().unwrap();
    let cwd = client.path();
    let host = tempdir().unwrap();
    let remote = host.path();
    fs::create_dir_all(remote.join("docs")).unwrap();
    for name in ["notes", "docs/a", "docs/b"] {
        fs::write(remote.join(name), "first").unwrap();
    }
    let server = Server::start(remote, true);
    server.run(cwd, "sync", &["pair", "--two-way"], true);
    let folder = cwd.join("pair");
    for name in ["notes", "docs/a", "docs/b"] {
        fs::write(remote.join(name), "theirs").unwrap();
        fs::write(folder.join(name), "mine").unwrap();
    }
    let out = server
        .command(cwd, "sync", &["pair", "--two-way"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("Sync: 0 sent, 0 received, 3 conflicts"),
        "{text}"
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("3 conflicts to resolve"));
    // A folder, given with the synced folder in front, takes this computer's version.
    let docs = folder.join("docs");
    let out = server.run(
        cwd,
        "sync",
        &["pair", "--two-way", "--keep-local", docs.to_str().unwrap()],
        false,
    );
    assert!(
        out.contains("SEND  docs/a  (conflict: keeping this computer's version)"),
        "{out}"
    );
    assert!(out.contains("1 conflict\n"), "{out}");
    assert_eq!(fs::read_to_string(remote.join("docs/b")).unwrap(), "mine");
    // A path typed from where the command runs, as Tab completion gives it.
    let out = server.run(
        cwd,
        "sync",
        &["pair", "--two-way", "--keep-remote", "pair/notes"],
        true,
    );
    assert!(
        out.contains("GET  notes  (conflict: keeping the share's version)"),
        "{out}"
    );
    assert_eq!(fs::read_to_string(folder.join("notes")).unwrap(), "theirs");
    let out = server.run(cwd, "sync", &["pair", "--two-way"], true);
    assert!(
        out.contains("Sync: 0 sent, 0 received, 0 conflicts"),
        "{out}"
    );
}

#[test]
fn a_run_max_change_stops_lists_no_transfers() {
    let client = tempdir().unwrap();
    let cwd = client.path();
    let host = tempdir().unwrap();
    let remote = host.path();
    for i in 0..5 {
        fs::write(remote.join(format!("f{i}")), "first").unwrap();
    }
    let server = Server::start(remote, true);
    server.run(cwd, "sync", &["pair", "--two-way"], true);
    for i in 0..5 {
        fs::write(remote.join(format!("f{i}")), "ENCRYPTED").unwrap();
    }
    let args = ["pair", "--two-way", "--max-change", "30"];
    let out = server.command(cwd, "sync", &args).output().unwrap();
    assert_eq!(out.status.code(), Some(5), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("GET"), "{stdout}");
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("would overwrite or delete 5 of the 5 files in this folder")
    );
    // A dry run shows the plan, then says it would stop.
    let out = server
        .command(cwd, "sync", &[&args[..], &["--dry-run"]].concat())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("GET  f0") && stdout.contains("Plan: 0 to send, 5 to receive"),
        "{stdout}"
    );
    assert_eq!(fs::read_to_string(cwd.join("pair/f0")).unwrap(), "first");
}

#[test]
fn two_way_history_of_older_versions_is_picked_up() {
    let client = tempdir().unwrap();
    let cwd = client.path();
    let host = tempdir().unwrap();
    let remote = host.path();
    let folder = cwd.join("pair");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("a"), "agreed").unwrap();
    fs::write(remote.join("a"), "edited there").unwrap();
    let server = Server::start(remote, true);
    // 0.8.4 kept the agreed versions in the folder, under the address.
    let share_id = sha(remote
        .canonicalize()
        .unwrap()
        .as_os_str()
        .as_encoded_bytes());
    let legacy = folder.join(format!(
        ".jalantol-{}.json",
        sha(format!("{}:{share_id}", server.1).as_bytes())
    ));
    fs::write(&legacy, format!("{{\"a\":\"{}\"}}", sha(b"agreed"))).unwrap();
    fs::write(folder.join(".jalantol-sync.lock"), "").unwrap();
    let out = server.run(cwd, "sync", &["pair", "--two-way"], true);
    assert!(
        out.contains("GET  a") && out.contains("0 conflicts"),
        "{out}"
    );
    assert_eq!(
        fs::read_to_string(folder.join("a")).unwrap(),
        "edited there"
    );
    // Nothing of Jalantol's is left in the folder.
    let left: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left, ["a"]);
    let kept = fs::read_dir(folder_state(&folder))
        .unwrap()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().starts_with("two-way-"));
    assert!(kept);
}

#[cfg(unix)]
#[test]
fn received_files_get_the_usual_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let client = tempdir().unwrap();
    let cwd = client.path();
    let host = tempdir().unwrap();
    fs::write(host.path().join("new"), "x").unwrap();
    fs::write(host.path().join("private"), "first").unwrap();
    let server = Server::start(host.path(), true);
    server.run(cwd, "sync", &["copy"], true);
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    // What this account's umask gives a new file.
    fs::write(cwd.join("probe"), "").unwrap();
    assert_eq!(mode(&cwd.join("copy/new")), mode(&cwd.join("probe")));
    // A replaced file keeps the permissions it had.
    let private = cwd.join("copy/private");
    fs::set_permissions(&private, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(host.path().join("private"), "second").unwrap();
    server.run(cwd, "sync", &["copy", "--replace"], true);
    assert_eq!(fs::read_to_string(&private).unwrap(), "second");
    assert_eq!(mode(&private), 0o600);
}

#[test]
fn the_trash_lists_restores_and_empties() {
    let client = tempdir().unwrap();
    let cwd = client.path();
    let host = tempdir().unwrap();
    let remote = host.path();
    fs::create_dir(remote.join("Desain")).unwrap();
    fs::write(remote.join("Desain/logo.png"), "logo").unwrap();
    let server = Server::start(remote, true);
    let args = ["pair", "--two-way", "--delete"];
    server.run(cwd, "sync", &args, true);
    fs::remove_file(remote.join("Desain/logo.png")).unwrap();
    server.run(cwd, "sync", &args, true);
    let folder = cwd.join("pair");
    assert!(!folder.join("Desain/logo.png").exists());
    let trash = |action: &[&str]| {
        let out = Command::new(BIN)
            .env("JALANTOL_STATE_DIR", state())
            .arg("trash")
            .args(action)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let at = folder.to_str().unwrap();
    let list = trash(&["list", at]);
    assert!(
        list.contains("  Desain/logo.png  (4 B)") && list.contains("1 file in"),
        "{list}"
    );
    let back = trash(&["restore", at, "Desain/logo.png"]);
    assert!(back.contains("Restored Desain/logo.png"), "{back}");
    assert_eq!(
        fs::read_to_string(folder.join("Desain/logo.png")).unwrap(),
        "logo"
    );
    // The restored file goes back to the share on the next sync.
    server.run(cwd, "sync", &args, true);
    assert_eq!(
        fs::read_to_string(remote.join("Desain/logo.png")).unwrap(),
        "logo"
    );
    // A month-old day empties on its own; today's stays until emptied.
    let old = folder.join(".jalantol-trash/2000-01-01");
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("old.txt"), "x").unwrap();
    fs::remove_file(folder.join("Desain/logo.png")).unwrap();
    server.run(cwd, "sync", &args, true);
    assert!(!old.exists());
    assert_eq!(trashed(remote), ["Desain/logo.png"]);
    trash(&["empty", remote.to_str().unwrap()]);
    assert!(!remote.join(".jalantol-trash").exists());
}

#[test]
fn get_into_existing_directory_and_ls_human() {
    let host = tempdir().unwrap();
    fs::create_dir_all(host.path().join("sub")).unwrap();
    fs::write(host.path().join("sub/weights.bin"), vec![0x5a; 4096]).unwrap();
    let dest = tempdir().unwrap();
    let server = Server::start(host.path(), false);

    // `ls --human` formats sizes cleanly while keeping default raw byte output intact.
    let human_out = server.run(dest.path(), "ls", &["sub", "--human"], true);
    assert!(
        human_out.contains("4.1 kB") && human_out.contains("sub/weights.bin"),
        "{human_out}"
    );

    // Passing an existing destination directory saves as `<dir>/<leaf>` automatically.
    let stdout = server.run(
        dest.path(),
        "get",
        &["sub/weights.bin", dest.path().to_str().unwrap()],
        true,
    );
    assert!(stdout.contains("weights.bin"), "{stdout}");
    assert_eq!(
        fs::read(dest.path().join("weights.bin")).unwrap(),
        vec![0x5a; 4096]
    );

    // Running it again still refuses to overwrite the existing file.
    server.run(
        dest.path(),
        "get",
        &["sub/weights.bin", dest.path().to_str().unwrap()],
        false,
    );

    // Passing a non-existent destination with a trailing slash creates the directory and saves inside it,
    // but a failed download (e.g. missing remote file) never leaves an empty directory behind.
    let missing_dir = format!("{}/", dest.path().join("never-created").to_string_lossy());
    server.run(
        dest.path(),
        "get",
        &["sub/missing.bin", &missing_dir],
        false,
    );
    assert!(!dest.path().join("never-created").exists());

    let new_dir = format!("{}/", dest.path().join("fresh-dir").to_string_lossy());
    server.run(dest.path(), "get", &["sub/weights.bin", &new_dir], true);
    assert_eq!(
        fs::read(dest.path().join("fresh-dir/weights.bin")).unwrap(),
        vec![0x5a; 4096]
    );
}

#[test]
fn drop_only_allows_uploads_and_blocks_downloads() {
    let host = tempdir().unwrap();
    fs::write(host.path().join("secret.txt"), "existing").unwrap();
    let cache = tempdir().unwrap();
    let mut child = Command::new(BIN)
        .env("JALANTOL_TOKEN", KEY)
        .env("JALANTOL_CACHE_DIR", cache.path())
        .env("JALANTOL_STATE_DIR", state())
        .args(["serve", "--port", "0", "--drop-only"])
        .arg(host.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut url = String::new();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        if let Some(u) = line.strip_prefix("Open: ") {
            url = u.trim_end_matches('/').to_owned();
        }
        if line.starts_with("Press Ctrl") {
            break;
        }
    }
    let c = client();
    // Listing returns an empty drop-only inbox; existing files are never disclosed.
    let list: serde_json::Value = c
        .get(format!("{url}/list?path="))
        .bearer_auth(KEY)
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(list["drop_only"], true);
    assert_eq!(list["write"], true);
    assert_eq!(list["entries"].as_array().unwrap().len(), 0);
    // Downloads are refused with 403 Forbidden.
    let dl = c
        .get(format!("{url}/file?path=secret.txt"))
        .bearer_auth(KEY)
        .send()
        .unwrap();
    assert_eq!(dl.status(), 403);
    // Uploads succeed and write into the inbox folder.
    let put = c
        .put(format!("{url}/file?path=dropped.txt"))
        .bearer_auth(KEY)
        .body("hello inbox")
        .send()
        .unwrap();
    assert_eq!(put.status(), 201);
    assert_eq!(
        fs::read_to_string(host.path().join("dropped.txt")).unwrap(),
        "hello inbox"
    );
    // Stats endpoint reflects the completed upload.
    let st: serde_json::Value = c
        .get(format!("{url}/stats"))
        .bearer_auth(KEY)
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(st["uploads"], 1);
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn serve_once_stops_after_first_download() {
    let host = tempdir().unwrap();
    fs::write(host.path().join("one.txt"), "once-only").unwrap();
    let cache = tempdir().unwrap();
    let mut child = Command::new(BIN)
        .env("JALANTOL_TOKEN", KEY)
        .env("JALANTOL_CACHE_DIR", cache.path())
        .env("JALANTOL_STATE_DIR", state())
        .args(["serve", "--port", "0", "--once"])
        .arg(host.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut url = String::new();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        if let Some(u) = line.strip_prefix("Open: ") {
            url = u.trim_end_matches('/').to_owned();
        }
        if line.starts_with("Press Ctrl") {
            break;
        }
    }
    // A partial byte-range request (e.g. first chunk of a resumed download)
    // must NOT prematurely stop a --once share.
    let c = client();
    let part = c
        .get(format!("{url}/file?path=one.txt"))
        .bearer_auth(KEY)
        .header("Range", "bytes=0-3")
        .send()
        .unwrap();
    assert_eq!(part.status(), 206);
    assert_eq!(part.text().unwrap(), "once");
    // Nor does a probe of the last byte, although it reaches the end.
    let tail = c
        .get(format!("{url}/file?path=one.txt"))
        .bearer_auth(KEY)
        .header("Range", "bytes=-1")
        .send()
        .unwrap();
    assert_eq!(tail.status(), 206);
    assert_eq!(tail.text().unwrap(), "y");
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        child.try_wait().unwrap().is_none(),
        "serve --once stopped on a partial range"
    );
    let st: serde_json::Value = c
        .get(format!("{url}/stats"))
        .bearer_auth(KEY)
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(st["downloads"], 0);
    assert_eq!(st["bytes_sent"], 5);

    // Completing the full download triggers --once cleanly.
    let body = c
        .get(format!("{url}/file?path=one.txt"))
        .bearer_auth(KEY)
        .send()
        .unwrap()
        .text()
        .unwrap();
    assert_eq!(body, "once-only");
    let start = Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "serve --once did not stop"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "{status}");
}

#[test]
fn multi_folder_deep_search_zip_and_preview_csp() {
    let host = tempdir().unwrap();
    fs::create_dir_all(host.path().join("a/deep")).unwrap();
    fs::create_dir_all(host.path().join("b")).unwrap();
    fs::write(host.path().join("a/deep/one.txt"), "first").unwrap();
    fs::write(host.path().join("b/two.txt"), "second").unwrap();
    let share = Server::start(host.path(), false);
    let c = client();

    // CSP must allow blob: URLs for inline image, PDF, audio and video previews.
    let home = c.get(&share.1).send().unwrap();
    let csp = home
        .headers()
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(csp.contains("img-src 'self' blob:"), "{csp}");
    assert!(csp.contains("frame-src 'self' blob:"), "{csp}");
    assert!(csp.contains("media-src 'self' blob:"), "{csp}");

    // Archiving selections from different subfolders (deeper item first) must succeed cleanly.
    let bytes = c
        .post(format!("{}/archive", share.1))
        .form(&[("key", KEY), ("paths", r#"["a/deep/one.txt","b/two.txt"]"#)])
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["a/deep/one.txt", "b/two.txt"]);
    let st = stats_after_downloads(&c, &share.1, 1);
    assert_eq!(st["downloads"], 1);
    assert!(st["bytes_sent"].as_u64().unwrap() > 0);
}

#[test]
fn ping_endpoint_and_cli_speed_test() {
    let host = tempdir().unwrap();
    fs::write(host.path().join("a.txt"), "hi").unwrap();
    let share = Server::start(host.path(), false);
    let c = client();

    // Unauthenticated /ping must be rejected.
    let unauth = c.get(format!("{}/ping", share.1)).send().unwrap();
    assert_eq!(unauth.status(), 401);

    // Authenticated /ping?bytes=65536 returns exact zero bytes.
    let body = c
        .get(format!("{}/ping?bytes=65536", share.1))
        .bearer_auth(KEY)
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .unwrap();
    assert_eq!(body.len(), 65536);
    assert!(body.iter().all(|&b| b == 0));

    // CLI `jalantol ping HOST --json` reports latency and throughput.
    let out = share.run(host.path(), "ping", &["--json"], true);
    let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
    assert!(v["rtt_ms"].as_f64().unwrap() >= 0.0);
    assert!(v["throughput_mb_s"].as_f64().unwrap() > 0.0);
    assert_eq!(v["bytes"].as_u64(), Some(4 * 1024 * 1024));
}

#[test]
fn stdin_send_and_stdout_get_pipes() {
    use std::io::Write;
    let host = tempdir().unwrap();
    let client_dir = tempdir().unwrap();
    let share = Server::start(host.path(), true);
    let payload = b"streamed via stdin -> jalantol -> stdout\nline two\n";

    // Pipe stdin into `jalantol send HOST - piped.txt`
    let mut child = share
        .command(client_dir.path(), "send", &["-", "piped.txt"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(payload).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(fs::read(host.path().join("piped.txt")).unwrap(), payload);

    // Pipe stdout from `jalantol get HOST piped.txt -`
    let get_out = share
        .command(client_dir.path(), "get", &["piped.txt", "-"])
        .output()
        .unwrap();
    assert!(
        get_out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&get_out.stderr)
    );
    assert_eq!(get_out.stdout, payload);
}

#[test]
fn sync_respects_jalantolignore_and_exclude_junk() {
    let host = tempdir().unwrap();
    let local = tempdir().unwrap();
    let dest = local.path().join("work");
    fs::create_dir_all(dest.join("node_modules/pkg")).unwrap();
    fs::write(dest.join(".jalantolignore"), "*.secret\n").unwrap();
    fs::write(dest.join("keep.txt"), "hello").unwrap();
    fs::write(dest.join("notes.secret"), "private").unwrap();
    fs::write(dest.join("Thumbs.db"), "junk").unwrap();
    fs::write(dest.join("node_modules/pkg/a.js"), "junk").unwrap();

    let share = Server::start(host.path(), true);
    share.run(
        local.path(),
        "sync",
        &["work", "--push", "--exclude-junk", "--exclude", "*.tmp"],
        true,
    );
    assert_eq!(
        fs::read_to_string(host.path().join("keep.txt")).unwrap(),
        "hello"
    );
    assert!(!host.path().join("notes.secret").exists());
    assert!(!host.path().join("Thumbs.db").exists());
    assert!(!host.path().join("node_modules").exists());

    // Pulling with --exclude-junk also skips ignored remote subtrees cleanly.
    fs::create_dir_all(host.path().join("node_modules/deep")).unwrap();
    fs::write(host.path().join("node_modules/deep/lib.js"), "ignored").unwrap();
    let pull_dir = tempdir().unwrap();
    share.run(pull_dir.path(), "sync", &["pulled", "--exclude-junk"], true);
    assert_eq!(
        fs::read_to_string(pull_dir.path().join("pulled/keep.txt")).unwrap(),
        "hello"
    );
    assert!(!pull_dir.path().join("pulled/node_modules").exists());

    // Empty --exclude pattern is rejected before syncing.
    let bad = share
        .command(pull_dir.path(), "sync", &["pulled", "--exclude", ""])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("invalid --exclude pattern"),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );
}

#[test]
fn media_ticket_range_streaming_and_isolation() {
    let host = tempdir().unwrap();
    fs::write(host.path().join("track.mp3"), b"ID3-audio-payload-123456").unwrap();
    let share = Server::start(host.path(), false);
    let c = client();

    // Issuing a ticket requires Bearer auth.
    let unauth = c
        .post(format!("{}/media-ticket", share.1))
        .json(&serde_json::json!({"path": "track.mp3"}))
        .send()
        .unwrap();
    assert_eq!(unauth.status(), 401);

    // Authenticated ticket mint returns a 48-hex capability token and safe MIME.
    let issued: serde_json::Value = c
        .post(format!("{}/media-ticket", share.1))
        .bearer_auth(KEY)
        .json(&serde_json::json!({"path": "track.mp3"}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let ticket = issued["ticket"].as_str().unwrap();
    assert_eq!(ticket.len(), 48);
    assert_eq!(issued["mime"], "audio/mpeg");

    // Ticket streams directly with Range support and no Bearer header required.
    let part = c
        .get(format!("{}/stream/{ticket}", share.1))
        .header("Range", "bytes=0-3")
        .send()
        .unwrap();
    assert_eq!(part.status(), 206);
    assert_eq!(
        part.headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap(),
        "audio/mpeg"
    );
    assert!(
        part.headers()
            .get("content-disposition")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("inline;")
    );
    assert_eq!(part.bytes().unwrap().as_ref(), b"ID3-");

    // Bogus ticket is rejected.
    let bogus = c
        .get(format!("{}/stream/{}", share.1, "0".repeat(48)))
        .send()
        .unwrap();
    assert_eq!(bogus.status(), 401);
}

#[test]
fn sync_json_plan_and_execution() {
    let host = tempdir().unwrap();
    let local = tempdir().unwrap();
    fs::write(host.path().join("hello.txt"), "world").unwrap();
    let share = Server::start(host.path(), true);

    let plan_raw = share.run(local.path(), "sync", &["dest", "--dry-run", "--json"], true);
    let plan: serde_json::Value = serde_json::from_str(plan_raw.trim()).unwrap();
    assert_eq!(plan["mode"], "pull");
    assert_eq!(plan["dry_run"], true);
    assert_eq!(plan["copied"], 1);
    assert_eq!(plan["items"][0]["path"], "hello.txt");

    let run_raw = share.run(local.path(), "sync", &["dest", "--json"], true);
    let done: serde_json::Value = serde_json::from_str(run_raw.trim()).unwrap();
    assert_eq!(done["dry_run"], false);
    assert_eq!(done["copied"], 1);
    assert_eq!(done["failures"].as_array().unwrap().len(), 0);
    assert_eq!(
        fs::read_to_string(local.path().join("dest/hello.txt")).unwrap(),
        "world"
    );

    // Large file delta sync with --json must keep stdout strictly pure JSON (no DELTA/RESUME lines).
    let mut big = vec![b'A'; 5 * 1024 * 1024];
    fs::write(host.path().join("big.bin"), &big).unwrap();
    let first_big = share.run(local.path(), "sync", &["dest", "--json"], true);
    let first_json: serde_json::Value = serde_json::from_str(first_big.trim()).unwrap();
    assert_eq!(first_json["copied"], 1);
    big[0] = b'B';
    fs::write(host.path().join("big.bin"), &big).unwrap();
    let delta_raw = share.run(local.path(), "sync", &["dest", "--replace", "--json"], true);
    let delta_json: serde_json::Value = serde_json::from_str(delta_raw.trim()).unwrap();
    assert_eq!(delta_json["copied"], 1);
    assert_eq!(delta_json["failures"].as_array().unwrap().len(), 0);
}

#[test]
fn guest_link_list_etag_304_sse_events_and_rate_limit() {
    use std::io::{BufRead, BufReader};
    let host = tempdir().unwrap();
    let local = tempdir().unwrap();
    fs::write(host.path().join("report.pdf"), b"%PDF-1.4\nhello").unwrap();
    let share = Server::start(host.path(), true);
    let c = client();

    // 1. Paged /list returns weak ETag and honors If-None-Match -> 304 Not Modified.
    let first = c
        .get(format!("{}/list?limit=50&offset=0", share.1))
        .bearer_auth(KEY)
        .send()
        .unwrap()
        .error_for_status()
        .unwrap();
    let etag = first
        .headers()
        .get("etag")
        .expect("paged /list must include ETag")
        .to_str()
        .unwrap()
        .to_owned();
    let second = c
        .get(format!("{}/list?limit=50&offset=0", share.1))
        .bearer_auth(KEY)
        .header("If-None-Match", &etag)
        .send()
        .unwrap();
    assert_eq!(second.status(), 304);

    // 2. Single-file expiring guest link works without Bearer key & isolates other files.
    let issued: serde_json::Value = c
        .post(format!("{}/guest-link", share.1))
        .bearer_auth(KEY)
        .json(&serde_json::json!({"path": "report.pdf", "ttl_secs": 600}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let guest_url = issued["url"].as_str().unwrap();
    assert!(guest_url.starts_with("/g/"));
    let dl = c.get(format!("{}{guest_url}", share.1)).send().unwrap();
    assert_eq!(dl.status(), 200);
    assert!(
        dl.headers()
            .get("content-disposition")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("attachment;")
    );
    assert_eq!(dl.bytes().unwrap().as_ref(), b"%PDF-1.4\nhello");
    let inline = c
        .get(format!("{}{guest_url}?inline=1", share.1))
        .send()
        .unwrap();
    assert_eq!(inline.status(), 200);
    assert_eq!(
        inline
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap(),
        "application/pdf"
    );
    assert_eq!(
        c.get(format!("{}/g/{}", share.1, "0".repeat(48)))
            .send()
            .unwrap()
            .status(),
        401
    );

    // 3. Authenticated SSE /events receives live upload notification.
    let url = share.1.clone();
    let sse_handle = std::thread::spawn(move || {
        let resp = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap()
            .get(format!("{url}/events"))
            .bearer_auth(KEY)
            .send()
            .unwrap()
            .error_for_status()
            .unwrap();
        let mut reader = BufReader::new(resp);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            if let Some(rest) = line.strip_prefix("data:") {
                let v: serde_json::Value = serde_json::from_str(rest.trim()).unwrap();
                if v["kind"] == "upload" {
                    return v;
                }
            }
            line.clear();
        }
        panic!("SSE stream closed without upload event");
    });
    std::thread::sleep(Duration::from_millis(150));
    let up = c
        .put(format!("{}/file?path=fresh.txt", share.1))
        .bearer_auth(KEY)
        .body("live-event-body")
        .send()
        .unwrap();
    assert_eq!(up.status(), 201);
    let ev = sse_handle.join().unwrap();
    assert_eq!(ev["path"], "fresh.txt");

    // 4. Rate-limited sync (`--limit 5M`) succeeds cleanly.
    share.run(local.path(), "sync", &["limited", "--limit", "5M"], true);
    assert_eq!(
        fs::read_to_string(local.path().join("limited/fresh.txt")).unwrap(),
        "live-event-body"
    );
}

#[test]
fn drop_only_blocks_overwrite_and_delta_guest_management_and_cli_json_flags() {
    use std::io::Read;
    let host = tempdir().unwrap();
    let local = tempdir().unwrap();
    fs::write(host.path().join("secret.txt"), "existing-secret").unwrap();
    fs::write(host.path().join("page.html"), "<script>alert(1)</script>").unwrap();
    fs::create_dir_all(host.path().join("sub")).unwrap();
    fs::write(host.path().join("sub/deep.txt"), "nested").unwrap();
    let c = client();

    // 1. drop_only rejects PUT ?old= and POST /delta (403), while still allowing new uploads.
    let drop_share = Server::start_args(host.path(), &["--drop-only"]);
    let overwrite = c
        .put(format!(
            "{}/file?path=secret.txt&old={}",
            drop_share.1,
            "0".repeat(64)
        ))
        .bearer_auth(KEY)
        .body("overwrite-attempt")
        .send()
        .unwrap();
    assert_eq!(overwrite.status(), 403);
    let delta = c
        .post(format!(
            "{}/delta?path=secret.txt&old={}&hash={}",
            drop_share.1,
            "0".repeat(64),
            "1".repeat(64)
        ))
        .bearer_auth(KEY)
        .body("{}")
        .send()
        .unwrap();
    assert_eq!(delta.status(), 403);
    let dropped = c
        .put(format!("{}/file?path=inbox.txt", drop_share.1))
        .bearer_auth(KEY)
        .body("hello-inbox")
        .send()
        .unwrap();
    assert_eq!(dropped.status(), 201);
    drop(drop_share);

    // 2. Guest link management: /qr.js unauthenticated, max_downloads=1, GET /guest-links, DELETE revoke, safe inline MIME.
    let share = Server::start(host.path(), true);
    let qr_js = c.get(format!("{}/qr.js", share.1)).send().unwrap();
    assert_eq!(qr_js.status(), 200);
    assert!(qr_js.text().unwrap().contains("window.qrSvg"));

    // One-time guest link ignores tiny Range: bytes=0-1 probes (Safari/PDF viewers),
    // enforces max_downloads=1 on full GETs, and allows short continuation ranges.
    let once_link: serde_json::Value = c
        .post(format!("{}/guest-link", share.1))
        .bearer_auth(KEY)
        .json(&serde_json::json!({"path": "secret.txt", "ttl_secs": 300, "max_downloads": 1}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let once_url = once_link["url"].as_str().unwrap();
    let probe = c
        .get(format!("{}{once_url}", share.1))
        .header("Range", "bytes=0-1")
        .send()
        .unwrap();
    assert_eq!(probe.status(), 206);
    assert_eq!(probe.text().unwrap(), "ex");
    let first_dl = c
        .get(format!("{}{once_url}?inline=1", share.1))
        .send()
        .unwrap();
    assert_eq!(first_dl.status(), 200);
    assert_eq!(first_dl.text().unwrap(), "existing-secret");
    let cont = c
        .get(format!("{}{once_url}", share.1))
        .header("Range", "bytes=2-6")
        .send()
        .unwrap();
    assert_eq!(cont.status(), 206);
    assert_eq!(cont.text().unwrap(), "istin");
    let second_dl = c.get(format!("{}{once_url}", share.1)).send().unwrap();
    assert_eq!(second_dl.status(), 401);

    // A download that stops partway does not use up a one-time link: it
    // counts once it reaches the end of the file.
    let partial_link: serde_json::Value = c
        .post(format!("{}/guest-link", share.1))
        .bearer_auth(KEY)
        .json(&serde_json::json!({"path": "secret.txt", "ttl_secs": 300, "max_downloads": 1}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let partial_url = partial_link["url"].as_str().unwrap();
    let first_part = c
        .get(format!("{}{partial_url}", share.1))
        .header("Range", "bytes=0-5")
        .send()
        .unwrap();
    assert_eq!(first_part.status(), 206);
    assert_eq!(first_part.text().unwrap(), "existi");
    let whole = c.get(format!("{}{partial_url}", share.1)).send().unwrap();
    assert_eq!(whole.status(), 200);
    assert_eq!(whole.text().unwrap(), "existing-secret");
    let used = c.get(format!("{}{partial_url}", share.1)).send().unwrap();
    assert_eq!(used.status(), 401);
    assert!(used.text().unwrap().contains("used up"));

    // Range: bytes=1- before any initial download MUST count toward max_downloads (no Range bypass).
    let range_link: serde_json::Value = c
        .post(format!("{}/guest-link", share.1))
        .bearer_auth(KEY)
        .json(&serde_json::json!({"path": "secret.txt", "ttl_secs": 300, "max_downloads": 1}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let range_url = range_link["url"].as_str().unwrap();
    let bypass_attempt = c
        .get(format!("{}{range_url}", share.1))
        .header("Range", "bytes=1-")
        .send()
        .unwrap();
    assert_eq!(bypass_attempt.status(), 206);
    assert_eq!(bypass_attempt.text().unwrap(), "xisting-secret");
    assert_eq!(
        c.get(format!("{}{range_url}", share.1))
            .send()
            .unwrap()
            .status(),
        401
    );

    // HTML guest link with ?inline=1 must still force attachment (no XSS).
    let html_link: serde_json::Value = c
        .post(format!("{}/guest-link", share.1))
        .bearer_auth(KEY)
        .json(&serde_json::json!({"path": "page.html", "ttl_secs": 300}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let html_url = html_link["url"].as_str().unwrap();
    let html_ticket = html_url.rsplit('/').next().unwrap();
    let html_resp = c
        .get(format!("{}{html_url}?inline=1", share.1))
        .send()
        .unwrap();
    assert_eq!(html_resp.status(), 200);
    assert!(
        html_resp
            .headers()
            .get("content-disposition")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("attachment;")
    );

    // GET /guest-links lists active links; DELETE /guest-link/{ticket} revokes immediately.
    let listed: serde_json::Value = c
        .get(format!("{}/guest-links", share.1))
        .bearer_auth(KEY)
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let links = listed["links"].as_array().unwrap();
    assert!(links.iter().any(|l| l["ticket"] == html_ticket));
    let revoked = c
        .delete(format!("{}/guest-link/{html_ticket}", share.1))
        .bearer_auth(KEY)
        .send()
        .unwrap();
    assert_eq!(revoked.status(), 204);
    assert_eq!(
        c.get(format!("{}{html_url}", share.1))
            .send()
            .unwrap()
            .status(),
        401
    );

    // 3. CLI parity flags: ls --recursive --json, get --limit, send --limit, trash list --json, schedules --json, doctor --json.
    let ls_out = share.run(local.path(), "ls", &["--recursive", "--json"], true);
    let ls_json: serde_json::Value = serde_json::from_str(ls_out.trim()).unwrap();
    assert!(
        ls_json["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["path"] == "sub/deep.txt")
    );

    share.run(
        local.path(),
        "get",
        &["sub/deep.txt", "got.txt", "--limit", "5M"],
        true,
    );
    assert_eq!(
        fs::read_to_string(local.path().join("got.txt")).unwrap(),
        "nested"
    );
    fs::write(local.path().join("up.txt"), "uploaded-limited").unwrap();
    share.run(
        local.path(),
        "send",
        &["up.txt", "up-remote.txt", "--limit", "5M"],
        true,
    );
    assert_eq!(
        fs::read_to_string(host.path().join("up-remote.txt")).unwrap(),
        "uploaded-limited"
    );

    let trash_dir = local.path().join("trash-test");
    fs::create_dir_all(trash_dir.join(".jalantol-trash/2026-12-27")).unwrap();
    fs::write(
        trash_dir.join(".jalantol-trash/2026-12-27/old.txt"),
        "trash-bytes",
    )
    .unwrap();
    let trash_out = Command::new(BIN)
        .args(["trash", "list", "--json"])
        .arg(&trash_dir)
        .output()
        .unwrap();
    assert!(trash_out.status.success());
    let trash_json: serde_json::Value = serde_json::from_slice(&trash_out.stdout).unwrap();
    assert_eq!(trash_json["count"], 1);
    assert_eq!(trash_json["entries"][0]["path"], "old.txt");

    let sched_out = Command::new(BIN)
        .args(["schedules", "--json"])
        .output()
        .unwrap();
    assert!(sched_out.status.success());
    let sched_json: serde_json::Value = serde_json::from_slice(&sched_out.stdout).unwrap();
    assert!(sched_json.is_array());

    let doc_out = Command::new(BIN)
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    assert!(doc_out.status.success());
    let doc_json: serde_json::Value = serde_json::from_slice(&doc_out.stdout).unwrap();
    assert!(doc_json["version"].is_string());
    drop(share);

    // 4. Open SSE /events client must not delay serve shutdown by 10s when --for expires.
    let mut timed = Command::new(BIN)
        .args(["serve"])
        .arg(host.path())
        .args(["--port", "0", "--for", "1s"])
        .env("JALANTOL_TOKEN", KEY)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(timed.stdout.take().unwrap());
    let mut url = String::new();
    let mut line = String::new();
    while stdout.read_line(&mut line).unwrap() > 0 {
        if let Some(u) = line.strip_prefix("Open: ") {
            url = u.trim().trim_end_matches('/').to_owned();
            break;
        }
        line.clear();
    }
    assert!(!url.is_empty());
    let sse_url = url.clone();
    let sse_client = std::thread::spawn(move || {
        if let Ok(mut resp) = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap()
            .get(format!("{sse_url}/events"))
            .bearer_auth(KEY)
            .send()
        {
            let mut sink = [0u8; 64];
            while resp.read(&mut sink).unwrap_or(0) > 0 {}
        }
    });
    let started = std::time::Instant::now();
    let status = timed.wait().unwrap();
    assert!(status.success());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "serve with open SSE client took too long to shut down: {:?}",
        started.elapsed()
    );
    let _ = sse_client.join();
}

#[test]
fn archive_dedup_max_downloads_send_replace_guest_cli_and_verify() {
    let host = tempdir().unwrap();
    let local = tempdir().unwrap();
    fs::create_dir_all(host.path().join("sub")).unwrap();
    fs::write(host.path().join("sub/nested.txt"), "inside-sub").unwrap();
    fs::write(host.path().join("alpha.txt"), "v1-alpha").unwrap();

    // 1. Archive deduplicates & folds ancestor paths, and rejects > 10_000 paths.
    let share = Server::start(host.path(), true);
    let c = client();
    let zip_bytes = c
        .post(format!("{}/archive", share.1))
        .form(&[
            ("key", KEY),
            ("paths", r#"["sub","sub","sub/nested.txt","alpha.txt"]"#),
        ])
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).unwrap();
    let mut names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["alpha.txt", "sub/", "sub/nested.txt"]);

    let many_paths: Vec<&str> = vec!["alpha.txt"; 10_001];
    let too_many = c
        .post(format!("{}/archive", share.1))
        .form(&[
            ("key", KEY),
            ("paths", &serde_json::to_string(&many_paths).unwrap()),
        ])
        .send()
        .unwrap();
    assert_eq!(too_many.status(), 400);

    // 2. `jalantol send --replace` atomically updates existing file and skips when unchanged.
    fs::write(local.path().join("up.txt"), "v2-updated").unwrap();
    let rep_out = share.run(
        local.path(),
        "send",
        &["up.txt", "alpha.txt", "--replace"],
        true,
    );
    assert!(rep_out.contains("alpha.txt"), "{rep_out}");
    assert_eq!(
        fs::read_to_string(host.path().join("alpha.txt")).unwrap(),
        "v2-updated"
    );
    let same_out = share.run(
        local.path(),
        "send",
        &["up.txt", "alpha.txt", "--replace"],
        true,
    );
    assert!(same_out.contains("Unchanged"), "{same_out}");

    // 2b. `jalantol get --replace`, `ls --sort size --human`, trimmed `JALANTOL_TOKEN`, `key list --json`, `doctor --json`.
    let local_got = local.path().join("pulled-alpha.txt");
    fs::write(&local_got, "stale-local-bytes").unwrap();
    let get_rep = share.run(
        local.path(),
        "get",
        &["alpha.txt", local_got.to_str().unwrap(), "--replace"],
        true,
    );
    assert!(get_rep.contains("Saved"), "{get_rep}");
    assert_eq!(fs::read_to_string(&local_got).unwrap(), "v2-updated");
    let get_same = share.run(
        local.path(),
        "get",
        &["alpha.txt", local_got.to_str().unwrap(), "--replace"],
        true,
    );
    assert!(get_same.contains("Unchanged"), "{get_same}");
    let ls_sorted = share.run(local.path(), "ls", &["--human", "--sort", "size"], true);
    assert!(ls_sorted.contains("Total:"), "{ls_sorted}");
    let trimmed_tok = Command::new(BIN)
        .env("JALANTOL_TOKEN", format!("  {KEY}  "))
        .env("JALANTOL_STATE_DIR", state())
        .args(["ls", share.1.trim_start_matches("http://")])
        .output()
        .unwrap();
    assert!(trimmed_tok.status.success(), "{trimmed_tok:?}");
    let keys_json_out = Command::new(BIN)
        .env("JALANTOL_STATE_DIR", state())
        .args(["key", "list", "--json"])
        .output()
        .unwrap();
    assert!(keys_json_out.status.success());
    let _: serde_json::Value = serde_json::from_slice(&keys_json_out.stdout).unwrap();

    // 3. `jalantol guest create / list / revoke` CLI workflow.
    let guest_host = share.1.trim_start_matches("http://");
    let run_guest = |args: &[&str]| -> String {
        let out = Command::new(BIN)
            .current_dir(local.path())
            .env("JALANTOL_TOKEN", KEY)
            .env("JALANTOL_STATE_DIR", state())
            .arg("guest")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let created_raw = run_guest(&[
        "create",
        guest_host,
        "alpha.txt",
        "--ttl",
        "10m",
        "--max-downloads",
        "1",
        "--json",
    ]);
    let created: serde_json::Value = serde_json::from_str(created_raw.trim()).unwrap();
    let ticket = created["ticket"].as_str().unwrap().to_owned();
    assert_eq!(created["max_downloads"].as_u64(), Some(1));
    let listed_raw = run_guest(&["list", guest_host, "--json"]);
    let listed: serde_json::Value = serde_json::from_str(listed_raw.trim()).unwrap();
    assert!(
        listed["links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["ticket"] == ticket)
    );
    run_guest(&["revoke", guest_host, &ticket]);
    assert_eq!(
        c.get(format!("{}/g/{ticket}", share.1))
            .send()
            .unwrap()
            .status(),
        401
    );

    // 4. `jalantol verify HOST FOLDER --json` detects identical vs modified/missing/extra.
    let mirror = local.path().join("mirror");
    share.run(local.path(), "sync", &["mirror"], true);
    let ok_raw = share.run(local.path(), "verify", &["mirror", "--json"], true);
    let ok_json: serde_json::Value = serde_json::from_str(ok_raw.trim()).unwrap();
    assert_eq!(ok_json["ok"], true);
    assert_eq!(ok_json["matched"].as_u64(), Some(2));
    // Tamper local file + add extra file -> exit code 6 (NeedsAttention).
    fs::write(mirror.join("alpha.txt"), "corrupted!").unwrap();
    fs::write(mirror.join("extra.txt"), "local-only").unwrap();
    let bad = share
        .command(local.path(), "verify", &["mirror", "--json"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(6));
    let bad_json: serde_json::Value = serde_json::from_slice(&bad.stdout).unwrap();
    assert_eq!(bad_json["ok"], false);
    assert_eq!(bad_json["mismatched"][0], "alpha.txt");
    assert_eq!(bad_json["extra_local"][0], "extra.txt");
    drop(share);

    // 5. `jalantol serve --max-downloads 2` serves 2 full downloads then exits cleanly.
    let mut cap = Command::new(BIN)
        .env("JALANTOL_TOKEN", KEY)
        .env("JALANTOL_STATE_DIR", state())
        .args(["serve", "--port", "0", "--max-downloads", "2"])
        .arg(host.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out_reader = BufReader::new(cap.stdout.take().unwrap());
    let mut cap_url = String::new();
    let mut line = String::new();
    while out_reader.read_line(&mut line).unwrap() > 0 {
        if let Some(u) = line.strip_prefix("Open: ") {
            cap_url = u.trim().trim_end_matches('/').to_owned();
        }
        if line.starts_with("Press Ctrl") {
            break;
        }
        line.clear();
    }
    assert!(!cap_url.is_empty());
    assert_eq!(
        c.get(format!("{cap_url}/file?path=alpha.txt"))
            .bearer_auth(KEY)
            .send()
            .unwrap()
            .text()
            .unwrap(),
        "v2-updated"
    );
    let st1 = stats_after_downloads(&c, &cap_url, 1);
    assert_eq!(st1["max_downloads"].as_u64(), Some(2));
    assert_eq!(st1["downloads_remaining"].as_u64(), Some(1));
    let page1: serde_json::Value = c
        .get(format!("{cap_url}/list?limit=50&offset=0"))
        .bearer_auth(KEY)
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(page1["max_downloads"].as_u64(), Some(2));
    assert_eq!(page1["downloads_remaining"].as_u64(), Some(1));
    assert!(cap.try_wait().unwrap().is_none());
    assert_eq!(
        c.get(format!("{cap_url}/file?path=alpha.txt"))
            .bearer_auth(KEY)
            .send()
            .unwrap()
            .text()
            .unwrap(),
        "v2-updated"
    );
    let waited = Instant::now();
    let status = loop {
        if let Some(st) = cap.try_wait().unwrap() {
            break st;
        }
        assert!(
            waited.elapsed() < Duration::from_secs(10),
            "serve --max-downloads 2 did not exit after 2 downloads"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "{status}");
}

/// Names in `dir`, without Jalantol's own and hidden ones.
fn shown_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    names
}

#[test]
fn a_synced_folder_that_is_gone_is_not_filled_again_from_the_other_side() {
    let client = tempdir().unwrap();
    let cwd = client.path();
    let host = tempdir().unwrap();
    for name in ["a", "b", "c"] {
        fs::write(host.path().join(name), name).unwrap();
    }
    let s = Server::start(host.path(), true);
    let args = ["pair", "--two-way"];
    s.run(cwd, "sync", &args, true);
    assert_eq!(shown_names(&cwd.join("pair")), ["a", "b", "c"]);

    // The disk it was on is not connected: nothing is made in its place.
    fs::remove_dir_all(cwd.join("pair")).unwrap();
    let out = s.command(cwd, "sync", &args).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("was synced before"), "{err}");
    assert!(!cwd.join("pair").exists());

    // An empty mount point instead: everything would come back. Stop.
    fs::create_dir(cwd.join("pair")).unwrap();
    let out = s.command(cwd, "sync", &args).output().unwrap();
    assert_eq!(out.status.code(), Some(5), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("are gone since the last sync"), "{err}");
    assert!(shown_names(&cwd.join("pair")).is_empty());
    let again = ["pair", "--two-way", "--max-change", "100"];
    s.run(cwd, "sync", &again, true);
    assert_eq!(shown_names(&cwd.join("pair")), ["a", "b", "c"]);

    // The same when the share's side is the one that is empty.
    for name in ["a", "b", "c"] {
        fs::remove_file(host.path().join(name)).unwrap();
    }
    let out = s.command(cwd, "sync", &args).output().unwrap();
    assert_eq!(out.status.code(), Some(5), "{out:?}");
    assert!(shown_names(host.path()).is_empty());
    // A file gone on one side alone is still copied back, as before.
    fs::write(host.path().join("a"), "a").unwrap();
    fs::write(host.path().join("b"), "b").unwrap();
    s.run(cwd, "sync", &args, true);
    assert_eq!(shown_names(host.path()), ["a", "b", "c"]);
}

#[test]
fn a_name_that_only_changed_case_is_renamed_on_the_other_side() {
    let client = tempdir().unwrap();
    let cwd = client.path();
    let folder = cwd.join("pair");
    let host = tempdir().unwrap();
    fs::write(host.path().join("Report.txt"), "first").unwrap();
    let s = Server::start(host.path(), true);
    let args = ["pair", "--two-way"];
    s.run(cwd, "sync", &args, true);
    assert_eq!(shown_names(&folder), ["Report.txt"]);

    // Renamed on the share.
    fs::rename(
        host.path().join("Report.txt"),
        host.path().join("report.txt"),
    )
    .unwrap();
    let out = s.run(cwd, "sync", &args, true);
    assert!(out.contains("RENAME  Report.txt  ->  report.txt"), "{out}");
    assert!(!out.contains("CONFLICT"), "{out}");
    assert_eq!(shown_names(&folder), ["report.txt"]);
    assert_eq!(
        fs::read_to_string(folder.join("report.txt")).unwrap(),
        "first"
    );
    let out = s.run(cwd, "sync", &args, true);
    assert!(
        out.contains("Sync: 0 sent, 0 received, 0 conflicts"),
        "{out}"
    );

    // Renamed and edited here.
    fs::rename(folder.join("report.txt"), folder.join("REPORT.txt")).unwrap();
    fs::write(folder.join("REPORT.txt"), "second").unwrap();
    let out = s.run(cwd, "sync", &args, true);
    assert!(out.contains("1 renamed"), "{out}");
    assert_eq!(shown_names(host.path()), ["REPORT.txt"]);
    assert_eq!(
        fs::read_to_string(host.path().join("REPORT.txt")).unwrap(),
        "second"
    );
    let out = s.run(cwd, "sync", &args, true);
    assert!(
        out.contains("Sync: 0 sent, 0 received, 0 conflicts"),
        "{out}"
    );
}

#[test]
fn watch_and_max_time_do_not_go_together() {
    let cwd = tempdir().unwrap();
    let out = Command::new(BIN)
        .env("JALANTOL_STATE_DIR", state())
        .current_dir(cwd.path())
        .args(["sync", "127.0.0.1:1", "pair", "--watch", "--max-time", "1h"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot be used with"));
}
