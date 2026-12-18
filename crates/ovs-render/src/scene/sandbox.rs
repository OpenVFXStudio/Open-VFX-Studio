//! Port of `packages/render/src/scene/sandbox.ts` (I4): the render-time scene sandbox. The scene page is served from a
//! synthetic origin through CDP Fetch-domain interception; only files inside the project are reachable (real paths,
//! so a symlink or junction that leads outside is refused, as in `bundle.rs`). https to the internet goes on to the
//! scene proxy (`net.rs`), which refuses OVS and the local network by the address it resolves; every other request
//! (plain http to other hosts, `file://`, a literal local address) is aborted here. WebSockets are not interceptable
//! here: the proxy decides for them too (`browser.rs` sends all traffic, loopback included, to it).
//!
//! The render's effect hosts (`effects/`) are served the same way: the host page at its own URL, each effect page at
//! its project path (`Serve::pages`). Effect pages run in sandboxed iframes (opaque origins), so project files and
//! libraries go out with `Access-Control-Allow-Origin: *` (a 404 too) for what a page fetches itself.
use super::RenderError;
use base64::Engine as _;
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::fetch::{
    ContinueRequestParams, EnableParams, EventRequestPaused, FailRequestParams,
    FulfillRequestParams, HeaderEntry, RequestPattern, RequestStage,
};
use chromiumoxide::cdp::browser_protocol::network::ErrorReason;
use futures::StreamExt;
use ovs_media::platform::strip_verbatim;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use tokio::task::JoinHandle;

/// The origin scene pages render under. `.invalid` never resolves, so nothing here can reach a real host.
pub const SCENE_ORIGIN: &str = "http://ovs-scene.invalid";
/// Asset base injected as `__OVS_ASSET_BASE__` (`asset('a/b.png')` → `SCENE_ORIGIN/a/b.png` → `<project>/a/b.png`).
pub const SCENE_ASSET_BASE: &str = "http://ovs-scene.invalid/";
/// Where OVS's builds of the checked scene libraries are served (`SCENE_LIBS_URL` + `three.js`).
pub const SCENE_LIBS_URL: &str = "http://ovs-scene.invalid/__ovs__/libs/";
/// Where the page itself lives; a project file cannot shadow it.
pub const SCENE_PAGE_URL: &str = "http://ovs-scene.invalid/__ovs__/scene.html";

/// The URL a scene page is served at: its own project path for an HTML scene OVS seeks itself (so relative URLs
/// resolve in its folder; that path serves the page, not the raw file), else [`SCENE_PAGE_URL`].
pub fn scene_page_url(page_path: Option<&str>) -> String {
    let Some(p) = page_path else {
        return SCENE_PAGE_URL.to_string();
    };
    let mut u = url::Url::parse(SCENE_ORIGIN).expect("the scene origin is a URL");
    u.set_path(&format!("/{}", p.trim_start_matches('/')));
    u.to_string()
}

/// The percent-decoded path of a scene-origin URL (`None` for any other URL).
pub(crate) fn scene_path_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    if u.scheme() != "http" || u.host_str() != Some("ovs-scene.invalid") || u.port().is_some() {
        return None;
    }
    percent_encoding::percent_decode_str(u.path())
        .decode_utf8()
        .ok()
        .map(|p| p.into_owned())
}

/// Whether a request URL is the page itself (the same decoded path, whatever the query or the escaping).
pub(crate) fn is_page(url: &str, page_url: &str) -> bool {
    scene_path_of(url).is_some_and(|p| Some(p) == scene_path_of(page_url))
}

fn content_type(file: &Path) -> &'static str {
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "json" => "application/json",
        "txt" => "text/plain",
        "css" => "text/css",
        "js" => "text/javascript",
        "html" => "text/html",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "ogg" => "audio/ogg",
        _ => "application/octet-stream",
    }
}

/// Lexical normalisation (`.`/`..` folded) of an absolute path.
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Strictly inside `root` (not `root` itself).
fn inside(root: &Path, p: &Path) -> bool {
    p != root && p.starts_with(root)
}

