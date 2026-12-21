use crate::{
    files::{self, Listing},
    key,
};
use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::{Client, RequestBuilder, Response};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

pub struct Peer {
    client: Client,
    url: String,
    token: String,
}

fn checked(req: RequestBuilder) -> Result<Response> {
    let response = req.send().context("could not reach Jalantol")?;
    if !response.status().is_success() {
        let status = response.status();
        bail!("{status}: {}", response.text()?);
    }
    Ok(response)
}

impl Peer {
    pub fn new(host: String) -> Result<Self> {
        let addr = crate::devices::resolve(&host)?;
        Ok(Self {
            client: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .timeout(None)
                .build()?,
            url: format!("http://{addr}"),
            token: key(false)?,
        })
    }

    fn list(&self, path: &str, recursive: bool) -> Result<Listing> {
        let req = self
            .client
            .get(format!("{}/list", self.url))
            .bearer_auth(&self.token)
            .query(&[("path", path)])
            .query(&[("recursive", recursive)]);
        Ok(checked(req)?.json()?)
    }

    pub fn ls(&self, path: &str) -> Result<()> {
        let list = self.list(path, false)?;
        for e in list.entries {
            if e.dir {
                println!("{:>12}  {}/", "<DIR>", e.path)
            } else {
                println!("{:>12}  {}", e.size, e.path)
            }
        }
        if list.skipped > 0 {
            eprintln!("Skipped {} hidden or unsupported entries", list.skipped)
        }
        Ok(())
    }

    pub fn get(&self, path: &str, output: Option<PathBuf>) -> Result<()> {
        files::validate(path)?;
        let dest = output.unwrap_or_else(|| PathBuf::from(path.rsplit('/').next().unwrap()));
        self.download(path, &dest, None, None)?;
        println!("Saved {}", dest.display());
        Ok(())
    }

    fn download(
        &self,
        path: &str,
        dest: &Path,
        expected: Option<&str>,
        old: Option<&str>,
    ) -> Result<()> {
        ensure!(
            old.is_some() || !dest.try_exists()?,
            "destination already exists"
        );
        let mut response = checked(
            self.client
                .get(format!("{}/file", self.url))
                .bearer_auth(&self.token)
                .query(&[("path", path)]),
        )?;
        let size = response.content_length().context("missing file size")?;
        let mut tmp = files::stage(dest)?;
        let mut digest = Sha256::new();
        let mut buf = vec![0; 256 * 1024];
        let mut count = 0;
        loop {
            let n = response.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if expected.is_some() {
                digest.update(&buf[..n]);
            }
            tmp.write_all(&buf[..n])?;
            count += n as u64;
        }
        ensure!(count == size, "incomplete transfer");
        if let Some(hash) = expected {
            ensure!(
                hex::encode(digest.finalize()) == hash,
                "source changed during transfer"
            );
        }
        files::commit(tmp, dest, old)
    }

    pub fn send(&self, file: &Path, remote: Option<String>) -> Result<()> {
        ensure!(file.is_file(), "select a file");
        let name = file
            .file_name()
            .and_then(|n| n.to_str())
            .context("invalid filename")?;
        let path = remote.as_deref().unwrap_or(name);
        files::validate(path)?;
        self.upload(file, path, &files::hash(file)?, None)?;
        println!("Sent {path}");
        Ok(())
    }

    fn upload(&self, file: &Path, path: &str, hash: &str, old: Option<&str>) -> Result<()> {
        let mut req = self
            .client
            .put(format!("{}/file", self.url))
            .bearer_auth(&self.token)
            .query(&[("path", path), ("hash", hash)]);
        if let Some(old) = old {
            req = req.query(&[("old", old)])
        }
        let input = File::open(file)?;
        checked(
            req.header("content-length", input.metadata()?.len())
                .body(input),
        )?;
        Ok(())
    }

