//! `jalantol sync … --schedule 1h`: a scheduled job that runs one sync at a
//! time, with the key from the key store, hidden, logged. A Task Scheduler
//! task on Windows, a systemd user timer on Linux, a launchd agent on macOS.

use anyhow::{Context, Result, bail, ensure};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Each scheduled run stops after this long; the next one continues.
pub const RUN_LIMIT: Duration = Duration::from_secs(12 * 3600);

/// What the task runs, besides `sync HOST FOLDER`.
pub struct Task<'a> {
    pub exe: &'a Path,
    pub host: &'a str,
    pub folder: &'a Path,
    /// `--replace`, `--push` or `--two-way`, as given.
    pub flags: &'a [&'a str],
    pub every: Duration,
    pub log: &'a Path,
    /// Local time of the first run, `2026-12-25T10:00:00`.
    pub start: &'a str,
}

/// One argument for a Windows command line, as `CommandLineToArgvW` reads it.
pub fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.into();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

pub(crate) fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// ISO 8601 for Task Scheduler: whole minutes, at least one.
fn period(d: Duration) -> String {
    let minutes = (d.as_secs() / 60).max(1);
    if minutes.is_multiple_of(1440) {
        format!("P{}D", minutes / 1440)
    } else if minutes.is_multiple_of(60) {
        format!("PT{}H", minutes / 60)
    } else {
        format!("PT{minutes}M")
    }
}

impl Task<'_> {
    /// The words after the program: `sync HOST FOLDER FLAGS --quiet …`.
    pub fn sync_args(&self) -> Vec<String> {
        let mut args = vec![
            "sync".to_owned(),
            self.host.to_owned(),
            self.folder.to_string_lossy().into_owned(),
        ];
        args.extend(self.flags.iter().map(|f| (*f).to_owned()));
        args.extend([
            "--quiet".into(),
            "--log".into(),
            self.log.to_string_lossy().into_owned(),
            "--max-time".into(),
            format!("{}s", RUN_LIMIT.as_secs()),
        ]);
        args
    }

    /// The arguments of the Task Scheduler action, which runs conhost.
    pub fn arguments(&self) -> String {
        let mut args = vec!["--headless".to_owned(), quote(&self.exe.to_string_lossy())];
        args.extend(self.sync_args().iter().map(|a| quote(a)));
        args.join(" ")
    }

    /// The Task Scheduler command and arguments. Prefers `jalantol-desktop.exe
    /// --run-hidden` when placed beside `jalantol.exe` so Task Scheduler gets
    /// zero console flash AND the real sync exit code; falls back to
    /// `conhost.exe --headless` for standalone CLI installations.
    pub fn command_and_arguments(&self) -> (String, String) {
        let desktop = self.exe.with_file_name("jalantol-desktop.exe");
        if desktop.is_file() {
            let mut args = vec!["--run-hidden".to_owned()];
            args.extend(self.sync_args().iter().map(|a| quote(a)));
            return (desktop.to_string_lossy().into_owned(), args.join(" "));
        }
        ("conhost.exe".to_owned(), self.arguments())
    }

    pub fn render(&self) -> String {
        let (command, arguments) = self.command_and_arguments();
        format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>{description}</Description>
  </RegistrationInfo>
  <Triggers>
    <TimeTrigger>
      <StartBoundary>{start}</StartBoundary>
      <Repetition>
        <Interval>{every}</Interval>
        <StopAtDurationEnd>false</StopAtDurationEnd>
      </Repetition>
      <Enabled>true</Enabled>
    </TimeTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>{limit}</ExecutionTimeLimit>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
      <Arguments>{arguments}</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
            description = xml(&format!(
                "Jalantol sync from {} into {}. Log: {}",
                self.host,
                self.folder.display(),
                self.log.display()
            )),
            start = self.start,
            every = period(self.every),
            // A little longer than --max-time, which stops the sync cleanly.
            limit = period(RUN_LIMIT + Duration::from_secs(3600)),
            command = xml(&quote(&command)),
            arguments = xml(&arguments),
        )
    }
}

