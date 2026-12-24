//! `jalantol sync … --schedule 1h`: a Windows Task Scheduler task that runs one
//! sync at a time, with the key from the credential store, hidden, logged.

use anyhow::{Context, Result, bail, ensure};
use std::{
    path::{Path, PathBuf},
    process::Command,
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

fn xml(text: &str) -> String {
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
    /// The arguments after the program, for the task's action.
    pub fn arguments(&self) -> String {
        let mut args = vec![
            "--headless".to_owned(),
            quote(&self.exe.to_string_lossy()),
            "sync".into(),
            quote(self.host),
            quote(&self.folder.to_string_lossy()),
        ];
        args.extend(self.flags.iter().map(|f| (*f).to_owned()));
        args.extend([
            "--quiet".into(),
            "--log".into(),
            quote(&self.log.to_string_lossy()),
            "--max-time".into(),
            format!("{}s", RUN_LIMIT.as_secs()),
        ]);
        args.join(" ")
    }

    pub fn render(&self) -> String {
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
      <Command>conhost.exe</Command>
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
            arguments = xml(&self.arguments()),
        )
    }
}

/// The task's name in Task Scheduler, under a Jalantol folder.
pub fn name(host: &str, folder: &Path) -> String {
    let leaf = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.display().to_string());
    let clean: String = format!("Sync {host} to {leaf}")
        .chars()
        .map(|c| if r#"\/:*?"<>|"#.contains(c) { '-' } else { c })
        .collect();
    format!("Jalantol\\{clean}")
}

/// Where a scheduled sync writes its log.
pub fn log_path(task: &str) -> Result<PathBuf> {
    let base = dirs::data_local_dir().context("no local app data folder")?;
    let file = task.trim_start_matches("Jalantol\\").replace(' ', "-");
    Ok(base
        .join(".jalantol")
        .join("logs")
        .join(format!("{file}.log")))
}

fn windows_only() -> Result<()> {
    if !cfg!(windows) {
        bail!(
            "--schedule uses Windows Task Scheduler. On Linux, run the sync from a systemd timer or cron with --quiet --log FILE"
        );
    }
    Ok(())
}

fn schtasks(args: &[&str]) -> Result<String> {
    let out = Command::new("schtasks.exe")
        .args(args)
        .output()
        .context("run schtasks.exe")?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(text)
}

/// Registers (or replaces) the task.
pub fn register(task_name: &str, task: &Task) -> Result<()> {
    windows_only()?;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("task.xml");
    // Task Scheduler reads the XML as UTF-16, as its declaration says.
    let mut bytes = vec![0xFF, 0xFE];
    for unit in task.render().encode_utf16() {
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

pub fn unregister(task_name: &str) -> Result<()> {
    windows_only()?;
    schtasks(&["/Delete", "/TN", task_name, "/F"])
        .with_context(|| format!("remove the scheduled task {task_name}"))?;
    Ok(())
}

/// The fields of `schtasks /Query /V` people need: next run, last run, result.
pub fn describe(task_name: &str) -> Result<String> {
    windows_only()?;
    let text = schtasks(&["/Query", "/TN", task_name, "/V", "/FO", "LIST"])
        .with_context(|| format!("no scheduled task {task_name}"))?;
    // "Last Result" is the hidden console's, always 0: the log has the sync's.
    let wanted = ["Next Run Time:", "Last Run Time:", "Status:"];
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| wanted.iter().any(|w| l.trim_start().starts_with(w)))
        .map(str::trim)
        .collect();
    ensure!(!lines.is_empty(), "unexpected schtasks output");
    Ok(lines.join("\n"))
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
            flags: &["--replace"],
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
            "<Arguments>--headless C:\\Users\\nama\\AppData\\Local\\Programs\\Jalantol\\jalantol.exe sync 100.64.0.10 &quot;D:\\Dari Spark&quot; --replace --quiet --log C:\\logs\\a&amp;b.log --max-time 43200s</Arguments>",
        ] {
            assert!(xml.contains(part), "{part}\n{xml}");
        }
        assert_eq!(
            name("100.64.0.10:7434", Path::new("D:\\Dari Spark")),
            "Jalantol\\Sync 100.64.0.10-7434 to Dari Spark"
        );
        assert!(
            log_path("Jalantol\\Sync spark to Dari Spark")
                .unwrap()
                .ends_with("Sync-spark-to-Dari-Spark.log")
        );
    }
}
