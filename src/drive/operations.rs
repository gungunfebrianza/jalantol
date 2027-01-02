use super::{transfer::Job, *};
use std::sync::atomic::{AtomicBool, Ordering};

struct FlagGuard<'a>(&'a AtomicBool);
impl Drop for FlagGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Hub {
    pub fn insights(&self) -> Result<Value> {
        let scrub = self
            .config("scrub_report")?
            .and_then(|s| serde_json::from_str::<Value>(&s).ok());
        let limits = self.limits(&self.prefs()?);
        let damage = {
            let db = self.reader()?;
            reliability::damage(&db)?
        };
        let status = match damage {
            Some(detail) => reliability::damage_notice(&detail, &self.device),
            None => self.config("health")?.unwrap_or_default(),
        };
        let source = self.config("last_source")?.unwrap_or_default();
        let audit = self.config("audit_report")?;
        let checked = self.config("last_check")?;
        let audited = self.config("audit_at")?;
        let flushed = self.try_flush_log();
        let db = self.reader()?;
        let mut stmt = db.prepare("SELECT at,op,detail FROM events ORDER BY id DESC LIMIT 100")?;
        let mut events=stmt.query_map([],|r|Ok(json!({"at":r.get::<_,i64>(0)?,"op":r.get::<_,String>(1)?,"detail":r.get::<_,String>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        if !flushed {
            let pending = self.runtime.pending_log.lock().unwrap().clone();
            if !pending.is_empty() {
                let mut merged: Vec<Value> = pending
                    .into_iter()
                    .rev()
                    .map(|(at, op, detail)| json!({"at":at,"op":op,"detail":detail}))
                    .collect();
                merged.extend(events);
                merged.truncate(100);
                events = merged;
            }
        }
        let mut stmt=db.prepare("SELECT id,at,source,dest,coalesce(files,(SELECT count(*) FROM members WHERE snap=ready_snapshots.id)),coalesce(excluded,0) FROM ready_snapshots LEFT JOIN snap_summary ON snap=id ORDER BY id DESC LIMIT 40")?;
        let snaps=stmt.query_map([],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"at":r.get::<_,i64>(1)?,"source":r.get::<_,String>(2)?,"dest":r.get::<_,String>(3)?,"files":r.get::<_,u64>(4)?,"excluded":r.get::<_,u64>(5)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let verified: u64 =
            db.query_row("SELECT coalesce(sum(n),0) FROM totals", [], |r| r.get(0))?;
        let invalid: u64 = db.query_row("SELECT count(*) FROM invalid", [], |r| r.get(0))?;
        let count = |reason: &str| -> rusqlite::Result<u64> {
            db.query_row(
                "SELECT count(*) FROM invalid WHERE reason=?",
                [reason],
                |r| r.get(0),
            )
        };
        let (trashed, deleted) = (count(catalog::TRASHED)?, count(catalog::DELETED)?);
        let remaining: u64 =
            db.query_row("SELECT remaining FROM backlog WHERE id=1", [], |r| r.get(0))?;
        let latest: i64 = db.query_row(
            "SELECT coalesce(max(finished),0) FROM jobs WHERE state IN ('done','restoring')",
            [],
            |r| r.get(0),
        )?;
        Ok(
            json!({"verified":verified.saturating_sub(invalid),"scrub":scrub,"limits":limits,"source":source,"health":status,"events":events,"snapshots":snaps,"invalid":invalid,"remaining":remaining,"latest":latest,"audit":audit,"auditAt":audited,"checked":checked,"available":fs2::available_space(&self.restore).ok(),"scanned":self.runtime.scan_count.load(Ordering::Relaxed),"readonly":self.runtime.read_only,"platform":std::env::consts::OS,"congested":self.runtime.congestion.load(Ordering::Relaxed)>now(),"held":self.holds()?,"trashed":trashed,"deleted":deleted}),
        )
    }
    pub fn accounting(&self) -> Result<Value> {
        let db = self.reader()?;
        let (ack,retry,pending):(u64,u64,u64)=db.query_row("SELECT coalesce(sum(ack),0),coalesce(sum(retry),0),coalesce(sum(pending),0) FROM ledger WHERE day=?",[day()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        let mut stmt = db.prepare("SELECT day,used FROM quota ORDER BY day DESC LIMIT 30")?;
        let samples = stmt
            .query_map([], |r| {
                Ok(json!([r.get::<_, String>(0)?, r.get::<_, u64>(1)?]))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(json!({"ack":ack,"retry":retry,"pending":pending,"samples":samples}))
    }
    pub fn extras(self: &Arc<Self>, v: &Value) -> Result<Value> {
        let id = v["id"].as_i64().unwrap_or(-1);
        match v["op"].as_str().unwrap_or_default() {
            "scrub" => {
                ensure!(
                    !self.runtime.scrub_active.swap(true, Ordering::AcqRel),
                    "A scrub check is already running"
                );
                let h = self.clone();
                let count = match h.prefs() {
                    Ok(p) => p.scrub_files.max(1),
                    Err(e) => {
                        self.runtime.scrub_active.store(false, Ordering::Release);
                        return Err(e);
                    }
                };
                std::thread::spawn(move || {
                    let _reset = FlagGuard(&h.runtime.scrub_active);
                    if let Err(e) = h.scrub(count) {
                        h.log("scrub failed", &e.to_string())
                    }
                });
            }
            "audit" | "reconnect" => {
                let audit = v["op"] == "audit";
                let flag = if audit {
                    &self.runtime.audit_active
                } else {
                    &self.runtime.reconnect_active
                };
                ensure!(
                    !flag.swap(true, Ordering::AcqRel),
                    if audit {
                        "A Drive audit is already running"
                    } else {
                        "A Drive reconnect is already running"
                    }
                );
                let h = self.clone();
                std::thread::spawn(move || {
                    let _reset = FlagGuard(if audit {
                        &h.runtime.audit_active
                    } else {
                        &h.runtime.reconnect_active
                    });
                    let result = if audit {
                        h.audit()
                    } else {
                        h.google
                            .reconnect(h.dir.parent().unwrap_or(&h.dir), &h.vault, &h.identify())
                            .and_then(|_| h.reconcile())
                    };
                    if let Err(e) = result {
                        let _ = h.set("health", &e.to_string());
                        h.log("check failed", &e.to_string());
                    } else if !audit {
                        h.log("reconnected", "Drive account verified");
                    }
                });
            }
            "diff" => return self.diff(id, v["other"].as_i64().context("missing snapshot")?),
            "kit" => {
                let base = self.dir.parent().context("Missing data folder")?;
                let key = auth::key_or_stored(base, "JALANTOL_RECOVERY_KEY", || {
                    Ok(self.vault.clone())
                })?
                .context("Set JALANTOL_RECOVERY_KEY on the source and restart the agent, or run jalantol drive keys set recovery there")?;
                let file = self.kit(&key)?;
                if self.prefs()?.autokit {
                    // The copy on Drive follows; the kit on disk is ready now.
                    self.kit_in_background(Hub::auto_kit);
                }
                return Ok(json!({"file":file.file_name().unwrap().to_string_lossy(),
                    "path":crate::server::shown(&file)}));
            }
            "prove" => {
                // On-demand health canary: a real restore of one small file.
                let id = self
                    .canary_job()?
                    .context("No verified file to restore yet")?;
                self.restore_job(id, false, true)?;
            }
            "retry_all" => {
                self.db().execute("UPDATE jobs SET state='queued',error='',hold=0,next=0,data=json_set(data,'$.retries',0) WHERE state='review'",[])?;
                self.wake_workers();
            }
            "open" => {
                let j = self.version(id)?;
                let f = crate::files::resolve(&self.root, &j.path)?;
                let folder = f.parent().context("missing source folder")?;
                ensure!(folder.is_dir(), "folder no longer exists");
                open::that(folder)?;
            }
            "thumb" => {
                use base64::Engine;
                let j = self.version(id)?;
                let kind = match j
                    .path
                    .rsplit('.')
                    .next()
                    .unwrap_or_default()
                    .to_lowercase()
                    .as_str()
                {
                    "jpg" | "jpeg" => "jpeg",
                    "png" => "png",
                    "webp" => "webp",
                    _ => bail!("unsupported image"),
                };
                ensure!(j.size <= 512 * 1024, "image too large");
                use sha2::Digest;
                use std::io::Read;
                let mut bytes = vec![];
                scan::open_checked(&self.root, &j.path)?
                    .take(j.size + 1)
                    .read_to_end(&mut bytes)?;
                ensure!(
                    hex::encode(sha2::Sha256::digest(&bytes)) == j.hash,
                    "source has changed"
                );
                return Ok(
                    json!({"src":format!("data:image/{kind};base64,{}",base64::engine::general_purpose::STANDARD.encode(bytes))}),
                );
            }
            "new_version" => {
                let mut j = self.version(id)?;
                let f = scan::open_checked(&self.root, &j.path)?;
                let m = f.metadata()?;
                let mut hash = <sha2::Sha256 as sha2::Digest>::new();
                transfer::hash_reader(&mut &f, &mut hash)?;
                j.hash = hex::encode(sha2::Digest::finalize(hash));
                j.size = m.len();
                j.modified = queue::modified(&m);
                ensure!(
                    j.total() <= 5_000_000_000_000 && queue::modified(&f.metadata()?) == j.modified,
                    "source too large or changing"
                );
                j.remote.clear();
                j.original_name = None;
                j.marker.clear();
                j.parent.clear();
                j.checksum.clear();
                j.retries = 0;
                j.done = 0;
                j.created = now();
                ensure!(!self.busy(&j.path, &j.dest)?, "already queued");
                self.db().execute(
                    "INSERT INTO jobs(data,state) VALUES (?,'queued')",
                    [serde_json::to_string(&j)?],
                )?;
                self.wake_workers();
            }
            "manifest" => return self.snapshot_manifest(id, v["after"].as_i64().unwrap_or(0)),
            "version" => return Ok(json!(self.version(id)?)),
            "receive" => {
                let job: Job = serde_json::from_value(v["job"].clone())?;
                let run = v["run"].as_str().context("missing restore id")?;
                ensure!(
                    google::valid_id(run) && run.starts_with("restore-"),
                    "invalid restore id"
                );
                let _g = self.runtime.restore.write().unwrap();
                self.materialize(&job, &format!("{run}/{}", job.path))?;
            }
            "space" => catalog::space(&self.restore, v["size"].as_u64().context("missing size")?)?,
            _ => bail!("unknown operation"),
        }
        self.changed();
        Ok(json!({}))
    }
    pub fn dispatch(self: &Arc<Self>, device: &str, mut v: Value) -> Result<Value> {
        v["device"] = json!(device);
        if device == self.device {
            return self.on_device(&v);
        }
        self.call(self.peers.get(device).context("unknown device")?, &v)
    }
    pub fn recover_group(
        self: &Arc<Self>,
        source: String,
        target: String,
        id: i64,
        folder: bool,
    ) -> Result<Value> {
        let h = self.clone();
        ensure!(
            !self.runtime.recover_active.swap(true, Ordering::AcqRel),
            "Another group restore is already running"
        );
        let prep = (|| -> Result<_> {
            let run = transfer::run_name(if folder { "snapshot" } else { "file" }, id)?;
            let first = if folder {
                self.dispatch(&source, json!({"op":"manifest","id":id}))?
            } else {
                let j = self.dispatch(&source, json!({"op":"version","id":id}))?;
                json!({"count":1,"total":j["size"],"jobs":[{"id":id,"job":j}]})
            };
            self.dispatch(&target, json!({"op":"space","size":first["total"]}))?;
            Ok((run, first))
        })();
        let (run, first) = match prep {
            Ok(v) => v,
            Err(e) => {
                self.runtime.recover_active.store(false, Ordering::Release);
                return Err(e);
            }
        };
        let shown = first["jobs"][0]["job"]["path"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let directory = run.clone();
        std::thread::spawn(move || {
            let _reset = FlagGuard(&h.runtime.recover_active);
            let mut complete = 0;
            let result = (|| -> Result<()> {
                let count = first["count"].as_u64().context("missing count")?;
                let mut page = first;
                let mut after = 0;
                while complete < count {
                    let items = page["jobs"]
                        .as_array()
                        .filter(|a| !a.is_empty())
                        .context("incomplete snapshot")?;
                    for item in items {
                        after = item["id"].as_i64().context("missing id")?;
                        h.dispatch(
                            &target,
                            json!({"op":"receive","job":item["job"],"run":directory}),
                        )?;
                        complete += 1;
                    }
                    if complete < count {
                        page =
                            h.dispatch(&source, json!({"op":"manifest","id":id,"after":after}))?;
                    }
                }
                Ok(())
            })();
            let summary = match &result {
                Ok(()) => format!("Restored {complete} files to {target} / {directory}"),
                Err(e) => format!("Restore stopped after {complete} files · {e}"),
            };
            // Every file was downloaded, decrypted and checked: that proves this
            // device's backups restore. Only the device that owns the catalog
            // records it, as it does for its own test restores.
            if result.is_ok() && source == h.device {
                let what = if folder {
                    format!(
                        "snapshot {id} · {complete} file{}",
                        if complete == 1 { "" } else { "s" }
                    )
                } else {
                    shown.clone()
                };
                let proof = json!({"at":now(),"ok":true,"path":what,"test":false,"detail":summary});
                let _ = h.set("proven", &proof.to_string());
            }
            h.log("restore", &summary);
        });
        Ok(json!({"run":run}))
    }
}