/// The task's name in Task Scheduler, under a Jalantol folder. The folder's
/// last name keeps it readable; a short hash of the whole path keeps
/// `D:\A\Data` and `E:\B\Data` from replacing each other's task and log.
pub fn name(host: &str, folder: &Path) -> String {
    // `D:\Data\` (as Tab completion types it) is the same folder as `D:\Data`.
    let folder = &without_trailing_slash(folder);
    // Windows and macOS paths ignore case: D:\Data and d:\data are one folder.
    let path = folder.to_string_lossy();
    let path = if cfg!(any(windows, target_os = "macos")) {
        path.to_lowercase()
    } else {
        path.into_owned()
    };
    let tag = &crate::keystore::fingerprint(&path)[..6];
    format!("{} ({tag})", legacy_name(host, folder))
}

/// `folder` without separators at its end, except for a root such as `D:\`
/// or `/`, which needs its one.
pub fn without_trailing_slash(folder: &Path) -> PathBuf {
    let text = folder.to_string_lossy();
    let trimmed = text.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() || trimmed.ends_with(':') {
        folder.to_path_buf()
    } else {
        PathBuf::from(trimmed)
    }
}

/// The name builds of 0.8.3 (tagged, never released) gave a task, before the
/// path's hash was added.
pub fn legacy_name(host: &str, folder: &Path) -> String {
    // The last name, split at either slash, so the name does not depend on
    // which system reads the path.
    let text = folder.to_string_lossy();
    let leaf = match folder.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => text.to_string(),
    };
    // A Windows path read on Linux or macOS is one name: split it at `\`.
    let leaf = match leaf.rsplit('\\').next() {
        Some(last) if !last.is_empty() => last.to_owned(),
        _ => leaf,
    };
    let clean: String = format!("Sync {host} to {leaf}")
        .chars()
        .map(|c| if r#"\/:*?"<>|"#.contains(c) { '-' } else { c })
        .collect();
    format!("Jalantol\\{clean}")
}

/// The name of the task already registered for this sync: today's name, or the
/// one 0.8.3 used. Today's name when neither exists.
pub fn existing(host: &str, folder: &Path) -> String {
    let current = name(host, folder);
    let legacy = legacy_name(host, folder);
    if cfg!(windows) && !exists(&current) && exists(&legacy) {
        legacy
    } else {
        current
    }
}

pub fn exists(task_name: &str) -> bool {
    schtasks(&["/Query", "/TN", task_name]).is_ok()
}

/// The file name a task's log and units are named after:
/// `Sync-spark-to-Data-0a1b2c`.
fn file_stem(task: &str) -> String {
    task.trim_start_matches("Jalantol\\")
        .chars()
        .filter(|c| !"()".contains(*c))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

/// Where a scheduled sync writes its log.
pub fn log_path(task: &str) -> Result<PathBuf> {
    let base = dirs::data_local_dir().context("no local app data folder")?;
    // Windows keeps Jalantol's data in .jalantol; elsewhere, the usual visible name.
    let app = if cfg!(windows) {
        ".jalantol"
    } else {
        "jalantol"
    };
    Ok(base
        .join(app)
        .join("logs")
        .join(format!("{}.log", file_stem(task))))
}

/// How the scheduled sync runs, for the message after scheduling it.
pub fn how_it_runs() -> &'static str {
    if cfg!(windows) {
        "It runs while you are signed in, hidden; runs missed while the PC slept start when it wakes."
    } else if cfg!(target_os = "macos") {
        "It runs while you are logged in; a run missed while the Mac slept starts when it wakes."
    } else {
        "It runs as a systemd user timer, also after a reboot, and while you are logged out when linger is on."
    }
}

/// The name people see and search for: the Task Scheduler task on Windows,
/// the timer or launchd label elsewhere.
pub fn shown_name(task: &str) -> String {
    if cfg!(windows) {
        task.to_owned()
    } else if cfg!(target_os = "macos") {
        unix::label(task)
    } else {
        format!("{}.timer", unix::unit(task))
    }
}

