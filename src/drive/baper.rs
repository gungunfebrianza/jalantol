//! Local, per-agent completion evidence for a dedicated Baper watch.
//! Export only opaque object identifiers and their input digests. No Drive credentials.
use super::*;

pub(super) fn channel(name: &str) -> bool {
    let mut fields = name.split('-');
    fields.next() == Some("Baper")
        && [24, 16].into_iter().all(|n| {
            fields
                .next()
                .is_some_and(|s| s.len() == n && s.bytes().all(|c| c.is_ascii_hexdigit()))
        })
        && fields.next().is_none()
}

impl Hub {
    pub(super) fn baper_receipts(&self) -> Result<()> {
        let watches = self.db().prepare(
            "SELECT source,MAX(s.id) FROM snapshots s WHERE source GLOB 'Baper-*'
             AND EXISTS (SELECT 1 FROM schedules w WHERE w.source=s.source AND w.dest=s.dest AND w.rule='watch')
             GROUP BY source"
        )?.query_map([], |row| Ok((row.get::<_,String>(0)?,row.get::<_,i64>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (source, snap) in watches {
            if !channel(&source) {
                continue;
            }
            let prefix = format!("{source}/");
            let mut files = BTreeMap::new();
            let mut finished = 0i64;
            let mut complete = true;
            {
                let db = self.db();
                // Only transient errors exhausted by the ordinary retry loop may restart.
                // Respect explicit holds, cancellations and integrity failures.
                db.execute(&format!("UPDATE jobs SET state='queued',next=0,error='',data=json_set(data,'$.retries',0)
                    WHERE state='review' AND hold=0 AND {} AND next<=?
                    AND json_extract(data,'$.path') GLOB ? AND json_extract(data,'$.dest')=(SELECT dest FROM snapshots WHERE id=?)", queue::GAVE_UP),
                    params![now()-3600, format!("{prefix}*"), snap])?;
                if !db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM ready_snapshots WHERE id=?)",
                    [snap],
                    |r| r.get::<_, bool>(0),
                )? {
                    complete = false;
                }
                let mut q = db.prepare(
                    "SELECT json_extract(data,'$.path'),json_extract(data,'$.hash'),finished,
                    state IN ('done','restoring') AND length(json_extract(data,'$.checksum'))=64
                    AND NOT EXISTS (SELECT 1 FROM invalid WHERE job=j.id)
                    FROM members m JOIN jobs j ON j.id=m.job WHERE m.snap=? AND ?",
                )?;
                let mut rows = q.query(params![snap, complete])?;
                while let Some(row) = rows.next()? {
                    if !row.get::<_, bool>(3)? {
                        complete = false;
                        break;
                    }
                    let path: String = row.get(0)?;
                    let rel = path
                        .strip_prefix(&prefix)
                        .context("unexpected Baper folder")?;
                    if rel.ends_with(".bapsnap")
                        || (rel.starts_with("objects/") && rel.ends_with(".bin"))
                    {
                        files.insert(rel.to_owned(), row.get::<_, String>(1)?);
                        finished = finished.max(row.get(2)?);
                    }
                }
            }
            if !complete {
                files.clear();
                finished = 0;
            }
            let dir = self.dir.join("baper");
            fs::create_dir_all(&dir)?;
            let out = dir.join(format!("{source}.json"));
            let mut receipt = json!({"version":1,"channel":source,"snap":snap,
                "checked":now(),"finished":finished,"files":files});
            // Rewrite only when the evidence changed, or as a ten-minute heartbeat.
            // An unchanged receipt also does not wake every dashboard.
            let previous = fs::read(&out)
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
            let same = previous.as_ref().is_some_and(|p| {
                let mut p = p.clone();
                p["checked"] = receipt["checked"].clone();
                p == receipt
            });
            let fresh = previous
                .as_ref()
                .and_then(|p| p["checked"].as_i64())
                .is_some_and(|t| now() - t < 600);
            if same && fresh {
                continue;
            }
            if same {
                receipt["checked"] = json!(now());
            }
            let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
            serde_json::to_writer(&mut temp, &receipt)?;
            temp.flush()?;
            catalog::persist_durable(temp, &out)?;
            if !same {
                self.changed();
            }
        }
        Ok(())
    }
}
