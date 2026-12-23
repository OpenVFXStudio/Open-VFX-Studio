//! Request security (port of `makeAuth` in `server.ts` and the `/media` onSend hook in `routes.ts`).
//!
//! Two layers:
//!  - [`guard`] runs on every request before routing: the Host must be `127.0.0.1:<port>` or `localhost:<port>`
//!    (DNS rebinding), or for `/media/` only an effect host's own site `<label>.localhost:<port>`
//!    ([`effect_site_ok`]), or it is 421; then the path is percent-decoded segment by segment (like find-my-way) and
//!    re-encoded canonically, so `/%61pi/health` routes to `/api/health` and `/%6Dedia/...` to `/media/...`.
//!  - [`authorize`] runs on the MATCHED route (axum `MatchedPath`), deny-by-default: unmatched URLs and wrong methods
//!    go to [`deny`]. Routes added later (Task 13 modules) get the policy of their prefix with no change here.
//!
//! [`media_headers`] adds nosniff / CORS / the sandbox CSP keyed on the matched route, never the raw URL.
use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, percent_encode};

use crate::errors::ApiError;
use crate::server::AppState;

pub const MEDIA_COOKIE: &str = "ovs_media";

/// Routes reachable without any token. The built studio UI (index.html + /assets/*) holds no secrets; it reads the
/// token from the URL it was opened with.
/// `/assets/` (empty rest) is the `/assets/*` route of Fastify too (it answers 404).
pub const PUBLIC_ROUTES: [&str; 3] = ["/", "/assets/", "/assets/{*path}"];

/// The WS route; the only one that also takes the API token as `?token=`.
pub const EVENTS_ROUTE: &str = "/api/events";

/// The /media routes that serve files from anywhere on disk, whole or a picture of one: never CORS-readable.
pub const ASSET_ROUTE: &str = "/media/asset/{id}";
pub const SOURCE_FRAME_ROUTE: &str = "/media/source-frame";
/// The pictures of the recent projects: other projects than the open one.
pub const PROJECT_PICTURE_ROUTE: &str = "/media/project-picture/{key}/{file}";
pub const SCENE_PAGE_ROUTE: &str = "/media/scene-page";
/// The preview's scene pages at their own path, with the media token in the path (`/media/__ovs__/<mt>/scenes/x/`),
/// so a folder scene's relative URLs resolve inside its folder and carry the token (motion graphics 2).
pub const SCENE_PATH_ROUTE: &str = "/media/__ovs__/{mt}/{*rest}";
/// The preview's effect host page (stage 3): the one /media route allowed to frame, and only the pages at
/// [`SCENE_PATH_ROUTE`] (`frame-src <origin>/media/__ovs__/`).
pub const EFFECT_HOST_ROUTE: &str = "/media/effect-host";

/// The token in a [`SCENE_PATH_ROUTE`] path.
fn path_token(uri: &Uri) -> Option<&str> {
    uri.path()
        .strip_prefix("/media/__ovs__/")?
        .split('/')
        .next()
}

/// A [`SCENE_PATH_ROUTE`] request for a page that gets the scene page's CSP (the internet over https and wss): the
/// scene page (`?scene=1`) or an effect page (`?effect=1`: effect pages follow the scenes' network rules), not one of
/// their files.
pub fn wants_scene_page(uri: &Uri) -> bool {
    wants_scene(uri) || wants_effect_page(uri)
}

/// `?scene=1`: the scene page itself.
pub fn wants_scene(uri: &Uri) -> bool {
    query_param(uri, "scene").as_deref() == Some("1")
}

/// `?effect=1`: an effect page with the effect runtime (stage 3), not the page's raw file.
pub fn wants_effect_page(uri: &Uri) -> bool {
    query_param(uri, "effect").as_deref() == Some("1")
}

/// What a matched route requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    Public,
    /// `?mt=` media token, or the media cookie on GET.
    Media,
    /// Bearer API token, or `?token=`.
    Events,
    /// Bearer API token.
    Api,
    Deny,
}

pub fn policy(route: Option<&str>) -> Policy {
    let Some(route) = route else {
        return Policy::Deny;
    };
    if PUBLIC_ROUTES.contains(&route) {
        Policy::Public
    } else if route.starts_with("/media/") {
        Policy::Media
    } else if route == EVENTS_ROUTE {
        Policy::Events
    } else if route.starts_with("/api/") {
        Policy::Api
    } else {
        Policy::Deny
    }
}

