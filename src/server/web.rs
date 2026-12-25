//! Browser-facing extras: cached assets, paged and recursive folder listings,
//! compression and ZIP downloads.

use super::*;
use std::io::Write;
use tower_http::compression::{
    CompressionLayer,
    predicate::{Predicate, SizeAbove},
};

/// Most matches a subfolder search returns, and most entries it visits.
const SEARCH_MATCHES: usize = 500;
const SEARCH_VISITS: usize = 200_000;

/// An embedded asset the browser may keep, revalidating it by content hash.
pub fn asset(headers: &HeaderMap, content_type: &'static str, body: &'static str) -> Response {
    // Weak: the same tag covers the compressed and uncompressed forms.
    let tag = format!(
        "W/\"{}\"",
        &hex::encode(Sha256::digest(body.as_bytes()))[..32]
    );
    let fresh = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|c| c.trim() == tag));
    let response = Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-cache")
        .header(header::ETAG, tag);
    if fresh {
        response
            .status(StatusCode::NOT_MODIFIED)
            .body(Body::empty())
    } else {
        response.body(Body::from(body))
    }
    .unwrap()
}

/// Gzip for text only. File downloads stay byte-exact so lengths and ranges
/// keep working, and event streams are never buffered.
pub fn compression() -> CompressionLayer<impl Predicate> {
    CompressionLayer::new().compress_when(SizeAbove::new(1024).and(
        |_: StatusCode, _: axum::http::Version, h: &HeaderMap, _: &axum::http::Extensions| {
            h.get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|t| {
                    t.starts_with("application/json")
                        || (t.starts_with("text/") && !t.starts_with("text/event-stream"))
                })
        },
    ))
}

#[derive(Serialize)]
pub(super) struct Page {
    #[serde(flatten)]
    listing: files::Listing,
    /// Matches before paging. Absent for unpaged listings.
    #[serde(skip_serializing_if = "Option::is_none")]
    total: Option<usize>,
    /// A subfolder search stopped early.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    truncated: bool,
}

impl Page {
    pub(super) fn all(listing: files::Listing) -> Self {
        Self {
            listing,
            total: None,
            truncated: false,
        }
    }
}

/// Case-insensitive, with digit runs compared as numbers: `a2` before `a10`.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    fn digits(s: &str) -> (&str, &str) {
        s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()))
    }
    let (mut x, mut y) = (a, b);
    loop {
        let (Some(c), Some(d)) = (x.chars().next(), y.chars().next()) else {
            return x.len().cmp(&y.len()).then_with(|| a.cmp(b));
        };
        let order = if c.is_ascii_digit() && d.is_ascii_digit() {
            let ((m, rest_x), (n, rest_y)) = (digits(x), digits(y));
            (x, y) = (rest_x, rest_y);
            let (m, n) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
            m.len().cmp(&n.len()).then_with(|| m.cmp(n))
        } else {
            (x, y) = (&x[c.len_utf8()..], &y[d.len_utf8()..]);
            c.to_lowercase().cmp(d.to_lowercase())
        };
        if order.is_ne() {
            return order;
        }
    }
}

fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// One page of a folder, or of its whole subtree when `deep`, filtered by name
/// and sorted the way the browser shows it. Never hashes files.
pub(super) fn page(s: &Share, q: &Params) -> Result<Page, Failure> {
    let source = files::Source::Confined(&s.dir);
    let list = |rel: &str| files::list_from(&source, &s.root, rel, false, s.write, None);
    let mut listing = list(&q.path).map_err(|_| INVALID)?;
    let term = q.q.to_lowercase();
    let matching =
        |e: &files::Entry| term.is_empty() || leaf(&e.path).to_lowercase().contains(&term);
    let mut truncated = false;
    if q.deep && !term.is_empty() {
        let mut queue: VecDeque<files::Entry> = std::mem::take(&mut listing.entries).into();
        let mut visited = 0;
        while let Some(entry) = queue.pop_front() {
            visited += 1;
            if visited > SEARCH_VISITS || listing.entries.len() >= SEARCH_MATCHES {
                truncated = true;
                break;
            }
            if entry.dir {
                match list(&entry.path) {
                    Ok(inner) => queue.extend(inner.entries),
                    Err(_) => listing.unreadable.push(entry.path.clone()),
                }
            }
            if matching(&entry) {
                listing.entries.push(entry);
            }
        }
    } else {
        listing.entries.retain(matching);
    }
    listing.entries.sort_by(|a, b| {
        let key = |e: &files::Entry| match q.sort.as_str() {
            "modified" => e.modified.unwrap_or(0),
            "size" if !e.dir => e.size,
            _ => 0,
        };
        b.dir
            .cmp(&a.dir)
            .then_with(|| key(b).cmp(&key(a)))
            .then_with(|| natural(leaf(&a.path), leaf(&b.path)))
            .then_with(|| a.path.cmp(&b.path))
    });
    let total = listing.entries.len();
    let start = q.offset.unwrap_or(0).min(total as u64) as usize;
    listing.entries = listing
        .entries
        .drain(start..)
        .take(q.limit.unwrap_or(usize::MAX))
        .collect();
    Ok(Page {
        listing,
        total: Some(total),
        truncated,
    })
}

