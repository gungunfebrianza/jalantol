use super::*;
use std::collections::BTreeSet;
use std::process::Command;

/// Every helper process starts here: no console window, and no secret from
/// this process's environment (they are removed at startup; this is the backstop).
pub(super) fn command(name: &str) -> Command {
    let c = crate::child::command(name);
    #[cfg(windows)]
    let c = {
        use std::os::windows::process::CommandExt;
        let mut c = c;
        c.creation_flags(0x08000000);
        c
    };
    c
}
/// Reaps a dialog process in the background so it never lingers as a zombie.
#[cfg(feature = "tray")]
fn reap(child: std::io::Result<std::process::Child>) {
    if let Ok(mut child) = child {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}
pub fn gpu_busy(limit: u8) -> bool {
    limit > 0
        && command("nvidia-smi")
            .args([
                "--query-gpu=utilization.gpu",
                "--format=csv,noheader,nounits",
            ])
            .output()
            .is_ok_and(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .filter_map(|v| v.trim().parse::<u8>().ok())
                    .any(|n| n >= limit)
            })
}
/// A desktop notification. The text travels in an environment variable, so
/// folder names never become part of a script. `warn` shows a warning icon.
fn notify(text: &str, warn: bool) {
    #[cfg(target_os = "macos")]
    let _ = command("osascript")
        .env("JT_NOTE", text)
        .args([
            "-e",
            // A warning also plays the alert sound.
            if warn {
                r#"display notification (system attribute "JT_NOTE") with title "Jalantol" sound name "Basso""#
            } else {
                r#"display notification (system attribute "JT_NOTE") with title "Jalantol""#
            },
        ])
        .status();
    #[cfg(target_os = "linux")]
    let _ = command("notify-send")
        .args(if warn {
            ["-u", "critical"]
        } else {
            ["-u", "normal"]
        })
        .args(["Jalantol", text])
        .status();
    #[cfg(windows)]
    let _=command("powershell.exe").env("JT_NOTE", text).env("JT_ICON", if warn {"Warning"} else {"Information"}).args(["-NoProfile","-NonInteractive","-Command",r#"Add-Type -AssemblyName System.Windows.Forms; $n=New-Object System.Windows.Forms.NotifyIcon; $n.Icon=[System.Drawing.SystemIcons]::($env:JT_ICON); $n.Visible=$true; $n.ShowBalloonTip(8000,'Jalantol',$env:JT_NOTE,$(if($env:JT_ICON -eq 'Warning'){2}else{1})); Start-Sleep 9; $n.Dispose()"#]).status();
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let _ = (text, warn);
}

/// Held uploads and backups trashed outside Jalantol, to notify about new ones.
fn alarms(h: &Hub) -> (BTreeSet<String>, u64) {
    let held = h
        .holds()
        .unwrap_or_default()
        .iter()
        .map(|x| {
            format!(
                "{}\0{}",
                x["dest"].as_str().unwrap_or(""),
                x["source"].as_str().unwrap_or("")
            )
        })
        .collect();
    let gone = h
        .db()
        .query_row(
            "SELECT count(*) FROM invalid WHERE reason IN (?,?)",
            [catalog::TRASHED, catalog::DELETED],
            |r| r.get(0),
        )
        .unwrap_or(0);
    (held, gone)
}
pub fn monitor(h: Arc<Hub>) {
    std::thread::spawn(move || {
        let mut busy = false;
        // What was already known when the agent started is shown by the
        // dashboard; only what happens from now on pops up.
        let (mut held, mut gone) = alarms(&h);
        #[cfg(not(windows))]
        let mut inhibitor: Option<std::process::Child> = None;
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let Ok(p) = h.prefs() else { continue };
            let db = h.db();
            let active = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM jobs WHERE state IN ('uploading','restoring'))",
                    [],
                    |r| r.get::<_, bool>(0),
                )
                .unwrap_or(false);
            let pending=db.query_row("SELECT EXISTS(SELECT 1 FROM jobs WHERE state IN ('uploading','queued','review'))",[],|r|r.get::<_,bool>(0)).unwrap_or(true);
            drop(db);
            if busy && !pending && p.notify {
                notify("Upload queue cleared. Check History.", false);
            }
            busy = pending;
            let (now_held, now_gone) = alarms(&h);
            if p.notify {
                for key in now_held.difference(&held) {
                    let (dest, source) = key.split_once('\0').unwrap_or((key, ""));
                    let place = if source.is_empty() {
                        dest.to_owned()
                    } else {
                        format!("{dest} / {source}")
                    };
                    notify(
                        &format!(
                            "Upload of {place} held: its files changed the way ransomware changes them. Open the dashboard before choosing Upload anyway."
                        ),
                        true,
                    );
                }
                if now_gone > gone {
                    notify(
                        &format!(
                            "{} moved to the Drive Trash or deleted outside Jalantol. Check the Trash in Google Drive: it keeps files for 30 days.",
                            catalog::copies(now_gone - gone)
                        ),
                        true,
                    );
                }
            }
            (held, gone) = (now_held, now_gone);
            let awake = p.awake && active;
            #[cfg(windows)]
            {
                #[link(name = "kernel32")]
                unsafe extern "system" {
                    fn SetThreadExecutionState(flags: u32) -> u32;
                }
                // Thread-local inhibition is reset by clearing ES_SYSTEM_REQUIRED or thread exit.
                unsafe {
                    SetThreadExecutionState(0x80000000 | u32::from(awake));
                }
            }
            #[cfg(not(windows))]
            {
                if let Some(c) = inhibitor.as_mut()
                    && c.try_wait().ok().flatten().is_some()
                {
                    inhibitor = None
                }
                if awake && inhibitor.is_none() {
                    #[cfg(target_os = "macos")]
                    {
                        inhibitor = command("caffeinate").args(["-i", "-t", "30"]).spawn().ok();
                    }
                    #[cfg(target_os = "linux")]
                    {
                        inhibitor = command("systemd-inhibit")
                            .args(["--what=sleep", "--why=Jalantol transfer", "sleep", "30"])
                            .spawn()
                            .ok();
                    }
                } else if !awake && let Some(mut c) = inhibitor.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
        }
    });
}

