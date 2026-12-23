//! Native Baper bridge. The agent capability is private to this login session.
//! Project grants are separate from dashboard sessions and peer credentials.
use super::*;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

#[derive(Default)]
pub(super) struct Bridge {
    pub secret: std::sync::OnceLock<String>,
    account: Mutex<Option<(Instant, &'static str)>>,
}

impl Hub {
    pub(super) fn publish_bridge(&self, port: u16) -> Result<()> {
        let secret = hex::encode(auth::random::<32>()?);
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)?;
        serde_json::to_writer(
            &mut tmp,
            &json!({"version":1,"port":port,"root":self.root,"secret":secret}),
        )?;
        tmp.flush()?;
        self.runtime
            .bridge
            .secret
            .set(secret)
            .map_err(|_| anyhow::anyhow!("Bridge already running"))?;
        tmp.persist(self.dir.join("baper-agent.json"))?;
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
            Ok(v) if v["user"]["permissionId"] == self.identify() => "connected",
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
        _body: &Value,
    ) -> Result<Value> {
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
                    "INSERT INTO schedules(source,dest,rule,next) VALUES(?,'Baper','watch',?)",
                    params![channel, now()],
                )?;
            }
            self.set(&name, &hash)?;
            self.log("Baper paired", channel);
        } else if !paired {
            ensure!(
                matches!(op, "status" | "events" | "test"),
                "Pair this project first"
            );
            return Ok(
                json!({"paired":false,"auth":if op=="test"{self.drive_health(true)}else{"unknown"}}),
            );
        }
        if op == "unpair" {
            self.set(&name, "")?;
            self.log("Baper disconnected", channel);
            return Ok(json!({"paired":false}));
        }
        let dest = self.bridge_watch(channel)?;
        let auth = self.drive_health(op == "test");
        let Some(dest) = dest else {
            return Ok(json!({"paired":true,"watch":false,"auth":auth}));
        };
        if op == "retry" {
            self.db().execute("UPDATE jobs SET state='queued',next=0,error='',data=json_set(data,'$.retries',0)
                WHERE state='review' AND hold=0 AND error LIKE 'retry:%' AND json_extract(data,'$.path') GLOB ?
                AND json_extract(data,'$.dest')=? AND NOT EXISTS(SELECT 1 FROM invalid WHERE job=jobs.id)", params![format!("{channel}/*"),dest])?;
            self.db().execute(
                "UPDATE schedules SET next=? WHERE source=? AND dest=? AND rule='watch'",
                params![now(), channel, dest],
            )?;
            self.changed();
        }
        ensure!(
            matches!(
                op,
                "watch" | "status" | "progress" | "test" | "retry" | "events"
            ),
            "Unsupported action"
        );
        let db = self.db();
        let (snap,scan_error):(Option<i64>,bool)=db.query_row(
            "SELECT (SELECT max(id) FROM snapshots WHERE source=?1 AND dest=?2),error!='' FROM schedules WHERE source=?1 AND dest=?2 AND rule='watch'",params![channel,dest],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let mut result=db.query_row("SELECT count(*),coalesce(sum(state IN ('done','restoring') AND bad=0),0),
            coalesce(sum(bad OR state IN ('cancelled','review') OR hold),0),
            coalesce(sum(state='review' AND hold=0 AND error LIKE 'retry:%' AND bad=0),0),
            coalesce(sum(size),0),coalesce(sum(CASE WHEN state IN ('done','restoring') THEN size ELSE min(done,size) END),0)
            FROM (SELECT state,hold,error,EXISTS(SELECT 1 FROM invalid WHERE job=j.id) AS bad,
            json_extract(data,'$.size') AS size,json_extract(data,'$.done') AS done FROM members m JOIN jobs j ON j.id=m.job WHERE m.snap=?)",[snap],
            |r|Ok(json!({"files":r.get::<_,u64>(0)?,"complete":r.get::<_,u64>(1)?,"blocked":r.get::<_,u64>(2)?,"retryable":r.get::<_,u64>(3)?,"bytes":r.get::<_,u64>(4)?,"sent":r.get::<_,u64>(5)?})))?;
        result["paired"] = json!(true);
        result["watch"] = json!(true);
        result["auth"] = json!(auth);
        result["snapshot"] = json!(snap);
        result["scan_error"] = json!(scan_error);
        Ok(result)
    }
}