/// Registers (or replaces) the scheduled sync. Says when it first runs.
pub fn register(task_name: &str, task: &Task, watch: bool) -> Result<String> {
    let first = if cfg!(windows) {
        windows_register(task_name, task)?;
        format!("first run at {}", &task.start[11..16])
    } else {
        unix::register(task_name, task)?
    };
    if let Some(path) = index_path() {
        let entry = Scheduled {
            name: task_name.to_owned(),
            host: task.host.to_owned(),
            folder: task.folder.to_path_buf(),
            every: task.every.as_secs(),
            log: task.log.to_path_buf(),
            watch,
            args: task.sync_args(),
        };
        // The index only helps `jalantol schedules`; the job runs without it.
        let _ = update_index(&path, task_name, Some(entry));
    }
    Ok(first)
}

/// Removes the scheduled job and its log. A job somebody already removed from
/// the scheduler by hand is only taken off Jalantol's list.
pub fn unregister(task_name: &str) -> Result<()> {
    let removed = if cfg!(windows) {
        remove_task(task_name)?
    } else {
        unix::unregister(task_name)?
    };
    ensure!(
        removed || list().iter().any(|s| s.name == task_name),
        "no scheduled sync {}",
        shown_name(task_name)
    );
    if let Ok(log) = log_path(task_name) {
        let _ = std::fs::remove_file(log);
    }
    if let Some(path) = index_path() {
        let _ = update_index(&path, task_name, None);
    }
    Ok(())
}

/// A sync this computer runs on a schedule, as `jalantol schedules` lists it.
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq)]
pub struct Scheduled {
    pub name: String,
    pub host: String,
    pub folder: PathBuf,
    /// Seconds between runs.
    pub every: u64,
    pub log: PathBuf,
    /// Also run it soon after a change (`schedules --watch`), with these
    /// arguments. Empty for schedules made before 0.8.8.
    #[serde(default)]
    pub watch: bool,
    #[serde(default)]
    pub args: Vec<String>,
}

fn index_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("jalantol").join("schedules.json"))
}

fn read_index(path: &Path) -> Vec<Scheduled> {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn update_index(path: &Path, name: &str, entry: Option<Scheduled>) -> Result<()> {
    let mut all = read_index(path);
    all.retain(|s| s.name != name);
    all.extend(entry);
    all.sort_by(|a, b| a.name.cmp(&b.name));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::files::durable_write(path, &serde_json::to_vec_pretty(&all)?)?;
    Ok(())
}

/// The syncs `--schedule` set up on this computer.
pub fn list() -> Vec<Scheduled> {
    index_path().map(|p| read_index(&p)).unwrap_or_default()
}

/// Next and last run, as the scheduler sees them.
pub fn describe(task_name: &str) -> Result<String> {
    if cfg!(windows) {
        windows_describe(task_name)
    } else {
        unix::describe(task_name)
    }
}

pub(crate) fn schtasks(args: &[&str]) -> Result<String> {
    let out = crate::child::command("schtasks.exe")
        .args(args)
        .output()
        .context("run schtasks.exe")?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(text)
}

fn windows_register(task_name: &str, task: &Task) -> Result<()> {
    create_task(task_name, &task.render())
}

/// Creates (or replaces) the Task Scheduler task `task_name` from its XML.
pub(crate) fn create_task(task_name: &str, xml: &str) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("task.xml");
    // Task Scheduler reads the XML as UTF-16, as its declaration says.
    let mut bytes = vec![0xFF, 0xFE];
    for unit in xml.encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
    std::fs::write(&file, bytes)?;
    schtasks(&[
        "/Create",
        "/TN",
        task_name,
        "/XML",
        &file.to_string_lossy(),
        "/F",
    ])
    .with_context(|| format!("create the scheduled task {task_name}"))?;
    Ok(())
}

/// Deletes a task. `false` if there was none; an error if it is still there.
pub(crate) fn remove_task(task_name: &str) -> Result<bool> {
    let deleted = schtasks(&["/Delete", "/TN", task_name, "/F"]);
    // A refusal and a missing task fail alike: ask which one it was.
    if let Err(e) = deleted {
        if task_info(task_name)?.is_some() {
            return Err(e.context(format!("remove the scheduled task {task_name}")));
        }
        return Ok(false);
    }
    remove_empty_folder();
    Ok(true)
}

