use super::{google::Ack, *};
use crate::files;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};

pub const CHUNK: u64 = 8 * 1024 * 1024;
pub(super) const OVERHEAD: u64 = 40;
/// Objects up to this size go up in one multipart request: one round trip instead of three.
pub const SMALL: u64 = 5 * 1024 * 1024;
/// Frame format of new encrypted uploads. 1 = random nonces with stored partial
/// frames, 2 = deterministic (SIV) nonces. Both decrypt the same way.
pub const FORMAT: u8 = 2;

fn legacy_format() -> u8 {
    1
}

/// Streams `r` into `h` using a 1 MiB buffer (128x larger than `io::copy`'s 8 KiB).
pub(super) fn hash_reader(r: &mut impl Read, h: &mut Sha256) -> std::io::Result<u64> {
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            return Ok(total);
        }
        h.update(&buf[..n]);
        total += n as u64;
    }
}

/// A new restore folder name people can read: what was restored, which
/// snapshot or version, and when. Four random hex digits keep two restores
/// started in the same second apart.
pub fn run_name(kind: &str, id: i64) -> Result<String> {
    Ok(format!(
        "restore-{kind}-{id}-{}-{}",
        chrono::Local::now().format("%Y-%m-%d-%H%M%S"),
        hex::encode(auth::random::<2>()?)
    ))
}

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
    // Reuse a single frame buffer across the entire recovery instead of
    // zero-allocating 8 MiB per frame on multi-GB restores.
    let mut data = Vec::with_capacity(n.min(CHUNK) as usize);
    for i in 0..frames {
        let want = (n - i * CHUNK).min(CHUNK) as usize;
        data.resize(want, 0);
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
    /// For a path that reuses another path's object: the small `.jtref`
    /// object left in this path's own folder, so `drive restore-drive` finds
    /// the path without the catalog.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub marker: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reservation: Option<(String, u64, u64)>,
    pub retries: u32,
    /// When the current run of transient failures began, in Unix seconds.
    #[serde(default)]
    pub retry_since: i64,
    pub modified: u64,
    pub created: i64,
    /// Encrypted frame format, see `FORMAT`.
    #[serde(default = "legacy_format")]
    pub format: u8,
    /// Status-change time (ctime / Windows ChangeTime) in ns when scanned; 0 if unknown.
    #[serde(default)]
    pub change: u64,
    /// Volume and file index (or device and inode) when scanned; empty if unknown.
    #[serde(default)]
    pub file_id: String,
    /// How often a corrupt or mismatched Drive copy was discarded and re-planned.
    #[serde(default)]
    pub quarantined: u32,
    /// The scan that planned this upload: its start in Unix milliseconds times
    /// 1000, plus a number fixed for each program, so two programs starting a
    /// scan in the same millisecond still differ; 0 for jobs from before 0.8.4. Recorded on Drive, so `drive restore-drive
    /// --timeline` groups uploads by backup run without the catalog.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub run: i64,
    /// This version did not look like its type, or looked encrypted. Such a
    /// file is only a warning sign when the one before it did not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub odd: bool,
    /// Claim generation; every update by the worker must still own it.
    #[serde(skip)]
    pub claim: i64,
}
fn is_zero(n: &i64) -> bool {
    *n == 0
}
pub fn fingerprint(key: &[u8; 32]) -> String {
    hex::encode(Sha256::digest(key))[..24].into()
}
/// Starts a hidden name. What follows is the sealed name, in base64.
const HIDDEN: &str = "jt1~";
fn name_scope(parent: &str) -> String {
    format!("jalantol-name-v1/{parent}")
}
/// A file or folder name as Drive sees it with `--hide-names`. The same name in
/// the same folder always gives the same text, so a folder is found again; the
/// folder is part of the seal, so equal names elsewhere look different.
pub fn hide_name(key: &[u8; 32], parent: &str, name: &str) -> Result<String> {
    let sealed = auth::seal_frame(key, name.as_bytes(), &name_scope(parent))?;
    Ok(format!("{HIDDEN}{}", B64.encode(sealed)))
}
/// What a name on Drive says.
pub enum Name {
    /// Not a hidden name.
    Plain,
    Shown(String),
    /// Hidden with another key, or no key was given.
    Locked,
}
/// Reads a name from Drive, keeping an ending such as `.jtenc`.
pub fn show_name(key: Option<&[u8; 32]>, parent: &str, name: &str) -> Name {
    let Some(code) = name.strip_prefix(HIDDEN) else {
        return Name::Plain;
    };
    // The alphabet has no dot, so the first one starts the ending.
    let (code, ending) = code.split_at(code.find('.').unwrap_or(code.len()));
    let Some(sealed) = B64.decode(code).ok().filter(|s| s.len() > 40) else {
        return Name::Plain;
    };
    key.and_then(|k| auth::unseal(k, &sealed, &name_scope(parent)).ok())
        .and_then(|name| String::from_utf8(name).ok())
        .map_or(Name::Locked, |name| Name::Shown(name + ending))
}
/// Hides every part of `dest/folder/name`.
pub fn hide_path(key: &[u8; 32], path: &str) -> Result<String> {
    let mut out = vec![];
    let mut parent = "";
    for (at, name) in path
        .match_indices('/')
        .map(|(i, _)| i)
        .chain([path.len()])
        .scan(0, |from, to| {
            let name = &path[*from..to];
            *from = to + 1;
            Some((to, name))
        })
    {
        out.push(hide_name(key, parent, name)?);
        parent = &path[..at];
    }
    Ok(out.join("/"))
}
/// Where an object goes on Drive.
struct Place {
    folder: String,
    name: String,
    /// The `path` app property: which path an object was uploaded for. Only
    /// Jalantol can change its own app properties, so `drive restore-drive`
    /// notices an object renamed or moved in Drive instead of restoring it
    /// under the wrong name.
    tag: String,
}
impl Job {
    /// The same file, to be uploaded again as a new object. `st` is the file as
    /// it was just hashed: an editor that saves by replacing the file gives it
    /// a new identity, and the upload checks that too.
    pub(super) fn start_over(&mut self, st: scan::Stamp) {
        self.size = st.size;
        self.modified = st.modified;
        self.change = st.change;
        self.file_id = st.file_id;
        self.remote.clear();
        self.parent.clear();
        self.checksum.clear();
        self.session.clear();
        self.marker.clear();
        self.reservation = None;
        self.original_name = None;
        self.done = 0;
        self.retries = 0;
        self.quarantined = 0;
        self.created = now();
    }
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
    fn deterministic(&self) -> bool {
        self.encrypted && self.format >= 2
    }
    fn secret<'a>(&self, h: &'a Hub) -> Result<&'a [u8; 32]> {
        let key = h.backup.as_deref().context("backup key missing")?;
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
            // A hidden name cannot be compared without the key, but renaming the
            // object in Drive replaces it with one that is not hidden.
            && m["name"].as_str().is_none_or(|n| {
                n == name || self.encrypted && n.starts_with(HIDDEN) && n.ends_with(".jtenc")
            })
            && m["parents"]
                .as_array()
                .is_some_and(|a| a.contains(&Value::String(self.parent.clone())))
            && (!self.checksum.is_empty() && m["sha256Checksum"] == self.checksum)
    }
    fn frame_path(&self, h: &Hub, i: u64) -> PathBuf {
        h.dir.join(format!("{}-{i}.part", self.remote))
    }
    pub fn discard_parts(&self, h: &Hub) {
        if self.encrypted && !self.deterministic() && google::valid_id(&self.remote) {
            let base = self.done / CHUNK;
            for i in base.saturating_sub(8)..=base + 8 {
                if fs::remove_file(self.frame_path(h, i)).is_ok() {
                    h.temp_changed();
                }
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
        let aad = self.aad(i);
        if self.deterministic() {
            // Recomputing gives the same bytes, so nothing needs to be kept on disk.
            return auth::seal_frame(key, &plain, &aad);
        }
        let path = self.frame_path(h, i);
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
        h.temp_added(wire.len() as u64);
        Ok(wire)
    }
    pub fn read_back(&self, h: &Hub, output: impl Write) -> Result<String> {
        self.download(&h.google, h.backup.as_deref(), output)
    }
    /// Streams the Drive object in range requests, so a stalled connection fails
    /// after one bounded request instead of holding a lock for a day.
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
        let total = self.total();
        let frames = total.div_ceil(CHUNK);
        let mut hash = Sha256::new();
        let mut wire = Sha256::new();
        let mut bytes = Vec::with_capacity(total.min(CHUNK) as usize);
        let mut span = 1u64;
        let mut i = 0;
        while i < frames {
            let end = (i + span).min(frames);
            let started = Instant::now();
            let mut stream =
                google.download_range(&self.remote, i * CHUNK, (end * CHUNK).min(total), total)?;
            for index in i..end {
                bytes.resize((total - index * CHUNK).min(CHUNK) as usize, 0);
                stream.read_exact(&mut bytes).map_err(google::cut_off)?;
                wire.update(&bytes);
                let decrypted;
                let plain: &[u8] = match key {
                    Some(k) => {
                        decrypted = auth::unseal(k, &bytes, &self.aad(index))?;
                        &decrypted
                    }
                    None => &bytes,
                };
                hash.update(plain);
                output.write_all(plain)?;
            }
            ensure!(
                stream.read(&mut [0]).map_err(google::cut_off)? == 0,
                "extra data after download"
            );
            // Grow the range while it is quick, shrink it on a slow link.
            span = if started.elapsed() < Duration::from_secs(20) {
                (span * 2).min(16)
            } else {
                (span / 2).max(1)
            };
            i = end;
        }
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
    /// Re-encrypts the local file and returns the digest Drive should report.
    /// Only possible for deterministic frames; also proves the plaintext still matches.
    fn local_wire(&self, h: &Hub) -> Result<String> {
        ensure!(
            self.deterministic(),
            "random-nonce frames cannot be recomputed"
        );
        let mut file = scan::open_checked(&h.root, &self.path)?;
        self.unchanged(&file)?;
        let mut wire = Sha256::new();
        let mut plain = Sha256::new();
        for i in 0..self.total().div_ceil(CHUNK) {
            wire.update(self.frame(h, &mut file, i, Some(&mut plain))?);
        }
        self.unchanged(&file)?;
        ensure!(
            hex::encode(plain.finalize()) == self.hash,
            "source changed after upload"
        );
        Ok(hex::encode(wire.finalize()))
    }
    fn finish(&mut self, h: &Hub, id: i64, m: Value, wire: Option<String>) -> Result<()> {
        ensure!(self.matches(&m), "Drive file size or identity mismatch");
        self.confirm_offset(h, self.total());
        let server = m["sha256Checksum"].as_str();
        // A digest of the bytes we streamed is authoritative. A recomputed one is
        // only a shortcut: if it disagrees, download and check the real object.
        let (expected, streamed) = if !self.encrypted {
            (Some(self.hash.clone()), true)
        } else if wire.is_some() {
            (wire, true)
        } else if self.deterministic() && self.original_name.is_none() {
            (self.local_wire(h).ok(), false)
        } else {
            (None, false)
        };
        let verified = match (server, expected) {
            (Some(check), Some(local)) if check == local => local,
            (Some(_), Some(_)) if streamed => bail!("Drive checksum mismatch"),
            _ => self.read_back(h, std::io::sink())?,
        };
        self.discard_parts(h);
        self.done = self.total();
        self.checksum = verified;
        self.session.clear();
        if self.encrypted && !self.deterministic() {
            let _ = fs::remove_file(self.frame_path(h, (self.done - 1) / CHUNK));
            h.temp_changed();
        }
        let mut db = h.db();
        let tx = db.transaction()?;
        ensure!(
            tx.execute(
                "UPDATE jobs SET state='done',data=?,error='',finished=? WHERE id=? AND state='uploading' AND gen=?",
                params![serde_json::to_string(&self)?, now(), id, self.claim],
            )? == 1,
            "hold: Job changed while uploading"
        );
        // Mirror the object's last known Drive metadata for future scans.
        tx.execute(
            "INSERT OR REPLACE INTO remote_state VALUES(?,?,?)",
            params![self.remote, m.to_string(), now()],
        )?;
        tx.commit()?;
        Ok(())
    }
    fn checkpoint(&self, h: &Hub, id: i64) -> Result<()> {
        ensure!(
            h.db().execute(
                "UPDATE jobs SET data=? WHERE id=? AND state='uploading' AND gen=?",
                params![serde_json::to_string(&self)?, id, self.claim],
            )? == 1,
            "hold: Job changed while uploading"
        );
        Ok(())
    }
    fn unchanged(&self, file: &fs::File) -> Result<()> {
        let meta = file.metadata()?;
        ensure!(
            meta.len() == self.size && super::queue::modified(&meta) == self.modified,
            "source changed. Rescan to queue its current version"
        );
        if !self.file_id.is_empty() {
            ensure!(
                scan::stamp(file)?.file_id == self.file_id,
                "source changed. Rescan to queue its current version"
            );
        }
        Ok(())
    }
    /// Settles the reservation of a job that will not go on: what reached
    /// Drive is counted, the rest goes back to the day's budget.
    pub(super) fn give_back(&mut self, h: &Hub) -> bool {
        let Some((ticket, start, n)) = self.reservation.take() else {
            return false;
        };
        let sent = self.done.saturating_sub(start).min(n);
        h.receipt(&ticket, sent, sent == 0);
        true
    }
    /// Gives back a reservation left over from an attempt that never reached Drive.
    fn release(&mut self, h: &Hub) {
        if let Some((ticket, _, _)) = self.reservation.take() {
            h.receipt(&ticket, 0, true);
        }
    }
    /// The Drive folder saved for this job is gone (someone deleted
    /// `Jalantol/<device>/…`): find or make it again and retry, instead of
    /// failing every attempt against the dead folder.
    fn missing_parent(
        &mut self,
        h: &Hub,
        id: i64,
        folder: &str,
        e: anyhow::Error,
    ) -> anyhow::Error {
        if !e.to_string().contains("HTTP 404") {
            return e;
        }
        h.google.forget_folders();
        match h.google.folder(folder) {
            Ok(parent) => {
                self.parent = parent;
                self.session.clear();
                self.done = 0;
                if let Err(e) = self.checkpoint(h, id) {
                    return e;
                }
                anyhow::anyhow!("retry: the Drive folder for this file was gone; it was made again")
            }
            Err(e) => e,
        }
    }
    fn upload_small(&mut self, h: &Hub, id: i64, file: &mut fs::File, body: &Value) -> Result<()> {
        let total = self.total();
        let mut plain = Sha256::new();
        let bytes = {
            let _slot = h.read_slot()?;
            self.frame(h, file, 0, Some(&mut plain))?
        };
        ensure!(
            hex::encode(plain.finalize()) == self.hash,
            "source changed. Rescan to queue its current version"
        );
        let wire = hex::encode(Sha256::digest(&bytes));
        self.release(h);
        let ticket = h.permit(id, total, self.retries > 0)?;
        if let Err(e) = self.unchanged(file) {
            h.receipt(&ticket, 0, true);
            return Err(e);
        }
        self.reservation = Some((ticket.clone(), 0, total));
        if let Err(e) = self.checkpoint(h, id) {
            self.reservation = None;
            h.receipt(&ticket, 0, true);
            return Err(e);
        }
        let started = Instant::now();
        let result = h.google.upload_small(body, bytes);
        h.runtime
            .tuning
            .lock()
            .unwrap()
            .report(result.is_err() || started.elapsed() > Duration::from_secs(5));
        match result {
            Ok(m) => {
                self.unchanged(file)?;
                self.finish(h, id, m, Some(wire))
            }
            Err(e) => {
                // The ID was reserved before sending, so a lost response is found
                // by the metadata probe on the next attempt instead of duplicated.
                h.runtime.aimd.lock().unwrap().congested();
                Err(e)
            }
        }
    }
    /// The Drive folder this path's objects go in, and the file's own name.
    fn place(&self, h: &Hub) -> Result<Place> {
        let plain = format!("{}/{}", self.dest, self.path);
        let path = if h.hide_names && self.encrypted {
            hide_path(self.secret(h)?, &plain)?
        } else {
            plain
        };
        let (folder, name) = path.rsplit_once('/').context("no destination")?;
        Ok(Place {
            folder: format!("Jalantol/{}/{folder}", h.device),
            name: name.to_owned(),
            // Of the hidden path: a plain hash of a path can be guessed.
            tag: hex::encode(Sha256::digest(&path)),
        })
    }
    /// A reused object lives in another path's folder (perhaps another
    /// device's), so without the catalog nothing would show this path on Drive.
    /// A zero-byte `.jtref` object in its own folder names the shared object.
    /// Its ID is reserved and saved first, so a retry never makes a second one.
    fn leave_marker(&mut self, h: &Hub, id: i64) -> Result<()> {
        if self.marker.is_empty() {
            self.marker = h.google.id()?;
            h.db()
                .execute("INSERT OR IGNORE INTO managed VALUES(?)", [&self.marker])?;
            self.checkpoint(h, id)?;
        } else if h.google.meta(&self.marker)?.is_some() {
            return Ok(());
        }
        self.create_marker(h)
    }
    /// Creates the `.jtref` object with the ID already in `marker`.
    pub(super) fn create_marker(&self, h: &Hub) -> Result<()> {
        let place = self.place(h)?;
        let parent = h.google.folder(&place.folder)?;
        let body = json!({"id":self.marker,"name":format!("{}.jtref", place.name),"parents":[parent],
            "mimeType":"application/octet-stream","appProperties":{"catalog":h.catalog_tag()?,
            "jalantol":"ref-v1","target":self.remote,"length":self.size.to_string(),
            "path":place.tag}});
        let mut body = body;
        if self.run > 0 {
            body["appProperties"]["run"] = json!(self.run.to_string());
        }
        match h.google.create_empty(&body) {
            Ok(_) => Ok(()),
            // An earlier attempt with this ID already landed.
            Err(e) if e.to_string().contains("409") => Ok(()),
            Err(e) => Err(e),
        }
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
            hash_reader(&mut file, &mut hash)?;
            self.unchanged(&file)?;
            ensure!(
                hex::encode(hash.finalize()) == self.hash,
                "Source changed. Rescan"
            );
            self.leave_marker(h, id)?;
            return self.finish(h, id, meta, None);
        }
        let place = self.place(h)?;
        if self.remote.is_empty() {
            self.parent = h.google.folder(&place.folder)?;
            self.remote = h.google.id()?;
            h.db()
                .execute("INSERT OR IGNORE INTO managed VALUES(?)", [&self.remote])?;
            self.checkpoint(h, id)?;
        } else if let Some(m) = h.google.meta(&self.remote)? {
            // A lost final response must not result in a second copy.
            return self.finish(h, id, m, None);
        }
        let name = if self.encrypted {
            format!("{}.jtenc", place.name)
        } else {
            place.name
        };
        let kind = match (self.encrypted, self.format) {
            (false, _) => "plain-v1",
            (true, 2..) => "encrypted-v2",
            (true, _) => "encrypted-v1",
        };
        let mut props = json!({"catalog":h.catalog_tag()?,"jalantol":kind,"length":self.size.to_string(),
            "path":place.tag});
        if self.run > 0 {
            props["run"] = json!(self.run.to_string());
        }
        if !self.encrypted {
            // Lets `drive restore-drive` check a plain file without the catalog:
            // Drive's own checksum describes whatever is stored now.
            props["sha256"] = json!(self.hash);
        }
        let body = json!({"id":self.remote,"name":name,"parents":[self.parent],"mimeType":"application/octet-stream","appProperties":props});
        if total == 0 {
            let m = match h.google.create_empty(&body) {
                Ok(m) => m,
                Err(e) => return Err(self.missing_parent(h, id, &place.folder, e)),
            };
            return self.finish(h, id, m, None);
        }
        if total <= SMALL && self.session.is_empty() && self.done == 0 {
            return self
                .upload_small(h, id, &mut file, &body)
                .map_err(|e| self.missing_parent(h, id, &place.folder, e));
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
        self.release(h);
        if session.is_empty() {
            session = match h.google.begin(&body, total) {
                Ok(s) => s,
                Err(e) => return Err(self.missing_parent(h, id, &place.folder, e)),
            };
            self.session = hex::encode(auth::seal(&h.vault, session.as_bytes(), &self.remote)?);
            self.done = 0;
        }
        self.checkpoint(h, id)?;
        let frames = total.div_ceil(CHUNK);
        let mut plain = Sha256::new();
        // Digest of the wire bytes from offset 0 up to `wire_at`.
        let mut wire = None;
        let mut wire_at = 0u64;
        if self.done == 0 {
            wire = Some(Sha256::new());
        } else if self.deterministic() {
            // Deterministic frames: recompute what Drive already holds, so the
            // final checksum is still verified without downloading the object.
            let mut w = Sha256::new();
            for index in 0..self.done / CHUNK {
                w.update(self.frame(h, &mut file, index, Some(&mut plain))?);
            }
            wire = Some(w);
            wire_at = (self.done / CHUNK) * CHUNK;
        } else if self.encrypted {
            let prefix = (self.done / CHUNK) * self.payload();
            hash_reader(&mut (&mut file).take(prefix), &mut plain)?;
        }
        let mut hashed = self.done / CHUNK;
        while self.done < total {
            self.unchanged(&file)?;
            let i = self.done / CHUNK;
            let start = (self.done % CHUNK) as usize;
            ensure!(
                start == 0
                    || !self.encrypted
                    || self.deterministic()
                    || self.frame_path(h, i).exists(),
                "missing encrypted checkpoint"
            );
            let limits = h.limits(&h.prefs()?);
            let width = h.runtime.aimd.lock().unwrap().width(limits.1);
            let end = (i + width).min(frames);
            let n = (end * CHUNK).min(total) - self.done;
            // Reserve budget and pacing before reading: no buffer waits on the limiter.
            let ticket = h.permit(id, n, self.retries > 0)?;
            let refund = |e: anyhow::Error| {
                h.receipt(&ticket, 0, true);
                e
            };
            let reading = Instant::now();
            let mut bytes = Vec::with_capacity(n as usize + start);
            {
                let _slot = h.read_slot().map_err(refund)?;
                for index in i..end {
                    let digest = (self.encrypted && index >= hashed).then_some(&mut plain);
                    bytes.extend_from_slice(
                        &self.frame(h, &mut file, index, digest).map_err(refund)?,
                    );
                    hashed = hashed.max(index + 1);
                }
            }
            if self.encrypted && end == frames && hex::encode(plain.clone().finalize()) != self.hash
            {
                h.receipt(&ticket, 0, true);
                bail!("source changed before final frame");
            }
            if let Some(w) = wire.as_mut() {
                if wire_at + start as u64 == self.done {
                    w.update(&bytes[..start]);
                    wire_at = self.done;
                } else if wire_at != self.done {
                    wire = None;
                }
            }
            bytes.drain(..start);
            let disk_slow = reading.elapsed() > Duration::from_secs(2);
            debug_assert_eq!(bytes.len() as u64, n);
            if let Some(w) = wire.as_mut() {
                w.update(&bytes);
                wire_at = self.done + n;
            }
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
            let elapsed = started.elapsed();
            h.runtime
                .tuning
                .lock()
                .unwrap()
                .report(ack < n || disk_slow || elapsed > Duration::from_secs(5));
            {
                let mut aimd = h.runtime.aimd.lock().unwrap();
                if ack == n
                    && h.runtime
                        .congestion
                        .load(std::sync::atomic::Ordering::Relaxed)
                        < now()
                {
                    aimd.success(elapsed, limits.1);
                } else {
                    aimd.congested();
                }
            }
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
                        // Drive kept less than we hashed. A recomputed digest replaces it later.
                        wire = None
                    }
                    if self.encrypted && !self.deterministic() {
                        for index in i..next / CHUNK {
                            if fs::remove_file(self.frame_path(h, index)).is_ok() {
                                h.temp_changed();
                            }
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
    /// Queues a restore or verification. One worker runs them in order, so a burst
    /// of requests never becomes a pile of threads blocked on the restore lock.
    pub fn restore(self: &Arc<Self>, id: i64, verify: bool) -> Result<()> {
        self.restore_job(id, verify, false)
    }
    pub(super) fn restore_job(self: &Arc<Self>, id: i64, verify: bool, canary: bool) -> Result<()> {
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
        let mut queue = self.runtime.restores.lock().unwrap();
        if queue.is_none() {
            let (tx, rx) = std::sync::mpsc::sync_channel::<RestoreRequest>(64);
            let h = self.clone();
            std::thread::spawn(move || {
                while let Ok(r) = rx.recv() {
                    h.run_restore(r);
                }
            });
            *queue = Some(tx);
        }
        queue
            .as_ref()
            .unwrap()
            .try_send(RestoreRequest {
                id,
                job,
                verify,
                canary,
            })
            .map_err(|e| match e {
                std::sync::mpsc::TrySendError::Full(_) => {
                    let _ = self.db().execute(
                        "UPDATE jobs SET state='done' WHERE id=? AND state='restoring'",
                        [id],
                    );
                    anyhow::anyhow!("Too many restores queued; wait for current restores to finish")
                }
                std::sync::mpsc::TrySendError::Disconnected(_) => {
                    anyhow::anyhow!("restore worker stopped")
                }
            })?;
        Ok(())
    }
    /// Checks a read-back's Drive digest against the stored checksum. Versions
    /// from releases that stored none get the digest this read-back proved.
    pub(super) fn read_back_matches(&self, id: i64, job: &Job, wire: &str) -> Result<()> {
        if job.checksum.len() == 64 {
            ensure!(wire == job.checksum, "Drive checksum mismatch");
        } else {
            self.db().execute(
                "UPDATE jobs SET data=json_set(data,'$.checksum',?) WHERE id=? AND length(coalesce(json_extract(data,'$.checksum'),''))!=64",
                params![wire, id],
            )?;
        }
        Ok(())
    }
    fn run_restore(&self, r: RestoreRequest) {
        let RestoreRequest {
            id,
            job,
            verify,
            canary,
        } = r;
        let _guard = self.runtime.restore.write().unwrap();
        let res = (|| -> Result<String> {
            if verify {
                // The plaintext hash is checked during the download either way.
                let wire = job.read_back(self, std::io::sink())?;
                self.read_back_matches(id, &job, &wire)?;
                return Ok(format!(
                    "Read-back verified {}",
                    chrono::Local::now().format("%F %R")
                ));
            }
            let run = run_name(if canary { "test" } else { "file" }, id)?;
            let rel = format!("{run}/{}", job.path);
            self.materialize(&job, &rel)?;
            if canary {
                // Keep only the newest monthly canary directory so `restore_dir`
                // does not accumulate 64 MiB/month indefinitely.
                for e in fs::read_dir(&self.restore).into_iter().flatten().flatten() {
                    let Some(name) = e.file_name().into_string().ok() else {
                        continue;
                    };
                    if name.starts_with("restore-test-")
                        && name != run
                        && e.metadata().is_ok_and(|m| m.is_dir())
                    {
                        let _ = fs::remove_dir_all(e.path());
                    }
                }
            }
            Ok(format!("Restored to {rel}"))
        })();
        // The health canary proves a real download and decryption end to end,
        // and so does any restore that wrote a verified file. A failed manual
        // restore is reported in the log but does not undo an earlier proof.
        if canary || (!verify && res.is_ok()) {
            let proof = json!({"at":now(),"ok":res.is_ok(),"path":job.path,"test":canary,
                "detail":res.as_ref().map_or_else(|e| e.to_string(), |m| m.clone())});
            let _ = self.set("proven", &proof.to_string());
        }
        let message = res.unwrap_or_else(|err| format!("Restore failed: {err}"));
        self.log(if verify { "verify" } else { "restore" }, &message);
        let _ = self.db().execute(
            "UPDATE jobs SET state='done',error=? WHERE id=?",
            params![message, id],
        );
        self.changed();
    }
}