/// Constant-time token comparison (length is not secret).
pub fn same_token(a: Option<&str>, b: &str) -> bool {
    let Some(a) = a else {
        return false;
    };
    let (x, y) = (a.as_bytes(), b.as_bytes());
    if x.len() != y.len() {
        return false;
    }
    let diff = x.iter().zip(y).fold(0u8, |acc, (p, q)| acc | (p ^ q));
    std::hint::black_box(diff) == 0
}

/// A query parameter given exactly once (a repeated key is not a string, like Fastify's parser).
pub fn query_param(uri: &Uri, key: &str) -> Option<String> {
    let q = uri.query()?;
    let mut found: Option<String> = None;
    for (k, v) in form_urlencoded::parse(q.as_bytes()) {
        if k == key {
            if found.is_some() {
                return None;
            }
            found = Some(v.into_owned());
        }
    }
    found
}

pub fn cookie_value(header: Option<&str>, name: &str) -> Option<String> {
    for part in header?.split(';') {
        let mut it = part.trim().splitn(2, '=');
        if it.next() == Some(name) {
            return Some(it.next().unwrap_or_default().to_string());
        }
    }
    None
}

pub fn unauthorized() -> Response {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "Unauthorized",
        "missing or bad token",
    )
    .into_response()
}

/// Fallback for unmatched URLs and wrong methods: deny by default.
pub async fn deny() -> Response {
    unauthorized()
}

