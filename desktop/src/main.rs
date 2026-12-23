#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read},
    net::TcpListener,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tauri::{
    Manager,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;

type Result<T> = std::result::Result<T, String>;
type Shared = Arc<Mutex<Supervisor>>;
fn error(e: impl ToString) -> String {
    e.to_string()
}

#[derive(Clone, Serialize, Deserialize, Debug)]
struct Config {
    source: PathBuf,
    restore: PathBuf,
    device: String,
    #[serde(default)]
    peers: Vec<String>,
    #[serde(default)]
    encrypt: bool,
}
impl Config {
    fn check(&self) -> Result<()> {
        if !self.source.is_absolute()
            || !self.source.is_dir()
            || !self.restore.is_absolute()
            || !self.restore.is_dir()
        {
            return Err("Choose two existing local folders.".into());
        }
        let source = self.source.canonicalize().map_err(error)?;
        let restore = self.restore.canonicalize().map_err(error)?;
        if source.parent().is_none() || source.starts_with(&restore) || restore.starts_with(&source)
        {
            return Err("Use separate folders and avoid sharing an entire drive.".into());
        }
        if self.device.is_empty()
            || self.device.len() > 32
            || !self
                .device
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        {
            return Err(
                "Use a short device name with letters, digits, underscores or dashes.".into(),
            );
        }
        if self.peers.len() > 32
            || self.peers.iter().any(|peer| {
                peer.len() > 320
                    || peer.contains(char::is_whitespace)
                    || !peer.contains('=')
                    || !peer.contains(':')
            })
        {
            return Err(
                "Enter a device and address for each peer, such as spark=spark:7440.".into(),
            );
        }
        Ok(())
    }
}
fn base() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .ok_or("Local storage unavailable")?
        .join(".jalantol/Drive"))
}
fn settings() -> Result<PathBuf> {
    Ok(base()?.join("desktop.json"))
}
fn agent() -> Result<Command> {
    let path = std::env::current_exe()
        .map_err(error)?
        .with_file_name(if cfg!(windows) {
            "jalantol.exe"
        } else {
            "jalantol"
        });
    if !path.is_file() {
        return Err("Place the Jalantol agent executable next to the desktop app.".into());
    }
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command.arg("drive").stdin(Stdio::null());
    Ok(command)
}

