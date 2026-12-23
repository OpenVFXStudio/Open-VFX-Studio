//! Files: project media under /media (range requests), assets by id, and the built studio UI at `/` and
//! `/assets/*` (port of `sendFile` and the media/studio routes of `routes.ts` / `server.ts`).
use std::io::SeekFrom;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

use ovs_media::platform::strip_verbatim;

use super::Query;
use crate::errors::{ApiError, ApiResult};
use crate::import::{is_inside_rel, relative, resolve};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/media/asset/{id}", get(asset))
        .route("/media/", get(media_root))
        .route("/media/{*rest}", get(media))
        .route("/", get(studio_index))
        .route("/assets/", get(studio_assets_root))
        .route("/assets/{*path}", get(studio_asset))
}

pub fn mime(file: &Path) -> &'static str {
    let ext = file
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "m4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "json" => "application/json; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => "application/octet-stream",
    }
}

/// Resolves a client path inside the project; anything outside it is a 403.
pub fn inside_project(dir: &Path, rel: &str) -> ApiResult<PathBuf> {
    let abs = resolve(dir, rel);
    let r = relative(dir, &abs);
    if !is_inside_rel(&r) || rel.contains('\0') {
        return Err(ApiError::forbidden("path is outside the project"));
    }
    Ok(abs)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeSpec {
    Whole,
    Bad,
    Part { start: u64, end: u64 },
}

fn num(s: &str) -> u64 {
    s.parse::<u64>().unwrap_or(u64::MAX)
}

/// `bytes=a-b` / `bytes=a-` / `bytes=-n` -> inclusive range; multi-range or junk -> whole file; unsatisfiable -> Bad.
pub fn parse_range(header: Option<&str>, size: u64) -> RangeSpec {
    let Some(h) = header else {
        return RangeSpec::Whole;
    };
    let Some(spec) = h.trim().strip_prefix("bytes=") else {
        return RangeSpec::Whole;
    };
    let Some((a, b)) = spec.split_once('-') else {
        return RangeSpec::Whole;
    };
    let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
    if !digits(a) || !digits(b) || (a.is_empty() && b.is_empty()) {
        return RangeSpec::Whole;
    }
    let (start, end) = if a.is_empty() {
        let n = num(b);
        if n == 0 {
            return RangeSpec::Bad;
        }
        (size.saturating_sub(n), size.wrapping_sub(1))
    } else {
        let start = num(a);
        let end = if b.is_empty() {
            size.wrapping_sub(1)
        } else {
            num(b).min(size.wrapping_sub(1))
        };
        (start, end)
    };
    if size == 0 || start >= size || start > end {
        return RangeSpec::Bad;
    }
    RangeSpec::Part { start, end }
}

fn hv(s: &str) -> HeaderValue {
    HeaderValue::from_str(s).unwrap_or_else(|_| HeaderValue::from_static(""))
}

/// Streams a file with `accept-ranges`, its type, `cache-control: no-cache` and range support (206/416).
pub async fn send_file(file: &Path, range: Option<&str>) -> ApiResult<Response> {
    let not_found = || ApiError::not_found("file not found");
    let meta = tokio::fs::metadata(file).await.map_err(|_| not_found())?;
    if !meta.is_file() {
        return Err(not_found());
    }
    let size = meta.len();
    let mut headers = HeaderMap::new();
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime(file)));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    let (status, start, len) = match parse_range(range, size) {
        RangeSpec::Bad => {
            headers.insert(header::CONTENT_RANGE, hv(&format!("bytes */{size}")));
            return Ok((StatusCode::RANGE_NOT_SATISFIABLE, headers).into_response());
        }
        RangeSpec::Whole => (StatusCode::OK, 0, size),
        RangeSpec::Part { start, end } => {
            headers.insert(
                header::CONTENT_RANGE,
                hv(&format!("bytes {start}-{end}/{size}")),
            );
            (StatusCode::PARTIAL_CONTENT, start, end - start + 1)
        }
    };
    headers.insert(header::CONTENT_LENGTH, hv(&len.to_string()));
    let mut f = tokio::fs::File::open(file).await.map_err(|_| not_found())?;
    if start > 0 {
        f.seek(SeekFrom::Start(start))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
    }
    let body = Body::from_stream(ReaderStream::new(f.take(len)));
    Ok((status, headers, body).into_response())
}

