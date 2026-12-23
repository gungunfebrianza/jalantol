use super::{google::Ack, *};
use crate::files;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};

pub const CHUNK: u64 = 8 * 1024 * 1024;
const OVERHEAD: u64 = 40;

// Offline recovery uses the original Drive ID and the authenticated frame sizes.
pub fn recover(
    id: &str,
    input: &std::path::Path,
    output: &std::path::Path,
    key: &[u8; 32],
) -> Result<()> {
    ensure!(google::valid_id(id), "expected a Drive file ID");
    let mut file = fs::File::open(input)?;
    let n = file.metadata()?.len();
    let frames = n.div_ceil(CHUNK);
    ensure!(
        n >= OVERHEAD && (n.is_multiple_of(CHUNK) || n % CHUNK >= OVERHEAD),
        "invalid encrypted file size"
    );
    let size = n - frames * OVERHEAD;
    let mut tmp = files::stage(output)?;
    for i in 0..frames {
        let mut data = vec![0; (n - i * CHUNK).min(CHUNK) as usize];
        file.read_exact(&mut data)?;
        tmp.write_all(&auth::unseal(
            key,
            &data,
            &format!("jalantol-v1/{id}/{i}/{size}"),
        )?)?;
    }
    files::commit(tmp, output, None)
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Job {
    pub path: String,
    pub dest: String,
    pub size: u64,
    pub hash: String,
    pub encrypted: bool,
    pub fingerprint: String,
    pub remote: String,
    pub parent: String,
    pub session: String,
    pub done: u64,
    pub checksum: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reservation: Option<(String, u64, u64)>,
    pub retries: u32,
    pub modified: u64,
    pub created: i64,
}
pub fn fingerprint(key: &[u8; 32]) -> String {
    hex::encode(Sha256::digest(key))[..24].into()
}
impl Job {
    fn payload(&self) -> u64 {
        if self.encrypted {
            CHUNK - OVERHEAD
        } else {
            CHUNK
        }
    }
    pub fn total(&self) -> u64 {
        if self.encrypted {
            self.size + self.size.div_ceil(self.payload()).max(1) * OVERHEAD
        } else {
            self.size
        }
    }
    fn aad(&self, i: u64) -> String {
        format!("jalantol-v1/{}/{i}/{}", self.remote, self.size)
    }
    fn secret<'a>(&self, h: &'a Hub) -> Result<&'a [u8; 32]> {
        let key = h.backup.as_ref().context("backup key missing")?;
        ensure!(fingerprint(key) == self.fingerprint, "backup key changed");
        Ok(key)
    }
    fn matches(&self, m: &Value) -> bool {
        m["id"] == self.remote
            && m["trashed"] != true
            && m["size"].as_str().and_then(|s| s.parse::<u64>().ok()) == Some(self.total())
    }
    pub fn same(&self, m: &Value) -> bool {
        let filename = self
            .original_name
            .as_deref()
            .unwrap_or_else(|| self.path.rsplit('/').next().unwrap_or_default());
        let name = if self.encrypted {
            format!("{filename}.jtenc")
        } else {
            filename.to_owned()
        };
        self.matches(m)
            && m["name"].as_str().is_none_or(|n| n == name)
            && m["parents"]
                .as_array()
                .is_some_and(|a| a.contains(&Value::String(self.parent.clone())))
            && (!self.checksum.is_empty() && m["sha256Checksum"] == self.checksum)
    }
    fn frame_path(&self, h: &Hub, i: u64) -> PathBuf {
        h.dir.join(format!("{}-{i}.part", self.remote))
    }
    pub fn discard_parts(&self, h: &Hub) {
        if self.encrypted && google::valid_id(&self.remote) {
            let base = self.done / CHUNK;
            for i in base.saturating_sub(8)..=base + 8 {
                let _ = fs::remove_file(self.frame_path(h, i));
            }
        }
    }
    fn frame(
        &self,
        h: &Hub,
        file: &mut fs::File,
        i: u64,
        digest: Option<&mut Sha256>,
    ) -> Result<Vec<u8>> {
        let offset = i * self.payload();
        let len = (self.size - offset).min(self.payload()) as usize;
        file.seek(SeekFrom::Start(offset))?;
        let mut plain = vec![0; len];
        file.read_exact(&mut plain)?;
        if let Some(d) = digest {
            d.update(&plain);
        }
        if !self.encrypted {
            return Ok(plain);
        }
        let key = self.secret(h)?;
        let path = self.frame_path(h, i);
        let aad = self.aad(i);
        // Keep the exact ciphertext until Drive acknowledges this entire frame.
        if path.exists() {
            let stored = fs::read(path)?;
            ensure!(
                auth::unseal(key, &stored, &aad)? == plain,
                "source changed during a resumed frame"
            );
            return Ok(stored);
        }
        let wire = auth::seal(key, &plain, &aad)?;
        let _space = h.runtime.frame_lock.lock().unwrap();
        ensure!(
            h.temp_usage()? + wire.len() as u64 <= h.prefs()?.temp_mb * 1024 * 1024,
            "hold: Temporary storage limit"
        );
        let mut tmp = files::stage(&path)?;
        tmp.write_all(&wire)?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(path)?;
        Ok(wire)
    }
    pub fn read_back(&self, h: &Hub, output: impl Write) -> Result<String> {
        self.download(&h.google, h.backup.as_ref(), output)
    }
    pub fn download(
        &self,
        google: &google::Google,
        backup: Option<&[u8; 32]>,
        mut output: impl Write,
    ) -> Result<String> {
        let key = if self.encrypted {
            Some(
                backup
                    .filter(|k| fingerprint(k) == self.fingerprint)
                    .context("original backup key required")?,
            )
        } else {
            None
        };
        let mut stream = google.download(&self.remote)?;
        let mut hash = Sha256::new();
        let mut wire = Sha256::new();
        let mut bytes = Vec::with_capacity(self.total().min(CHUNK) as usize);
        for i in 0..self.total().div_ceil(CHUNK) {
            bytes.resize((self.total() - i * CHUNK).min(CHUNK) as usize, 0);
            stream.read_exact(&mut bytes)?;
            wire.update(&bytes);
            if let Some(k) = key {
                bytes = auth::unseal(k, &bytes, &self.aad(i))?
            }
            hash.update(&bytes);
            output.write_all(&bytes)?;
        }
        ensure!(stream.read(&mut [0])? == 0, "extra data after download");
        ensure!(
            hex::encode(hash.finalize()) == self.hash,
            "download checksum failed"
        );
        Ok(hex::encode(wire.finalize()))
    }

    fn confirm_offset(&mut self, h: &Hub, next: u64) {
        if let Some((ticket, start, n)) = self.reservation.take() {
            h.receipt(&ticket, next.saturating_sub(start).min(n), false)
        }
    }
    fn finish(&mut self, h: &Hub, id: i64, m: Value, wire: Option<String>) -> Result<()> {
        ensure!(self.matches(&m), "Drive file size or identity mismatch");
        self.confirm_offset(h, self.total());
        let server = m["sha256Checksum"].as_str();
        let expected = if !self.encrypted {
            Some(self.hash.clone())
        } else {
            wire
        };
        let verified = match (server, expected) {
            (Some(check), Some(local)) => {
                ensure!(check == local, "Drive checksum mismatch");
                local
            }
            _ => self.read_back(h, std::io::sink())?,
        };
        self.discard_parts(h);
        self.done = self.total();
        self.checksum = verified;
        self.session.clear();
        if self.encrypted {
            let _ = fs::remove_file(self.frame_path(h, (self.done - 1) / CHUNK));
        }
        h.db().execute(
            "UPDATE jobs SET state='done',data=?,error='',finished=? WHERE id=?",
            params![serde_json::to_string(&self)?, now(), id],
        )?;
        Ok(())
    }
    fn checkpoint(&self, h: &Hub, id: i64) -> Result<()> {
        h.db().execute(
            "UPDATE jobs SET data=? WHERE id=?",
            params![serde_json::to_string(&self)?, id],
        )?;
        Ok(())
    }
    fn unchanged(&self, file: &fs::File) -> Result<()> {
        let meta = file.metadata()?;
        ensure!(
            meta.len() == self.size && super::queue::modified(&meta) == self.modified,
            "source changed. Rescan to queue its current version"
        );
        Ok(())
    }
    pub fn upload(&mut self, h: &Hub, id: i64) -> Result<()> {
        if self.encrypted {
            self.secret(h)?;
        }
        let mut file = scan::open_checked(&h.root, &self.path)?;
        self.unchanged(&file)?;
        let total = self.total();
        if self.original_name.is_some() {
            // Logical aliases never create, modify or replace a remote object.
            let meta = h
                .google
                .meta(&self.remote)?
                .context("Shared Drive copy missing. Remove job and rescan")?;
            ensure!(
                self.same(&meta),
                "Shared Drive copy changed. Remove job and rescan"
            );
            let mut hash = Sha256::new();
            std::io::copy(&mut file, &mut hash)?;
            self.unchanged(&file)?;
            ensure!(
                hex::encode(hash.finalize()) == self.hash,
                "Source changed. Rescan"
            );
            return self.finish(h, id, meta, None);
        }
        let (sub, name) = self.path.rsplit_once('/').unwrap_or(("", &self.path));
        let mut folder = format!("Jalantol/{}/{}", h.device, self.dest);
        if !sub.is_empty() {
            folder.push('/');
            folder.push_str(sub)
        }
        if self.remote.is_empty() {
            self.parent = h.google.folder(&folder)?;
            self.remote = h.google.id()?;
            h.db()
                .execute("INSERT OR IGNORE INTO managed VALUES(?)", [&self.remote])?;
            self.checkpoint(h, id)?;
        } else if let Some(m) = h.google.meta(&self.remote)? {
            // A lost final response must not result in a second copy.
            return self.finish(h, id, m, None);
        }
        let name = if self.encrypted {
            format!("{name}.jtenc")
        } else {
            name.into()
        };
        let body = json!({"id":self.remote,"name":name,"parents":[self.parent],"mimeType":"application/octet-stream","appProperties":{"catalog":h.catalog_tag()?,"jalantol":if self.encrypted{"encrypted-v1"}else{"plain-v1"},"length":self.size.to_string()}});
        if total == 0 {
            let m = h.google.create_empty(&body)?;
            return self.finish(h, id, m, None);
        }
        let mut session = String::new();
        if !self.session.is_empty() {
            session = String::from_utf8(auth::unseal(
                &h.vault,
                &hex::decode(&self.session)?,
                &self.remote,
            )?)?;
            match h.google.put(&session, 0, total, vec![])? {
                Ack::Offset(n) => {
                    self.confirm_offset(h, n);
                    self.done = n
                }
                Ack::Complete(m) => return self.finish(h, id, m, None),
                Ack::Expired => {
                    self.confirm_offset(h, 0);
                    self.discard_parts(h);
                    session.clear();
                    self.done = 0;
                }
            }
        }
        if session.is_empty() {
            session = h.google.begin(&body, total)?;
            self.session = hex::encode(auth::seal(&h.vault, session.as_bytes(), &self.remote)?);
            self.done = 0;
        }
        self.checkpoint(h, id)?;
        let mut wire = (self.done == 0).then(Sha256::new);
        let mut plain = Sha256::new();
        if self.encrypted && self.done > 0 {
            let remaining = (self.done / CHUNK) * self.payload();
            std::io::copy(&mut (&mut file).take(remaining), &mut plain)?;
        }
        let mut hashed = self.done / CHUNK;
        let mut width = 1u64;
        while self.done < total {
            self.unchanged(&file)?;
            let i = self.done / CHUNK;
            let start = (self.done % CHUNK) as usize;
            ensure!(
                start == 0 || !self.encrypted || self.frame_path(h, i).exists(),
                "missing encrypted checkpoint"
            );
            let limits = h.limits(&h.prefs()?);
            let end = (i + width.min(limits.1)).min(total.div_ceil(CHUNK));
            let reading = Instant::now();
            let mut bytes = Vec::new();
            {
                let _slot = h.read_slot()?;
                for index in i..end {
                    let digest = (self.encrypted && index >= hashed).then_some(&mut plain);
                    let frame = self.frame(h, &mut file, index, digest)?;
                    if bytes.is_empty() {
                        bytes = frame;
                        bytes
                            .reserve(((end * CHUNK).min(total) - i * CHUNK) as usize - bytes.len());
                    } else {
                        bytes.extend_from_slice(&frame)
                    }
                    hashed = hashed.max(index + 1);
                }
            }
            if self.encrypted && end == total.div_ceil(CHUNK) {
                ensure!(
                    hex::encode(plain.clone().finalize()) == self.hash,
                    "source changed before final frame"
                );
            }
            if start > 0 {
                bytes.drain(..start);
            }
            let disk_slow = reading.elapsed() > Duration::from_secs(2);
            let n = bytes.len() as u64;
            if let Some(d) = wire.as_mut() {
                d.update(&bytes)
            }
            let ticket = h.permit(id, n, self.retries > 0)?;
            if let Err(e) = self.unchanged(&file) {
                h.receipt(&ticket, 0, true);
                return Err(e);
            }
            self.reservation = Some((ticket.clone(), self.done, n));
            if let Err(e) = self.checkpoint(h, id) {
                self.reservation = None;
                h.receipt(&ticket, 0, true);
                return Err(e);
            }
            let started = Instant::now();
            let response = h.google.put(&session, self.done, total, bytes);
            let ack = match &response {
                Ok(Ack::Offset(next)) => next.saturating_sub(self.done).min(n),
                Ok(Ack::Complete(_)) => n,
                _ => 0,
            };
            if response.is_ok() {
                self.confirm_offset(h, self.done + ack);
            }
            h.runtime
                .tuning
                .lock()
                .unwrap()
                .report(ack < n || disk_slow || started.elapsed() > Duration::from_secs(5));
            width = if ack == n
                && started.elapsed() < Duration::from_secs(2)
                && h.runtime
                    .congestion
                    .load(std::sync::atomic::Ordering::Relaxed)
                    < now()
            {
                (width * 2).min(8).min(limits.2.div_ceil(8))
            } else {
                (width / 2).max(1)
            };
            match response? {
                Ack::Expired => {
                    self.discard_parts(h);
                    self.session.clear();
                    self.done = 0;
                    self.checkpoint(h, id)?;
                    bail!("retry: expired Drive session")
                }
                Ack::Offset(next) => {
                    ensure!(
                        next > self.done && next <= self.done + n && next < total,
                        "retry: ambiguous Drive acknowledgement"
                    );
                    if next != self.done + n {
                        wire = None
                    }
                    if self.encrypted {
                        for index in i..next / CHUNK {
                            let _ = fs::remove_file(self.frame_path(h, index));
                        }
                    }
                    self.done = next;
                    self.retries = 0;
                    self.checkpoint(h, id)?;
                    h.changed();
                }
                Ack::Complete(m) => {
                    self.unchanged(&file)?;
                    return self.finish(h, id, m, wire.map(|h| hex::encode(h.finalize())));
                }
            }
        }
        bail!("retry: waiting for final metadata")
    }
}

