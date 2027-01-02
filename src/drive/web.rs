use super::*;
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use subtle::ConstantTimeEq;
use transfer::Job;

struct StateData {
    hub: Arc<Hub>,
    owner: zeroize::Zeroizing<String>,
    host: String,
    failures: Mutex<BTreeMap<std::net::IpAddr, (i64, u32)>>,
    sessions: Mutex<BTreeMap<String, (i64, i64)>>,
}
fn redact(result: &mut Value) {
    for key in ["history", "jobs", "schedules", "folders"] {
        result[key] = json!([]);
    }
    for key in ["events", "snapshots"] {
        result["info"][key] = json!([]);
    }
    result["info"]["held"] = json!([]);
    result["info"]["source"] = json!("");
    result["info"]["health"] = json!("");
    result["info"]["readonly"] = json!(true);
    result["last"] = json!("");
    result["proven"] = Value::Null;
    result["kit"] = Value::Null;
    result["next"] = Value::Null;
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().context("missing request field")
}
fn authenticated(headers: &HeaderMap, key: &str) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "))
        .is_some_and(|s| bool::from(key.as_bytes().ct_eq(s.as_bytes())))
}

impl Hub {
    pub fn call(&self, host: &str, body: &Value) -> Result<Value> {
        let name = self
            .peers
            .iter()
            .find(|(_, h)| *h == host)
            .map(|(n, _)| n.as_str())
            .unwrap_or("");
        ensure!(
            self.config(&format!("revoked:{name}"))?.is_none(),
            "Access revoked"
        );
        let mut data = body.clone();
        data["agent"] = json!(self.device);
        data["account"] = json!(self.identify());
        if self.coordinator.is_none() {
            self.authorize(name, field(body, "op")?)?;
        }
        let req = if let Some(tls) = &self.runtime.tls {
            let peer = if self.coordinator.is_some() {
                "coordinator"
            } else {
                name
            };
            tls.clients
                .get(peer)
                .context("Untrusted peer")?
                .post(format!(
                    "https://{}/peer",
                    host.strip_prefix("http://")
                        .context("Invalid peer address")?
                ))
        } else {
            self.http.post(format!("{host}/peer"))
        };
        let res = req
            .timeout(Duration::from_secs(
                if matches!(
                    body["op"].as_str(),
                    Some("preview" | "queue" | "receive" | "new_version" | "kit")
                ) {
                    7 * 24 * 3600
                } else {
                    20
                },
            ))
            .bearer_auth(
                self.runtime
                    .keys
                    .get(name)
                    .or(self.pair.as_ref())
                    .map(|k| k.as_str())
                    .context("pairing disabled")?,
            )
            .json(&data)
            .send()?;
        let v: Value = res.json()?;
        if let Some(e) = v["error"].as_str() {
            bail!("{e}")
        }
        ensure!(
            v["account"] == self.identify(),
            "paired agent uses another Drive account"
        );
        let mut result = v["result"].clone();
        if body["op"] == "status" && !security::allowed(&self.grants(name)?, "browse") {
            redact(&mut result);
        }
        Ok(result)
    }
    /// Lightweight tray monitor summary: reads only counters and active alerts
    /// from the WAL reader pool without deserializing job/history/event rows.
    pub(super) fn tray_summary(&self) -> Result<Value> {
        let db = self.reader()?;
        let (count, remaining): (i64, u64) =
            db.query_row("SELECT n, remaining FROM backlog WHERE id=1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let uploading: i64 = db.query_row(
            "SELECT count(*) FROM jobs WHERE state='uploading'",
            [],
            |r| r.get(0),
        )?;
        // The same reading as `drive status --check`, so the tray and the
        // command never disagree about what needs a person.
        let attention = status::Attention::read(&db)?;
        drop(db);
        let prefs = self.prefs().ok();
        let paused = prefs.as_ref().is_some_and(|p| p.paused);
        let drain = prefs.as_ref().is_some_and(|p| p.drain);
        let power = self.config("power")?.unwrap_or_default();
        let schedules = attention
            .failing
            .iter()
            .map(|(source, dest, error)| json!({"source": source, "dest": dest, "error": error}))
            .collect::<Vec<_>>();
        let tasks = attention
            .tasks
            .iter()
            .map(|(task, error)| json!({"task": task, "error": error}))
            .collect::<Vec<_>>();
        Ok(json!({
            "count": count,
            "uploading": uploading,
            "review": attention.review,
            "paused": paused || drain,
            "drain": drain,
            "power": power,
            "attention": attention.count(),
            "info": {
                "remaining": remaining,
                "held": attention.held,
                "health": attention.warning(&self.device),
                "trashed": attention.trashed,
                "deleted": attention.deleted,
                "invalid": attention.trashed + attention.deleted + attention.flagged,
            },
            "schedules": schedules,
            "tasks": tasks,
        }))
    }
    pub(super) fn snapshot(&self, query: &Value) -> Result<Value> {
        let last = self
            .config("last_dest")?
            .unwrap_or_else(|| "Archive".into());
        let saved = self.config("saved")?.unwrap_or_else(|| "0".into());
        let power = self.config("power")?.unwrap_or_default();
        let info = self.insights()?;
        let proven: Value = self
            .config("proven")?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(
                || json!({"at":null,"ok":false,"path":"","detail":"No restore proven yet"}),
            );
        let fts = self.config("fts")?.as_deref() == Some("1");
        let db = self.reader()?;
        // How far the newest recovery kit lags behind the catalog.
        let kit = match self
            .config("kit")?
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        {
            Some(k) => {
                let newer: i64 = db.query_row(
                    "SELECT count(*) FROM ready_snapshots WHERE id>?",
                    [k["snapshot"].as_i64().unwrap_or(0)],
                    |r| r.get(0),
                )?;
                json!({"at":k["at"],"file":k["file"],"newer":newer,"drive":k["drive"]})
            }
            None => {
                json!({"at":null,"file":null,"newer":db.query_row("SELECT count(*) FROM ready_snapshots",[],|r|r.get::<_,i64>(0))?})
            }
        };
        let search = query["search"].as_str().unwrap_or("");
        // Keyset cursor "finished:id" for history pages; `offset` still works.
        let before = query["before"]
            .as_str()
            .and_then(|s| s.split_once(':'))
            .and_then(|(f, i)| Some((f.parse::<i64>().ok()?, i.parse::<i64>().ok()?)));
        let indexed = fts && search.chars().count() >= 3;
        let pattern = format!("\"{}\"", search.replace('"', "\"\""));
        let offset = query["offset"].as_u64().unwrap_or(0).min(100_000_000);
        let project = query["project"]
            .as_str()
            .filter(|s| baper::channel(s))
            .map(|s| format!("{s}/*"));
        let mut jobs = vec![];
        let mut history = vec![];
        for (sql, out) in [
            (
                "SELECT id,state,hold,data,coalesce((SELECT reason FROM invalid WHERE job=id),error),finished FROM jobs WHERE state NOT IN ('done','restoring','cancelled') AND (:project IS NULL OR j_path GLOB :project) ORDER BY state='uploading' DESC,state='review' DESC,id LIMIT 100",
                &mut jobs,
            ),
            (
                if indexed {
                    "SELECT id,state,hold,data,coalesce((SELECT reason FROM invalid WHERE job=id),error),finished FROM jobs WHERE state IN ('done','restoring') AND id IN (SELECT rowid FROM history_fts WHERE path MATCH ?1) AND (?3 IS NULL OR (finished,id)<(?3,?4)) ORDER BY finished DESC,id DESC LIMIT 50 OFFSET ?2"
                } else {
                    "SELECT id,state,hold,data,coalesce((SELECT reason FROM invalid WHERE job=id),error),finished FROM jobs WHERE state IN ('done','restoring') AND (?1='' OR instr(lower(j_path),lower(?1))>0) AND (?3 IS NULL OR (finished,id)<(?3,?4)) ORDER BY finished DESC,id DESC LIMIT 50 OFFSET ?2"
                },
                &mut history,
            ),
        ] {
            let mut stmt = db.prepare(sql)?;
            let mut rows = if sql.contains("?1") {
                let offset = if before.is_some() { 0 } else { offset };
                stmt.query(params![
                    if indexed { pattern.as_str() } else { search },
                    offset,
                    before.map(|b| b.0),
                    before.map(|b| b.1)
                ])?
            } else {
                stmt.query([project.as_deref()])?
            };
            while let Some(r) = rows.next()? {
                let j: Job = serde_json::from_str(&r.get::<_, String>(3)?)?;
                out.push(json!({"id":r.get::<_,i64>(0)?,"state":r.get::<_,String>(1)?,"hold":r.get::<_,bool>(2)?,"hash":j.hash,"checksum":j.checksum,"attempts":j.retries,"created":j.created,"path":j.path,"total":j.total(),"size":j.size,"done":j.done,"error":r.get::<_,String>(4)?,"dest":j.dest,"encrypted":j.encrypted,"remote":j.remote,"finished":r.get::<_,i64>(5)?}));
            }
        }
        let mut stmt = db.prepare("SELECT id,source,dest,rule,next,error FROM schedules")?;
        let schedules=stmt.query_map([],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"source":r.get::<_,String>(1)?,"dest":r.get::<_,String>(2)?,"rule":r.get::<_,String>(3)?,"next":r.get::<_,i64>(4)?,"error":r.get::<_,String>(5)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut stmt = db.prepare("SELECT dest,bytes,n FROM totals ORDER BY bytes DESC")?;
        let folders=stmt.query_map([],|r|Ok(json!({"dest":r.get::<_,String>(0)?,"bytes":r.get::<_,u64>(1)?,"files":r.get::<_,u64>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let stale: u64 = db.query_row("SELECT COALESCE(sum(older),0) FROM totals", [], |r| {
            r.get(0)
        })?;
        let count: u64 = db.query_row("SELECT n FROM backlog WHERE id=1", [], |r| r.get(0))?;
        Ok(
            json!({"info":info,"device":self.device,"last":last,"saved":saved,"power":power,"jobs":jobs,"schedules":schedules,"history":history,"folders":folders,"older":stale,"encrypted":self.encrypted,"count":count,"proven":proven,"kit":kit,
                "next":history.last().map(|h| format!("{}:{}", h["finished"], h["id"]))}),
        )
    }
    pub fn on_device(self: &Arc<Self>, v: &Value) -> Result<Value> {
        let op = field(v, "op")?;
        if self.runtime.read_only && self.coordinator.is_some() {
            ensure!(op == "status", "Device allows status only");
        }
        if !matches!(
            op,
            "status"
                | "browse"
                | "thumb"
                | "manifest"
                | "version"
                | "space"
                | "receive"
                | "inventory"
                | "matches"
                | "tray_summary"
        ) {
            ensure!(
                op.len() <= 32 && op.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
                "invalid operation"
            );
            self.log(
                "request",
                &format!("{op} · {}", v["id"].as_i64().unwrap_or_default()),
            );
        }
        let id = v["id"].as_i64().unwrap_or(-1);
        match op {
            "status" => return self.snapshot(v),
            "tray_summary" => return self.tray_summary(),
            "inventory" => return self.inventory(v["after"].as_i64().unwrap_or(0)),
            "matches" => return self.local_matches(v),
            "browse" => {
                return self.browse(
                    field(v, "source")?,
                    v["offset"].as_u64().unwrap_or(0).min(100_000_000),
                    v["filter"].as_str().unwrap_or(""),
                );
            }
            "preview" | "queue" => {
                let token = v["token"].as_str().unwrap_or("");
                ensure!(op != "queue" || !token.is_empty(), "preview required");
                // "Upload anyway" on a preview the guard would hold.
                let allow = op == "queue" && v["allow"] == true;
                if allow {
                    self.allow_changes(field(v, "source")?, field(v, "dest")?)?;
                }
                // The guard setting chosen in the upload dialog, kept per folder.
                if op == "queue"
                    && let Some(mode) = v["guard"].as_str()
                {
                    self.set_guard_mode(
                        field(v, "source")?,
                        field(v, "dest")?,
                        guard::Mode::parse(mode)?,
                    )?;
                }
                let result = self.scan(
                    field(v, "source")?,
                    field(v, "dest")?,
                    field(v, "rule")?,
                    op == "queue",
                    token,
                );
                if allow && result.is_err() {
                    self.take_allowance(field(v, "source")?, field(v, "dest")?)?;
                }
                return result;
            }
            "priority" | "pause" | "resume" | "cancel" => self.control(id, op)?,
            "restore" | "verify" => self.restore(id, op == "verify")?,
            "remove" | "run" => self.schedule(id, op == "remove")?,
            // "Upload anyway" on a held folder: its schedule runs again shortly.
            "allow" => {
                let (source, dest) = (field(v, "source")?, field(v, "dest")?);
                self.allow_changes(source, dest)?;
                let scheduled = self.db().execute(
                    "UPDATE schedules SET next=min(next,?) WHERE source=? AND dest=?",
                    params![now(), source, dest],
                )?;
                if let Some(t) = self.runtime.bridge.scheduler.get() {
                    t.unpark();
                }
                return Ok(json!({"scheduled": scheduled}));
            }
            _ => return self.extras(v),
        }
        Ok(json!({}))
    }
    fn peer(self: &Arc<Self>, v: &Value) -> Result<Value> {
        ensure!(
            self.identify() == field(v, "account")?,
            "different Drive account"
        );
        if self.coordinator.is_some() {
            ensure!(self.device == field(v, "device")?, "unexpected agent name");
            self.authorize("coordinator", field(v, "op")?)?;
            let mut response = self.on_device(v)?;
            if v["op"] == "status" && !security::allowed(&self.grants("coordinator")?, "browse") {
                redact(&mut response);
            }
            return Ok(response);
        }
        ensure!(
            self.peers.contains_key(field(v, "agent")?),
            "unpaired agent"
        );
        let agent = field(v, "agent")?;
        ensure!(
            self.config(&format!("revoked:{agent}"))?.is_none(),
            "Access revoked"
        );
        self.authorize(agent, field(v, "op")?)?;
        match field(v, "op")? {
            "lookup" => self.matches(v, Some(agent)),
            "reserve" => self.book(
                agent,
                v["bytes"].as_u64().context("missing size")?,
                v["retry"] == true,
            ),
            "receipt" => {
                self.settle(
                    agent,
                    field(v, "ticket")?,
                    v["ack"].as_u64().context("missing ack")?,
                    v["unused"] == true,
                )?;
                Ok(json!({}))
            }
            "policy" => Ok(json!(self.prefs()?)),
            _ => bail!("invalid peer request"),
        }
    }
    pub(super) fn dashboard(self: &Arc<Self>, v: &Value) -> Result<Value> {
        self.step_up(security::approval(v)?)?;
        match field(v, "op")? {
            "permissions" => {
                let device = field(v, "device")?;
                ensure!(self.peers.contains_key(device), "Unknown device");
                let grant = field(v, "allow")?;
                security::validate(grant)?;
                self.set(&format!("grant:{device}"), grant)?;
                self.log("permissions", &format!("{device} {grant}"));
                Ok(json!({}))
            }
            "review_cleanup" | "apply_cleanup" | "review_retention" | "apply_retention" => {
                self.review_storage(v)
            }
            "repair" => self.repair(),
            "activity" => Ok(json!({})),
            "receive" | "manifest" | "version" | "space" | "matches" | "lookup" => {
                bail!("internal operation")
            }
            "review_archive" | "archive_local" => self.archive(v),
            "restore_group" => self.recover_group(
                field(v, "device")?.into(),
                field(v, "target")?.into(),
                v["id"].as_i64().context("missing ID")?,
                v["folder"] == true,
            ),
            "revoke" => {
                let name = field(v, "device")?;
                ensure!(self.peers.contains_key(name), "unknown peer");
                self.set(&format!("revoked:{name}"), "1")?;
                self.log("revoked", name);
                Ok(json!({}))
            }
            "speed_test" => Ok(json!({"probe":"x".repeat(1024*1024)})),
            "tray_pause" => {
                let mut p = self.prefs()?;
                if let Some(b) = v["paused"].as_bool() {
                    p.paused = b;
                }
                if let Some(b) = v["drain"].as_bool() {
                    p.drain = b;
                }
                if let Some(until) = v["pause_until"].as_i64() {
                    p.pause_until = until.max(0);
                }
                self.set("prefs", &serde_json::to_string(&p)?)?;
                if !p.paused && !p.drain {
                    self.db().execute(
                        "UPDATE jobs SET next=0 WHERE state='queued' AND error LIKE 'hold:%'",
                        [],
                    )?;
                    self.wake_workers();
                }
                self.changed();
                Ok(json!({"paused":p.paused,"drain":p.drain,"pause_until":p.pause_until}))
            }
            "trigger_all" => {
                let n = self.db().execute("UPDATE schedules SET next=?", [now()])?;
                if n > 0 {
                    self.wake_workers();
                    self.changed();
                }
                Ok(json!({"triggered": n}))
            }
            "settings" => {
                // Partial form: {changes, rev}. Merged into the current policy, and
                // refused if someone else saved settings since the form was loaded.
                let p: Prefs = if v["changes"].is_object() {
                    ensure!(
                        v["rev"].as_i64() == Some(self.prefs_rev()?),
                        "Settings changed elsewhere. Reload and apply again."
                    );
                    let mut merged = serde_json::to_value(self.prefs()?)?;
                    for (k, value) in v["changes"].as_object().unwrap() {
                        ensure!(merged.get(k).is_some(), "unknown setting {k}");
                        merged[k] = value.clone();
                    }
                    serde_json::from_value(merged)?
                } else {
                    serde_json::from_value(v["prefs"].clone())?
                };
                ensure!(
                    (1..=20000).contains(&p.budget) && (1..=1000).contains(&p.speed),
                    "invalid limits"
                );
                ensure!(
                    (1..=8).contains(&p.workers)
                        && (1..=8).contains(&p.hashers)
                        && (1..=8).contains(&p.readers)
                        && p.gpu <= 100
                        && p.excludes.len() <= 100
                        && p.excludes.iter().all(|s| s.len() < 256)
                        && p.settle <= 86400
                        && (1..=3650).contains(&p.archive_days)
                        && (1..=1000).contains(&p.keep_models),
                    "invalid scan or network limits"
                );
                self.budgets(&p)?;
                self.log("settings", "Coordinator policy updated");
                self.set("prefs", &serde_json::to_string(&p)?)?;
                self.db().execute(
                    "UPDATE jobs SET next=0 WHERE state='queued' AND error LIKE 'hold:%'",
                    [],
                )?;
                Ok(json!({"prefs_rev":self.prefs_rev()?}))
            }
            "overview" => {
                let growth:f64=self.reader()?.query_row("WITH samples AS (SELECT day,used FROM quota WHERE day>=date('now','-30 days')) SELECT COALESCE(((SELECT used FROM samples ORDER BY day DESC LIMIT 1)-(SELECT used FROM samples ORDER BY day LIMIT 1))/NULLIF(julianday(max(day))-julianday(min(day)),0),0.0) FROM samples",[],|r|r.get(0))?;
                let mut names = vec![self.device.clone()];
                names.extend(self.peers.keys().cloned());
                let prefs = self.prefs()?;
                let grants = self
                    .peers
                    .keys()
                    .map(|n| Ok((n.clone(), self.grants(n)?)))
                    .collect::<Result<BTreeMap<_, _>>>()?;
                let sent = self.usage()?;
                let accounting = self.accounting()?;
                let peer_status = self.runtime.peer_status.lock().unwrap().clone();
                Ok(
                    json!({"grants":grants,"tls":self.runtime.tls.as_ref().map(|t|&t.fingerprint),"tls_certs":self.runtime.tls.as_ref().map(|t|t.cert_summaries()),"peer_status":peer_status,"accounting":accounting,"devices":names,"prefs":prefs,"spent":sent,"drive":*self.account.lock().unwrap(),"growth":growth,"prefs_rev":self.prefs_rev()?}),
                )
            }
            _ => {
                let device = field(v, "device")?;
                if device == self.device {
                    return self.on_device(v);
                }
                self.call(self.peers.get(device).context("unknown device")?, v)
            }
        }
    }
}

async fn api(
    State(s): State<Arc<StateData>>,
    axum::extract::ConnectInfo(remote): axum::extract::ConnectInfo<std::net::SocketAddr>,
    verified: Option<axum::Extension<peer_tls::Verified>>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    Json(v): Json<Value>,
) -> Response {
    let peer = uri.path() == "/peer";
    if peer && s.hub.runtime.tls.is_some() {
        let name = if s.hub.coordinator.is_some() {
            "coordinator"
        } else {
            v["agent"].as_str().unwrap_or("")
        };
        if !verified.is_some_and(|cert| cert.0.0 == name) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
    }
    let ip = remote.ip();
    {
        let mut failures = s.failures.lock().unwrap();
        failures.retain(|_, (until, _)| *until > now());
        if failures.get(&ip).is_some_and(|(_, n)| *n >= 12) {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({"error":"Too many failed attempts. Retry in a minute."})),
            )
                .into_response();
        }
    }
    let idle = || {
        s.hub
            .runtime
            .idle
            .load(std::sync::atomic::Ordering::Relaxed)
    };
    let expiry = {
        let mut sessions = s.sessions.lock().unwrap();
        sessions.retain(|_, (end, last)| *end > now() && *last + idle() > now());
        sessions
            .iter_mut()
            .find(|(k, _)| authenticated(&headers, k))
            .map(|(key, (_, last))| {
                if v["op"] == "activity" {
                    *last = now();
                }
                key.clone()
            })
    };
    // A companion can hand its local browser a single-use login. Never put
    // the agent credential, project grant or owner key in the browser URL.
    let approved = if !peer
        && ip.is_loopback()
        && s.hub.runtime.companion
        && v["op"] == "login"
        && headers
            .get(header::HOST)
            .is_some_and(|h| h == s.host.as_str())
        && headers
            .get(header::ORIGIN)
            .is_some_and(|h| h == format!("http://{}", s.host).as_str())
    {
        let mut slot = s.hub.runtime.bridge.dashboard.lock().unwrap();
        if slot.as_ref().is_some_and(|(token, start)| {
            start.elapsed() < Duration::from_secs(30) && authenticated(&headers, token)
        }) {
            *slot = None;
            true
        } else {
            false
        }
    } else {
        false
    };
    let ok = if peer {
        let address = s
            .hub
            .coordinator
            .as_ref()
            .or_else(|| s.hub.peers.get(v["agent"].as_str().unwrap_or("")));
        address.is_some_and(|url| url.starts_with(&format!("http://{}:", remote.ip())))
            && s.hub
                .runtime
                .keys
                .get(v["agent"].as_str().unwrap_or(""))
                .or(s.hub.pair.as_ref())
                .is_some_and(|k| authenticated(&headers, k))
    } else {
        s.hub.coordinator.is_none()
            && (approved || expiry.is_some() || authenticated(&headers, &s.owner))
    };
    if !ok
        || headers
            .get(header::HOST)
            .is_none_or(|h| h != s.host.as_str())
    {
        s.failures
            .lock()
            .unwrap()
            .entry(ip)
            .or_insert((now() + 60, 0))
            .1 += 1;
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"Invalid Drive owner or pairing key"})),
        )
            .into_response();
    }
    if !peer && v["op"] == "login" {
        if expiry.is_some() {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let Ok(raw) = auth::random::<32>() else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        let key = hex::encode(raw);
        let mut sessions = s.sessions.lock().unwrap();

        if sessions.len() >= 32
            && let Some(oldest) = sessions
                .iter()
                .min_by_key(|(_, (_, last))| *last)
                .map(|(k, _)| k.clone())
        {
            // Evict only the least recently used session, not every signed-in tab.
            sessions.remove(&oldest);
        }
        sessions.insert(key.clone(), (now() + 8 * 3600, now()));
        return (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"session":key})),
        )
            .into_response();
    }
    if !peer && v["op"] == "lock" {
        s.sessions
            .lock()
            .unwrap()
            .retain(|k, _| !authenticated(&headers, k));
        return Json(json!({})).into_response();
    }
    if !peer && v["op"] == "kit_download" {
        // Hand the newest local recovery kit to the browser, so it can be saved
        // straight to a USB drive or another disk. The kit is already encrypted.
        let hub = s.hub.clone();
        let name = v["file"].as_str().unwrap_or_default().to_owned();
        return match tokio::task::spawn_blocking(move || hub.kit_file(&name)).await {
            Ok(Ok((name, file, size))) => (
                [
                    (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
                    (
                        header::CONTENT_DISPOSITION,
                        format!("attachment; filename=\"{name}\""),
                    ),
                    (header::CACHE_CONTROL, "no-store".to_owned()),
                    (header::CONTENT_LENGTH, size.to_string()),
                ],
                axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(
                    tokio::fs::File::from_std(file),
                )),
            )
                .into_response(),
            Ok(Err(e)) => Json(json!({"error":e.to_string()})).into_response(),
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
    }
    if !peer && v["op"] == "events" {
        use axum::response::sse::{Event, Sse};
        let mut events = s
            .hub
            .runtime
            .change
            .get_or_init(|| tokio::sync::watch::channel(0).0)
            .subscribe();
        let (tx, rx) =
            tokio::sync::mpsc::channel::<std::result::Result<Event, std::convert::Infallible>>(1);
        tokio::spawn(async move {
            let valid = || {
                expiry.as_ref().is_none_or(|key| {
                    s.sessions
                        .lock()
                        .unwrap()
                        .get(key)
                        .is_some_and(|(end, last)| {
                            *end > now()
                                && *last
                                    + s.hub
                                        .runtime
                                        .idle
                                        .load(std::sync::atomic::Ordering::Relaxed)
                                    > now()
                        })
                })
            };
            while valid() {
                tokio::select! {
                    _=tx.closed()=>break,
                    _=tokio::time::sleep(Duration::from_secs(30))=>{},
                    r=events.changed()=>{if r.is_err(){break} tokio::time::sleep(Duration::from_millis(600)).await;events.borrow_and_update();}
                }
                if !valid() {
                    break;
                }
                if tx.send(Ok(Event::default().data("refresh"))).await.is_err() {
                    break;
                }
            }
        });
        return Sse::new(tokio_stream::wrappers::ReceiverStream::new(rx))
            .keep_alive(Default::default())
            .into_response();
    }
    // A mutating request retried after a lost response replays the first answer.
    let idem = (!peer)
        .then(|| v["idem"].as_str())
        .flatten()
        .filter(|k| !k.is_empty() && k.len() <= 64 && !read_only(v["op"].as_str().unwrap_or("")))
        .map(|k| format!("{}:{k}", v["op"].as_str().unwrap_or("")));
    if let Some(key) = &idem {
        let mut replies = s.hub.runtime.replies.lock().unwrap();
        replies.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(600));
        match replies.get(key) {
            Some((_, Some(done))) => {
                return ([(header::CACHE_CONTROL, "no-store")], Json(done.clone())).into_response();
            }
            Some((_, None)) => {
                return (
                    [(header::CACHE_CONTROL, "no-store")],
                    Json(json!({"error":"Request already in progress"})),
                )
                    .into_response();
            }
            None => {
                if replies.len() >= 1024
                    && let Some(oldest) = replies
                        .iter()
                        .min_by_key(|(_, (at, _))| *at)
                        .map(|(k, _)| k.clone())
                {
                    replies.remove(&oldest);
                }
                replies.insert(key.clone(), (Instant::now(), None));
            }
        }
    }
    let hub = s.hub.clone();
    // Ensure a cancelled/disconnected HTTP request clears its pending idempotency
    // slot immediately instead of wedging the key for 10 minutes.
    struct IdemGuard {
        hub: Arc<Hub>,
        key: Option<String>,
    }
    impl Drop for IdemGuard {
        fn drop(&mut self) {
            if let Some(k) = self.key.take() {
                self.hub.runtime.replies.lock().unwrap().remove(&k);
            }
        }
    }
    let mut idem_guard = IdemGuard {
        hub: hub.clone(),
        key: idem,
    };
    let result = tokio::task::spawn_blocking(move || {
        if peer {
            s.hub
                .peer(&v)
                .map(|r| json!({"result":r,"account":s.hub.identify()}))
        } else {
            s.hub.dashboard(&v)
        }
    })
    .await;
    let body = match result {
        Ok(Ok(v)) => {
            if let Some(key) = idem_guard.key.take() {
                hub.runtime
                    .replies
                    .lock()
                    .unwrap()
                    .insert(key, (Instant::now(), Some(v.clone())));
            }
            v
        }
        failed => {
            // Errors are not remembered: IdemGuard drops and removes the pending key.
            match failed {
                Ok(Err(e)) => json!({"error":e.to_string()}),
                _ => json!({"error":"Operation failed"}),
            }
        }
    };
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}
/// Operations that change nothing and need no idempotency key.
fn read_only(op: &str) -> bool {
    matches!(
        op,
        "status"
            | "tray_summary"
            | "overview"
            | "inventory"
            | "matches"
            | "browse"
            | "preview"
            | "events"
            | "activity"
            | "history"
            | "logs"
            | "space"
            | "receive"
            | "thumb"
            | "thumbnail"
            | "diff"
            | "speed_test"
            | "login"
            | "lock"
            | "manifest"
            | "version"
    ) || op.starts_with("review_")
}
fn bridge_error(error: &anyhow::Error) -> Response {
    let message = error.to_string();
    if message.contains("Not enough restore space") {
        return StatusCode::INSUFFICIENT_STORAGE.into_response();
    }
    if message.contains("OS authorization") {
        return StatusCode::FORBIDDEN.into_response();
    }
    StatusCode::CONFLICT.into_response()
}
async fn bridge(
    State(s): State<Arc<StateData>>,
    axum::extract::Path((channel, op)): axum::extract::Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let Some(secret) = s.hub.runtime.bridge.secret.get() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if headers.contains_key(header::ORIGIN)
        || headers
            .get(header::HOST)
            .is_none_or(|h| h != s.host.as_str())
        || !authenticated(&headers, secret)
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let key = headers
        .get("x-baper-grant")
        .and_then(|x| x.to_str().ok())
        .unwrap_or("")
        .to_owned();
    if op == "dashboard" && s.hub.runtime.companion {
        let result = tokio::task::spawn_blocking(move || -> Result<()> {
            ensure!(s.hub.grant(&channel, &key)?.2, "Pair project first");
            s.hub.step_up("baper_dashboard")?;
            ensure!(s.hub.grant(&channel, &key)?.2, "Grant revoked");
            let token = hex::encode(auth::random::<32>()?);
            *s.hub.runtime.bridge.dashboard.lock().unwrap() = Some((token.clone(), Instant::now()));
            open::that(format!(
                "http://{}/#source={channel}&launch={token}",
                s.host
            ))?;
            Ok(())
        })
        .await;
        return match result {
            Ok(Ok(())) => Json(json!({"opened":true})).into_response(),
            _ => StatusCode::FORBIDDEN.into_response(),
        };
    }
    let changes = s
        .hub
        .runtime
        .change
        .get_or_init(|| tokio::sync::watch::channel(0).0);
    let mut events = changes.subscribe();
    if op == "events" && body["cursor"].as_u64() == Some(*events.borrow_and_update()) {
        let _ = tokio::time::timeout(Duration::from_secs(4), events.changed()).await;
    }
    let cursor = *events.borrow_and_update();
    if op == "part" {
        // The permit travels with the response body, so the limit covers the
        // whole transfer and not only preparing the file.
        let Ok(slot) = s
            .hub
            .runtime
            .bridge
            .downloads
            .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(4)))
            .clone()
            .try_acquire_owned()
        else {
            return StatusCode::TOO_MANY_REQUESTS.into_response();
        };
        let result = tokio::task::spawn_blocking(move || -> Result<_> {
            use std::io::Seek;
            let mut file = tempfile::tempfile_in(&s.hub.dir)?;
            let size = s.hub.recovery_part(&channel, &key, &body, &mut file)?;
            file.rewind()?;
            Ok((file, size))
        })
        .await;
        return match result {
            Ok(Ok((file, size))) => (
                [
                    (header::CACHE_CONTROL, "no-store".to_owned()),
                    (header::CONTENT_LENGTH, size.to_string()),
                ],
                axum::body::Body::from_stream({
                    use tokio_stream::StreamExt;
                    tokio_util::io::ReaderStream::new(tokio::fs::File::from_std(file)).map(
                        move |chunk| {
                            let _held = &slot;
                            chunk
                        },
                    )
                }),
            )
                .into_response(),
            Ok(Err(e)) => bridge_error(&e),
            _ => StatusCode::CONFLICT.into_response(),
        };
    }
    let result =
        tokio::task::spawn_blocking(move || s.hub.project_api(&channel, &op, &key, &body)).await;
    match result {
        Ok(Ok(mut v)) => {
            v["cursor"] = json!(cursor);
            ([(header::CACHE_CONTROL, "no-store")], Json(v)).into_response()
        }
        Ok(Err(e)) => bridge_error(&e),
        _ => StatusCode::CONFLICT.into_response(),
    }
}