fn range_of(h: &HeaderMap) -> Option<&str> {
    h.get(header::RANGE).and_then(|v| v.to_str().ok())
}

async fn media(
    State(app): State<AppState>,
    UrlPath(rest): UrlPath<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    media_file(&app, &rest, &headers).await
}

/// `/media/` with an empty rest: Fastify's `/media/*` matches it too (NoProject, or 404 for the project folder).
async fn media_root(State(app): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    media_file(&app, "", &headers).await
}

pub(crate) async fn media_file(
    app: &AppState,
    rest: &str,
    headers: &HeaderMap,
) -> ApiResult<Response> {
    let (dir, _) = app.svc.require()?;
    send_file(&inside_project(&dir, rest)?, range_of(headers)).await
}

/// `/assets/` with an empty rest: 404 like Fastify's `/assets/*`.
async fn studio_assets_root() -> Response {
    not_found_text()
}

fn not_found_text() -> Response {
    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "text/plain")],
        "not found",
    )
        .into_response()
}

/// True when `file` is (or resolves, through symlinks, to) a path inside `root`.
pub async fn inside_dir(root: &Path, file: &Path) -> bool {
    async fn real(p: &Path) -> PathBuf {
        match tokio::fs::canonicalize(p).await {
            Ok(r) => strip_verbatim(r),
            Err(_) => resolve(Path::new("."), p),
        }
    }
    let (r, f) = (real(root).await, real(file).await);
    let rel = relative(&r, &f);
    rel.is_empty() || is_inside_rel(&rel)
}

/// Refuses a request from another page than the core's own. Sandboxed scene pages have an opaque origin ("null").
pub(crate) fn own_page(headers: &HeaderMap) -> ApiResult<()> {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return Ok(());
    };
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    let own = format!("http://{}", host.unwrap_or_default());
    match origin.as_bytes() == own.as_bytes() {
        true => Ok(()),
        false => Err(ApiError::forbidden("cross-origin request refused")),
    }
}

/// I2: an asset by id, wherever it lives (imports keep absolute paths outside the project). Only paths the project
/// itself records are served, but that path may be anywhere on disk, so scene code must not read it: no CORS header,
/// foreign/opaque Origins get 403, and the OVS home dir is refused.
async fn asset(
    State(app): State<AppState>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    uri: Uri,
) -> ApiResult<Response> {
    own_page(&headers)?;
    let q = Query::of(&uri);
    let variant = match q.get("variant")?.as_deref() {
        None | Some("original") => "original",
        Some("proxy") => "proxy",
        Some(other) => {
            return Err(ApiError::invalid(format!(
                "variant: Invalid enum value. Expected 'original' | 'proxy', received '{other}'"
            )));
        }
    };
    let (dir, state) = app.svc.require()?;
    let Some(a) = state.project.assets.get(&id) else {
        return Err(ApiError::not_found(format!("asset {id} not found")));
    };
    let rel = if variant == "proxy" {
        crate::proxy_colour::played(&app.svc, &dir, a);
        a.proxy.clone()
    } else {
        Some(a.path.clone())
    };
    let Some(rel) = rel.filter(|r| !r.is_empty()) else {
        return Err(ApiError::not_found(format!("asset {id} has no {variant}")));
    };
    let file = resolve(&dir, &rel);
    // Defence in depth only: never serve the OVS home dir (session.json holds the API token). A hard link to a file
    // in there is not detected.
    if inside_dir(&app.home, &file).await {
        return Err(ApiError::not_found(format!("asset {id} not found")));
    }
    send_file(&file, range_of(&headers)).await
}

async fn studio_index(State(app): State<AppState>) -> ApiResult<Response> {
    let index = app.studio_dist.join("index.html");
    if !tokio::fs::try_exists(&index).await.unwrap_or(false) {
        return Ok((
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "Studio UI is not built. Run: pnpm --filter studio build",
        )
            .into_response());
    }
    send_file(&index, None).await
}

async fn studio_asset(
    State(app): State<AppState>,
    UrlPath(rel): UrlPath<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let base = app.studio_dist.join("assets");
    let abs = resolve(&base, &rel);
    let inner = relative(&base, &abs);
    if inner.is_empty() || !is_inside_rel(&inner) || rel.contains('\0') {
        return Ok((
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "text/plain")],
            "not found",
        )
            .into_response());
    }
    send_file(&abs, range_of(&headers)).await
}
