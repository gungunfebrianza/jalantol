//! What scripts and services see: the banner of a fixed-key share, exit codes,
//! quiet logged syncs, and a clean stop on SIGTERM.

use std::{
    fs,
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
};
use tempfile::tempdir;

const BIN: &str = env!("CARGO_BIN_EXE_jalantol");
const KEY: &str = "fedcba0987654321fedcba0987654321";

/// Jalantol's data folder for every process these tests start.
fn state() -> &'static Path {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    DIR.get_or_init(|| tempdir().unwrap()).path()
}

/// A share with a fixed key, its address, and the banner it printed.
struct Share(Child, String, Vec<String>);
impl Drop for Share {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn share(root: &Path) -> Share {
    let mut child = Command::new(BIN)
        .env("JALANTOL_STATE_DIR", state())
        .env("JALANTOL_TOKEN", KEY)
        .arg("serve")
        .arg(root)
        .args(["--port", "0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (mut addr, mut banner) = (String::new(), vec![]);
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        if let Some(url) = line.strip_prefix("Open: http://") {
            addr = url.trim_end_matches('/').to_owned();
        }
        let done = line.starts_with("Press Ctrl");
        banner.push(line);
        if done {
            break;
        }
    }
    Share(child, addr, banner)
}

fn jalantol(key: &str, args: &[&str]) -> std::process::Output {
    Command::new(BIN)
        .env("JALANTOL_STATE_DIR", state())
        .env("JALANTOL_TOKEN", key)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn a_fixed_key_is_never_printed() {
    let dir = tempdir().unwrap();
    let s = share(dir.path());
    let banner = s.2.join("\n");
    assert!(!banner.contains(KEY), "{banner}");
    assert!(
        banner.contains("Access key: set by JALANTOL_TOKEN (fingerprint "),
        "{banner}"
    );
}

#[test]
fn exit_codes_tell_a_scheduler_what_went_wrong() {
    let dir = tempdir().unwrap();
    let s = share(dir.path());
    let dest = dir.path().join("out");
    let dest = dest.to_str().unwrap();
    let out = jalantol(KEY, &["sync", &s.1, dest]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");

    let wrong = jalantol("0000000000000000000000000000000000000000", &["ls", &s.1]);
    assert_eq!(wrong.status.code(), Some(3), "{wrong:?}");
    let text = String::from_utf8_lossy(&wrong.stderr);
    assert!(text.contains("jalantol key save HOST"), "{text}");

    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let closed = jalantol(KEY, &["ls", &format!("127.0.0.1:{port}")]);
    assert_eq!(closed.status.code(), Some(2), "{closed:?}");
    let text = String::from_utf8_lossy(&closed.stderr);
    assert!(text.contains("nothing is listening"), "{text}");
}

#[test]
fn quiet_logged_syncs_keep_one_summary_per_run() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("share");
    fs::create_dir(&root).unwrap();
    for i in 0..5 {
        fs::write(root.join(format!("f{i}.txt")), format!("file {i}")).unwrap();
    }
    let s = share(&root);
    let dest = dir.path().join("out");
    let log = dir.path().join("logs").join("sync.log");
    let args = [
        "sync",
        &s.1,
        dest.to_str().unwrap(),
        "--quiet",
        "--log",
        log.to_str().unwrap(),
    ];
    for _ in 0..2 {
        let out = jalantol(KEY, &args);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    }
    let text = fs::read_to_string(&log).unwrap();
    assert!(!text.contains("ADD"), "{text}");
    assert_eq!(text.matches("] Sync started").count(), 2, "{text}");
    assert_eq!(text.matches("] Finished: ok").count(), 2, "{text}");
    assert!(text.contains("5 copied, 0 identical"), "{text}");
    assert!(text.contains("0 copied, 5 identical"), "{text}");
    assert_eq!(fs::read_to_string(dest.join("f3.txt")).unwrap(), "file 3");
}

#[test]
fn max_time_stops_a_run_with_its_own_exit_code() {
    // A host that accepts connections and never answers: the run hangs.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let host = silent.local_addr().unwrap().to_string();
    let dir = tempdir().unwrap();
    let dest = dir.path().join("out");
    let began = std::time::Instant::now();
    let out = jalantol(
        KEY,
        &["sync", &host, dest.to_str().unwrap(), "--max-time", "2s"],
    );
    assert_eq!(out.status.code(), Some(4), "{out:?}");
    assert!(began.elapsed().as_secs() < 30);
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.to_lowercase().contains("stopped after --max-time 2 s"),
        "{text}"
    );
}

#[cfg(unix)]
#[test]
fn sigterm_stops_a_share_like_ctrl_c() {
    let dir = tempdir().unwrap();
    let mut s = share(dir.path());
    let pid = s.0.id().to_string();
    assert!(
        Command::new("kill")
            .args(["-TERM", &pid])
            .status()
            .unwrap()
            .success()
    );
    let status = s.0.wait().unwrap();
    let mut stderr = String::new();
    std::io::Read::read_to_string(&mut s.0.stderr.take().unwrap(), &mut stderr).unwrap();
    assert!(status.success(), "{status:?} {stderr}");
    assert!(
        stderr.contains("Stopping: finishing open transfers"),
        "{stderr}"
    );
}

#[test]
fn a_run_with_no_key_and_nobody_to_type_one_says_what_fixes_it() {
    let dir = tempdir().unwrap();
    // No share needed: the key is asked for before connecting. Port 9 has no
    // stored key on any machine that runs the tests.
    let out = Command::new(BIN)
        .env("JALANTOL_STATE_DIR", state())
        .env_remove("JALANTOL_TOKEN")
        .args(["ls", "127.0.0.1:9"])
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("jalantol key save 127.0.0.1:9"), "{text}");
}

#[cfg(windows)]
#[test]
fn stop_event_stops_a_key_file_share_cleanly() {
    use sha2::{Digest, Sha256};
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent},
    };

    let dir = tempdir().unwrap();
    let key_file = dir.path().join("share.key");
    fs::write(&key_file, format!("{KEY}\n")).unwrap();
    let mut child = Command::new(BIN)
        .env("JALANTOL_STATE_DIR", state())
        .arg("serve")
        .arg(dir.path())
        .args(["--port", "0", "--key-file"])
        .arg(&key_file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        if line.unwrap().starts_with("Press Ctrl") {
            break;
        }
    }
    let canonical = fs::canonicalize(&key_file).unwrap();
    let shown = canonical
        .display()
        .to_string()
        .trim_start_matches(r"\\?\")
        .to_lowercase();
    let fp = hex::encode(Sha256::digest(shown.as_bytes()))[..12].to_owned();
    let wide: Vec<u16> = format!("Local\\JalantolStop-{fp}\0")
        .encode_utf16()
        .collect();
    // SAFETY: wide is NUL-terminated UTF-16; handle is checked before use.
    let signaled = unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, wide.as_ptr());
        assert!(!h.is_null(), "named stop event not created");
        let ok = SetEvent(h) != 0;
        CloseHandle(h);
        ok
    };
    assert!(signaled);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Stopping: finishing open transfers"),
        "{stderr}"
    );
}