/// The project file a request URL maps to, or `None` when it is not a file inside the project (symlinks and junctions
/// resolved). Blocking (file-system probes): call it from `spawn_blocking`.
pub fn project_file_for(project_dir: &Path, url: &str) -> Option<PathBuf> {
    let u = url::Url::parse(url).ok()?;
    if u.scheme() != "http" || u.host_str() != Some("ovs-scene.invalid") || u.port().is_some() {
        return None;
    }
    let raw = u.path().trim_start_matches('/');
    // Strict percent-decoding: a malformed escape (`%ZZ`) is refused, as `decodeURIComponent` throws on it.
    if raw
        .as_bytes()
        .iter()
        .enumerate()
        .any(|(i, b)| *b == b'%' && !is_escape(&raw.as_bytes()[i + 1..]))
    {
        return None;
    }
    let rel = percent_encoding::percent_decode_str(raw)
        .decode_utf8()
        .ok()?
        .into_owned();
    if rel.is_empty() || rel.contains('\0') {
        return None;
    }
    let root = std::fs::canonicalize(project_dir)
        .map(strip_verbatim)
        .unwrap_or_else(|_| normalize(project_dir));
    let joined = Path::new(&rel);
    // A rooted or drive-prefixed path would replace the base in `join`; refuse it outright.
    if joined.has_root()
        || joined
            .components()
            .any(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
    {
        return None;
    }
    let abs = normalize(&root.join(joined));
    if !inside(&root, &abs) {
        return None;
    }
    let real = std::fs::canonicalize(&abs).ok().map(strip_verbatim)?;
    (inside(&root, &real) && real.is_file()).then_some(real)
}

/// An https URL whose host is not local by its name or literal address (the proxy checks what a name resolves to).
fn internet(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str()
                .is_some_and(|h| !super::net::is_private_host(h, &[]))
    })
}

fn is_escape(rest: &[u8]) -> bool {
    rest.len() >= 2 && rest[0].is_ascii_hexdigit() && rest[1].is_ascii_hexdigit()
}

fn header(name: &str, value: &str) -> HeaderEntry {
    HeaderEntry::new(name.to_string(), value.to_string())
}

/// The headers of every answer the sandbox makes: its type, `no-store` (a page reads the project file as it is now,
/// never Chrome's HTTP cache of an earlier read, nor one a page stored on the profile's disk), and with `cors` the
/// open `Access-Control-Allow-Origin` an effect page (an opaque origin) needs.
fn reply_headers(ctype: &str, cors: bool) -> Vec<HeaderEntry> {
    let mut headers = vec![
        header("content-type", ctype),
        header("cache-control", "no-store"),
    ];
    if cors {
        headers.push(header("access-control-allow-origin", "*"));
    }
    headers
}

fn fulfil(
    ev: &EventRequestPaused,
    status: i64,
    ctype: &str,
    cors: bool,
    body: &[u8],
) -> FulfillRequestParams {
    let mut p = FulfillRequestParams::new(ev.request_id.clone(), status);
    p.response_headers = Some(reply_headers(ctype, cors));
    p.body = Some(
        base64::engine::general_purpose::STANDARD
            .encode(body)
            .into(),
    );
    p
}

/// The project files a scene's pages were served (real paths), shared by every page of one render.
pub(crate) type Loads = Arc<std::sync::Mutex<std::collections::BTreeSet<PathBuf>>>;

/// What a scene page is served: the page's URL, OVS's scene libraries, and where the project files it loads are
/// noted (they are part of what the render shows, so the scene cache checks them: `render_scene`). `pages` are more
/// pages served in place of the file at their (decoded) path: an effect host's effect pages, each with the effect
/// runtime put first (`effects/serve.rs`); empty for a scene.
#[derive(Clone)]
pub(crate) struct Serve {
    pub page_url: Arc<String>,
    pub libs: Arc<PathBuf>,
    pub loads: Loads,
    pub pages: Arc<std::collections::HashMap<String, Arc<String>>>,
}

