use super::{scan::Preview, transfer::Job, *};
use crate::files;
use chrono::{Datelike, Local, Timelike};

use std::thread;

/// A transient upload error goes to review once it has failed this many times in a row,
const GIVE_UP_ATTEMPTS: u32 = 24;
/// for at least this long, while other uploads verified in the meantime.
const GIVE_UP_SECS: i64 = 86_400;
/// SQL for a job in review only because a passing error lasted too long. It may
/// start again; one that failed a check may not. Matches what `work` writes.
pub(super) const GAVE_UP: &str =
    "(error LIKE 'retry:%' OR error LIKE 'Gave up after %. Last error: retry:%')";

pub fn modified(m: &fs::Metadata) -> u64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|t| t.as_nanos() as u64)
        .unwrap_or_default()
}
pub(super) fn ignored(path: &str) -> bool {
    path.split('/').any(|p| {
        p.to_ascii_lowercase().starts_with("client_secret")
            || matches!(
                p.to_ascii_lowercase().as_str(),
                "node_modules" | "__pycache__" | "cache" | "caches" | "thumbs.db" | "desktop.ini"
            )
            || [".part", ".partial", ".tmp", ".crdownload"]
                .iter()
                .any(|s| p.to_ascii_lowercase().ends_with(s))
    })
}
fn next_run(rule: &str) -> Result<i64> {
    if rule == "watch" {
        return Ok(now() + 300);
    }
    let (day, clock) = rule
        .split_once('@')
        .context("use daily@HH:MM or sunday@HH:MM")?;
    ensure!(matches!(day, "daily" | "sunday"), "bad schedule");
    let time = chrono::NaiveTime::parse_from_str(clock, "%H:%M")?;
    let start = Local::now();
    for n in 1..=60 * 24 * 9 {
        let date = start + chrono::Duration::minutes(n);
        if date.hour() == time.hour()
            && date.minute() == time.minute()
            && (day == "daily" || date.weekday() == chrono::Weekday::Sun)
        {
            return Ok(date.timestamp() - date.second() as i64);
        }
    }
    bail!("no matching schedule")
}
/// Whether Windows runs on battery, read directly from the power manager.
#[cfg(target_os = "windows")]
fn on_battery() -> Option<bool> {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    // SAFETY: GetSystemPowerStatus only writes the plain-data struct passed to it.
    let status = unsafe {
        let mut s: SYSTEM_POWER_STATUS = std::mem::zeroed();
        (GetSystemPowerStatus(&mut s) != 0).then_some(s)
    }?;
    // ACLineStatus: 0 offline, 1 online, 255 unknown.
    match status.ACLineStatus {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}
/// Metered state needs WinRT, so it comes from PowerShell, at most every five minutes.
#[cfg(target_os = "windows")]
fn metered() -> bool {
    static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    if let Some((at, v)) = *CACHE.lock().unwrap()
        && at.elapsed() < Duration::from_secs(300)
    {
        return v;
    }
    use std::os::windows::process::CommandExt;
    let script = r#"try {$c=[Windows.Networking.Connectivity.NetworkInformation,Windows.Networking.Connectivity,ContentType=WindowsRuntime]::GetInternetConnectionProfile().GetConnectionCost(); if ($c.Roaming -or $c.NetworkCostType -in 'Fixed','Variable') {'metered'}} catch {}"#;
    let v = crate::drive::desktop::command("powershell.exe")
        .creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains("metered"));
    *CACHE.lock().unwrap() = Some((Instant::now(), v));
    v
}
fn power_hold(p: &Prefs) -> Option<&'static str> {
    #[cfg(target_os = "windows")]
    {
        if p.battery && on_battery() == Some(true) {
            return Some("On battery");
        }
        if p.metered && metered() {
            return Some("Metered connection");
        }
    }
    #[cfg(target_os = "macos")]
    {
        static CACHE: Mutex<Option<(Instant, Option<&'static str>)>> = Mutex::new(None);
        if let Some((at, reason)) = *CACHE.lock().unwrap()
            && at.elapsed() < Duration::from_secs(60)
        {
            return reason.filter(|r| {
                (p.battery && *r == "On battery") || (p.metered && *r == "Metered connection")
            });
        }
        let reason = if p.battery
            && crate::child::command("pmset")
                .args(["-g", "batt"])
                .output()
                .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("Battery Power"))
        {
            Some("On battery")
        } else if p.metered
            && crate::child::command("scutil")
                .arg("--nwi")
                .output()
                .is_ok_and(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .to_lowercase()
                        .contains("expensive")
                })
        {
            Some("Metered connection")
        } else {
            None
        };
        *CACHE.lock().unwrap() = Some((Instant::now(), reason));
        if reason.is_some() {
            return reason;
        }
    }
    #[cfg(target_os = "linux")]
    {
        if p.battery
            && fs::read_dir("/sys/class/power_supply")
                .into_iter()
                .flatten()
                .flatten()
                .any(|e| {
                    fs::read_to_string(e.path().join("status"))
                        .is_ok_and(|s| s.trim() == "Discharging")
                })
        {
            return Some("On battery");
        }
        if p.metered {
            static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
            let is_metered = if let Some((at, v)) = *CACHE.lock().unwrap()
                && at.elapsed() < Duration::from_secs(60)
            {
                v
            } else {
                let v = crate::child::command("nmcli")
                    .args(["-g", "GENERAL.METERED", "device", "show"])
                    .env("LC_ALL", "C")
                    .output()
                    .is_ok_and(|o| {
                        String::from_utf8_lossy(&o.stdout)
                            .lines()
                            .any(|s| s.starts_with("yes"))
                    });
                *CACHE.lock().unwrap() = Some((Instant::now(), v));
                v
            };
            if is_metered {
                return Some("Metered connection");
            }
        }
    }
    None
}

