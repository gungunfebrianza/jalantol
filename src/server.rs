use crate::files;
use anyhow::Result;
use axum::{
    Form, Json, Router,
    body::Body,
    extract::{Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{Html, Response},
    routing::{get, post},
};
use http_body_util::BodyExt;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use subtle::ConstantTimeEq;
use tokio::{fs::File, io::AsyncWriteExt, task::spawn_blocking};
use tokio_util::io::ReaderStream;

struct Share {
    paused: Arc<AtomicBool>,
    root: PathBuf,
    token: String,
    write: bool,
    host: String,
    scans: Arc<tokio::sync::Semaphore>,
    uploads: tokio::sync::Mutex<()>,
}
type Shared = Arc<Share>;
type Failure = (StatusCode, &'static str);
const DENIED: Failure = (StatusCode::UNAUTHORIZED, "Invalid access key");
const INVALID: Failure = (StatusCode::BAD_REQUEST, "Invalid or inaccessible path");
const IO_ERROR: Failure = (StatusCode::INTERNAL_SERVER_ERROR, "File operation failed");
const CONFLICT: Failure = (
    StatusCode::CONFLICT,
    "Destination already exists or has changed",
);

pub async fn serve(
    root: PathBuf,
    listener: tokio::net::TcpListener,
    token: String,
    write: bool,
    paused: Arc<AtomicBool>,
) -> Result<()> {
    let local = listener.local_addr()?;
    let host = if local.port() == 80 {
        local.ip().to_string()
    } else {
        local.to_string()
    };
    let mode = if write { "read + write" } else { "read only" };
    println!(
        "Jalantol  |  {mode}\nFolder: {}\nOpen: http://{host}/\nAccess key: {token}\nPress Ctrl+C to stop.",
        root.display()
    );
    let state = Arc::new(Share {
        paused,
        root,
        token,
        write,
        host,
        scans: Arc::new(tokio::sync::Semaphore::new(1)),
        uploads: tokio::sync::Mutex::new(()),
    });
    let app = Router::new()
        .route("/", get(async || Html(include_str!("../web/index.html"))))
        .route(
            "/app.js",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../web/app.js"),
                )
            }),
        )
        .route(
            "/style.css",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "text/css")],
                    include_str!("../web/style.css"),
                )
            }),
        )
        .route("/list", get(list))
        .route("/file", get(download).put(upload))
        .route("/download", post(browser_download))
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state);
    axum::serve(listener, app).await?;
    Ok(())
}

async fn guard(State(s): State<Shared>, req: Request, next: Next) -> Result<Response, Failure> {
    if s.paused.load(Ordering::Acquire) {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "Sharing paused on the host",
        ));
    }
    let headers = req.headers();
    if headers
        .get(header::HOST)
        .is_none_or(|v| v != s.host.as_str())
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "Use the address printed by Jalantol",
        ));
    }
    if !matches!(
        req.uri().path(),
        "/" | "/app.js" | "/style.css" | "/download"
    ) {
        let key = bearer(headers).ok_or(DENIED)?;
        if !bool::from(s.token.as_bytes().ct_eq(key.as_bytes())) {
            return Err(DENIED);
        }
    }
    let mut response = next.run(req).await;
    let h = response.headers_mut();
    h.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.insert(header::CONTENT_SECURITY_POLICY, "default-src 'self'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'self'".parse().unwrap());
    Ok(response)
}

fn bearer(h: &HeaderMap) -> Option<&str> {
    h.get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Params {
    path: String,
    recursive: bool,
    hash: Option<String>,
    old: Option<String>,
}

async fn list(
    State(s): State<Shared>,
    Query(q): Query<Params>,
) -> Result<Json<files::Listing>, Failure> {
    let permit = if q.recursive {
        Some(
            s.scans
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| IO_ERROR)?,
        )
    } else {
        None
    };
    spawn_blocking(move || {
        let _permit = permit;
        files::list(&s.root, &q.path, q.recursive, s.write)
    })
    .await
    .map_err(|_| IO_ERROR)?
    .map(Json)
    .map_err(|_| INVALID)
}

// A form lets the browser stream directly to disk without putting credentials in URLs.
#[derive(Deserialize)]
struct Download {
    key: String,
    path: String,
}

async fn browser_download(
    State(s): State<Shared>,
    Form(body): Form<Download>,
) -> Result<Response, Failure> {
    if !bool::from(s.token.as_bytes().ct_eq(body.key.as_bytes())) {
        return Err(DENIED);
    }
    stream(s, body.path).await
}

async fn download(State(s): State<Shared>, Query(q): Query<Params>) -> Result<Response, Failure> {
    stream(s, q.path).await
}

async fn stream(s: Shared, path: String) -> Result<Response, Failure> {
    let target = files::resolve(&s.root, &path).map_err(|_| INVALID)?;
    let file = File::open(target)
        .await
        .map_err(|_| (StatusCode::NOT_FOUND, "File unavailable"))?;
    let m = file.metadata().await.map_err(|_| IO_ERROR)?;
    if !m.is_file() {
        return Err(INVALID);
    }
    let name = utf8_percent_encode(path.rsplit('/').next().unwrap(), NON_ALPHANUMERIC);
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename*=UTF-8''{name}"),
        )
        .header(header::CONTENT_LENGTH, m.len())
        .body(Body::from_stream(ReaderStream::with_capacity(
            file,
            128 * 1024,
        )))
        .unwrap())
}

async fn upload(
    State(s): State<Shared>,
    Query(q): Query<Params>,
    headers: HeaderMap,
    mut body: Body,
) -> Result<StatusCode, Failure> {
    if !s.write {
        return Err((
            StatusCode::FORBIDDEN,
            "Read-only share. Restart with --write to upload",
        ));
    }
    let size: u64 = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|h| h.to_str().ok()?.parse().ok())
        .ok_or((StatusCode::LENGTH_REQUIRED, "Missing file size"))?;
    let dest = files::resolve(&s.root, &q.path).map_err(|_| INVALID)?;
    if dest.exists() && q.old.is_none() {
        return Err(CONFLICT);
    }
    let tmp = files::stage(&dest).map_err(|_| IO_ERROR)?;
    let file = File::from_std(tmp.reopen().map_err(|_| IO_ERROR)?);
    let mut writer = tokio::io::BufWriter::with_capacity(128 * 1024, file);
    let mut digest = Sha256::new();
    let mut count = 0;
    while let Some(frame) = body.frame().await {
        if let Ok(chunk) = frame.map_err(|_| IO_ERROR)?.into_data() {
            count += chunk.len() as u64;
            if q.hash.is_some() {
                digest.update(&chunk)
            }
            writer.write_all(&chunk).await.map_err(|_| IO_ERROR)?;
        }
    }
    if count != size || q.hash.is_some_and(|h| h != hex::encode(digest.finalize())) {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Source changed during transfer",
        ));
    }
    writer.flush().await.map_err(|_| IO_ERROR)?;
    drop(writer);
    spawn_blocking(move || {
        let _guard = s.uploads.blocking_lock();
        files::resolve(&s.root, &q.path).map_err(|_| INVALID)?;
        files::commit(tmp, &dest, q.old.as_deref()).map_err(|_| CONFLICT)
    })
    .await
    .map_err(|_| IO_ERROR)??;
    Ok(StatusCode::CREATED)
}