/// Serves the page and project files to `page`; aborts every other request. Call before navigating to
/// `SCENE_PAGE_URL`. The returned task answers requests until it is aborted (the page's lifetime).
pub(crate) async fn sandbox_page(
    page: &Page,
    project_dir: &Path,
    html: Arc<String>,
    serve: Serve,
) -> Result<JoinHandle<()>, RenderError> {
    let mut events = page
        .event_listener::<EventRequestPaused>()
        .await
        .map_err(|e| RenderError::Browser(format!("cannot intercept requests: {e}")))?;
    let pattern = RequestPattern {
        url_pattern: Some("*".into()),
        resource_type: None,
        request_stage: Some(RequestStage::Request),
    };
    page.execute(EnableParams {
        patterns: Some(vec![pattern]),
        handle_auth_requests: None,
    })
    .await
    .map_err(|e| RenderError::Browser(format!("cannot intercept requests: {e}")))?;
    let page = page.clone();
    let project = project_dir.to_path_buf();
    Ok(tokio::spawn(async move {
        while let Some(ev) = events.next().await {
            let page = page.clone();
            let project = project.clone();
            let html = html.clone();
            let serve = serve.clone();
            tokio::spawn(async move {
                let ok = handle(&page, &project, &html, &serve, &ev).await;
                if !ok {
                    let _ = page
                        .execute(FailRequestParams::new(
                            ev.request_id.clone(),
                            ErrorReason::Failed,
                        ))
                        .await;
                }
            });
        }
    }))
}

/// Answers one paused request; false when no answer could be sent (the caller then fails it).
async fn handle(
    page: &Page,
    project: &Path,
    html: &str,
    serve: &Serve,
    ev: &EventRequestPaused,
) -> bool {
    let (page_url, libs_dir) = (serve.page_url.as_str(), serve.libs.as_path());
    let url = ev.request.url.as_str();
    if let Some(name) = url
        .strip_prefix(SCENE_LIBS_URL)
        .and_then(|f| f.strip_suffix(".js"))
        .filter(|n| super::SCENE_LIBS.contains(n))
    {
        let reply = match tokio::fs::read(libs_dir.join(format!("{name}.js"))).await {
            Ok(js) => fulfil(ev, 200, "text/javascript", true, &js),
            Err(_) => fulfil(ev, 404, "text/plain", false, b"not found"),
        };
        return page.execute(reply).await.is_ok();
    }
    if is_page(url, page_url) {
        return page
            .execute(fulfil(
                ev,
                200,
                "text/html; charset=utf-8",
                false,
                html.as_bytes(),
            ))
            .await
            .is_ok();
    }
    if let Some(own) = scene_path_of(url).and_then(|p| serve.pages.get(&p)) {
        return page
            .execute(fulfil(
                ev,
                200,
                "text/html; charset=utf-8",
                true,
                own.as_bytes(),
            ))
            .await
            .is_ok();
    }
    if !url.starts_with(SCENE_ASSET_BASE) {
        if internet(url) {
            return page
                .execute(ContinueRequestParams::new(ev.request_id.clone()))
                .await
                .is_ok();
        }
        return page
            .execute(FailRequestParams::new(
                ev.request_id.clone(),
                ErrorReason::BlockedByClient,
            ))
            .await
            .is_ok();
    }
    let (p, u) = (project.to_path_buf(), url.to_string());
    let file = tokio::task::spawn_blocking(move || project_file_for(&p, &u))
        .await
        .ok()
        .flatten();
    let body = match file {
        Some(f) => tokio::fs::read(&f).await.ok().map(|b| (f, b)),
        None => None,
    };
    let reply = match body {
        Some((f, bytes)) => {
            let reply = fulfil(ev, 200, content_type(&f), true, &bytes);
            serve.loads.lock().expect("scene loads").insert(f);
            reply
        }
        // With CORS too: an effect page (an opaque origin) then sees the 404 rather than a network error.
        None => fulfil(ev, 404, "text/plain", true, b"not found"),
    };
    page.execute(reply).await.is_ok()
}

#[cfg(test)]
mod reply_tests {
    use super::*;

    #[test]
    fn answers_are_never_cached() {
        for cors in [false, true] {
            let h = reply_headers("text/html", cors);
            let has = |n: &str, v: &str| h.iter().any(|e| e.name == n && e.value == v);
            assert!(has("cache-control", "no-store"), "{h:?}");
            assert!(has("content-type", "text/html"), "{h:?}");
            assert_eq!(has("access-control-allow-origin", "*"), cors, "{h:?}");
        }
    }
}