struct Running {
    child: Child,
    port: u16,
    owner: String,
}
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Default)]
struct Supervisor {
    running: Option<Running>,
    starting: bool,
    restarts: u8,
    notice: String,
    locked: bool,
    last_input: Option<std::time::Instant>,
    idle_seconds: u64,
    config: Option<Config>,
}
fn start(config: &Config) -> Result<Running> {
    config.check()?;
    let port = if TcpListener::bind(("127.0.0.1", 7440)).is_ok() {
        "7440"
    } else {
        "0"
    };
    let mut cmd = agent()?;
    cmd.arg("run")
        .arg(&config.source)
        .arg("--restore-dir")
        .arg(&config.restore)
        .arg("--device")
        .arg(&config.device)
        .args(["--port", port, "--desktop-child"])
        .stdin(Stdio::piped());
    for peer in &config.peers {
        cmd.arg("--peer").arg(peer);
    }
    if config.encrypt {
        cmd.arg("--encrypt");
    }
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(error)?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let err = Arc::new(Mutex::new(String::new()));
    let detail = err.clone();
    let reader = thread::spawn(move || {
        for line in BufReader::new(stderr)
            .lines()
            .map_while(std::result::Result::ok)
        {
            if line.starts_with("Error:") {
                *detail.lock().unwrap() = line.chars().take(230).collect();
            }
        }
    });
    let mut running = Running {
        child,
        port: 0,
        owner: String::new(),
    };
    for line in BufReader::new(stdout)
        .lines()
        .map_while(std::result::Result::ok)
    {
        if let Some(s) = line.strip_prefix("Dashboard: http://127.0.0.1:") {
            running.port = s.trim_end_matches('/').parse().map_err(error)?;
        }
        if let Some(k) = line.strip_prefix("Owner key: ")
            && running.port != 0
            && k.len() == 64
            && k.bytes().all(|b| b.is_ascii_hexdigit())
        {
            running.owner = k.into();
            return Ok(running);
        }
    }
    drop(running);
    let _ = reader.join();
    let detail = err.lock().unwrap().clone();
    Err(if detail.is_empty() {
        "Could not start the agent. Check Google sign-in and connectivity.".into()
    } else {
        detail
    })
}
fn launch(state: &Shared, config: Config, manual: bool) -> Result<()> {
    {
        let mut s = state.lock().unwrap();
        if s.running.is_some() || s.starting {
            return Err("The device is already running or connecting.".into());
        }
        s.starting = true;
        if manual {
            s.restarts = 0;
        }
        s.notice.clear();
    }
    let result = start(&config);
    let mut s = state.lock().unwrap();
    s.starting = false;
    match result {
        Ok(r) => {
            s.running = Some(r);
            s.config = Some(config.clone());
            if manual {
                s.locked = false;
                s.last_input = Some(std::time::Instant::now());
                s.idle_seconds = 900;
            }
            if manual
                && std::fs::write(settings()?, serde_json::to_vec(&config).map_err(error)?).is_err()
            {
                s.notice = "Running. Could not save folder preferences.".into();
            }
            Ok(())
        }
        Err(e) => {
            s.notice = e.clone();
            Err(e)
        }
    }
}
fn request(port: u16, key: &str, body: &Value, timeout: u64) -> Result<Value> {
    let response = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(timeout))
        .build()
        .map_err(error)?
        .post(format!("http://127.0.0.1:{port}/api"))
        .bearer_auth(key)
        .json(body)
        .send()
        .map_err(error)?;
    if !response.status().is_success() {
        return Err(format!("Agent returned {}", response.status()));
    }
    response.json().map_err(error)
}
#[tauri::command]
fn diagnostics(app: tauri::AppHandle, state: tauri::State<Shared>) -> Result<Value> {
    let s = state.lock().unwrap();
    let configured = settings()?;
    let config = std::fs::read(configured)
        .ok()
        .and_then(|v| serde_json::from_slice::<Config>(&v).ok());
    let fallback = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    };
    Ok(
        json!({"config":config,"device":fallback,"signedIn":base()?.join("oauth.bin").is_file(),
        "available":agent().is_ok(),"starting":s.starting,"notice":s.notice,"restarts":s.restarts,
        "port":s.running.as_ref().map(|r|r.port),"locked":s.locked,"startup":app.autolaunch().is_enabled().unwrap_or(false)}),
    )
}
#[tauri::command]
fn startup(app: tauri::AppHandle, enable: bool) -> Result<()> {
    if enable {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    }
    .map_err(error)
}
#[tauri::command]
async fn pick(app: tauri::AppHandle, client: bool) -> Option<PathBuf> {
    let dialog = app.dialog().file();
    let p = if client {
        dialog
            .add_filter("Google Desktop OAuth", &["json"])
            .blocking_pick_file()
    } else {
        dialog.blocking_pick_folder()
    }?;
    p.into_path().ok()
}
#[tauri::command]
async fn connect_google(state: tauri::State<'_, Shared>, path: PathBuf) -> Result<()> {
    {
        let s = state.lock().unwrap();
        if s.running.is_some() || s.starting {
            return Err("Stop the current agent first.".into());
        }
    }
    if !path.is_absolute()
        || !path.is_file()
        || path
            .extension()
            .is_none_or(|s| !s.eq_ignore_ascii_case("json"))
        || path.metadata().map_err(error)?.len() > 65536
    {
        return Err("Select a Desktop OAuth client JSON file.".into());
    }
    let client: Value =
        serde_json::from_reader(std::fs::File::open(&path).map_err(error)?.take(65537))
            .map_err(|_| "Invalid client JSON")?;
    if !client["installed"]["client_id"].is_string()
        || !client["installed"]["client_secret"].is_string()
    {
        return Err("Google Cloud must issue this client for a Desktop app.".into());
    }
    let ok = agent()?
        .arg("login")
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(error)?;
    if !ok.success() {
        return Err("Google sign-in failed or timed out. Check the Drive API, test user and operating system keyring.".into());
    }
    Ok(())
}
#[tauri::command]
async fn start_drive(state: tauri::State<'_, Shared>, config: Config) -> Result<()> {
    launch(&state, config, true)
}
#[tauri::command]
async fn drive_request(state: tauri::State<'_, Shared>, body: Value) -> Result<Value> {
    let op = body["op"].as_str().ok_or("Invalid request")?;
    let (port, owner) = {
        let mut s = state.lock().unwrap();
        if s.last_input
            .is_some_and(|t| t.elapsed().as_secs() >= s.idle_seconds)
        {
            s.locked = true;
        }
        if op == "lock" {
            s.locked = true;
            return Ok(json!({}));
        }
        if s.locked {
            return Err("Desktop locked".into());
        }
        if op == "activity" {
            s.last_input = Some(std::time::Instant::now());
            return Ok(json!({}));
        }
        let r = s
            .running
            .as_mut()
            .ok_or("Agent unavailable. Check the desktop setup screen.")?;
        if r.child.try_wait().map_err(error)?.is_some() {
            return Err("Agent restarting".into());
        }
        (r.port, r.owner.clone())
    };
    if op == "login" {
        return Ok(json!({"session":"desktop"}));
    }
    if op == "events" {
        return Err("Use desktop refresh".into());
    }
    let overview = op == "overview";
    let result = tauri::async_runtime::spawn_blocking(move || request(port, &owner, &body, 604800))
        .await
        .map_err(error)??;
    if overview && let Some(minutes) = result["prefs"]["idle_minutes"].as_u64() {
        state.lock().unwrap().idle_seconds = minutes.clamp(1, 1440) * 60;
    }
    Ok(result)
}
#[tauri::command]
async fn unlock(state: tauri::State<'_, Shared>) -> Result<()> {
    let result = agent()?
        .arg("unlock")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(error)?;
    if !result.success() {
        return Err(
            "Authenticate locally with Windows Hello, macOS or polkit, and unlock the OS keyring."
                .into(),
        );
    }
    let mut s = state.lock().unwrap();
    s.last_input = Some(std::time::Instant::now());
    s.locked = false;
    Ok(())
}

