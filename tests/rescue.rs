//! End to end: the built `jalantol` binary restores from a small fake Google
//! Drive laid out the way agents upload, with neither a catalog nor a kit.
//! Debug builds only: release builds have no way to point at a fake Drive.
#![cfg(all(feature = "drive", debug_assertions))]

use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Command, Output},
    sync::{Arc, Mutex},
    thread,
};

const BIN: &str = env!("CARGO_BIN_EXE_jalantol");
const BACKUP: [u8; 32] = [7; 32];
const FOLDER: &str = "application/vnd.google-apps.folder";

#[derive(Default)]
struct Drive {
    meta: BTreeMap<String, Value>,
    bytes: BTreeMap<String, Vec<u8>>,
    next: usize,
}

impl Drive {
    fn add(&mut self, parent: &str, name: &str, props: Value, bytes: Option<Vec<u8>>) -> String {
        self.next += 1;
        let id = format!("obj{:04}", self.next);
        let folder = bytes.is_none();
        let mut m = json!({"id":id,"name":name,"parents":[parent],
            "mimeType":if folder {FOLDER} else {"application/octet-stream"},
            "appProperties":props,"createdTime":format!("2026-12-{:02}T08:00:00.000Z", self.next),
            "trashed":false});
        if let Some(b) = bytes {
            m["size"] = json!(b.len().to_string());
            m["sha256Checksum"] = json!(hex::encode(Sha256::digest(&b)));
            self.bytes.insert(id.clone(), b);
        }
        self.meta.insert(id.clone(), m);
        id
    }
    /// A folder as agents make them: found by a tag of its parent and name.
    fn folder(&mut self, parent: &str, name: &str) -> String {
        let tag = hex::encode(Sha256::digest(format!("{parent}/{name}")));
        self.add(parent, name, json!({ "jt": tag }), None)
    }
    fn list(&self, q: &str) -> Value {
        let parent = q.split('\'').nth(1).unwrap_or_default();
        let tag = q.split("value='").nth(1).and_then(|t| t.split('\'').next());
        let files: Vec<&Value> = self
            .meta
            .values()
            .filter(|m| m["parents"][0] == parent)
            .filter(|m| tag.is_none_or(|t| m["appProperties"]["jt"] == t))
            .collect();
        json!({ "files": files })
    }
}

fn tag(rel: &str) -> String {
    hex::encode(Sha256::digest(rel))
}

fn plain(d: &mut Drive, parent: &str, rel: &str, body: &[u8]) -> String {
    let name = rel.rsplit('/').next().unwrap();
    d.add(
        parent,
        name,
        json!({"jalantol":"plain-v1","length":body.len().to_string(),
            "sha256":hex::encode(Sha256::digest(body)),"path":tag(rel)}),
        Some(body.to_vec()),
    )
}

/// One frame, sealed like an agent's upload: bound to the object's ID.
fn encrypted(d: &mut Drive, parent: &str, rel: &str, body: &[u8]) -> String {
    let name = format!("{}.jtenc", rel.rsplit('/').next().unwrap());
    let id = d.add(
        parent,
        &name,
        json!({"jalantol":"encrypted-v2","length":body.len().to_string(),"path":tag(rel)}),
        Some(vec![]),
    );
    let nonce = [9u8; 24];
    let aad = format!("jalantol-v1/{id}/0/{}", body.len());
    let mut sealed = nonce.to_vec();
    sealed.extend(
        XChaCha20Poly1305::new((&BACKUP).into())
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: body,
                    aad: aad.as_bytes(),
                },
            )
            .unwrap(),
    );
    let m = d.meta.get_mut(&id).unwrap();
    m["size"] = json!(sealed.len().to_string());
    m["sha256Checksum"] = json!(hex::encode(Sha256::digest(&sealed)));
    d.bytes.insert(id.clone(), sealed);
    id
}

fn answer(drive: &Mutex<Drive>, stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let target = line.split(' ').nth(1).unwrap_or_default().to_owned();
    let mut range = None;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).unwrap() <= 2 {
            break;
        }
        if let Some(v) = h.to_ascii_lowercase().strip_prefix("range: bytes=") {
            let (a, b) = v.trim().split_once('-').unwrap();
            range = Some((a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()));
        }
    }
    let url = url::Url::parse(&format!("http://fake{target}")).unwrap();
    let query: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
    let d = drive.lock().unwrap();
    let (status, body, kind) = if url.path() == "/drive/v3/files" {
        (
            "200 OK",
            d.list(&query["q"]).to_string().into_bytes(),
            "application/json",
        )
    } else if let Some(id) = url.path().strip_prefix("/drive/v3/files/") {
        match (d.meta.get(id), query.get("alt")) {
            (Some(_), Some(_)) => {
                let bytes = &d.bytes[id];
                match range {
                    Some((a, b)) => (
                        "206 Partial Content",
                        bytes[a..=b].to_vec(),
                        "application/octet-stream",
                    ),
                    None => ("200 OK", bytes.clone(), "application/octet-stream"),
                }
            }
            (Some(m), None) => ("200 OK", m.to_string().into_bytes(), "application/json"),
            (None, _) => ("404 Not Found", b"{}".to_vec(), "application/json"),
        }
    } else {
        ("404 Not Found", b"{}".to_vec(), "application/json")
    };
    let mut out = stream;
    let _ = write!(
        out,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = out.write_all(&body);
}