/// What a schedule says about files its last backup could not read.
fn unread(paths: &[String]) -> Option<String> {
    let first = paths.first()?;
    Some(match paths.len() {
        1 => format!("1 file or folder could not be read and was left out: {first}"),
        n => format!("{n} files or folders could not be read and were left out, such as {first}"),
    })
}
impl Hub {
    pub fn browse(&self, source: &str, offset: u64, query: &str) -> Result<Value> {
        let dir = if source.is_empty() {
            self.root.clone()
        } else {
            files::resolve(&self.root, source)?
        };
        ensure!(!ignored(source), "excluded source");
        if dir.is_file() {
            return Ok(json!({"dirs":[],"files":[],"more":false}));
        }
        let prefs = self.prefs()?;
        let (mut dirs, mut files) = (Vec::new(), Vec::new());
        let mut count = 0;
        let query = query.to_lowercase();
        for item in fs::read_dir(dir)? {
            let item = item?;
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            if files::validate(&name).is_err() || !name.to_lowercase().contains(&query) {
                continue;
            }
            let path = if source.is_empty() {
                name
            } else {
                format!("{source}/{name}")
            };
            if ignored(&path)
                || prefs
                    .excludes
                    .iter()
                    .any(|s| !s.is_empty() && path.contains(s))
            {
                continue;
            }
            let m = item.metadata()?;
            if !files::regular(&m) {
                continue;
            }
            count += 1;
            if count <= offset {
                continue;
            }
            if count > offset + 250 {
                break;
            }
            if m.is_dir() {
                dirs.push(path)
            } else {
                files.push(path)
            }
        }
        dirs.sort();
        files.sort();
        Ok(json!({"dirs":dirs,"files":files,"more":count>offset+250}))
    }
    pub(super) fn last_copy(&self, path: &str, dest: &str) -> Result<Option<(i64, Job)>> {
        let db = self.reader()?;
        let data: Option<(i64, String)> = db
            .prepare_cached(
                "SELECT id,data FROM (SELECT id,data FROM jobs WHERE j_path=? AND j_dest=? AND state IN ('done','restoring') ORDER BY id DESC LIMIT 1) WHERE id NOT IN (SELECT job FROM invalid)",
            )?
            .query_row(params![path, dest], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        Ok(data
            .map(|(id, s)| serde_json::from_str(&s).map(|j| (id, j)))
            .transpose()?)
    }
    pub(super) fn busy(&self, path: &str, dest: &str) -> Result<bool> {
        let db = self.reader()?;
        Ok(db
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM jobs WHERE j_path=? AND j_dest=? AND state NOT IN ('done','restoring','cancelled'))",
            )?
            .query_row(params![path, dest], |r| r.get(0))?)
    }
    pub fn scan(
        &self,
        source: &str,
        dest: &str,
        rule: &str,
        commit: bool,
        expected: &str,
    ) -> Result<Value> {
        let _scan = self
            .scanning
            .try_lock()
            .map_err(|_| anyhow::anyhow!("A scan is already in progress"))?;
        if baper::channel(source) {
            ensure!(!self.db().query_row("SELECT EXISTS(SELECT 1 FROM baper_gate WHERE source=? AND (mode!='' OR cleanup!=''))",[source], |r| r.get::<_,bool>(0))?, "Resume this project or finish cleanup in Baper");
        }
        files::validate(dest)?;
        ensure!(dest.len() <= 200, "destination too long");
        if !source.is_empty() {
            files::validate(source)?;
            ensure!(!ignored(source), "excluded folder")
        }
        let next = if rule == "once" { 0 } else { next_run(rule)? };
        let selection = (source.to_owned(), dest.to_owned(), rule.to_owned());
        if commit && !expected.is_empty() {
            let mut cached = self.preview.lock().unwrap();
            let preview = cached
                .as_ref()
                .context("Preview again after restarting the agent")?;
            ensure!(
                preview.token == expected
                    && preview.selection == selection
                    && preview.created.elapsed() < Duration::from_secs(1800),
                "Preview expired or replaced. Preview again."
            );
            let prefs = self.prefs()?;
            ensure!(
                preview.excludes == prefs.excludes
                    && preview.settle == prefs.settle
                    && preview.dedup == prefs.dedup,
                "Scan settings changed. Preview again."
            );
            preview.each(|j, _| {
                if preview.carried.contains(&j.path) {
                    return Ok(());
                }
                let m = files::resolve(&self.root, &j.path)?.metadata()?;
                ensure!(
                    m.is_file() && m.len() == j.size && modified(&m) == j.modified,
                    "Source changed. Preview again."
                );
                Ok(())
            })?;
            let p = cached.take().unwrap();
            drop(cached);
            self.check_guard(&p)?;
            return self.enqueue(p, next, true);
        }
        let audit_key = format!("audit:{}", serde_json::to_string(&(source, dest))?);
        let fast = rule == "watch"
            && self
                .config(&audit_key)?
                .and_then(|v| v.parse::<i64>().ok())
                .is_some_and(|t| now() - t < 86400);
        let full_key = format!("walk:{audit_key}");
        let p = self.prefs()?;
        let signature = serde_json::to_string(&(&p.excludes, p.settle, p.dedup))?;
        let delta = if fast
            && commit
            && self.config(&full_key)?.is_some_and(|s| {
                s.split_once('|').is_some_and(|(time, policy)| {
                    policy == signature && time.parse::<i64>().is_ok_and(|t| now() - t < 300)
                })
            }) {
            self.delta(source, dest, &p)?
        } else {
            if rule == "watch" && commit {
                self.runtime
                    .dirty
                    .lock()
                    .unwrap()
                    .remove(&(source.into(), dest.into()));
            }
            None
        };
        let full = delta.is_none();
        let (preview, mut summary) = self.build_plan(selection, fast && full, delta)?;
        if commit {
            self.check_guard(&preview)?;
            let val = self.enqueue(preview, next, false)?;
            if rule == "watch" && full {
                self.set(&full_key, &format!("{}|{signature}", now()))?;
            }
            if rule == "watch" && !fast {
                self.set(&audit_key, &now().to_string())?;
            }
            return Ok(val);
        }
        summary["next"] = json!(next);
        summary["guard_mode"] = json!(self.guard_mode(source, dest)?.name());
        if rule == "once" || rule == "watch" {
            summary["guard"] = json!(
                self.guard(source, dest, &preview.signals)?
                    .map(|h| Self::warning_text(&h))
            );
        }
        *self.preview.lock().unwrap() = Some(preview);
        Ok(summary)
    }
    fn enqueue(&self, p: Preview, next: i64, user: bool) -> Result<Value> {
        let (source, dest, rule) = &p.selection;
        let watermark = p.watermark;
        let saved = p.saved;
        if let Some(why) = unread(&p.unreadable) {
            self.log("backup", &why);
        }
        let mut db = self.db();
        let tx = db.transaction()?;
        if next > 0 && user {
            tx.execute("INSERT INTO schedules(source,dest,rule,next) VALUES (?,?,?,?) ON CONFLICT(source,dest) DO UPDATE SET rule=excluded.rule,next=excluded.next,error=''",params![source,dest,rule,next])?;
        }
        if rule == "once" || rule == "watch" {
            tx.execute(
                "INSERT INTO snapshots(at,source,dest) VALUES(?,?,?)",
                params![now(), source, dest],
            )?;
            let snap = tx.last_insert_rowid();
            if let Some(base) = p.base {
                ensure!(
                    tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM ready_snapshots WHERE id=?)",
                        [base],
                        |r| r.get::<_, bool>(0)
                    )?,
                    "Previous snapshot changed"
                );
            }
            let mut touched = std::collections::BTreeSet::new();
            members::stage_begin(&tx)?;
            let mut added = 0u64;
            p.each(|job, known| {
                let job_id = if let Some(id) = known {
                    ensure!(
                        !tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM invalid WHERE job=?)",
                            [id],
                            |r| r.get::<_, bool>(0)
                        )?,
                        "Drive changed. Preview again"
                    );
                    id
                } else {
                    let busy: bool = tx
                        .prepare_cached(
                            "SELECT EXISTS(SELECT 1 FROM jobs WHERE j_path=? AND j_dest=? AND id>? AND state!='cancelled')",
                        )?
                        .query_row(params![job.path, dest, watermark], |r| r.get(0))?;
                    ensure!(!busy, "queue changed. Preview again");
                    tx.prepare_cached("INSERT INTO jobs(data,state) VALUES (?,'queued')")?
                        .execute([serde_json::to_string(&job)?])?;
                    added += 1;
                    tx.last_insert_rowid()
                };
                touched.insert(job.path.clone());
                members::stage(&tx, job_id)?;
                Ok(())
            })?;
            members::seal(&tx, snap, p.base.map(|b| (b, &touched)))?;
            let files: u64 =
                tx.query_row("SELECT count(*) FROM members WHERE snap=?", [snap], |r| {
                    r.get(0)
                })?;
            let previous:Option<u64>=tx.query_row("SELECT files FROM snapshots JOIN snap_summary ON snap=id WHERE source=? AND dest=? ORDER BY id DESC LIMIT 1",params![source,dest],|r|r.get(0)).optional()?;
            if added == 0 && !user && (files == 0 || (previous == Some(files) && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM ready_snapshots WHERE id=(SELECT max(id) FROM snapshots WHERE source=? AND dest=? AND id<?) AND NOT EXISTS(SELECT job FROM members WHERE snap=? EXCEPT SELECT job FROM members WHERE snap=ready_snapshots.id))",
                params![source,dest,snap,snap],|r|r.get::<_,bool>(0))?)) {
                members::drop_snapshot(&tx, snap)?;
                tx.execute("DELETE FROM snapshots WHERE id=?", [snap])?;
            } else {
                tx.execute(
                    "INSERT INTO snap_summary VALUES(?,?,?)",
                    params![snap, files, p.excluded],
                )?;
                if p.deferred{tx.execute("INSERT INTO unfinished VALUES(?)",[snap])?;}
            }
            tx.execute("INSERT OR REPLACE INTO meta VALUES ('saved',CAST(COALESCE((SELECT v FROM meta WHERE k='saved'),0) AS INTEGER)+?)",[saved])?;
        }
        tx.execute("INSERT OR REPLACE INTO meta VALUES ('last_dest',?)", [dest])?;
        tx.execute(
            "INSERT OR REPLACE INTO meta VALUES ('last_source',?)",
            [source],
        )?;
        tx.commit()?;
        self.wake_workers();
        if baper::channel(source)
            && let Some(t) = self.runtime.bridge.receipts.get()
        {
            t.unpark();
        }
        self.changed();
        Ok(json!({"queued":true,"unreadable":p.unreadable}))
    }
    pub fn schedule(&self, id: i64, delete: bool) -> Result<()> {
        if delete {
            let pair = self
                .db()
                .query_row("SELECT source,dest FROM schedules WHERE id=?", [id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .optional()?;
            self.db()
                .execute("DELETE FROM schedules WHERE id=?", [id])?;
            // Nothing will retry a removed schedule's held upload or pending dirty watch set.
            if let Some((source, dest)) = pair {
                self.runtime
                    .dirty
                    .lock()
                    .unwrap()
                    .remove(&(source.clone(), dest.clone()));
                self.release(&source, &dest)?;
                let still_scheduled: bool = self
                    .db()
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM schedules WHERE source=? AND dest=?)",
                        params![source, dest],
                        |r| r.get(0),
                    )
                    .unwrap_or(false);
                if !still_scheduled {
                    let pair_key = json!([source, dest]);
                    for prefix in ["audit:", "walk:audit:", "guard_mode:"] {
                        let _ = self.db().execute(
                            "DELETE FROM meta WHERE k=?",
                            [format!("{prefix}{pair_key}")],
                        );
                    }
                }
            }
        } else {
            self.db()
                .execute("UPDATE schedules SET next=? WHERE id=?", params![now(), id])?;
        }
        Ok(())
    }
    pub(super) fn schedules(&self) -> Result<()> {
        let ids = self
            .db()
            .prepare("SELECT id FROM schedules")?
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids {
            let marker = self.dir.join(format!("trigger-{id}"));
            if marker.try_exists()? {
                self.schedule(id, false)?;
                fs::remove_file(marker)?;
                self.log("trigger", &format!("Schedule {id} requested locally"));
            }
        }
        let row = self
            .db()
            .query_row(
                "SELECT id,source,dest,rule FROM schedules WHERE next<=? AND NOT EXISTS(SELECT 1 FROM baper_gate g WHERE g.source=schedules.source AND (g.mode!='' OR g.cleanup!='')) ORDER BY next LIMIT 1",
                [now()],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        if let Some((id, source, dest, rule)) = row {
            let result = self.scan(
                &source,
                &dest,
                if rule == "watch" { "watch" } else { "once" },
                true,
                "",
            );
            let next = if result.is_err() {
                now() + 300
            } else {
                next_run(&rule)?
            };
            self.db().execute(
                "UPDATE schedules SET next=?,error=? WHERE id=?",
                params![
                    next,
                    match result {
                        Ok(done) => {
                            let left: Vec<String> =
                                serde_json::from_value(done["unreadable"].clone())
                                    .unwrap_or_default();
                            unread(&left).unwrap_or_default()
                        }
                        Err(e) => e.to_string(),
                    },
                    id
                ],
            )?;
        }
        Ok(())
    }
    pub fn control(&self, id: i64, op: &str) -> Result<()> {
        let db = self.db();
        let query = match op {
            "priority" => "UPDATE jobs SET next=-1 WHERE id=? AND state='queued'",
            "pause" => "UPDATE jobs SET hold=1 WHERE id=? AND state IN ('queued','uploading')",
            "resume" => {
                "UPDATE jobs SET hold=0,next=0,error='',state=CASE WHEN state='review' THEN 'queued' ELSE state END WHERE id=? AND state IN ('review','queued','uploading')"
            }
            "cancel" => {
                "UPDATE jobs SET state='cancelled',data=json_set(data,'$.session','') WHERE id=? AND state IN ('review','queued')"
            }
            _ => bail!("unknown queue action"),
        };
        ensure!(
            db.execute(query, [id])? == 1,
            "Pause the job and wait for its current chunk before removing it"
        );
        if op == "cancel" {
            let data: String =
                db.query_row("SELECT data FROM jobs WHERE id=?", [id], |r| r.get(0))?;
            drop(db);
            let mut job: Job = serde_json::from_str(&data)?;
            job.discard_parts(self);
            // A cancelled job gives back what it reserved of the day's budget.
            if job.give_back(self) {
                let _ = self.db().execute(
                    "UPDATE jobs SET data=json_remove(data,'$.reservation') WHERE id=?",
                    [id],
                );
            }
        }
        if matches!(op, "resume" | "priority") {
            self.wake_workers();
        }
        self.changed();
        Ok(())
    }
    fn claim(&self) -> Result<Option<(i64, Job)>> {
        let db = self.db();
        let found=db.query_row("WITH ready AS MATERIALIZED (SELECT id,data,next FROM jobs WHERE state='queued' AND hold=0 AND next<=? AND NOT EXISTS(SELECT 1 FROM baper_gate g WHERE g.source=substr(json_extract(data,'$.path'),1,47) AND substr(json_extract(data,'$.path'),48,1)='/' AND g.dest=json_extract(data,'$.dest') AND g.mode!='') ORDER BY next,id LIMIT 64) SELECT id,data FROM ready ORDER BY (next<0) DESC, (json_extract(data,'$.created')<=?2) DESC, (json_extract(data,'$.size')<1048576) DESC,id LIMIT 1",params![now(),now()-60],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?;
        if let Some((id, data)) = found {
            let mut job: Job = serde_json::from_str(&data)?;
            // Bump the generation: a worker still holding an older claim can no
            // longer write this row, and two workers can never claim it at once.
            job.claim = match db
                .query_row(
                    "UPDATE jobs SET state='uploading',error='',gen=gen+1 WHERE id=? AND state='queued' RETURNING gen",
                    [id],
                    |r| r.get(0),
                )
                .optional()?
            {
                Some(g) => g,
                None => return Ok(None),
            };
            return Ok(Some((id, job)));
        }
        Ok(None)
    }
    #[cfg(test)]
    pub fn reserve(&self, n: u64) -> Result<Value> {
        self.book(&self.device, n, false)
    }
    pub fn book(&self, agent: &str, n: u64, retry: bool) -> Result<Value> {
        ensure!(
            self.coordinator.is_none() && n <= transfer::CHUNK * 8,
            "invalid budget request"
        );
        let p = self.prefs()?;
        if p.paused {
            return Ok(json!({"hold":"Paused by owner","prefs":p}));
        }
        let mut pace = self.pace.lock().unwrap();
        let today = day();
        let used: u64 = self
            .db()
            .query_row("SELECT sent FROM usage WHERE day=?", [&today], |r| r.get(0))
            .optional()?
            .unwrap_or_default();
        if used + n > p.budget * 1_000_000_000 {
            return Ok(json!({"hold":"Daily budget reached","prefs":p}));
        }
        let ticket = hex::encode(auth::random::<16>()?);
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO tickets VALUES(?,?,?,?,NULL,?,?)",
            params![ticket, agent, today, n, retry, now()],
        )?;
        tx.execute(
            "INSERT INTO usage VALUES (?,?) ON CONFLICT(day) DO UPDATE SET sent=sent+excluded.sent",
            params![today, n],
        )?;
        tx.commit()?;
        drop(db);
        let rate = self.limits(&p).2;
        *pace = (*pace).max(Instant::now())
            + Duration::from_secs_f64(n as f64 / (rate * 1_000_000) as f64);
        Ok(
            json!({"ticket":ticket,"wait":pace.saturating_duration_since(Instant::now()).as_millis() as u64,"prefs":p}),
        )
    }
    pub fn settle(&self, agent: &str, ticket: &str, ack: u64, unused: bool) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        if !unused
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM tickets WHERE id=? AND agent=? AND ack=?)",
                params![ticket, agent, ack],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Ok(());
        }
        let (day, n): (String, u64) = tx.query_row(
            "SELECT day,n FROM tickets WHERE id=? AND agent=? AND ack IS NULL",
            params![ticket, agent],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        ensure!(ack <= n && (!unused || ack == 0), "invalid acknowledgement");
        if unused {
            tx.execute("UPDATE usage SET sent=sent-? WHERE day=?", params![n, day])?;
            tx.execute("DELETE FROM tickets WHERE id=?", [ticket])?;
        } else {
            tx.execute("UPDATE tickets SET ack=? WHERE id=?", params![ack, ticket])?;
        }
        tx.commit()?;
        self.changed();
        Ok(())
    }
    pub fn receipt(&self, ticket: &str, ack: u64, unused: bool) {
        let result = if let Some(host) = &self.coordinator {
            self.call(
                host,
                &json!({"op":"receipt","ticket":ticket,"ack":ack,"unused":unused}),
            )
            .map(|_| ())
        } else {
            self.settle(&self.device, ticket, ack, unused)
        };
        if result.is_err() {
            let _ = self.db().execute(
                "INSERT OR IGNORE INTO outbox VALUES(?,?,?,?)",
                params![ticket, ack, unused, now()],
            );
            self.log("budget", "Receipt delayed. Reservation retained");
        }
    }
    fn flush_receipts(&self, host: &str) -> Result<()> {
        let list = {
            let db = self.db();
            db.execute("DELETE FROM outbox WHERE at<?", [now() - 30 * 86400])?;
            db.prepare("SELECT ticket,ack,unused FROM outbox ORDER BY at LIMIT 32")?
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, u64>(1)?,
                        r.get::<_, bool>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (ticket, ack, unused) in list {
            if self
                .call(
                    host,
                    &json!({"op":"receipt","ticket":ticket,"ack":ack,"unused":unused}),
                )
                .is_ok()
            {
                self.db()
                    .execute("DELETE FROM outbox WHERE ticket=?", [ticket])?;
            }
        }
        Ok(())
    }
    pub fn permit(&self, id: i64, n: u64, retry: bool) -> Result<String> {
        let held = || -> Result<bool> {
            Ok(self
                .db()
                .query_row("SELECT hold OR NOT (NOT EXISTS(SELECT 1 FROM baper_gate g WHERE g.source=substr(json_extract(data,'$.path'),1,47) AND substr(json_extract(data,'$.path'),48,1)='/' AND g.dest=json_extract(data,'$.dest') AND g.mode!='')) FROM jobs WHERE id=?", [id], |r| r.get(0))?)
        };
        if held()? {
            bail!("hold: Paused")
        }
        if let Some(reason) = self.config("power")?.filter(|s| !s.is_empty()) {
            bail!("hold: {reason}")
        }
        let res = if let Some(host) = &self.coordinator {
            self.call(host, &json!({"op":"reserve","bytes":n,"retry":retry}))
                .map_err(|_| anyhow::anyhow!("hold: Waiting for coordinator"))?
        } else {
            self.book(&self.device, n, retry)?
        };
        if let Some(reason) = res["hold"].as_str() {
            bail!("hold: {reason}")
        }
        let wait = res["wait"].as_u64().context("missing rate reservation")?;
        let ticket = res["ticket"].as_str().context("missing budget ticket")?;
        let end = Instant::now() + Duration::from_millis(wait);
        loop {
            if held()?
                || self.prefs()?.paused
                || self.config("power")?.is_some_and(|s| !s.is_empty())
            {
                self.receipt(ticket, 0, true);
                bail!("hold: Paused")
            }
            if Instant::now() >= end {
                break;
            }
            thread::sleep(
                end.saturating_duration_since(Instant::now())
                    .min(Duration::from_secs(1)),
            );
        }
        Ok(ticket.into())
    }
    /// Sleeps until woken by new work or a settings change, or until `limit`.
    fn idle(&self, limit: Duration) {
        let (lock, cv) = &self.runtime.work;
        let seen = *lock.lock().unwrap();
        let _ = cv
            .wait_timeout_while(
                lock.lock().unwrap(),
                limit.clamp(Duration::from_millis(200), Duration::from_secs(30)),
                |n| *n == seen,
            )
            .unwrap();
    }
    /// Time until the earliest queued job becomes due.
    fn next_due(&self) -> Result<Duration> {
        let next: Option<i64> = self.reader()?.query_row(
            "SELECT min(next) FROM jobs WHERE state='queued' AND hold=0",
            [],
            |r| r.get(0),
        )?;
        Ok(match next {
            Some(t) if t > now() => Duration::from_secs((t - now()) as u64),
            Some(_) => Duration::from_secs(2),
            None => Duration::from_secs(30),
        })
    }
    /// A small, recent, verified file for the monthly restore canary.
    pub(super) fn canary_job(&self) -> Result<Option<i64>> {
        let db = self.reader()?;
        Ok(db
            .query_row(
                "SELECT id FROM (SELECT id FROM jobs WHERE state='done' AND json_extract(data,'$.size')<=67108864 ORDER BY id DESC LIMIT 256) ORDER BY random() LIMIT 1",
                [],
                |r| r.get::<_, i64>(0),
            )
            .optional()?)
    }
    /// Runs one periodic task in its own error scope, so a failing task never
    /// stops the ones after it. Its last error is kept as `task:<name>` (shown
    /// by `attention`) and logged once per distinct message, not every tick.
    pub(super) fn periodic(&self, name: &str, run: impl FnOnce() -> Result<()>) {
        let key = format!("task:{name}");
        let before = self.config(&key).ok().flatten().unwrap_or_default();
        match run() {
            Ok(()) => {
                if !before.is_empty() {
                    let _ = self.set(&key, "");
                    self.changed();
                }
            }
            Err(e) => {
                let message = e.to_string();
                if message != before {
                    self.log(&format!("{name} failed"), &message);
                    let _ = self.set(&key, &message);
                    self.changed();
                }
            }
        }
    }
    /// Drive works for this account again (an upload verified, or a check or
    /// Reconnect succeeded): lift the queue-wide hold and bring back the jobs
    /// that stopped only because the sign-in expired or Drive was full.
    /// A verified upload proves both; a check or Reconnect (`space` false)
    /// proves only the sign-in, so a hold for a full Drive stays.
    pub(super) fn account_recovered_for(&self, space: bool) -> Result<()> {
        use std::sync::atomic::Ordering::Relaxed;
        let full = self.runtime.held_for_space.load(Relaxed);
        if space || !full {
            self.runtime.account_hold.store(0, Relaxed);
            self.runtime.held_for_space.store(false, Relaxed);
        }
        let sign_in = "error LIKE '%Google authorization expired%' OR error LIKE '%invalid_grant%'
               OR error LIKE '%Google token exchange failed%'";
        let space_errors = if space {
            " OR error LIKE '%storageQuotaExceeded%'"
        } else {
            ""
        };
        let n = self.db().execute(
            &format!(
                "UPDATE jobs SET state='queued',next=0,error='' WHERE state IN ('review','queued')
                 AND ({sign_in}{space_errors})"
            ),
            [],
        )?;
        if n > 0 {
            self.log("reconnected", &format!("{n} uploads queued again"));
            self.wake_workers();
            self.changed();
        }
        Ok(())
    }
    /// The sign-in works again: see `account_recovered_for`.
    pub(super) fn account_recovered(&self) -> Result<()> {
        self.account_recovered_for(false)
    }
    /// Health canary: once a month restore one small random file end to end
    /// (download, decrypt, checksum, write) and record it. A test that cannot
    /// start is recorded as a failed proof and tried again a day later.
    pub(super) fn monthly_test_restore(self: &Arc<Self>) -> Result<()> {
        let month = Local::now().format("%Y-%m").to_string();
        if self.config("sample")?.as_ref() == Some(&month) {
            return Ok(());
        }
        let retry_at = self
            .config("sample_retry")?
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        if retry_at > now() {
            // Still failed: keep saying so until the retry a day later.
            let last = self.config("sample_error")?.unwrap_or_default();
            ensure!(last.is_empty(), "{last}");
            return Ok(());
        }
        let Some(id) = self.canary_job()? else {
            return Ok(());
        };
        match self.restore_job(id, false, true) {
            Ok(()) => {
                self.set("sample", &month)?;
                self.set("sample_retry", "")?;
                self.set("sample_error", "")?;
                Ok(())
            }
            Err(e) => {
                self.set("sample_retry", &(now() + 86400).to_string())?;
                self.set("sample_error", &e.to_string())?;
                let proof = serde_json::json!({"at":now(),"ok":false,"test":true,
                    "detail":format!("Test restore could not start: {e}")});
                self.set("proven", &proof.to_string())?;
                Err(e)
            }
        }
    }
    /// Stops new uploads, lets running ones reach a checkpoint, and leaves a
    /// clean, checkpointed catalog behind.
    pub fn shutdown(&self) {
        self.runtime
            .stopping
            .store(true, std::sync::atomic::Ordering::SeqCst);
        // Remove the bridge secret immediately so a forced kill on a slow uplink
        // can never leave a live secret file behind.
        let _ = fs::remove_file(self.dir.join("baper-agent.json"));
        self.wake_workers();
        if let Some(t) = self.runtime.bridge.scheduler.get() {
            t.unpark();
        }
        if let Some(t) = self.runtime.bridge.receipts.get() {
            t.unpark();
        }
        // Leave a 3 s margin under desktop's 10 s STOP_GRACE for log flush and WAL checkpoint.
        let until = Instant::now() + Duration::from_secs(7);
        while Instant::now() < until {
            let busy: i64 = self
                .reader()
                .ok()
                .and_then(|db| {
                    db.query_row(
                        "SELECT count(*) FROM jobs WHERE state IN ('uploading','restoring')",
                        [],
                        |r| r.get(0),
                    )
                    .ok()
                })
                .unwrap_or(0);
            if busy == 0 {
                break;
            }
            thread::sleep(Duration::from_millis(200));
        }
        self.flush_log();
        self.readers.clear();
        let _ = self.db().execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
    pub fn work(&self) -> Result<bool> {
        let pref = self.prefs()?;
        if pref.paused || pref.drain || self.config("power")?.is_some_and(|s| !s.is_empty()) {
            return Ok(false);
        }
        if self
            .runtime
            .stopping
            .load(std::sync::atomic::Ordering::Relaxed)
            || self
                .runtime
                .account_hold
                .load(std::sync::atomic::Ordering::Relaxed)
                > now()
        {
            return Ok(false);
        }
        let Some((id, mut j)) = self.claim()? else {
            return Ok(false);
        };
        self.changed();
        if let Err(err) = j.upload(self, id) {
            let reason = err.to_string();
            // A corrupt or foreign Drive copy is discarded and uploaded again,
            // up to three times, instead of waiting for someone to notice.
            let corrupt = reason.contains("Drive checksum mismatch")
                || reason.contains("Drive file size or identity mismatch")
                || reason.contains("download checksum failed");
            if corrupt && j.quarantined < 3 && j.original_name.is_none() {
                let managed = !j.remote.is_empty()
                    && self.db().query_row(
                        "SELECT EXISTS(SELECT 1 FROM managed WHERE remote=?)",
                        [&j.remote],
                        |r| r.get::<_, bool>(0),
                    )?;
                if managed {
                    let _ = self.google.move_to_trash(&j.remote);
                }
                j.discard_parts(self);
                j.remote.clear();
                j.session.clear();
                j.done = 0;
                j.checksum.clear();
                j.quarantined += 1;
                self.db().execute(
                    "UPDATE jobs SET data=?,state='queued',error=?,next=? WHERE id=? AND state='uploading' AND gen=?",
                    params![serde_json::to_string(&j)?, format!("Quarantined: {reason}"), now() + 60, id, j.claim],
                )?;
                self.log(
                    "quarantine",
                    &format!("Job {id} · {reason}. Uploading again."),
                );
                self.changed();
                return Ok(true);
            }
            if reason.starts_with("retry:") && j.retries == 0 {
                j.retry_since = now();
            }
            // A "transient" error that keeps failing while other uploads verify
            // is not transient: after a day and enough attempts it goes to review.
            let persistent = reason.starts_with("retry:")
                && j.retries + 1 >= GIVE_UP_ATTEMPTS
                && now() - j.retry_since >= GIVE_UP_SECS
                && self
                    .runtime
                    .last_ok
                    .load(std::sync::atomic::Ordering::Relaxed)
                    > j.retry_since;
            let reason = if persistent {
                format!(
                    "Gave up after {} attempts over {} hours while other uploads verified. Last error: {reason}",
                    j.retries + 1,
                    (now() - j.retry_since) / 3600
                )
            } else {
                reason
            };
            let fault = google::fault(&reason);
            let delay = if reason == "hold: Daily budget reached" {
                300
            } else if fault == google::Fault::Hold {
                5
            } else if matches!(fault, google::Fault::SignIn | google::Fault::Full) {
                // Every other upload would fail the same way: hold the whole
                // queue, keep this job queued, and say why once.
                let wait = if fault == google::Fault::SignIn {
                    300
                } else {
                    900
                };
                self.runtime.held_for_space.store(
                    fault == google::Fault::Full,
                    std::sync::atomic::Ordering::Relaxed,
                );
                self.runtime
                    .account_hold
                    .store(now() + wait, std::sync::atomic::Ordering::Relaxed);
                self.set("health", &reason)?;
                wait
            } else if fault == google::Fault::Transient {
                // Transient Drive errors back off up to 30 minutes; only a failure
                // that outlives a working link ends in review (see above).
                self.runtime
                    .congestion
                    .store(now() + 60, std::sync::atomic::Ordering::Relaxed);
                self.runtime.aimd.lock().unwrap().congested();
                j.retries = j.retries.saturating_add(1);
                let backoff = (1i64 << j.retries.min(11)).min(1800);
                let jitter = i64::from(auth::random::<1>()?[0] % 16);
                google::retry_after(&reason).map_or(backoff, |after| after.max(backoff.min(60)))
                    + jitter
            } else {
                0
            };
            self.db().execute(
                "UPDATE jobs SET data=?,state=?,error=?,next=? WHERE id=? AND state='uploading' AND gen=?",
                params![
                    serde_json::to_string(&j)?,
                    if delay > 0 { "queued" } else { "review" },
                    reason,
                    now() + delay,
                    id,
                    j.claim
                ],
            )?;
            self.log("upload", &format!("Job {id} · {reason}"));
        } else {
            self.runtime
                .last_ok
                .store(now(), std::sync::atomic::Ordering::Relaxed);
            if self
                .runtime
                .account_hold
                .swap(0, std::sync::atomic::Ordering::Relaxed)
                != 0
            {
                self.account_recovered_for(true)?;
            }
            // The link works again: bring jobs that were backing off forward.
            if j.retries == 0 {
                self.db().execute(
                    "UPDATE jobs SET next=min(next,?) WHERE state='queued' AND next>? AND error LIKE 'retry:%'",
                    params![now() + 5, now() + 5],
                )?;
            }
            self.finish_repairs(id)?;
            if j.path.starts_with("Baper-")
                && let Some(t) = self.runtime.bridge.receipts.get()
            {
                t.unpark();
            }
            self.log("verified", &format!("Job {id} · {} bytes", j.done));
        }
        self.changed();
        Ok(true)
    }
    fn refresh_policy(&self) -> Result<()> {
        if let Some(host) = &self.coordinator {
            let v = self.call(host, &json!({"op":"policy"}))?;
            self.flush_receipts(host)?;
            let p: Prefs = serde_json::from_value(v)?;
            let updated = serde_json::to_string(&p)?;
            if self.config("prefs")?.as_deref() != Some(&updated) {
                self.budgets(&p)?;
                self.set("prefs", &updated)?;
            }
        }
        let p = self.prefs()?;
        if p.adaptive {
            self.memory_sample();
        }
        let reason = if desktop::gpu_busy(p.gpu) {
            "GPU busy"
        } else {
            power_hold(&p).unwrap_or("")
        };
        if self.config("power")?.as_deref() != Some(reason) {
            self.set("power", reason)?;
            self.changed();
        }
        Ok(())
    }
    fn watch(self: &Arc<Self>) {
        use notify::Watcher;
        let h = self.clone();
        thread::spawn(move || {
            let has_watch = || {
                h.reader()
                    .ok()
                    .and_then(|db| {
                        db.query_row(
                            "SELECT EXISTS(SELECT 1 FROM schedules WHERE rule='watch')",
                            [],
                            |r| r.get::<_, bool>(0),
                        )
                        .ok()
                    })
                    .unwrap_or(false)
            };
            loop {
                while !has_watch() {
                    if h.runtime
                        .stopping
                        .load(std::sync::atomic::Ordering::Relaxed)
                    {
                        return;
                    }
                    thread::sleep(Duration::from_secs(5));
                }
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                let events = Arc::new(Mutex::new(tuning::Changes::default()));
                let queue = events.clone();
                let root = h.root.clone();
                let Ok(mut w) =
                    notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
                        let mut q = queue.lock().unwrap();
                        match r {
                            Ok(e) if e.kind.is_access() => return,
                            Ok(e) if !e.need_rescan() && !e.paths.is_empty() => {
                                for path in e.paths {
                                    q.add(
                                        path.strip_prefix(&root)
                                            .ok()
                                            .and_then(|s| s.to_str())
                                            .filter(|s| !s.is_empty())
                                            .map(|s| s.replace('\\', "/")),
                                    );
                                }
                            }
                            _ => q.add(None),
                        }
                        let _ = tx.try_send(());
                    })
                else {
                    return;
                };
                if w.watch(&h.root, notify::RecursiveMode::Recursive).is_err() {
                    h.log("watch", "Using five minute scans (retrying watcher)");
                    for _ in 0..12 {
                        if h.runtime
                            .stopping
                            .load(std::sync::atomic::Ordering::Relaxed)
                        {
                            return;
                        }
                        thread::sleep(Duration::from_secs(5));
                    }
                    continue;
                }
                loop {
                    match rx.recv_timeout(Duration::from_secs(5)) {
                        Ok(()) => {
                            if h.runtime
                                .stopping
                                .load(std::sync::atomic::Ordering::Relaxed)
                            {
                                return;
                            }
                            thread::sleep(Duration::from_secs(3));
                            if h.runtime
                                .stopping
                                .load(std::sync::atomic::Ordering::Relaxed)
                            {
                                return;
                            }
                            let _ = rx.try_recv();
                            let changes = std::mem::take(&mut *events.lock().unwrap());
                            if let Err(e) = h.wake_changes(changes) {
                                h.log("watch", &e.to_string());
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            if h.runtime
                                .stopping
                                .load(std::sync::atomic::Ordering::Relaxed)
                            {
                                return;
                            }
                            // Release the recursive OS watcher if all watch schedules were removed.
                            if !has_watch() {
                                break;
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
            }
        });
    }
    pub fn start(self: &Arc<Self>) {
        let _ = self.set("power", "Checking device policy");
        // Structure check in the background: destructive maintenance waits for it.
        // Without a full result on record (first start, or after an upgrade), or
        // with damage on record, it is the full check.
        let h = self.clone();
        thread::spawn(move || {
            let full = !h
                .config("integrity_full")
                .ok()
                .flatten()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .is_some_and(|r| r["ok"] == true);
            if let Err(e) = h.check_catalog(full) {
                eprintln!("Catalog check: {e}");
            }
        });
        self.watch();
        desktop::monitor(self.clone());
        let h = self.clone();
        thread::spawn(move || {
            loop {
                if h.runtime
                    .stopping
                    .load(std::sync::atomic::Ordering::Relaxed)
                {
                    return;
                }
                if let Err(e) = h.refresh_policy() {
                    let _ = h.set("power", "Waiting for coordinator");
                    eprintln!("Agent policy: {e}");
                }
                thread::sleep(Duration::from_secs(15));
            }
        });
        let h = self.clone();
        thread::spawn(move || {
            let _ = h.runtime.bridge.receipts.set(thread::current());
            loop {
                if h.runtime
                    .stopping
                    .load(std::sync::atomic::Ordering::Relaxed)
                {
                    return;
                }
                if let Err(e) = h.baper_receipts() {
                    h.log("Baper receipt", &e.to_string());
                }
                thread::park_timeout(Duration::from_secs(60));
                if h.runtime
                    .stopping
                    .load(std::sync::atomic::Ordering::Relaxed)
                {
                    return;
                }
                thread::sleep(Duration::from_millis(350));
            }
        });
        let h = self.clone();
        thread::spawn(move || {
            let _ = h.runtime.bridge.scheduler.set(thread::current());
            let mut refresh = 0;
            let mut next_audit = 0;
            let mut next_kit = 0;
            let mut next_review = 0;
            let mut maintenance = 0;
            loop {
                if h.runtime
                    .stopping
                    .load(std::sync::atomic::Ordering::Relaxed)
                {
                    return;
                }
                // Each periodic task runs in its own error scope: one that fails
                // (a test restore into an unplugged disk, a full queue) must never
                // stop the backups scheduled after it.
                h.periodic("reconcile", || {
                    if refresh < now() {
                        refresh = now() + 300;
                        if let Err(e) = h.reconcile() {
                            h.set("health", &e.to_string())?;
                            h.changed();
                        }
                    }
                    Ok(())
                });
                let p = match h.prefs() {
                    Ok(p) => p,
                    Err(e) => {
                        eprintln!("Schedule: {e}");
                        h.flush_log();
                        thread::park_timeout(Duration::from_secs(10));
                        continue;
                    }
                };
                if maintenance <= now()
                    && !h
                        .runtime
                        .housekeeping_active
                        .swap(true, std::sync::atomic::Ordering::AcqRel)
                {
                    maintenance = now() + 900;
                    let worker = h.clone();
                    thread::spawn(move || {
                        if let Err(e) = worker.housekeeping() {
                            worker.log("maintenance", &e.to_string());
                        }
                        worker
                            .runtime
                            .housekeeping_active
                            .store(false, std::sync::atomic::Ordering::Release);
                    });
                }
                let held = p.paused
                    || h.config("power")
                        .ok()
                        .flatten()
                        .is_some_and(|s| !s.is_empty());
                if !held {
                    h.periodic("retention", || {
                    if next_review <= now() {
                        next_review = now() + 3600;
                        let key = format!("{}:{}:{}", day(), p.archive_days, p.keep_models);
                        if h.config("retention_day")?.as_ref() != Some(&key)
                            && !h
                                .runtime
                                .retention_active
                                .swap(true, std::sync::atomic::Ordering::AcqRel)
                        {
                            let agent = h.clone();
                            let rules = p.clone();
                            thread::spawn(move || {
                                match agent.retention_review(&rules) {
                                    Ok((n, bytes)) => {
                                        if n > 0 {
                                            agent.log("retention",&format!("{n} local archive candidates ({bytes} bytes). Review in Storage. No files moved."));
                                        }
                                        let _ = agent.set("retention_day", &key);
                                    }
                                    Err(e) => agent.log("retention failed", &e.to_string()),
                                }
                                agent
                                    .runtime
                                    .retention_active
                                    .store(false, std::sync::atomic::Ordering::Release);
                            });
                        }
                    }
                    Ok(())
                    });
                    h.periodic("audit", || {
                        if p.monthly
                            && next_audit <= now()
                            && h.config("audit_at")?
                                .and_then(|s| s.parse::<i64>().ok())
                                .unwrap_or(0)
                                < now() - 30 * 86400
                            && !h
                                .runtime
                                .audit_active
                                .swap(true, std::sync::atomic::Ordering::AcqRel)
                        {
                            next_audit = now() + 3600;
                            let audit = h.clone();
                            thread::spawn(move || {
                                if let Err(e) = audit.audit() {
                                    audit.log("audit failed", &e.to_string());
                                }
                                audit
                                    .runtime
                                    .audit_active
                                    .store(false, std::sync::atomic::Ordering::Release);
                            });
                        }
                        Ok(())
                    });
                    h.periodic("test restore", || {
                        if p.monthly {
                            h.monthly_test_restore()?;
                        }
                        Ok(())
                    });
                    h.periodic("recovery kit", || {
                        if p.autokit && next_kit <= now() && h.kit_due()? {
                            next_kit = now() + 600;
                            h.kit_in_background(Hub::auto_kit);
                        }
                        Ok(())
                    });
                    h.periodic("shared copy schedule", || {
                        if (!h.peers.is_empty() || h.coordinator.is_some())
                            && h.config("pins_day")?.as_ref() != Some(&day())
                        {
                            h.set("pins_day", &day())?;
                            let agent = h.clone();
                            thread::spawn(move || {
                                agent.periodic("shared copy renewal", || agent.renew_pins());
                            });
                        }
                        Ok(())
                    });
                    h.periodic("schedules", || h.schedules());
                }
                h.flush_log();
                thread::park_timeout(Duration::from_secs(10));
            }
        });
        for index in 0..8 {
            let h = self.clone();
            thread::spawn(move || {
                loop {
                    if h.runtime
                        .stopping
                        .load(std::sync::atomic::Ordering::Relaxed)
                    {
                        return;
                    }
                    let limit = if h
                        .runtime
                        .congestion
                        .load(std::sync::atomic::Ordering::Relaxed)
                        > now()
                    {
                        1
                    } else {
                        h.prefs().map_or(1, |p| h.limits(&p).0)
                    };
                    if index >= limit {
                        h.idle(Duration::from_secs(4));
                        continue;
                    }
                    match h.work() {
                        Ok(true) => continue,
                        Ok(false) => {}
                        Err(e) => eprintln!("Queue: {e}"),
                    }
                    h.idle(h.next_due().unwrap_or(Duration::from_secs(30)));
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar() {
        assert!(next_run("daily@12:30").unwrap() > now());
        assert!(next_run("sunday@00:10").is_ok());
        assert!(next_run("daily@25:12").is_err());
    }
}