struct ReadSlot<'a>(&'a Hub);
impl Drop for ReadSlot<'_> {
    fn drop(&mut self) {
        *self.0.runtime.readers.0.lock().unwrap() -= 1;
        self.0.runtime.readers.1.notify_one();
    }
}
impl Hub {
    fn read_slot(&self) -> Result<ReadSlot<'_>> {
        let p = self.prefs()?;
        let max = p.readers.clamp(1, self.limits(&p).0);
        let (lock, cv) = &self.runtime.readers;
        let mut n = cv.wait_while(lock.lock().unwrap(), |n| *n >= max).unwrap();
        *n += 1;
        Ok(ReadSlot(self))
    }
    pub fn materialize(&self, job: &Job, rel: &str) -> Result<()> {
        catalog::space(&self.restore, job.size)?;
        let dest = files::resolve(&self.restore, rel)?;
        let mut tmp = files::stage(&dest)?;
        ensure!(
            tmp.path().canonicalize()?.starts_with(&self.restore),
            "unsafe restore folder"
        );
        job.read_back(self, &mut tmp)?;
        ensure!(
            files::resolve(&self.restore, rel)? == dest,
            "restore target changed"
        );
        files::commit(tmp, &dest, None)
    }
    pub fn restore(self: &Arc<Self>, id: i64, verify: bool) -> Result<()> {
        if !verify {
            catalog::space(&self.restore, self.version(id)?.size)?;
        }
        let job = {
            let db = self.db();
            let data: String = db.query_row(
                "SELECT data FROM jobs WHERE id=? AND state='done'",
                [id],
                |r| r.get(0),
            )?;
            let job: Job = serde_json::from_str(&data)?;
            db.execute(
                "UPDATE jobs SET state='restoring',error='' WHERE id=?",
                [id],
            )?;
            job
        };
        let h = self.clone();
        std::thread::spawn(move || {
            let _guard = h.runtime.restore.write().unwrap();
            let res = (|| -> Result<String> {
                if verify {
                    job.read_back(&h, std::io::sink())?;
                    return Ok(format!(
                        "Read-back verified {}",
                        chrono::Local::now().format("%F %R")
                    ));
                }
                let rel = format!("restore-{id}-{}/{}", now(), job.path);
                h.materialize(&job, &rel)?;
                Ok(format!("Restored to {rel}"))
            })();
            let message = res.unwrap_or_else(|err| format!("Restore failed: {err}"));
            h.log(if verify { "verify" } else { "restore" }, &message);
            let _ = h.db().execute(
                "UPDATE jobs SET state='done',error=? WHERE id=?",
                params![message, id],
            );
        });
        Ok(())
    }
}