/// Segment characters kept as they are; everything else (including a decoded `/`) is percent-encoded.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Decodes each path segment once and re-encodes it canonically (`/%61pi/x` -> `/api/x`, `a%2Fb` stays one segment).
pub fn canonical_path(raw: &str) -> String {
    raw.split('/')
        .map(|seg| {
            let bytes: Vec<u8> = percent_decode_str(seg).collect();
            percent_encode(&bytes, SEGMENT).to_string()
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn host_ok(host: Option<&str>, port: u16) -> bool {
    host.is_some_and(|h| h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}"))
}

/// A site of its own for the preview's effect hosts: `<label>.localhost:<port>`, one DNS label of lower-case letters,
/// digits and `-` (the studio names one per set of effect pages: `fx<hash>`). Chromium sends `*.localhost` to this
/// machine itself (never DNS), and puts each such site's sandboxed frames in a renderer process of their own, so a page
/// that never yields freezes only the hosts of its own set. Taken for `/media/` only ([`guard`]).
pub fn effect_site_ok(host: Option<&str>, port: u16) -> bool {
    let Some(label) = host
        .and_then(|h| h.strip_suffix(&format!(".localhost:{port}")))
        .filter(|l| !l.is_empty() && l.len() <= 63)
    else {
        return false;
    };
    label
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !label.starts_with('-')
        && !label.ends_with('-')
}

/// Pre-routing layer: Host check (421), then path canonicalization. An effect host's own site ([`effect_site_ok`]) may
/// reach `/media/` (by the canonical path) and nothing else.
pub async fn guard(State(app): State<AppState>, mut req: Request, next: Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok());
    let bad_host = || {
        ApiError::new(
            StatusCode::MISDIRECTED_REQUEST,
            "BadHost",
            "requests must use 127.0.0.1 or localhost",
        )
        .into_response()
    };
    let effect_site = !host_ok(host, app.port) && effect_site_ok(host, app.port);
    if !host_ok(host, app.port) && !effect_site {
        return bad_host();
    }
    let path = req.uri().path();
    let canon = canonical_path(path);
    if effect_site && !canon.starts_with("/media/") {
        return bad_host();
    }
    if canon != path {
        let pq = match req.uri().query() {
            Some(q) => format!("{canon}?{q}"),
            None => canon,
        };
        match pq.parse::<Uri>() {
            Ok(u) => *req.uri_mut() = u,
            Err(_) => return unauthorized(),
        }
    }
    next.run(req).await
}

/// Route layer: the token check for the matched route.
pub async fn authorize(State(app): State<AppState>, req: Request, next: Next) -> Response {
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_string());
    let tokens = &app.tokens;
    if route.as_deref() == Some(SCENE_PATH_ROUTE) {
        return if same_token(path_token(req.uri()), &tokens.media) {
            next.run(req).await
        } else {
            unauthorized()
        };
    }
    match policy(route.as_deref()) {
        Policy::Public => next.run(req).await,
        Policy::Media => {
            if same_token(query_param(req.uri(), "mt").as_deref(), &tokens.media) {
                let mut resp = next.run(req).await;
                let cookie = format!(
                    "{MEDIA_COOKIE}={}; Path=/media; HttpOnly; SameSite=Strict",
                    tokens.media
                );
                if let Ok(v) = HeaderValue::from_str(&cookie) {
                    resp.headers_mut().insert(header::SET_COOKIE, v);
                }
                return resp;
            }
            let cookie = req
                .headers()
                .get(header::COOKIE)
                .and_then(|c| c.to_str().ok());
            if req.method() == Method::GET
                && same_token(cookie_value(cookie, MEDIA_COOKIE).as_deref(), &tokens.media)
            {
                return next.run(req).await;
            }
            unauthorized()
        }
        p @ (Policy::Api | Policy::Events) => {
            let bearer = req
                .headers()
                .get(header::AUTHORIZATION)
                .and_then(|h| h.to_str().ok())
                .and_then(|h| h.strip_prefix("Bearer "));
            if same_token(bearer, &tokens.api)
                || (p == Policy::Events
                    && same_token(query_param(req.uri(), "token").as_deref(), &tokens.api))
            {
                return next.run(req).await;
            }
            unauthorized()
        }
        Policy::Deny => unauthorized(),
    }
}

/// The CSP for active content under /media: an opaque origin (`sandbox allow-scripts`) plus a network lockdown, so
/// it can load only from the core's /media/ (plus inline/data/blob:) and cannot send what it reads anywhere else.
/// With `web` (the scene page: motion graphics 2, goal 5) it may also load from the internet over https and wss, never
/// plain http, so neither the core nor a local-network service is reachable (the shell also refuses local hosts by
/// what they resolve to). Such a page *can* send what it reads, its media token included, to the internet: accepted
/// (ARCHITECTURE.md (Open-VFX-Studio-dev), Scenes).
///
/// With `frames` (the effect host only, [`EFFECT_HOST_ROUTE`]) it may frame the effect pages at [`SCENE_PATH_ROUTE`]
/// (`frame-src <origin>/media/__ovs__/`); every other page frames nothing (`default-src 'none'`).
pub fn media_csp(origin: &str, web: bool, frames: bool) -> String {
    let o = origin;
    let w = if web { " https:" } else { "" };
    let ws = if web { " https: wss:" } else { "" };
    let f = if frames {
        format!(" frame-src {o}/media/__ovs__/;")
    } else {
        String::new()
    };
    format!(
        "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' {o}/media/{w}; style-src 'unsafe-inline' {o}/media/{w}; \
         img-src {o}/media/ data: blob:{w}; media-src {o}/media/ data: blob:{w}; font-src {o}/media/ data:{w}; connect-src {o}/media/{ws};{f} \
         form-action 'none'; base-uri 'none'"
    )
}

/// Route layer (outermost): /media response headers, keyed on the matched route (R32, I2, a06d81e).
pub async fn media_headers(req: Request, next: Next) -> Response {
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_string());
    let Some(route) = route.filter(|r| r.starts_with("/media/")) else {
        return next.run(req).await;
    };
    // Host is validated by `guard`.
    let origin = format!(
        "http://{}",
        req.headers()
            .get(header::HOST)
            .and_then(|h| h.to_str().ok())
            .unwrap_or_default()
    );
    let scene_page =
        route == SCENE_PAGE_ROUTE || (route == SCENE_PATH_ROUTE && wants_scene_page(req.uri()));
    let host = route == EFFECT_HOST_ROUTE;
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // These serve files from anywhere on disk or of other projects, so they must never be readable cross-origin by scene
    // code.
    if ![ASSET_ROUTE, SOURCE_FRAME_ROUTE, PROJECT_PICTURE_ROUTE].contains(&route.as_str()) {
        h.insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("*"),
        );
    }
    let ty = h
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let active = ty.starts_with("text/html")
        || ty.starts_with("image/svg+xml")
        || ty.starts_with("application/xhtml+xml");
    if (scene_page || host || active)
        && let Ok(v) = HeaderValue::from_str(&media_csp(&origin, scene_page, host))
    {
        h.insert(header::CONTENT_SECURITY_POLICY, v);
    }
    resp
}