/// A task as Task Scheduler reports it.
pub(crate) struct TaskInfo {
    pub state: String,
    pub next: String,
    pub last: String,
}

/// Asks the Task Scheduler API, because `schtasks` translates its output to
/// the language of Windows. `None` if there is no such task.
pub(crate) fn task_info(task_name: &str) -> Result<Option<TaskInfo>> {
    let script = format!(
        "$ErrorActionPreference = 'Stop'; \
         $s = New-Object -ComObject Schedule.Service; $s.Connect(); \
         try {{ $t = $s.GetFolder('\\').GetTask('{}') }} catch {{ \
           $e = $_.Exception; if ($e.InnerException) {{ $e = $e.InnerException }}; \
           if (@(-2147024894, -2147024893) -contains $e.HResult) {{ 'missing'; exit 0 }}; throw }}; \
         $f = {{ param($d) if ($d.Year -lt 2000) {{ '-' }} else {{ \
           $d.ToString('yyyy-MM-dd HH:mm', [Globalization.CultureInfo]::InvariantCulture) }} }}; \
         '{{0}}|{{1}}|{{2}}' -f [int]$t.State, (& $f $t.NextRunTime), (& $f $t.LastRunTime)",
        task_name.replace('\'', "''")
    );
    let out = crate::child::command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .context("run powershell.exe")?;
    let text = String::from_utf8_lossy(&out.stdout);
    ensure!(
        out.status.success(),
        "Task Scheduler did not answer: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    if text.trim() == "missing" {
        return Ok(None);
    }
    parse_task(&text).map(Some)
}

fn parse_task(text: &str) -> Result<TaskInfo> {
    let fields: Vec<&str> = text.trim().split('|').collect();
    let [state, next, last] = fields[..] else {
        bail!("unexpected answer from Task Scheduler: {}", text.trim());
    };
    let time = |t: &str, none: &str| if t == "-" { none.into() } else { t.to_owned() };
    Ok(TaskInfo {
        state: match state {
            "1" => "Disabled",
            "2" => "Queued",
            "3" => "Ready",
            "4" => "Running",
            _ => "Unknown",
        }
        .into(),
        next: time(next, "none"),
        last: time(last, "never"),
    })
}

