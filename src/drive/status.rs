//! `drive status` and `drive holds`: what needs a person, read from a device's
//! catalog without starting an agent, so a headless machine can be checked
//! over SSH or from a monitor.
use super::*;
use std::path::Path;

/// Opens a device's catalog beside a running agent: one connection that
/// waits for the agent's writes instead of failing.
fn catalog(dir: &Path, vault: &[u8; 32]) -> Result<rusqlite::Connection> {
    ensure!(dir.join("catalog.jtdb").is_file(), "unknown device");
    catalog::Readers::new(dir, vault)
        .exporter()
        .map_err(|e| point_to_copies(e, dir))
}

/// Says how to get a catalog back when its file cannot be read as one.
pub(super) fn point_to_copies(e: anyhow::Error, dir: &Path) -> anyhow::Error {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    let unreadable = e
        .chain()
        .filter_map(|c| c.downcast_ref::<rusqlite::Error>())
        .filter_map(rusqlite::Error::sqlite_error_code)
        .any(|c| matches!(c, NotADatabase | DatabaseCorrupt));
    if !unreadable {
        return e;
    }
    let device = dir.file_name().unwrap_or_default().to_string_lossy();
    anyhow::anyhow!(
        "{e:#}. If the file is damaged, `jalantol drive restore-catalog --device {device}` shows its backup copies"
    )
}