fn serve(drive: Drive) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let drive = Arc::new(Mutex::new(drive));
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let drive = drive.clone();
            thread::spawn(move || answer(&drive, stream));
        }
    });
    url
}

fn run(url: &str, data: &Path, backup: bool, args: &[&str]) -> Output {
    let mut cmd = Command::new(BIN);
    cmd.arg("drive")
        .args(args)
        .env("JALANTOL_TEST_GOOGLE", url)
        .env("JALANTOL_TEST_DATA", data)
        .env("JALANTOL_VAULT_KEY", hex::encode([4u8; 32]))
        .env_remove("JALANTOL_RECOVERY_KEY");
    if backup {
        cmd.env("JALANTOL_BACKUP_KEY", hex::encode(BACKUP));
    } else {
        cmd.env_remove("JALANTOL_BACKUP_KEY");
    }
    cmd.output().unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn restore_drive_and_fetch_kit_from_the_binary() {
    let mut d = Drive::default();
    let top = d.folder("root", "Jalantol");
    let studio = d.folder(&top, "studio");
    let archive = d.folder(&studio, "Archive");
    let work = d.folder(&archive, "Kerja");
    let old = plain(&mut d, &archive, "Archive/notes.txt", b"old notes");
    let notes = plain(&mut d, &archive, "Archive/notes.txt", b"new notes");
    encrypted(&mut d, &work, "Archive/Kerja/report.docx", b"secret report");
    // A path that reused the notes object: only a marker in its own folder.
    d.add(
        &archive,
        "copy.txt.jtref",
        json!({"jalantol":"ref-v1","target":notes,"length":"9","path":tag("Archive/copy.txt")}),
        Some(vec![]),
    );
    let kits = d.folder(&top, "Recovery kits");
    let kit_folder = d.folder(&kits, "studio");
    let kit = b"JTK1 not a real kit, only bytes to fetch".to_vec();
    d.add(
        &kit_folder,
        "jalantol-studio-2026-12-24-213826.jtkit",
        json!({"jalantol":"kit-v1","sha256":hex::encode(Sha256::digest(&kit))}),
        Some(kit.clone()),
    );
    let between = d.meta[&old]["createdTime"]
        .as_str()
        .unwrap()
        .replace("08:00:00", "09:00:00");
    let url = serve(d);
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");

    let list = run(
        &url,
        &data,
        false,
        &["restore-drive", "--device", "studio", "--list"],
    );
    assert!(list.status.success(), "{}", text(&list));
    let shown = text(&list);
    assert!(
        shown.contains("Archive/Kerja/report.docx")
            && shown.contains("Archive/copy.txt")
            && shown.contains("3 files"),
        "{shown}"
    );

    let out = tmp.path().join("restored");
    let o = run(
        &url,
        &data,
        false,
        &["restore-drive", "--device", "studio", out.to_str().unwrap()],
    );
    assert!(!o.status.success());
    assert!(
        text(&o).contains("these backups are encrypted"),
        "{}",
        text(&o)
    );
    let o = run(
        &url,
        &data,
        true,
        &["restore-drive", "--device", "studio", out.to_str().unwrap()],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("Restored and verified 3 of 3 files"),
        "{}",
        text(&o)
    );
    assert_eq!(
        fs::read(out.join("Archive/notes.txt")).unwrap(),
        b"new notes"
    );
    assert_eq!(
        fs::read(out.join("Archive/copy.txt")).unwrap(),
        b"new notes"
    );
    assert_eq!(
        fs::read(out.join("Archive/Kerja/report.docx")).unwrap(),
        b"secret report"
    );

    let before = tmp.path().join("before");
    let o = run(
        &url,
        &data,
        true,
        &[
            "restore-drive",
            "--device",
            "studio",
            "--before",
            &between,
            before.to_str().unwrap(),
        ],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read(before.join("Archive/notes.txt")).unwrap(),
        b"old notes"
    );
    assert!(!before.join("Archive/copy.txt").exists());

    let o = run(&url, &data, false, &["fetch-kit", "--json"]);
    assert!(o.status.success(), "{}", text(&o));
    let found: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(found[0]["device"], "studio");
    let saved = tmp.path().join("kit.jtkit");
    let o = run(
        &url,
        &data,
        false,
        &["fetch-kit", "--device", "studio", saved.to_str().unwrap()],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(fs::read(&saved).unwrap(), kit);
    // The test data folder is the only state the binary touched.
    assert!(data.is_dir());
}
