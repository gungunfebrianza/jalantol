//! Restoring straight from Google Drive when neither the catalog nor a recovery
//! kit is left. Every object Jalantol uploads carries its kind and plaintext
//! length, and encrypted frames are bound to the object's Drive ID, so each
//! file can be checked without the catalog: encrypted ones by their
//! authenticated frames, plain ones by Drive's SHA-256.
use super::{
    transfer::{CHUNK, OVERHEAD},
    *,
};
use crate::files;
use sha2::{Digest, Sha256};
use std::{io::Read, path::Path};

const FOLDER: &str = "application/vnd.google-apps.folder";

struct Found {
    id: String,
    rel: String,
    encrypted: bool,
    /// Plaintext bytes, as recorded at upload.
    length: u64,
    /// Bytes stored on Drive.
    size: u64,
    /// Drive's SHA-256 of what it stores now.
    checksum: Option<String>,
    /// The plaintext SHA-256 recorded at upload (plain files since 0.8.2).
    original: Option<String>,
    created: String,
}

/// Drive bytes for `length` plaintext bytes, as uploads lay them out.
fn stored(length: u64, encrypted: bool) -> u64 {
    if encrypted {
        length + length.div_ceil(CHUNK - OVERHEAD).max(1) * OVERHEAD
    } else {
        length
    }
}

fn plain_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != ".."
}

pub fn restore_drive(
    google: &google::Google,
    device: &str,
    dest: Option<&str>,
    output: &Path,
    backup: Option<&[u8; 32]>,
) -> Result<String> {
    ensure!(!output.try_exists()?, "choose a new output folder");
    let mut top = format!("Jalantol/{device}");
    if let Some(d) = dest {
        ensure!(
            plain_name(d),
            "give one destination folder name, e.g. Archive"
        );
        top = format!("{top}/{d}");
    }
    let start = google
        .find_folder(&top)?
        .with_context(|| format!("no {top} folder made by Jalantol in this Drive account"))?;
    let mut newest: BTreeMap<String, Found> = BTreeMap::new();
    let (mut older, mut other) = (0u64, 0u64);
    let mut stack = vec![(start, dest.unwrap_or_default().to_owned())];
    while let Some((folder, prefix)) = stack.pop() {
        for item in google.children(&folder)? {
            let name = item["name"].as_str().unwrap_or_default();
            let id = item["id"].as_str().unwrap_or_default();
            if !plain_name(name) || !google::valid_id(id) {
                other += 1;
                continue;
            }
            let rel = if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            };
            if item["mimeType"] == FOLDER {
                stack.push((id.to_owned(), rel));
                continue;
            }
            let props = &item["appProperties"];
            let encrypted = match props["jalantol"].as_str() {
                Some("plain-v1") => false,
                Some("encrypted-v1" | "encrypted-v2") => true,
                _ => {
                    other += 1;
                    continue;
                }
            };
            let rel = if encrypted {
                match rel.strip_suffix(".jtenc") {
                    Some(r) => r.to_owned(),
                    None => {
                        other += 1;
                        continue;
                    }
                }
            } else {
                rel
            };
            let (Some(length), Some(size)) = (
                props["length"].as_str().and_then(|n| n.parse().ok()),
                item["size"].as_str().and_then(|n| n.parse().ok()),
            ) else {
                other += 1;
                continue;
            };
            if files::validate(&rel).is_err() {
                other += 1;
                continue;
            }
            let found = Found {
                id: id.to_owned(),
                rel: rel.clone(),
                encrypted,
                length,
                size,
                checksum: item["sha256Checksum"].as_str().map(String::from),
                original: props["sha256"].as_str().map(String::from),
                created: item["createdTime"].as_str().unwrap_or_default().to_owned(),
            };
            // Each new version is a new object beside the old ones: keep the newest.
            match newest.get(&rel) {
                Some(f) if (&f.created, &f.id) >= (&found.created, &found.id) => older += 1,
                Some(_) => {
                    older += 1;
                    newest.insert(rel, found);
                }
                None => {
                    newest.insert(rel, found);
                }
            }
        }
    }
    ensure!(!newest.is_empty(), "no Jalantol backups found under {top}");
    let key = if newest.values().any(|f| f.encrypted) {
        Some(backup.context(
            "these backups are encrypted: set JALANTOL_BACKUP_KEY or run jalantol drive keys set backup",
        )?)
    } else {
        None
    };
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(output)?;
    let root = output.canonicalize()?;
    catalog::space(&root, newest.values().map(|f| f.length).sum())?;
    let total = newest.len();
    let mut failed = vec![];
    for (n, f) in newest.values().enumerate() {
        let result = (|| -> Result<()> {
            let path = files::resolve(&root, &f.rel)?;
            let mut tmp = files::stage(&path)?;
            ensure!(
                tmp.path().canonicalize()?.starts_with(&root),
                "unsafe restore folder"
            );
            fetch(google, f, key, &mut tmp)?;
            files::commit(tmp, &path, None)
        })();
        if let Err(e) = result {
            failed.push(format!("{}: {e:#}", f.rel));
        }
        if (n + 1) % 100 == 0 {
            eprintln!("{} of {total} files checked", n + 1);
        }
    }
    let mut report = format!(
        "Restored and verified {} of {total} files into {}",
        total - failed.len(),
        crate::server::shown(&root)
    );
    if older > 0 {
        report.push_str(&format!(
            "\n{older} older versions left on Drive: a recovery kit restores those"
        ));
    }
    if other > 0 {
        report.push_str(&format!("\n{other} other items skipped"));
    }
    if !failed.is_empty() {
        bail!("{report}\nFailed:\n  {}", failed.join("\n  "));
    }
    Ok(report)
}