fn holds(db: &rusqlite::Connection) -> Result<Vec<Value>> {
    Ok(db
        .query_row("SELECT v FROM meta WHERE k='guard'", [], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default())
}

/// What needs a person, read the same way for the tray and for
/// `drive status --check`, so the two cannot disagree.
pub(super) struct Attention {
    pub review: i64,
    pub held: Vec<Value>,
    /// What a catalog check found wrong; stays until a full check passes.
    pub damage: Option<String>,
    /// Why the last Drive check failed.
    pub health: String,
    pub trashed: i64,
    pub deleted: i64,
    /// Versions that failed a check, other than trashed or deleted ones.
    pub flagged: i64,
    /// Schedules with an error that is not explained by a held upload.
    pub failing: Vec<(String, String, String)>,
    /// Background tasks (test restore, recovery kit, …) whose last run failed.
    pub tasks: Vec<(String, String)>,
}
impl Attention {
    pub fn read(db: &rusqlite::Connection) -> Result<Self> {
        let review: i64 =
            db.query_row("SELECT count(*) FROM jobs WHERE state='review'", [], |r| {
                r.get(0)
            })?;
        let gone = |reason: &str| -> Result<i64> {
            Ok(db.query_row(
                "SELECT count(*) FROM invalid WHERE reason=?",
                [reason],
                |r| r.get(0),
            )?)
        };
        let (trashed, deleted) = (gone(catalog::TRASHED)?, gone(catalog::DELETED)?);
        let invalid: i64 = db.query_row("SELECT count(*) FROM invalid", [], |r| r.get(0))?;
        let held = holds(db)?;
        let health: String = db
            .query_row("SELECT v FROM meta WHERE k='health'", [], |r| r.get(0))
            .optional()?
            .unwrap_or_default();
        // A held upload also leaves its schedule with an error: counted once.
        let failing = db
            .prepare("SELECT source,dest,error FROM schedules WHERE error!='' ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<Vec<(String, String, String)>>>()?
            .into_iter()
            .filter(|(source, dest, _)| {
                !held
                    .iter()
                    .any(|h| h["source"] == *source && h["dest"] == *dest)
            })
            .collect();
        let tasks = db
            .prepare("SELECT substr(k,6),v FROM meta WHERE k LIKE 'task:%' AND v!='' ORDER BY k")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<(String, String)>>>()?;
        Ok(Self {
            review,
            held,
            damage: reliability::damage(db)?,
            health,
            trashed,
            deleted,
            flagged: invalid - trashed - deleted,
            failing,
            tasks,
        })
    }
    /// The one warning the dashboard shows: damage comes before a failed Drive check.
    pub fn warning(&self, device: &str) -> String {
        match &self.damage {
            Some(detail) => reliability::damage_notice(detail, device),
            None => self.health.clone(),
        }
    }
    /// How many separate things need a person.
    pub fn count(&self) -> usize {
        self.held.len()
            + usize::from(self.damage.is_some())
            + usize::from(!self.health.is_empty())
            + usize::from(self.trashed > 0 || self.deleted > 0 || self.flagged > 0)
            + self.failing.len()
            + usize::from(self.review > 0)
            + self.tasks.len()
    }
}

fn place(h: &Value) -> String {
    let dest = h["dest"].as_str().unwrap_or_default();
    match h["source"].as_str().unwrap_or_default() {
        "" => dest.to_owned(),
        s => format!("{dest} / {s}"),
    }
}

pub(super) fn when(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "unknown".into())
}

/// The device's state, and how many things need a person: an upload held,
/// backups trashed or deleted outside Jalantol, versions that failed a check,
/// uploads waiting for review.
#[cfg(test)]
pub fn status(dir: &Path, vault: &[u8; 32], device: &str) -> Result<(String, usize)> {
    status_with(dir, vault, device, None, None, false)
}

/// Same as `status`, with optional backup freshness limit (`max_age`), mTLS
/// identity directory inspection (`tls_dir`), and JSON output.
pub fn status_with(
    dir: &Path,
    vault: &[u8; 32],
    device: &str,
    max_age: Option<std::time::Duration>,
    tls_dir: Option<&Path>,
    json_out: bool,
) -> Result<(String, usize)> {
    let db = catalog(dir, vault)?;
    let mut out = String::new();
    macro_rules! say {
        ($($t:tt)*) => {{
            out.push_str(&format!($($t)*));
            out.push('\n');
        }};
    }
    let last: Option<(i64, String, i64)> = db
        .query_row(
            "SELECT at,dest,coalesce(files,0) FROM ready_snapshots LEFT JOIN snap_summary ON snap=id ORDER BY at DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let count = |state: &str| -> Result<i64> {
        Ok(
            db.query_row("SELECT count(*) FROM jobs WHERE state=?", [state], |r| {
                r.get(0)
            })?,
        )
    };
    let (uploading, queued) = (count("uploading")?, count("queued")?);
    let Attention {
        review,
        held,
        damage,
        health,
        trashed,
        deleted,
        flagged,
        failing,
        tasks,
    } = Attention::read(&db)?;
    say!("{device}");
    match &last {
        Some((at, dest, files)) => say!("  Last backup: {} ({dest}, {files} files)", when(*at)),
        None => say!("  Last backup: none yet"),
    }
    say!("  Uploads: {uploading} uploading, {queued} waiting, {review} need review");
    say!("  Held uploads: {}", held.len());
    for h in &held {
        say!(
            "    {}: {}, since {}",
            place(h),
            h["reason"].as_str().unwrap_or_default(),
            when(h["at"].as_i64().unwrap_or_default())
        );
        let examples = h["examples"]
            .as_array()
            .map(|e| {
                e.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        if !examples.is_empty() {
            say!("      Open a few of these files first: {examples}");
        }
    }
    say!("  Backup copies moved to the Drive Trash outside Jalantol: {trashed}");
    say!("  Backup copies deleted from Drive outside Jalantol: {deleted}");
    say!("  Versions that failed a check: {flagged}");
    let schedules = db
        .prepare("SELECT id,source,dest,rule,next,error FROM schedules ORDER BY id")?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !schedules.is_empty() {
        say!("  Schedules ({}):", schedules.len());
        for (id, source, dest, rule, next, error) in &schedules {
            let label = if source.is_empty() {
                dest.clone()
            } else {
                format!("{dest} / {source}")
            };
            let suffix = if error.is_empty() {
                format!("next {}", when(*next))
            } else {
                format!("error: {error}")
            };
            say!("    #{id} {label} ({rule}) · {suffix}");
        }
    }
    if let Some(detail) = &damage {
        say!("  Catalog damaged: {detail}");
    }
    if !health.is_empty() {
        say!("  Last Drive check failed: {health}");
    }
    for (source, dest, error) in &failing {
        say!("  Schedule for {dest} {source} failed: {error}");
    }
    for (task, error) in &tasks {
        say!("  Last {task} failed: {error}");
    }
    let mut stale = false;
    if let Some(limit) = max_age {
        let limit_secs = i64::try_from(limit.as_secs()).unwrap_or(i64::MAX);
        match &last {
            Some((at, _, _)) if now().saturating_sub(*at) > limit_secs => {
                stale = true;
                say!("  Last backup is older than the --max-age limit");
            }
            None => {
                stale = true;
                say!("  No backup has completed yet (--max-age check)");
            }
            _ => {}
        }
    }
    let mut tls_certs: Option<Vec<peer_tls::CertSummary>> = None;
    let mut tls_error: Option<String> = None;
    if let Some(path) = tls_dir {
        match peer_tls::inspect_dir(path) {
            Ok(certs) => {
                say!("  Mutual TLS certificates ({}):", certs.len());
                for c in &certs {
                    let utc = |ts: i64| {
                        chrono::DateTime::from_timestamp(ts, 0)
                            .map(|t| t.format("%Y-%m-%d UTC").to_string())
                            .unwrap_or_else(|| "unknown".into())
                    };
                    let expiry = match c.expires_at {
                        Some(exp) if c.expired => format!("EXPIRED ({})", utc(exp)),
                        Some(exp) if c.expiring_soon => {
                            let days = u64::try_from(exp.saturating_sub(now()))
                                .unwrap_or(0)
                                .div_ceil(86400);
                            format!("expires in {days}d ({})", utc(exp))
                        }
                        Some(exp) => format!("valid until {}", utc(exp)),
                        None => "expiry unknown".into(),
                    };
                    say!(
                        "    {}: SHA-256 {} · {expiry}",
                        c.name,
                        &c.fingerprint[..12.min(c.fingerprint.len())]
                    );
                }
                tls_certs = Some(certs);
            }
            Err(e) => {
                say!("  Mutual TLS directory check failed: {e}");
                tls_error = Some(e.to_string());
            }
        }
    }
    let mut todo = vec![];
    if stale {
        todo.push(
            "last backup is older than the --max-age limit: check schedules and Google sign-in"
                .into(),
        );
    }
    if let Some(err) = &tls_error {
        todo.push(format!("check --tls-dir certificates: {err}"));
    }
    if let Some(certs) = &tls_certs {
        for c in certs {
            if !c.expired && !c.expiring_soon {
                continue;
            }
            let state = if c.expired {
                "has expired"
            } else {
                "expires within 30 days"
            };
            let action = if c.name == "local" {
                format!(
                    "generate a new identity with `jalantol drive identity`, copy its public.pem to peers/{device}.next.pem on each peer, then replace local key.pem and public.pem"
                )
            } else if let Some(peer) = c.name.strip_suffix(" (next)") {
                format!(
                    "replace or remove peers/{peer}.next.pem with a fresh public.pem from {peer}"
                )
            } else {
                format!(
                    "generate a new identity on {} with `jalantol drive identity` and place its public.pem at peers/{}.next.pem",
                    c.name, c.name
                )
            };
            todo.push(format!("mTLS certificate '{}' {state}: {action}", c.name));
        }
    }
    if damage.is_some() {
        todo.push(format!(
            "the catalog is damaged: stop the agent, then `jalantol drive restore-catalog --device {device}` shows its backup copies"
        ));
    }
    if !health.is_empty() {
        todo.push(
            "Drive could not be checked: reconnect in the dashboard if the sign-in expired".into(),
        );
    }
    if !failing.is_empty() {
        todo.push("a schedule is failing: open the dashboard to see why".into());
    }
    if !held.is_empty() {
        todo.push(format!(
            "{} held: if the files are yours, `jalantol drive holds --device {device} --allow DEST`; if they are damaged, restore the last snapshot",
            if held.len() == 1 { "an upload is" } else { "uploads are" }
        ));
    }
    if trashed > 0 {
        todo.push(
            "restore the trashed copies from the Trash in Google Drive within 30 days".into(),
        );
    }
    if deleted > 0 || flagged > 0 {
        todo.push("open Recovery in the dashboard and choose Repair damaged versions".into());
    }
    if review > 0 {
        todo.push("uploads wait for review in Transfers".into());
    }
    for (task, _) in &tasks {
        todo.push(format!(
            "the {task} keeps failing: see the log in the dashboard"
        ));
    }
    let todo_count = todo.len();
    if json_out {
        let payload = json!({
            "device": device,
            "last_backup": last.as_ref().map(|(at, dest, files)| json!({"at": at, "dest": dest, "files": files})),
            "stale": stale,
            "uploads": {"uploading": uploading, "queued": queued, "review": review},
            "held": held,
            "trashed_outside": trashed,
            "deleted_outside": deleted,
            "flagged": flagged,
            "catalog_damage": damage,
            "health_error": if health.is_empty() { Value::Null } else { Value::String(health) },
            "failing_schedules": failing
                .iter()
                .map(|(source, dest, error)| json!({"source": source, "dest": dest, "error": error}))
                .collect::<Vec<_>>(),
            "failing_tasks": tasks
                .iter()
                .map(|(task, error)| json!({"task": task, "error": error}))
                .collect::<Vec<_>>(),
            "schedules": schedules
                .iter()
                .map(|(id, source, dest, rule, next, error)| json!({
                    "id": id,
                    "source": source,
                    "dest": dest,
                    "rule": rule,
                    "next": next,
                    "error": if error.is_empty() { Value::Null } else { Value::String(error.clone()) },
                }))
                .collect::<Vec<_>>(),
            "tls_certs": tls_certs,
            "tls_error": tls_error,
            "todo": todo,
            "needs_attention": todo_count > 0,
        });
        return Ok((serde_json::to_string(&payload)?, todo_count));
    }
    if todo.is_empty() {
        say!("Nothing needs attention.");
    }
    for t in &todo {
        say!("To do: {t}");
    }
    Ok((out.trim_end().to_owned(), todo_count))
}

/// Lists held uploads, or lets one through once after approval at this
/// computer, as Upload anyway does: the
/// next upload of that folder within an hour is not held, and its schedule
/// runs within a minute.
#[cfg(test)]
pub fn holds_command(
    dir: &Path,
    vault: &[u8; 32],
    device: &str,
    allow: Option<&str>,
    source: &str,
) -> Result<String> {
    holds_command_with(dir, vault, device, allow, source, false)
}

pub fn holds_command_with(
    dir: &Path,
    vault: &[u8; 32],
    device: &str,
    allow: Option<&str>,
    source: &str,
    json_out: bool,
) -> Result<String> {
    let db = catalog(dir, vault)?;
    let held = holds(&db)?;
    let Some(dest) = allow else {
        if json_out {
            return Ok(serde_json::to_string(&held)?);
        }
        if held.is_empty() {
            return Ok(format!("No uploads are held on {device}."));
        }
        return Ok(held
            .iter()
            .map(|h| {
                format!(
                    "{}: {}, since {}",
                    place(h),
                    h["reason"].as_str().unwrap_or_default(),
                    when(h["at"].as_i64().unwrap_or_default())
                )
            })
            .collect::<Vec<_>>()
            .join("\n"));
    };
    let hold = held
        .iter()
        .find(|h| h["dest"] == dest && h["source"] == source)
        .with_context(|| {
            format!(
                "no held upload of {dest}{} on {device}; `jalantol drive holds --device {device}` lists them",
                if source.is_empty() { String::new() } else { format!(" / {source}") }
            )
        })?;
    let how = security::approve_release()?;
    let t = now();
    db.execute(
        "INSERT OR REPLACE INTO meta VALUES(?,?)",
        params![
            format!("guard_allow:{}", json!([source, dest])),
            t.to_string()
        ],
    )?;
    db.execute(
        "UPDATE schedules SET next=min(next,?) WHERE source=? AND dest=?",
        params![t, source, dest],
    )?;
    db.execute(
        "INSERT INTO events(at,op,detail) VALUES(?,?,?)",
        params![
            t,
            "guard",
            format!("Upload anyway chosen for {dest} {source} from the command line{how}")
        ],
    )?;
    Ok(format!(
        "Upload of {} allowed once, within the next hour. A schedule for it runs within a minute; start any other upload of it again.",
        place(hold)
    ))
}

/// Lists completed snapshots recorded in a device's catalog (for headless servers).
pub fn snapshots_cli(dir: &Path, vault: &[u8; 32], device: &str, json_out: bool) -> Result<String> {
    let db = catalog(dir, vault)?;
    let rows = db
        .prepare(
            "SELECT r.id, r.at, r.source, r.dest,
                    coalesce(s.files, (SELECT count(*) FROM members WHERE snap=r.id)),
                    coalesce(s.excluded, 0)
             FROM ready_snapshots r
             LEFT JOIN snap_summary s ON s.snap = r.id
             ORDER BY r.id DESC
             LIMIT 200",
        )?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if json_out {
        let items: Vec<Value> = rows
            .iter()
            .map(|(id, at, source, dest, files, excluded)| {
                json!({
                    "id": id,
                    "at": at,
                    "source": source,
                    "dest": dest,
                    "files": files,
                    "excluded": excluded,
                })
            })
            .collect();
        return Ok(serde_json::to_string(&json!({
            "device": device,
            "count": items.len(),
            "snapshots": items,
        }))?);
    }
    if rows.is_empty() {
        return Ok(format!("No completed snapshots recorded for {device} yet."));
    }
    let mut lines = vec![format!("{device} — {} snapshot(s):", rows.len())];
    for (id, at, source, dest, files, excluded) in &rows {
        let target = if source.is_empty() {
            dest.clone()
        } else {
            format!("{dest} / {source}")
        };
        let excl = if *excluded > 0 {
            format!(", {excluded} excluded")
        } else {
            String::new()
        };
        lines.push(format!(
            "  #{id:<4} {}  {target}  ({files} files{excl})",
            when(*at)
        ));
    }
    Ok(lines.join("\n"))
}