fn show(handle: &tauri::AppHandle) {
    if let Some(win) = handle.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn monitor(state: Shared, label: MenuItem<tauri::Wry>) {
    loop {
        thread::sleep(Duration::from_secs(4));
        let (restart, probe) = {
            let mut s = state.lock().unwrap();
            if s.running
                .as_mut()
                .is_some_and(|r| r.child.try_wait().ok().flatten().is_some())
            {
                s.running.take();
                s.notice = "Agent stopped. Retrying connection.".into();
            }
            let restart =
                if s.running.is_none() && !s.starting && s.config.is_some() && s.restarts < 3 {
                    s.restarts += 1;
                    s.config.clone()
                } else {
                    None
                };
            let probe = s.running.as_ref().map(|r| {
                (
                    r.port,
                    r.owner.clone(),
                    s.config.as_ref().unwrap().device.clone(),
                )
            });
            (restart, probe)
        };
        if let Some(cfg) = restart {
            let _ = label.set_text("Restarting agent…");
            let _ = launch(&state, cfg, false);
            continue;
        }
        if let Some((port, key, device)) = probe {
            let msg = match request(port, &key, &json!({"op":"status","device":device}), 5) {
                Ok(v) => format!(
                    "{} pending · {:.1} MB left · port {port}",
                    v["count"].as_u64().unwrap_or(0),
                    v["info"]["remaining"].as_u64().unwrap_or(0) as f64 / 1e6
                ),
                Err(_) => "Checking connection…".into(),
            };
            let _ = label.set_text(msg);
        } else {
            let _ = label.set_text("Open setup to connect");
        }
    }
}

fn main() {
    let state = Shared::default();
    let shared = state.clone();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg("--startup")
                .build(),
        )
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            diagnostics,
            startup,
            pick,
            connect_google,
            start_drive,
            drive_request,
            unlock
        ])
        .setup(move |app| {
            let show_item = MenuItem::with_id(app, "show", "Open Jalantol", true, None::<&str>)?;
            let progress =
                MenuItem::with_id(app, "progress", "Checking connection…", false, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit and stop agent", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &progress, &quit])?;
            let tray = TrayIconBuilder::new()
                .icon(tauri::image::Image::from_bytes(include_bytes!(
                    "../icons/icon.png"
                ))?)
                .menu(&menu)
                .tooltip("Jalantol Drive")
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show" => show(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app);
            if tray.is_ok()
                && let Some(w) = app.get_webview_window("main")
            {
                let win = w.clone();
                w.on_window_event(move |e| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                        api.prevent_close();
                        let _ = win.hide();
                    }
                });
            }
            thread::spawn(move || monitor(shared, progress));
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Jalantol could not open");
    app.run(|app, event| {
        if let tauri::RunEvent::Exit = event {
            app.state::<Shared>().lock().unwrap().running.take();
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_nested_folders_and_bad_device_names() {
        let base = std::env::current_dir().unwrap();
        let mut cfg = Config {
            source: base.join("src"),
            restore: base.clone(),
            device: "windows".into(),
            encrypt: false,
            peers: vec![],
        };
        assert!(cfg.check().is_err());
        cfg.restore = base.join("icons");
        assert!(cfg.check().is_ok());
        cfg.device = "../other".into();
        assert!(cfg.check().is_err());
    }
}