/// Downloads one object and checks it without the catalog.
fn fetch(
    google: &google::Google,
    f: &Found,
    key: Option<&[u8; 32]>,
    mut out: impl Write,
) -> Result<()> {
    ensure!(
        f.size == stored(f.length, f.encrypted),
        "size on Drive does not match the recorded length"
    );
    if f.size == 0 {
        return Ok(());
    }
    let frames = f.size.div_ceil(CHUNK);
    let mut hash = Sha256::new();
    let mut written = 0u64;
    let mut buf = Vec::with_capacity(f.size.min(CHUNK) as usize);
    let mut first = 0;
    while first < frames {
        let last = (first + 16).min(frames);
        let mut stream =
            google.download_range(&f.id, first * CHUNK, (last * CHUNK).min(f.size), f.size)?;
        for i in first..last {
            buf.resize((f.size - i * CHUNK).min(CHUNK) as usize, 0);
            stream.read_exact(&mut buf)?;
            hash.update(&buf);
            if f.encrypted {
                let key = key.context("backup key required")?;
                let plain =
                    auth::unseal(key, &buf, &format!("jalantol-v1/{}/{i}/{}", f.id, f.length))
                        .context("wrong backup key, or the object was changed")?;
                written += plain.len() as u64;
                out.write_all(&plain)?;
            } else {
                written += buf.len() as u64;
                out.write_all(&buf)?;
            }
        }
        ensure!(stream.read(&mut [0])? == 0, "extra data after download");
        first = last;
    }
    ensure!(
        written == f.length,
        "restored size differs from the recorded length"
    );
    if !f.encrypted {
        let got = hex::encode(hash.finalize());
        ensure!(
            f.checksum.as_deref().is_none_or(|c| c == got),
            "download checksum failed"
        );
        // Older uploads carry no original hash: Drive's checksum is all there is.
        ensure!(
            f.original.as_deref().is_none_or(|c| c == got),
            "file on Drive differs from the one uploaded"
        );
        ensure!(
            f.checksum.is_some() || f.original.is_some(),
            "no checksum to verify against"
        );
    }
    Ok(())
}