/// Sends what is written to it as body chunks.
struct Channel(tokio::sync::mpsc::Sender<io::Result<Bytes>>);

impl Write for Channel {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .blocking_send(Ok(Bytes::copy_from_slice(buf)))
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Deserialize)]
pub(super) struct Archive {
    key: String,
    /// JSON array of paths below the share.
    paths: String,
}

/// Stream the chosen files and folders as one uncompressed ZIP.
pub(super) async fn archive(
    State(s): State<Shared>,
    Form(form): Form<Archive>,
) -> Result<Response, Failure> {
    if !bool::from(s.token.as_bytes().ct_eq(form.key.as_bytes())) {
        return Err(DENIED);
    }
    crate::awake::touch();
    let paths: Vec<String> = serde_json::from_str(&form.paths).map_err(|_| INVALID)?;
    if paths.is_empty() {
        return Err(INVALID);
    }
    let permit = s.archives.clone().try_acquire_owned().map_err(|_| BUSY)?;
    let checked = s.clone();
    let (items, name) = blocking(move || {
        let source = files::Source::Confined(&checked.dir);
        let mut items = vec![];
        for path in &paths {
            files::resolve(&checked.root, path).map_err(|_| INVALID)?;
            let meta = checked.dir.symlink_metadata(path).map_err(|_| MISSING)?;
            if !meta.is_file() && !meta.is_dir() {
                return Err(INVALID);
            }
            items.push((path.clone(), meta.is_dir()));
        }
        // Names inside the archive are relative to the folder being browsed.
        let base = paths[0].rsplit_once('/').map_or("", |(dir, _)| dir);
        let name = match (paths.len(), base) {
            (1, _) => leaf(&paths[0]).to_owned(),
            (_, "") => source.folder_name(&checked.root),
            (_, dir) => leaf(dir).to_owned(),
        };
        Ok((items, name))
    })
    .await?;
    let strip = items[0]
        .0
        .rsplit_once('/')
        .map_or(0, |(dir, _)| dir.len() + 1);
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    spawn_blocking(move || {
        let _permit = permit;
        let out = io::BufWriter::with_capacity(256 * 1024, Channel(tx.clone()));
        if let Err(e) = write_zip(&s, items, strip, out) {
            // Ends the body with an error, so a partial archive never looks whole.
            let _ = tx.blocking_send(Err(e));
        }
    });
    let name = utf8_percent_encode(&format!("{name}.zip"), NON_ALPHANUMERIC).to_string();
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "application/zip")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename*=UTF-8''{name}"),
        )
        .body(Body::from_stream(
            tokio_stream::wrappers::ReceiverStream::new(rx),
        ))
        .unwrap())
}

fn write_zip(
    s: &Share,
    mut pending: Vec<(String, bool)>,
    strip: usize,
    out: impl Write,
) -> io::Result<()> {
    let mut zip = zip::ZipWriter::new_stream(out);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .large_file(true);
    let source = files::Source::Confined(&s.dir);
    let mut skipped = vec![];
    pending.reverse();
    while let Some((path, dir)) = pending.pop() {
        let inside = path
            .get(strip..)
            .ok_or_else(|| io::Error::other("bad path"))?;
        if dir {
            match files::list_from(&source, &s.root, &path, false, false, None) {
                Ok(listing) => {
                    zip.add_directory(inside, options)?;
                    pending.extend(listing.entries.into_iter().rev().map(|e| (e.path, e.dir)));
                }
                Err(_) => skipped.push(path),
            }
            continue;
        }
        let Ok((file, stamp)) = open(s, &path) else {
            skipped.push(path);
            continue;
        };
        zip.start_file(inside, options)?;
        let mut reader = file.take(stamp.size);
        let copied = io::copy(&mut reader, &mut zip)?;
        let unchanged = reader
            .into_inner()
            .metadata()
            .is_ok_and(|m| Stamp::of(&m) == stamp);
        if copied != stamp.size || !unchanged {
            return Err(io::Error::other("file changed during download"));
        }
    }
    if !skipped.is_empty() {
        zip.start_file("NOT-INCLUDED.txt", options)?;
        zip.write_all(skipped.join("\n").as_bytes())?;
    }
    zip.finish()?.into_inner().flush()
}

#[cfg(test)]
mod tests {
    use super::natural;

    #[test]
    fn names_sort_like_people_read_them() {
        let mut names = ["b", "A10", "a2", "a02x", "a1"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["a1", "a2", "a02x", "A10", "b"]);
    }
}