    fn reconcile(&self, root: &Path, local: Listing, remote: Listing, dry: bool) -> Result<()> {
        type Hashes = BTreeMap<String, String>;
        fn hashes(list: Listing) -> Result<Hashes> {
            list.entries
                .into_iter()
                .map(|entry| {
                    files::validate(&entry.path)?;
                    Ok((entry.path, entry.hash.context("missing file hash")?))
                })
                .collect()
        }
        let id = remote
            .share_id
            .as_deref()
            .context("upgrade the host to support two-way sync")?;
        let pair = hex::encode(Sha256::digest(format!("{}:{id}", self.url)));
        let state = root.join(format!(".jalantol-{pair}.json"));
        let previous: Hashes = match state.symlink_metadata() {
            Ok(meta) => {
                ensure!(meta.is_file(), "invalid sync history");
                serde_json::from_reader(std::io::BufReader::new(File::open(&state)?))
                    .context("invalid sync history. Back up both folders before resetting it")?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Hashes::new(),
            Err(e) => return Err(e.into()),
        };
        let local = hashes(local)?;
        let remote = hashes(remote)?;
        let paths: std::collections::BTreeSet<_> = local.keys().chain(remote.keys()).collect();
        let mut next = Hashes::new();
        let (mut sent, mut received, mut conflicts) = (0, 0, 0);
        for path in paths {
            let baseline = previous.get(path);
            let here = local.get(path);
            let there = remote.get(path);
            // Reconcile only when at most one side has changed since agreement.
            // Missing files are restored, never interpreted as deletion requests.
            let (push, hash, old) = match (here, there) {
                (Some(a), Some(b)) if a == b => {
                    next.insert(path.clone(), a.clone());
                    continue;
                }
                (Some(a), None) => (true, a, None),
                (None, Some(b)) => (false, b, None),
                (Some(a), Some(b)) if baseline == Some(b) => (true, a, Some(b.as_str())),
                (Some(a), Some(b)) if baseline == Some(a) => (false, b, Some(a.as_str())),
                _ => {
                    println!("CONFLICT  {path}  (both versions kept)");
                    conflicts += 1;
                    // Keep a conflict unresolved until both contents agree.
                    continue;
                }
            };
            let direction = if push {
                sent += 1;
                "SEND"
            } else {
                received += 1;
                "GET"
            };
            println!("{direction}  {path}");
            if !dry {
                let file = files::resolve(root, path)?;
                if push {
                    self.upload(&file, path, hash, old)
                } else {
                    self.download(path, &file, Some(hash), old)
                }
                .with_context(|| format!("transferring {path}"))?;
            }
            next.insert(path.clone(), hash.clone());
        }
        if !dry && next != previous {
            let mut tmp = files::stage(&state)?;
            serde_json::to_writer(tmp.as_file_mut(), &next)?;
            tmp.as_file().sync_all()?;
            tmp.persist(state)?;
        }
        println!(
            "{}: {sent} send, {received} receive, {conflicts} conflicts",
            if dry { "Plan" } else { "Sync" }
        );
        ensure!(
            dry || conflicts == 0,
            "resolve conflicts by making both versions identical, then sync again"
        );
        Ok(())
    }

    pub fn sync(
        &self,
        folder: &Path,
        push: bool,
        replace: bool,
        dry_run: bool,
        two_way: bool,
    ) -> Result<()> {
        let remote = self.list("", true)?;
        ensure!(
            !(push || two_way) || remote.write || dry_run,
            "read-only share. Restart with --write to upload"
        );
        let exists = folder.try_exists()?;
        ensure!(!push || exists, "local source does not exist");
        if !exists && !dry_run {
            fs::create_dir_all(folder)?;
        }
        let (root, local) = if exists || !dry_run {
            let root = folder.canonicalize()?;
            let local = files::list(&root, "", true, true)?;
            (root, local)
        } else {
            (
                folder.to_owned(),
                Listing {
                    share_id: None,
                    folder: String::new(),
                    write: true,
                    entries: vec![],
                    skipped: 0,
                },
            )
        };
        if local.skipped + remote.skipped > 0 {
            eprintln!(
                "Hidden or unsupported entries skipped: {} local, {} remote",
                local.skipped, remote.skipped
            );
        }
        if two_way {
            return self.reconcile(&root, local, remote, dry_run);
        }
        let (src, dst) = if push {
            (local, remote)
        } else {
            (remote, local)
        };
        let mut hashes = BTreeMap::new();
        for entry in dst.entries {
            hashes.insert(entry.path, entry.hash.context("missing destination hash")?);
        }
        let (mut changed, mut same, mut conflicts) = (0, 0, 0);
        for entry in src.entries {
            let path = entry.path;
            files::validate(&path)?;
            let hash = entry.hash.context("missing source hash")?;
            let old = hashes.get(&path).map(String::as_str);
            if old == Some(&hash) {
                same += 1;
                continue;
            }
            if old.is_some() && !replace {
                println!("SKIP changed  {path}");
                conflicts += 1;
                continue;
            }
            let action = if old.is_some() { "UPDATE" } else { "ADD" };
            println!("{action}  {path}  ({} bytes)", entry.size);
            if !dry_run {
                let file = files::resolve(&root, &path)?;
                if push {
                    self.upload(&file, &path, &hash, old)
                } else {
                    self.download(&path, &file, Some(&hash), old)
                }
                .with_context(|| format!("transferring {path}"))?;
            }
            changed += 1;
        }
        let mode = if dry_run { "planned" } else { "copied" };
        println!("{changed} {mode}, {same} identical, {conflicts} changed files skipped");
        if conflicts > 0 {
            eprintln!("Use --replace to update changed files from the source.")
        }
        Ok(())
    }
}
