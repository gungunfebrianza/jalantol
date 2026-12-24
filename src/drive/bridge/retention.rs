//! Baper authenticates encrypted manifests. We bind the submitted decision to
//! the entire watch inventory and only retire matching, complete memberships.
use super::*;
use std::collections::BTreeSet;

pub(super) struct Approval {
    token: String,
    channel: String,
    dest: String,
    when: Instant,
    request: Value,
    plan: Value,
}

fn inventory(db: &Connection, channel: &str, dest: &str, request: &Value) -> Result<Value> {
    let snap:i64=db.query_row("SELECT id FROM ready_snapshots WHERE id=(SELECT max(id) FROM snapshots WHERE source=? AND dest=?)",params![channel,dest],|r|r.get(0))?;
    let remove: BTreeSet<String> = serde_json::from_value(request["remove"].clone())?;
    let mut q=db.prepare("SELECT j.id,json_extract(data,'$.path'),json_extract(data,'$.hash'),json_extract(data,'$.done'),state FROM members m JOIN jobs j ON j.id=m.job WHERE m.snap=? ORDER BY json_extract(data,'$.path')")?;
    let mut rows = q.query([snap])?;
    let prefix = format!("{channel}/");
    let mut hash = Sha256::new();
    let mut retained = Vec::new();
    let mut discard = BTreeSet::new();
    let mut manifests = 0;
    let mut bytes = 0u64;
    let mut newest = None;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let path: String = row.get(1)?;
        let digest: String = row.get(2)?;
        let rel = path
            .strip_prefix(&prefix)
            .context("Invalid watch membership")?;
        ensure!(manifest(rel) || block(rel), "Unexpected project file");
        ensure!(row.get::<_, String>(4)? == "done", "Recovery in progress");
        hash.update(format!("{rel}\0{digest}\n"));
        bytes += row.get::<_, u64>(3)?;
        if manifest(rel) {
            newest = Some(rel.to_owned());
        }
        if remove.contains(rel) {
            discard.insert(id);
        } else {
            retained.push(id);
            manifests += usize::from(manifest(rel));
        }
    }
    ensure!(
        hex::encode(hash.finalize()) == request["inventory"]
            && discard.len() == remove.len()
            && manifests > 0
            && newest.is_some_and(|n| !remove.contains(&n)),
        "Project inventory changed"
    );
    // Only supersede snapshots that are subsets of the reviewed current snapshot.
    // Unknown historical entries (even other versions of the same path) stay pinned.
    let mut snapshots = BTreeSet::new();
    let mut versions = Vec::new();
    let mut reclaim = 0u64;
    if !discard.is_empty() {
        let mut q=db.prepare("SELECT s.id FROM ready_snapshots s WHERE source=? AND dest=? AND NOT EXISTS(SELECT job FROM members WHERE snap=s.id EXCEPT SELECT job FROM members WHERE snap=?)")?;
        snapshots = q
            .query_map(params![channel, dest, snap], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<_>>()?;
        ensure!(snapshots.contains(&snap), "Watch changed");
        let mut refs = db.prepare("SELECT snap FROM members WHERE job=?")?;
        let mut eligible=db.prepare("SELECT json_extract(data,'$.done') FROM jobs WHERE id=? AND state='done'
        AND id NOT IN (SELECT job FROM archived) AND id NOT IN (SELECT replacement FROM repairs)
        AND id NOT IN(SELECT job FROM invalid) AND json_extract(data,'$.remote') NOT IN (SELECT remote FROM pinned)
        AND (json_extract(data,'$.original_name') IS NOT NULL OR json_extract(data,'$.remote') IN (SELECT remote FROM managed))")?;
        for id in discard {
            let mut rows = refs.query([id])?;
            let mut held = false;
            while let Some(row) = rows.next()? {
                if !snapshots.contains(&row.get::<_, i64>(0)?) {
                    held = true;
                    break;
                }
            }
            if !held
                && let Some(n) = eligible
                    .query_row([id], |r| r.get::<_, u64>(0))
                    .optional()?
            {
                versions.push(json!({"id":id}));
                reclaim += n;
            }
        }
    }
    let summary = json!({"snapshot":snap,"bytes":bytes,"versions":versions.len(),"eligible":reclaim,"superseded":snapshots.len(),"retained":manifests});
    Ok(
        json!({"summary":summary,"members":retained,"snapshots":snapshots.into_iter().map(|id|json!({"id":id})).collect::<Vec<_>>(),"versions":versions}),
    )
}

impl Hub {
    pub(super) fn baper_storage(
        &self,
        channel: &str,
        dest: &str,
        op: &str,
        body: &Value,
    ) -> Result<Value> {
        let apply = op == "apply_storage";
        if apply {
            self.require_integrity()?;
        }
        let review = if apply {
            let r = self
                .runtime
                .bridge
                .approval
                .lock()
                .unwrap()
                .take()
                .context("Review storage first")?;
            ensure!(
                r.channel == channel
                    && r.dest == dest
                    && r.token == body["token"]
                    && r.when.elapsed() < Duration::from_secs(300),
                "Review expired"
            );
            self.step_up("baper_cleanup")?;
            Some(r)
        } else {
            None
        };
        let _maintenance = self
            .runtime
            .maintenance
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Maintenance active"))?;
        let _scan = self
            .scanning
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Scan active"))?;
        let _restore = self
            .runtime
            .restore
            .try_write()
            .map_err(|_| anyhow::anyhow!("Restore active"))?;
        let sessions = self.runtime.bridge.recovery.lock().unwrap();
        ensure!(
            !sessions
                .values()
                .any(|s| s.channel == channel && s.created.elapsed() < Duration::from_secs(900)),
            "Recovery active"
        );
        let mut db = self.db();
        let tx = db.transaction()?;
        let request = review.as_ref().map_or(body, |r| &r.request);
        let plan = inventory(&tx, channel, dest, request)?;
        if let Some(r) = review {
            ensure!(
                r.plan == plan
                    && r.when.elapsed() < Duration::from_secs(300)
                    && self.preview.lock().unwrap().is_none(),
                "Review again"
            );
            ensure!(tx.query_row("SELECT EXISTS(SELECT 1 FROM schedules WHERE source=? AND dest=? AND rule='watch')",params![channel,dest],|r|r.get::<_,bool>(0))?,"Watch changed");
            tx.execute(
                "INSERT INTO snapshots(at,source,dest) VALUES(?,?,?)",
                params![now(), channel, dest],
            )?;
            let snap = tx.last_insert_rowid();
            let keep = plan["members"].as_array().context("Invalid inventory")?;
            members::stage_begin(&tx)?;
            for id in keep {
                members::stage(&tx, id.as_i64().context("Invalid member")?)?;
            }
            members::seal(&tx, snap, None)?;
            tx.execute(
                "INSERT INTO snap_summary VALUES(?,?,0)",
                params![snap, keep.len()],
            )?;
            Self::prune(&tx, &plan)?;
            tx.execute(
                "UPDATE schedules SET next=? WHERE source=? AND dest=?",
                params![now() + 60, channel, dest],
            )?;
            if body["journal"] == true {
                let n=tx.execute("INSERT INTO baper_gate(source,dest,cleanup) VALUES(?,?,?) ON CONFLICT(source) DO UPDATE SET cleanup=excluded.cleanup WHERE cleanup=''",params![channel,dest,r.token])?;
                ensure!(n == 1, "Resolve the previous cleanup first");
            }
            tx.commit()?;
            drop(db);
            self.log("Baper retention", channel);
            return Ok(json!({"committed":true}));
        }
        tx.commit()?;
        let token = hex::encode(auth::random::<24>()?);
        let result = json!({"summary":plan["summary"],"token":token});
        if plan["snapshots"].as_array().is_some_and(|a| !a.is_empty()) {
            *self.runtime.bridge.approval.lock().unwrap() = Some(Approval {
                token,
                channel: channel.into(),
                dest: dest.into(),
                when: Instant::now(),
                request: body.clone(),
                plan,
            });
        }
        Ok(result)
    }
}