#[cfg(feature = "tray")]
pub fn tray(
    listener: std::net::TcpListener,
    owner: String,
    h: Arc<Hub>,
    url: String,
) -> Result<()> {
    use tao::{
        event::{Event, StartCause},
        event_loop::{ControlFlow, EventLoopBuilder},
    };
    use tray_icon::{
        TrayIconBuilder,
        menu::{Menu, MenuEvent, MenuItem},
    };
    ensure!(h.coordinator.is_none(), "use --tray on the coordinator");
    let ev = EventLoopBuilder::<MenuEvent>::with_user_event().build();
    let proxy = ev.create_proxy();
    MenuEvent::set_event_handler(Some(move |e| {
        let _ = proxy.send_event(e);
    }));
    let menu = Menu::new();
    let show = MenuItem::new("Open dashboard", true, None);
    let key = MenuItem::new("Show owner key", true, None);
    let pause = MenuItem::new("Pause or resume", true, None);
    let quiet = MenuItem::new("Toggle quiet mode", true, None);
    let speed = MenuItem::new("Waiting for transfers", false, None);
    let quit = MenuItem::new("Quit Jalantol Drive", true, None);
    menu.append_items(&[&show, &key, &speed, &pause, &quiet, &quit])?;
    let mut builder = Some(
        TrayIconBuilder::new()
            .with_icon(crate::tray::road_icon()?)
            .with_menu(Box::new(menu))
            .with_tooltip("Jalantol Drive"),
    );
    let mut tray = None;
    let server = h.clone();
    let auth = owner.clone();
    std::thread::spawn(move || {
        let result = tokio::runtime::Runtime::new().unwrap().block_on(async {
            tokio::select! {
                result = web::serve(listener, auth, server.clone()) => result,
                // Ctrl+C in the console stops as cleanly as Quit in the menu.
                _ = tokio::signal::ctrl_c() => {
                    let h = server.clone();
                    let _ = tokio::task::spawn_blocking(move || h.shutdown()).await;
                    std::process::exit(0)
                }
            }
        });
        if let Err(e) = result {
            eprintln!("{e}")
        }
    });
    let mut last = (Instant::now(), h.usage()?);
    ev.run(move|event,_,flow|{
        *flow=ControlFlow::WaitUntil(Instant::now()+Duration::from_secs(3));
        match event{
            Event::NewEvents(StartCause::Init)=>{tray=builder.take().unwrap().build().ok();if tray.is_none(){*flow=ControlFlow::ExitWithCode(1);}}
            Event::NewEvents(StartCause::ResumeTimeReached{..})=>{
                let n=h.usage().unwrap_or_default();
                speed.set_text(format!("{:.1} MB/s reserved",n.saturating_sub(last.1) as f64/1e6/last.0.elapsed().as_secs_f64()));
                last=(Instant::now(),n);
            }
            Event::UserEvent(e)=>{
                if e.id==quit.id(){tray.take();h.shutdown();*flow=ControlFlow::Exit;}
                else if e.id==show.id(){let _=open::that(&url);}
                else if e.id==key.id(){
                    // The key stays in process until explicitly displayed on the local desktop.
                    #[cfg(windows)]
                    {reap(command("powershell.exe").env("JT_SHOW",&*owner).args(["-NoProfile","-Command","Add-Type -AssemblyName PresentationFramework; [System.Windows.MessageBox]::Show($env:JT_SHOW,'Jalantol owner key (Ctrl+C to copy dialog)')"]).spawn());}
                    #[cfg(target_os="macos")]
                    {reap(command("osascript").env("JT_SHOW",&*owner).args(["-e",r#"display dialog "Jalantol owner key" default answer (system attribute "JT_SHOW")"#]).spawn());}
                    #[cfg(target_os="linux")]
                    {use std::process::Stdio;if let Ok(mut child)=command("zenity").args(["--text-info","--title=Jalantol owner key"]).stdin(Stdio::piped()).spawn(){if let Some(mut stdin)=child.stdin.take(){let _=stdin.write_all(owner.as_bytes());}reap(Ok(child));}}
                }
                else if let Ok(mut p)=h.prefs(){
                    if e.id==quiet.id(){p.quiet = !p.quiet;}
                    if e.id==pause.id(){p.paused = !p.paused;p.pause_until=0;p.drain=false;}
                    let _=h.set("prefs",&json!(p).to_string());
                    h.changed();
                }
            }
            _=>{}
        }
    })
}