/// Task Scheduler keeps an empty Jalantol folder after its last task goes;
/// schtasks cannot remove folders, the Task Scheduler COM API can.
pub(crate) fn remove_empty_folder() {
    let script = "$s = New-Object -ComObject Schedule.Service; $s.Connect(); \
        $f = $s.GetFolder('\\Jalantol'); \
        if ($f.GetTasks(1).Count -eq 0 -and $f.GetFolders(0).Count -eq 0) \
        { $s.GetFolder('\\').DeleteFolder('Jalantol', 0) }";
    let _ = crate::child::command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Next run, last run and state. The last result is left out: it is the
/// hidden console's, always 0, and the log has the sync's.
fn windows_describe(task_name: &str) -> Result<String> {
    let t = task_info(task_name)?.with_context(|| format!("no scheduled task {task_name}"))?;
    Ok(format!(
        "State: {}\nNext run: {}\nLast run: {}",
        t.state, t.next, t.last
    ))
}

/// systemd user timers (Linux) and launchd agents (macOS).
pub(crate) mod unix {
    use super::*;
    use crate::service::word;

    /// `jalantol-sync-spark-to-data-0a1b2c`: lowercase, safe in unit names.
    pub fn unit(task: &str) -> String {
        let mut out = String::from("jalantol-");
        for c in file_stem(task).to_lowercase().chars() {
            let c = if c.is_ascii_alphanumeric() || c == '.' {
                c
            } else {
                '-'
            };
            if !(c == '-' && out.ends_with('-')) {
                out.push(c);
            }
        }
        out.trim_end_matches('-').to_owned()
    }

    /// `org.jalantol.sync-spark-to-data-0a1b2c`.
    pub fn label(task: &str) -> String {
        format!("org.jalantol.{}", &unit(task)["jalantol-".len()..])
    }

    pub fn service_unit(task: &Task) -> String {
        let mut exec = vec![word(&task.exe.to_string_lossy())];
        exec.extend(task.sync_args().iter().map(|a| word(a)));
        format!(
            "# Written by `jalantol sync --schedule`. Change it with that command.\n\
             [Unit]\n\
             Description=Jalantol sync from {host} into {folder}\n\
             After=network-online.target\n\
             \n\
             [Service]\n\
             Type=oneshot\n\
             ExecStart={exec}\n\
             # --max-time stops a run after 12 hours; the next one continues.\n\
             TimeoutStartSec=13h\n\
             Nice=10\n\
             {hardening}",
            host = task.host.replace('%', "%%"),
            folder = task.folder.display().to_string().replace('%', "%%"),
            exec = exec.join(" "),
            hardening = crate::service::HARDENING,
        )
    }

    pub fn timer_unit(task: &Task) -> String {
        format!(
            "# Written by `jalantol sync --schedule`. Change it with that command.\n\
             [Unit]\n\
             Description=Jalantol sync from {host} every {minutes} min\n\
             \n\
             [Timer]\n\
             # A minute after it is enabled or the machine starts, then every interval\n\
             # after the last run began. A run never overlaps the one before.\n\
             OnActiveSec=1min\n\
             OnUnitActiveSec={seconds}s\n\
             AccuracySec=1min\n\
             \n\
             [Install]\n\
             WantedBy=timers.target\n",
            host = task.host.replace('%', "%%"),
            minutes = task.every.as_secs() / 60,
            seconds = task.every.as_secs(),
        )
    }

    pub fn plist(label: &str, task: &Task) -> String {
        let mut words = vec![task.exe.to_string_lossy().into_owned()];
        words.extend(task.sync_args());
        let args: String = words
            .iter()
            .map(|w| format!("    <string>{}</string>\n", xml(w)))
            .collect();
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- Written by `jalantol sync --schedule`. Change it with that command. -->
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
{args}  </array>
  <key>StartInterval</key>
  <integer>{seconds}</integer>
  <key>RunAtLoad</key>
  <true/>
  <key>ProcessType</key>
  <string>Background</string>
</dict>
</plist>
"#,
            label = xml(label),
            seconds = task.every.as_secs(),
        )
    }

    pub(crate) fn run(program: &str, args: &[&str]) -> Result<String> {
        let out = crate::child::command(program)
            .args(args)
            .output()
            .with_context(|| format!("run {program}"))?;
        ensure!(
            out.status.success(),
            "`{program} {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn systemd_dir() -> Result<PathBuf> {
        Ok(dirs::config_dir()
            .context("no home folder to keep the timer in")?
            .join("systemd/user"))
    }

    pub(crate) fn plist_path(label: &str) -> Result<PathBuf> {
        Ok(dirs::home_dir()
            .context("no home folder")?
            .join("Library/LaunchAgents")
            .join(format!("{label}.plist")))
    }

    #[cfg(unix)]
    pub(crate) fn domain() -> String {
        // SAFETY: getuid has no preconditions and cannot fail.
        format!("gui/{}", unsafe { libc::getuid() })
    }
    #[cfg(not(unix))]
    pub(crate) fn domain() -> String {
        unreachable!("launchd runs only on macOS")
    }

    /// launchd agents need someone logged in at the Mac: an SSH session
    /// alone has no `gui/UID` domain to load them into.
    pub(crate) fn check_gui() -> Result<()> {
        ensure!(
            run("launchctl", &["print", &domain()]).is_ok(),
            "this needs you to be logged in at the Mac (its desktop), not only over SSH: launchd has no session to run it in"
        );
        Ok(())
    }

    pub fn register(task_name: &str, task: &Task) -> Result<String> {
        if cfg!(target_os = "macos") {
            check_gui()?;
            let label = label(task_name);
            let path = plist_path(&label)?;
            std::fs::create_dir_all(path.parent().unwrap())?;
            // Replacing a loaded agent: unload the old one first.
            let _ = run("launchctl", &["bootout", &format!("{}/{label}", domain())]);
            std::fs::write(&path, plist(&label, task))?;
            run(
                "launchctl",
                &["bootstrap", &domain(), &path.to_string_lossy()],
            )?;
            return Ok("first run now".into());
        }
        let unit = unit(task_name);
        let dir = systemd_dir()?;
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(format!("{unit}.service")), service_unit(task))?;
        std::fs::write(dir.join(format!("{unit}.timer")), timer_unit(task))?;
        run("systemctl", &["--user", "daemon-reload"])?;
        run("systemctl", &["--user", "enable", &format!("{unit}.timer")])?;
        // Restart, so a changed interval counts from now.
        run(
            "systemctl",
            &["--user", "restart", &format!("{unit}.timer")],
        )?;
        let user = std::env::var("USER").unwrap_or_default();
        if run("loginctl", &["enable-linger", &user]).is_err() {
            eprintln!(
                "It runs only while you are logged in. To run it after you log out too: sudo loginctl enable-linger {user}"
            );
        }
        Ok("first run in a minute".into())
    }

    /// Unloads a launchd agent and removes its file. An error if launchd
    /// still has it, which keeps the file so it can be tried again.
    pub(crate) fn remove_agent(label: &str) -> Result<bool> {
        let target = format!("{}/{label}", domain());
        let unloaded = run("launchctl", &["bootout", &target]);
        // It also fails when nothing was loaded, and takes a moment otherwise.
        let mut tries = 0;
        while run("launchctl", &["print", &target]).is_ok() {
            if tries == 20 {
                unloaded.with_context(|| format!("stop {label}"))?;
                bail!("{label} is still stopping. Try again in a moment");
            }
            tries += 1;
            std::thread::sleep(Duration::from_millis(300));
        }
        match std::fs::remove_file(plist_path(label)?) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(unloaded.is_ok()),
            Err(e) => Err(e).with_context(|| format!("remove the file of {label}")),
        }
    }

    /// `false` if there was no such job.
    pub fn unregister(task_name: &str) -> Result<bool> {
        if cfg!(target_os = "macos") {
            return remove_agent(&label(task_name));
        }
        let unit = unit(task_name);
        let dir = systemd_dir()?;
        let timer = dir.join(format!("{unit}.timer"));
        if !timer.exists() {
            return Ok(false);
        }
        // While systemd cannot be asked, the timer would go on without its file.
        run(
            "systemctl",
            &["--user", "disable", "--now", &format!("{unit}.timer")],
        )?;
        let _ = run("systemctl", &["--user", "stop", &format!("{unit}.service")]);
        std::fs::remove_file(&timer)?;
        let _ = std::fs::remove_file(dir.join(format!("{unit}.service")));
        let _ = run("systemctl", &["--user", "daemon-reload"]);
        Ok(true)
    }

    pub fn describe(task_name: &str) -> Result<String> {
        if cfg!(target_os = "macos") {
            let label = label(task_name);
            let text = run("launchctl", &["print", &format!("{}/{label}", domain())])
                .with_context(|| format!("no scheduled sync {label}"))?;
            let wanted = ["state =", "runs =", "run interval =", "last exit code ="];
            let lines: Vec<&str> = text
                .lines()
                .map(str::trim)
                .filter(|l| wanted.iter().any(|w| l.starts_with(w)))
                .collect();
            return Ok(lines.join("\n"));
        }
        let unit = unit(task_name);
        ensure!(
            systemd_dir()?.join(format!("{unit}.timer")).exists(),
            "no scheduled sync {unit}.timer"
        );
        let text = run(
            "systemctl",
            &[
                "--user",
                "show",
                &format!("{unit}.timer"),
                "-p",
                "ActiveState",
                "-p",
                "NextElapseUSecRealtime",
                "-p",
                "LastTriggerUSec",
            ],
        )?;
        let field = |name: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(&format!("{name}=")))
                .filter(|v| !v.is_empty() && *v != "n/a")
                .unwrap_or("none")
                .to_owned()
        };
        Ok(format!(
            "State: {}\nNext run: {}\nLast run: {}",
            field("ActiveState"),
            field("NextElapseUSecRealtime"),
            field("LastTriggerUSec")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_survive_windows_quoting() {
        assert_eq!(quote("plain"), "plain");
        assert_eq!(quote("D:\\Dari Spark"), "\"D:\\Dari Spark\"");
        assert_eq!(quote("D:\\"), "D:\\");
        assert_eq!(quote("D:\\with space\\"), "\"D:\\with space\\\\\"");
        assert_eq!(quote("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(quote(""), "\"\"");
    }

    #[test]
    fn task_states_do_not_depend_on_the_language() {
        let t = parse_task("4|2027-01-02 22:00|-\r\n").unwrap();
        assert_eq!(
            (&t.state[..], &t.next[..], &t.last[..]),
            ("Running", "2027-01-02 22:00", "never")
        );
        assert!(parse_task("Bereit").is_err());
        #[cfg(windows)]
        {
            // Read only: a task that is not there is not an error.
            let name = "Jalantol\\No such task's name";
            assert!(task_info(name).unwrap().is_none());
            assert!(!remove_task(name).unwrap());
        }
    }

    #[test]
    fn periods_are_whole_minutes() {
        assert_eq!(period(Duration::from_secs(3600)), "PT1H");
        assert_eq!(period(Duration::from_secs(1800)), "PT30M");
        assert_eq!(period(Duration::from_secs(86_400)), "P1D");
        assert_eq!(period(Duration::from_secs(20)), "PT1M");
    }

    #[test]
    fn tasks_run_one_quiet_logged_sync_at_a_time() {
        let task = Task {
            exe: Path::new("C:\\Users\\nama\\AppData\\Local\\Programs\\Jalantol\\jalantol.exe"),
            host: "100.64.0.10",
            folder: Path::new("D:\\Dari Spark"),
            flags: &["--replace", "--max-change=30"],
            every: Duration::from_secs(3600),
            log: Path::new("C:\\logs\\a&b.log"),
            start: "2026-12-25T10:00:00",
        };
        let xml = task.render();
        for part in [
            "<Interval>PT1H</Interval>",
            "<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>",
            "<StartWhenAvailable>true</StartWhenAvailable>",
            "<LogonType>InteractiveToken</LogonType>",
            "<ExecutionTimeLimit>PT13H</ExecutionTimeLimit>",
            "<Command>conhost.exe</Command>",
            "<Arguments>--headless C:\\Users\\nama\\AppData\\Local\\Programs\\Jalantol\\jalantol.exe sync 100.64.0.10 &quot;D:\\Dari Spark&quot; --replace --max-change=30 --quiet --log C:\\logs\\a&amp;b.log --max-time 43200s</Arguments>",
        ] {
            assert!(xml.contains(part), "{part}\n{xml}");
        }
        assert_eq!(
            legacy_name("100.64.0.10:7434", Path::new("D:\\Dari Spark")),
            "Jalantol\\Sync 100.64.0.10-7434 to Dari Spark"
        );
        let one = name("spark", Path::new("D:\\A\\Data"));
        let other = name("spark", Path::new("E:\\B\\Data"));
        assert!(one.starts_with("Jalantol\\Sync spark to Data ("), "{one}");
        assert_ne!(one, other);
        assert!(
            name("spark", Path::new("/home/nama/Data"))
                .starts_with("Jalantol\\Sync spark to Data (")
        );
        #[cfg(windows)]
        {
            let tag = |n: &str| n[n.len() - 8..].to_owned();
            assert_eq!(tag(&one), tag(&name("spark", Path::new("d:\\a\\data"))));
        }
        assert_ne!(log_path(&one).unwrap(), log_path(&other).unwrap());
        assert_eq!(one, name("spark", Path::new("D:\\A\\Data\\")));
        assert_eq!(without_trailing_slash(Path::new("D:\\")), Path::new("D:\\"));
        assert_eq!(without_trailing_slash(Path::new("/")), Path::new("/"));
        assert_eq!(
            without_trailing_slash(Path::new("/srv/data//")),
            Path::new("/srv/data")
        );
        let dir = tempfile::tempdir().unwrap();
        let index = dir.path().join("schedules.json");
        let entry = |name: &str| Scheduled {
            name: name.into(),
            host: "spark".into(),
            folder: "D:\\Data".into(),
            every: 3600,
            log: "x.log".into(),
            watch: false,
            args: vec![],
        };
        update_index(&index, "b", Some(entry("b"))).unwrap();
        update_index(&index, "a", Some(entry("a"))).unwrap();
        update_index(&index, "a", Some(entry("a"))).unwrap();
        let names: Vec<_> = read_index(&index).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["a", "b"]);
        update_index(&index, "a", None).unwrap();
        assert_eq!(read_index(&index).len(), 1);
        assert!(
            log_path("Jalantol\\Sync spark to Data (0a1b2c)")
                .unwrap()
                .ends_with("Sync-spark-to-Data-0a1b2c.log")
        );
        assert!(
            log_path("Jalantol\\Sync spark to Dari Spark")
                .unwrap()
                .ends_with("Sync-spark-to-Dari-Spark.log")
        );
    }

    #[test]
    fn tasks_prefer_desktop_hidden_launcher_when_present() {
        let dir = tempfile::tempdir().unwrap();
        let spaced = dir.path().join("My Tools");
        std::fs::create_dir(&spaced).unwrap();
        let exe = spaced.join("jalantol.exe");
        let desktop = spaced.join("jalantol-desktop.exe");
        std::fs::write(&exe, b"").unwrap();
        std::fs::write(&desktop, b"").unwrap();
        let task = Task {
            exe: &exe,
            host: "100.64.0.10",
            folder: Path::new("D:\\Dari-Spark"),
            flags: &["--replace"],
            every: Duration::from_secs(3600),
            log: Path::new("C:\\logs\\sync.log"),
            start: "2026-12-25T10:00:00",
        };
        let xml = task.render();
        assert!(
            xml.contains(&format!(
                "<Command>&quot;{}&quot;</Command>",
                desktop.display()
            )),
            "{xml}"
        );
        assert!(
            xml.contains("<Arguments>--run-hidden sync 100.64.0.10"),
            "{xml}"
        );
    }

    #[test]
    fn timers_and_agents_run_the_same_logged_sync() {
        let task = Task {
            exe: Path::new("/usr/local/bin/jalantol"),
            host: "spark",
            folder: Path::new("/home/nama/dari spark"),
            flags: &["--replace"],
            every: Duration::from_secs(3600),
            log: Path::new("/home/nama/.local/share/jalantol/logs/x.log"),
            start: "2026-12-25T10:00:00",
        };
        let name = "Jalantol\\Sync 100.64.0.10-7434 to Dari Spark (0a1b2c)";
        assert_eq!(
            unix::unit(name),
            "jalantol-sync-100.64.0.10-7434-to-dari-spark-0a1b2c"
        );
        assert_eq!(
            unix::label(name),
            "org.jalantol.sync-100.64.0.10-7434-to-dari-spark-0a1b2c"
        );
        let service = unix::service_unit(&task);
        for part in [
            "Type=oneshot\n",
            "ExecStart=/usr/local/bin/jalantol sync spark \"/home/nama/dari spark\" --replace --quiet --log /home/nama/.local/share/jalantol/logs/x.log --max-time 43200s\n",
            "TimeoutStartSec=13h\n",
            "NoNewPrivileges=yes\n",
        ] {
            assert!(service.contains(part), "{part}\n{service}");
        }
        let timer = unix::timer_unit(&task);
        assert!(timer.contains("OnUnitActiveSec=3600s\n"), "{timer}");
        assert!(timer.contains("WantedBy=timers.target\n"), "{timer}");
        let plist = unix::plist("org.jalantol.x", &task);
        for part in [
            "<string>org.jalantol.x</string>",
            "    <string>/usr/local/bin/jalantol</string>\n    <string>sync</string>\n    <string>spark</string>\n    <string>/home/nama/dari spark</string>\n",
            "<integer>3600</integer>",
        ] {
            assert!(plist.contains(part), "{part}\n{plist}");
        }
    }
}
