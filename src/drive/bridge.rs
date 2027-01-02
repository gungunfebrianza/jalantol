//! Native Baper bridge. The agent capability is private to this login session.
//! Project grants are separate from dashboard sessions and peer credentials.
mod retention;
use super::*;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

#[derive(Default)]
pub(super) struct Bridge {
    pub dashboard: Mutex<Option<(String, Instant)>>,
    pub scheduler: std::sync::OnceLock<std::thread::Thread>,
    pub receipts: std::sync::OnceLock<std::thread::Thread>,
    pub downloads: std::sync::OnceLock<std::sync::Arc<tokio::sync::Semaphore>>,
    pub secret: std::sync::OnceLock<zeroize::Zeroizing<String>>,
    approval: Mutex<Option<retention::Approval>>,
    recovery: Mutex<BTreeMap<String, Recovery>>,
    account: Mutex<Option<(Instant, &'static str)>>,
}

/// Removes the published bridge capability file when the agent stops.
pub(super) struct Published(pub PathBuf);
impl Drop for Published {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct Recovery {
    channel: String,
    snap: i64,
    manifest: String,
    created: Instant,
}
fn manifest(name: &str) -> bool {
    let Some((time, nonce)) = name
        .strip_suffix(".bapsnap")
        .and_then(|n| n.split_once('-'))
    else {
        return false;
    };
    time.len() == 20
        && time.bytes().all(|b| b.is_ascii_digit())
        && nonce.len() == 16
        && nonce.bytes().all(|b| b.is_ascii_hexdigit())
}
fn block(path: &str) -> bool {
    let Some((prefix, id)) = path
        .strip_prefix("objects/")
        .and_then(|s| s.strip_suffix(".bin"))
        .and_then(|s| s.split_once('/'))
    else {
        return false;
    };
    prefix.len() == 2
        && id.len() == 64
        && id.starts_with(prefix)
        && id.bytes().all(|b| b.is_ascii_hexdigit())
}
impl Hub {
    fn wake_schedule(&self) {
        if let Some(t) = self.runtime.bridge.scheduler.get() {
            t.unpark();
        }
        self.changed();
    }
    pub(super) fn grant(&self, channel: &str, key: &str) -> Result<(String, String, bool)> {
        ensure!(
            baper::channel(channel) && !self.runtime.read_only && self.coordinator.is_none(),
            "Unavailable"
        );
        ensure!(
            key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid project grant"
        );
        let name = format!("baper-grant:{channel}");
        let hash = hex::encode(Sha256::digest(key.as_bytes()));
        let paired = self
            .config(&name)?
            .is_some_and(|v| bool::from(v.as_bytes().ct_eq(hash.as_bytes())));
        Ok((name, hash, paired))
    }
    fn begin_recovery(&self, channel: &str, dest: &str, body: &Value) -> Result<Value> {
        let name = body["manifest"].as_str().context("Select a manifest")?;
        ensure!(manifest(name), "Invalid manifest");
        let (snap,index_size):(i64,u64)=self.db().query_row("SELECT s.id,json_extract(j.data,'$.size') FROM ready_snapshots s JOIN members m ON m.snap=s.id JOIN jobs j ON j.id=m.job
            WHERE s.source=? AND s.dest=? AND j.j_path=? ORDER BY s.id DESC LIMIT 1",params![channel,dest,format!("{channel}/{name}")],|r|Ok((r.get(0)?,r.get(1)?)))?;
        catalog::space(&self.dir, index_size.max(4 * 1024 * 1024 * 3))?;
        self.step_up("baper_restore")?;
        let ticket = hex::encode(auth::random::<32>()?);
        let mut sessions = self.runtime.bridge.recovery.lock().unwrap();
        sessions
            .retain(|_, s| s.created.elapsed() < Duration::from_secs(900) && s.channel != channel);
        ensure!(sessions.len() < 16, "Too many active recovery sessions");
        sessions.insert(
            ticket.clone(),
            Recovery {
                channel: channel.into(),
                snap,
                manifest: name.into(),
                created: Instant::now(),
            },
        );
        Ok(json!({"ticket":ticket,"snapshot":snap,"index_size":index_size}))
    }
    pub(super) fn recovery_part(
        &self,
        channel: &str,
        key: &str,
        body: &Value,
        mut out: impl Write,
    ) -> Result<u64> {
        ensure!(self.grant(channel, key)?.2, "Pair this project");
        let path = body["path"].as_str().context("Missing path")?;
        let snap = {
            let mut sessions = self.runtime.bridge.recovery.lock().unwrap();
            let s = sessions
                .get_mut(body["ticket"].as_str().unwrap_or(""))
                .context("Unknown recovery session")?;
            ensure!(
                s.channel == channel
                    && (path == s.manifest || block(path))
                    && s.created.elapsed() < Duration::from_secs(900),
                "Recovery denied"
            );
            s.created = Instant::now();
            s.snap
        };
        let _guard = self
            .runtime
            .restore
            .try_read()
            .map_err(|_| anyhow::anyhow!("Another restore is active"))?;
        let data:String=self.db().query_row("SELECT j.data FROM ready_snapshots s JOIN members m ON m.snap=s.id JOIN jobs j ON j.id=m.job
         WHERE s.id=? AND s.source=? AND j.j_path=? AND j.j_dest=s.dest", params![snap,channel,format!("{channel}/{path}")],|r|r.get(0))?;
        let job: transfer::Job = serde_json::from_str(&data)?;
        catalog::space(&self.dir, job.size)?;
        ensure!(
            job.size
                <= if block(path) {
                    4 * 1024 * 1024 + 65536
                } else {
                    256 * 1024 * 1024
                },
            "Oversize recovery object"
        );
        ensure!(
            job.read_back(self, &mut out)? == job.checksum,
            "Drive checksum mismatch"
        );
        Ok(job.size)
    }

    pub(super) fn publish_bridge(&self, port: u16) -> Result<()> {
        // Serialized straight from borrowed fields: a `json!` value would keep
        // its own copy of the secret that is freed without being wiped.
        #[derive(Serialize)]
        struct Published<'a> {
            version: u8,
            port: u16,
            root: &'a std::path::Path,
            secret: &'a str,
        }
        let raw = zeroize::Zeroizing::new(auth::random::<32>()?);
        let secret = zeroize::Zeroizing::new(hex::encode(raw.as_slice()));
        drop(raw);
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)?;
        // Restrict file permissions BEFORE writing the secret so inherited ACLs
        // never briefly expose the bridge secret on disk.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tmp.as_file()
                .set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        #[cfg(windows)]
        crate::service::restrict_windows_acl(tmp.path())?;
        serde_json::to_writer(
            &mut tmp,
            &Published {
                version: 1,
                port,
                root: &self.root,
                secret: &secret,
            },
        )?;
        tmp.flush()?;
        self.runtime
            .bridge
            .secret
            .set(secret)
            .map_err(|_| anyhow::anyhow!("Bridge already running"))?;
        let dest = self.dir.join("baper-agent.json");
        catalog::persist_durable(tmp, &dest)?;
        Ok(())
    }
    fn drive_health(&self, force: bool) -> &'static str {
        let mut cache = self.runtime.bridge.account.lock().unwrap();
        if let Some((when, status)) = *cache
            && !force
            && when.elapsed() < Duration::from_secs(90)
        {
            return status;
        }
        let status = match self.google.account() {
            Ok(v) if v["user"]["permissionId"] == self.identify() => {
                *self.account.lock().unwrap() = v;
                "connected"
            }
            Ok(_) => "reconnect",
            Err(e) => {
                let msg = e.to_string().to_lowercase();
                if [
                    "authorization expired",
                    "invalid_grant",
                    "refresh token",
                    "reconnect",
                    "drive login",
                ]
                .iter()
                .any(|x| msg.contains(x))
                {
                    "reconnect"
                } else {
                    "unavailable"
                }
            }
        };
        *cache = Some((Instant::now(), status));
        status
    }
    fn bridge_watch(&self, channel: &str) -> Result<Option<String>> {
        let db = self.db();
        let mut q =
            db.prepare("SELECT dest FROM schedules WHERE source=? AND rule='watch' LIMIT 2")?;
        let mut dests = q
            .query_map([channel], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ensure!(dests.len() <= 1, "Keep one project watch");
        Ok(dests.pop())
    }

    pub(super) fn project_api(
        &self,
        channel: &str,
        op: &str,
        key: &str,
        body: &Value,
    ) -> Result<Value> {
        let (name, hash, paired) = self.grant(channel, key)?;
        if op == "watch" {
            let source = self.root.join(channel);
            ensure!(
                source.is_dir()
                    && source.canonicalize()? == self.root.canonicalize()?.join(channel),
                "Invalid project source"
            );
            self.step_up("baper_pair")?;
            if self.bridge_watch(channel)?.is_none() {
                self.db().execute(
                    "INSERT INTO schedules(source,dest,rule,next) VALUES(?1,coalesce((SELECT dest FROM baper_gate WHERE source=?1),'Baper'),'watch',?2)",
                    params![channel, now()],
                )?;
            }
            let dest = self.bridge_watch(channel)?.context("Missing watch")?;
            self.db().execute("INSERT INTO baper_gate(source,dest) VALUES(?,?) ON CONFLICT(source) DO UPDATE SET dest=excluded.dest,mode=''",params![channel,dest])?;
            self.set(&name, &hash)?;
            self.wake_schedule();
            self.log("Baper paired", channel);
        } else if !paired {
            ensure!(
                matches!(op, "status" | "events" | "test"),
                "Pair this project first"
            );
            return Ok(
                json!({"paired":false,"companion":self.runtime.companion,"auth":if op=="test"{self.drive_health(true)}else{"unknown"}}),
            );
        }
        if op == "unpair" {
            ensure!(
                !self.db().query_row(
                    "SELECT EXISTS(SELECT 1 FROM baper_gate WHERE source=? AND cleanup!='')",
                    [channel],
                    |r| r.get::<_, bool>(0)
                )?,
                "Finish pending cleanup first"
            );
            self.db().execute("DELETE FROM meta WHERE k=?", [&name])?;
            self.db()
                .execute("DELETE FROM baper_gate WHERE source=?", [channel])?;
            let _ = fs::remove_file(self.dir.join("baper").join(format!("{channel}.json")));
            self.runtime
                .bridge
                .recovery
                .lock()
                .unwrap()
                .retain(|_, r| r.channel != channel);
            self.log("Baper disconnected", channel);
            return Ok(json!({"paired":false}));
        }
        let mut dest = self.bridge_watch(channel)?;
        let (saved, mut mode, cleanup) = self
            .db()
            .query_row(
                "SELECT dest,mode,cleanup FROM baper_gate WHERE source=?",
                [channel],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?
            .unwrap_or_default();
        let fallback = if !matches!(op, "points" | "restore") {
            None
        } else if saved.is_empty() {
            self.db()
                .query_row(
                    "SELECT dest FROM ready_snapshots WHERE source=? ORDER BY id DESC LIMIT 1",
                    [channel],
                    |r| r.get(0),
                )
                .optional()?
        } else {
            Some(saved)
        };
        if op == "cleanup_status" || op == "cleanup_done" {
            let matches = !cleanup.is_empty() && body["token"] == cleanup;
            if op == "cleanup_done" && matches {
                self.db().execute(
                    "UPDATE baper_gate SET cleanup='' WHERE source=? AND cleanup=?",
                    params![channel, cleanup],
                )?;
                self.wake_schedule();
            }
            return Ok(json!({"committed":matches,"pending":!cleanup.is_empty()}));
        }
        if op == "reconnect" {
            self.step_up("reconnect")?;
            self.google.reconnect(
                self.dir.parent().context("Missing data folder")?,
                &self.vault,
                &self.identify(),
            )?;
            *self.runtime.bridge.account.lock().unwrap() = None;
            self.account_recovered()?;
        }
        if matches!(op, "pause" | "resume" | "stop") {
            let d = dest.as_ref().context("No active watch")?;
            if op == "stop" {
                self.step_up("baper_stop")?;
            }
            let _scan = self
                .scanning
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Scan active"))?;
            mode = match op {
                "pause" => "paused",
                "stop" => "stopped",
                _ => "",
            }
            .into();
            let mut db = self.db();
            let tx = db.transaction()?;
            tx.execute("INSERT INTO baper_gate(source,dest,mode) VALUES(?,?,?) ON CONFLICT(source) DO UPDATE SET dest=excluded.dest,mode=excluded.mode",params![channel,d,mode])?;
            if op == "stop" {
                tx.execute(
                    "DELETE FROM schedules WHERE source=? AND dest=? AND rule='watch'",
                    params![channel, d],
                )?;
                dest = None;
            }
            tx.commit()?;
            drop(db);
            self.wake_schedule();
        }
        if op == "notify" || op == "resume" {
            self.db().execute(
                "UPDATE schedules SET next=? WHERE source=? AND rule='watch'",
                params![now(), channel],
            )?;
            self.wake_schedule();
        }
        if matches!(op, "review_storage" | "apply_storage") {
            return self.baper_storage(channel, &dest.context("Missing watch")?, op, body);
        }
        if op == "points" {
            let dest = dest.or(fallback).context("No project history")?;
            let db = self.db();
            let mut q=db.prepare("SELECT DISTINCT json_extract(j.data,'$.path') AS path FROM jobs j
                WHERE json_extract(j.data,'$.dest')=?2 AND json_extract(j.data,'$.path') GLOB ?3
                AND EXISTS(SELECT 1 FROM members m JOIN ready_snapshots s ON s.id=m.snap WHERE m.job=j.id AND s.source=?1 AND s.dest=?2)
                ORDER BY path DESC LIMIT 100")?;
            let names = q
                .query_map(
                    params![channel, dest, format!("{channel}/*.bapsnap")],
                    |r| r.get::<_, String>(0),
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let points = names
                .iter()
                .filter_map(|p| p.split_once('/').map(|(_, name)| name))
                .filter(|s| manifest(s))
                .collect::<Vec<_>>();
            return Ok(json!({"points":points}));
        }
        if op == "restore" {
            return self.begin_recovery(
                channel,
                &dest.or(fallback).context("No project history")?,
                body,
            );
        }
        if op == "finish" {
            let mut sessions = self.runtime.bridge.recovery.lock().unwrap();
            let ticket = body["ticket"].as_str().unwrap_or("");
            if sessions.get(ticket).is_some_and(|s| s.channel == channel) {
                sessions.remove(ticket);
            }
            return Ok(json!({}));
        }
        let auth = self.drive_health(op == "test");
        let mut result = json!({"paired":true,"watch":dest.is_some(),"auth":auth,"paused":mode=="paused","stopped":mode=="stopped","cleanup_pending":!cleanup.is_empty()});
        result["companion"] = json!(self.runtime.companion);
        if auth == "connected" {
            let info = self.account.lock().unwrap();
            if let Some((user, domain)) = info["user"]["emailAddress"]
                .as_str()
                .and_then(|s| s.split_once('@'))
            {
                result["email"] = json!(format!(
                    "{}***@{domain}",
                    user.chars().next().unwrap_or('*')
                ));
            }
            for k in ["usage", "limit"] {
                result[k] = info["storageQuota"][k].clone();
            }
        }
        let Some(dest) = dest else {
            return Ok(result);
        };
        if op == "retry" {
            self.db().execute(&format!("UPDATE jobs SET state='queued',next=0,error='',data=json_set(data,'$.retries',0)
                WHERE state='review' AND hold=0 AND {} AND json_extract(data,'$.path') GLOB ?
                AND json_extract(data,'$.dest')=? AND NOT EXISTS(SELECT 1 FROM invalid WHERE job=jobs.id)", queue::GAVE_UP), params![format!("{channel}/*"),dest])?;
            self.db().execute(
                "UPDATE schedules SET next=? WHERE source=? AND dest=? AND rule='watch'",
                params![now(), channel, dest],
            )?;
            self.wake_schedule();
        }
        ensure!(
            matches!(
                op,
                "watch"
                    | "status"
                    | "progress"
                    | "test"
                    | "retry"
                    | "events"
                    | "pause"
                    | "resume"
                    | "notify"
                    | "reconnect"
            ),
            "Unsupported action"
        );
        let db = self.db();
        let (snap,scan_error):(Option<i64>,bool)=db.query_row(
            "SELECT (SELECT max(id) FROM snapshots WHERE source=?1 AND dest=?2),error!='' FROM schedules WHERE source=?1 AND dest=?2 AND rule='watch'",params![channel,dest],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let stats=db.query_row(&format!("SELECT count(*),coalesce(sum(state IN ('done','restoring') AND bad=0),0),
            coalesce(sum(bad OR state IN ('cancelled','review') OR hold),0),
            coalesce(sum(state='review' AND hold=0 AND {} AND bad=0),0),
            coalesce(sum(size),0),coalesce(sum(CASE WHEN state IN ('done','restoring') THEN size ELSE min(done,size) END),0),min(CASE WHEN state='queued' AND error LIKE 'retry:%' THEN next END)
            FROM (SELECT state,hold,error,next,EXISTS(SELECT 1 FROM invalid WHERE job=j.id) AS bad,
            json_extract(data,'$.size') AS size,json_extract(data,'$.done') AS done FROM members m JOIN jobs j ON j.id=m.job WHERE m.snap=?)", queue::GAVE_UP),[snap],
            |r|Ok(json!({"files":r.get::<_,u64>(0)?,"complete":r.get::<_,u64>(1)?,"blocked":r.get::<_,u64>(2)?,"retryable":r.get::<_,u64>(3)?,"bytes":r.get::<_,u64>(4)?,"sent":r.get::<_,u64>(5)?,"retry_at":r.get::<_,Option<i64>>(6)?})))?;
        result
            .as_object_mut()
            .unwrap()
            .extend(stats.as_object().unwrap().clone());
        result["snapshot"] = json!(snap);
        result["scan_error"] = json!(scan_error);
        drop(db);
        // Age and pass/fail of the last end-to-end restore (health canary) — never
        // expose global user file paths (`path`/`detail`) to a project bridge.
        result["proven"] = self
            .config("proven")?
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .map(|p| json!({"at": p["at"], "ok": p["ok"]}))
            .unwrap_or(Value::Null);
        Ok(result)
    }
}