async fn health(State(s): State<Arc<StateData>>, headers: HeaderMap) -> Response {
    use sha2::{Digest, Sha256};
    let Some(secret) = s.hub.runtime.bridge.secret.get() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if headers.contains_key(header::ORIGIN)
        || headers
            .get(header::HOST)
            .is_none_or(|h| h != s.host.as_str())
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"version":1,"bridge":2,"release":env!("CARGO_PKG_VERSION"),"instance":hex::encode(Sha256::digest(secret.as_bytes()))})),
    )
        .into_response()
}

pub async fn serve(listener: std::net::TcpListener, owner: String, hub: Arc<Hub>) -> Result<()> {
    serve_routes(listener, owner, hub, false).await
}
pub(super) async fn serve_routes(
    listener: std::net::TcpListener,
    owner: String,
    hub: Arc<Hub>,
    peer_only: bool,
) -> Result<()> {
    let host = listener.local_addr()?.to_string();
    let mut router = Router::new().route("/peer", post(api));
    if !peer_only && hub.coordinator.is_none() {
        if listener.local_addr()?.ip().is_loopback()
            && !hub.runtime.read_only
            && !hub
                .dir
                .canonicalize()?
                .starts_with(hub.root.canonicalize()?)
        {
            hub.publish_bridge(listener.local_addr()?.port())?;
            router = router
                .route("/api/v1/health", get(health))
                .route("/api/v1/projects/{channel}/{op}", post(bridge));
        }
        router=router.route("/",get(async||([(header::CONTENT_SECURITY_POLICY,"default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"),(header::CACHE_CONTROL,"no-store")],Html(include_str!("../../web/drive/index.html")))))
        .route("/sound.js",get(async|h: HeaderMap|crate::server::web::asset(&h,"text/javascript",include_str!("../../web/drive/sound.js"))))
        .route("/drive.js",get(async|h: HeaderMap|crate::server::web::asset(&h,"text/javascript",include_str!("../../web/drive/drive.js"))))
        .route("/workspace.js",get(async|h: HeaderMap|crate::server::web::asset(&h,"text/javascript",include_str!("../../web/drive/workspace.js"))))
        .route("/lang.js",get(async|h: HeaderMap|crate::server::web::asset(&h,"text/javascript",include_str!("../../web/drive/lang.js"))))
        .route("/lang-drive.js",get(async|h: HeaderMap|crate::server::web::asset(&h,"text/javascript",include_str!("../../web/drive/lang-drive.js"))))
        .route("/storage.js",get(async|h: HeaderMap|crate::server::web::asset(&h,"text/javascript",include_str!("../../web/drive/storage.js"))))
        .route("/tokens.css",get(async|h: HeaderMap|crate::server::web::asset(&h,"text/css",include_str!("../../web/drive/tokens.css"))))
        .route("/components.css",get(async|h: HeaderMap|crate::server::web::asset(&h,"text/css",include_str!("../../web/drive/components.css"))))
        .route("/drive.css",get(async|h: HeaderMap|crate::server::web::asset(&h,"text/css",include_str!("../../web/drive/drive.css"))))
        .route("/workspace.css",get(async|h: HeaderMap|crate::server::web::asset(&h,"text/css",include_str!("../../web/drive/workspace.css"))))
        .route("/api",post(api));
    }
    let routes = router
        .layer(crate::server::web::compression())
        .with_state(Arc::new(StateData {
            hub: hub.clone(),
            owner: zeroize::Zeroizing::new(owner),
            host,
            failures: Mutex::default(),
            sessions: Mutex::default(),
        }));
    let socket = tokio::net::TcpListener::from_std(listener)?;
    if hub.runtime.tls.is_some() && (peer_only || hub.coordinator.is_some()) {
        return peer_tls::serve(socket, hub, routes).await;
    }
    // Bounded plain HTTP: at most 128 connections, and a client must send its
    // request headers within 30 seconds or the connection is closed.
    let slots = Arc::new(tokio::sync::Semaphore::new(128));
    let mut backoff = Duration::from_millis(50);
    let mut logged = None::<Instant>;
    loop {
        // A client that resets before it is accepted, or a full descriptor table,
        // must not stop the agent: wait briefly and keep accepting.
        let (tcp, addr) = match socket.accept().await {
            Ok(accepted) => {
                backoff = Duration::from_millis(50);
                accepted
            }
            Err(e) => {
                // Logged at most once a minute; the wait doubles up to a second
                // while accepting keeps failing (as with no free descriptors).
                if logged.is_none_or(|at| at.elapsed() > Duration::from_secs(60)) {
                    eprintln!("Dashboard accept failed: {e}");
                    logged = Some(Instant::now());
                }
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(1));
                continue;
            }
        };
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            drop(tcp);
            continue;
        };
        let service = routes
            .clone()
            .layer(axum::Extension(axum::extract::ConnectInfo::<
                std::net::SocketAddr,
            >(addr)));
        tokio::spawn(async move {
            let _permit = permit;
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(hyper_util::rt::TokioTimer::new())
                .header_read_timeout(Duration::from_secs(30))
                .serve_connection(
                    hyper_util::rt::TokioIo::new(tcp),
                    hyper_util::service::TowerToHyperService::new(service),
                )
                .await;
        });
    }
}
