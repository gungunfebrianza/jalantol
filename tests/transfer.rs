use reqwest::blocking::Client;
use std::{
    fs,
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
};
use tempfile::tempdir;

const BIN: &str = env!("CARGO_BIN_EXE_jalantol");
const KEY: &str = "1234567890abcdef1234567890abcdef";

struct Server(Child, String);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Server {
    fn start(root: &Path, write: bool) -> Self {
        let mut command = Command::new(BIN);
        command
            .env("JALANTOL_TOKEN", KEY)
            .arg("serve")
            .arg(root)
            .args(["--port", "0"]);
        if write {
            command.arg("--write");
        }
        let mut server = Server(
            command.stdout(Stdio::piped()).spawn().unwrap(),
            String::new(),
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
    fn run(&self, cwd: &Path, action: &str, args: &[&str], success: bool) -> String {
        let out = Command::new(BIN)
            .env("JALANTOL_TOKEN", KEY)
            .current_dir(cwd)
            .args([action, &self.1[7..]])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success, "{action} {args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap()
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
    let c = Client::builder().no_proxy().build().unwrap();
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
    let c = Client::builder().no_proxy().build().unwrap();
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
    use std::{
        io::{Read, Write},
        net::{Shutdown, TcpStream},
    };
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
