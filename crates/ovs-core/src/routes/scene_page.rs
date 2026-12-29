//! `GET /media/scene-page`: the studio preview's scene page (R20/R26/C2), port of the scene-page route and
//! `injectScenePage` of `routes.ts`. The sandbox CSP is added by `auth::media_headers` (keyed on this route).
//!
//! Effect pages in the preview (stage 3 Task 11, Open-VFX-Studio-dev plans/2026-12-18-effect-pages): an effect page
//! at its own path, `/media/__ovs__/<mt>/effects/<name>.html?effect=1` (a folder effect: `effects/<name>/?effect=1`),
//! with the frame size and `effect-runtime.js` first in its head (never the scene runtime) and the scenes' CSP; the
//! effect host at `/media/effect-host?mt=` (the studio posts its config), the one page that may frame, and only those
//! pages; both scripts at `/media/effect-libs/`.
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::{Map, Value, json};

use ovs_render::js::js_json_number;
use ovs_render::scene::GONE_JS;

use super::Query;
use super::media::inside_project;
use crate::errors::{ApiError, ApiResult};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/media/scene-page", get(scene_page))
        .route(crate::auth::SCENE_PATH_ROUTE, get(scene_at_path))
        .route("/media/scene-libs/{file}", get(scene_lib))
        .route(crate::auth::EFFECT_HOST_ROUTE, get(effect_host))
        .route("/media/effect-libs/{file}", get(effect_lib))
}

/// The OVS scripts `/media/effect-libs/` serves (built next to the scene runtime by `@ovs/scene`).
const EFFECT_LIBS: [&str; 2] = ["effect-host.js", "effect-runtime.js"];

/// `effect-host.js` (the host page's script) or `effect-runtime.js` (what effect pages get first).
async fn effect_lib(
    State(app): State<AppState>,
    axum::extract::Path(file): axum::extract::Path<String>,
) -> ApiResult<Response> {
    if !EFFECT_LIBS.contains(&file.as_str()) {
        return Err(ApiError::not_found(format!("no effect script {file}")));
    }
    let path = app.svc.scene_runtime().with_file_name(&file);
    let js = tokio::fs::read(&path).await.map_err(|_| {
        ApiError::not_found(format!(
            "no effect script {file} (run `pnpm --filter @ovs/scene build`)"
        ))
    })?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        js,
    )
        .into_response())
}

/// The origin of a /media request (its Host was checked by `auth::guard`).
fn origin_of(headers: &HeaderMap) -> String {
    format!(
        "http://{}",
        headers
            .get(header::HOST)
            .and_then(|h| h.to_str().ok())
            .unwrap_or_default()
    )
}

/// `?mt=<media token>`, escaped as a URL component.
fn token_query(mt: &str) -> String {
    format!(
        "?mt={}",
        percent_encoding::utf8_percent_encode(mt, COMPONENT)
    )
}

/// `/media/effect-host?mt=`: the preview's effect host, a page that only loads `effect-host.js`; the studio posts its
/// config (`ovs:host-init`). Its CSP (`auth::media_headers`) lets it frame the effect pages and read the clip's proxy
/// under /media/, and reach nothing else.
async fn effect_host(State(app): State<AppState>, headers: HeaderMap) -> Response {
    let src = format!(
        "{}/media/effect-libs/effect-host.js{}",
        origin_of(&headers),
        token_query(&app.tokens.media)
    );
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><script src=\"{src}\"></script></head><body></body></html>"
        ),
    )
        .into_response()
}

/// An effect page as the preview gets it: after its header, first in its head the frame size and rate
/// (`__OVS_CONFIG__`, read before the runtime makes `ovs.output`), the asset base and token, `effect-runtime.js`
/// (by URL, with the token), then the scene libraries' import map; never the scene runtime nor the scene bridge.
pub fn inject_effect_page(page: &str, origin: &str, query: &str, config: &Value) -> String {
    let head = format!(
        "<script>globalThis.__OVS_CONFIG__={};globalThis.__OVS_ASSET_BASE__={};globalThis.__OVS_ASSET_QUERY__={};{PREVIEW}</script>\
         <script src=\"{origin}/media/effect-libs/effect-runtime.js{query}\"></script>",
        lit(config),
        lit(&json!(format!("{origin}/media/"))),
        lit(&json!(query)),
    );
    let map = ovs_render::scene::import_map(&format!("{origin}/media/scene-libs/"), query);
    ovs_render::scene::effect_page_with_head(page, &[&head, &map])
}

/// `/media/__ovs__/<mt>/<path>?effect=1`: the effect page of project effect `<path>` (`effects/<name>.html`, or the
/// folder `effects/<name>/`: without its slash it is sent to the one with it). Anything else, a page reached through a
/// link or one outside the project is 404.
async fn effect_at_path(
    app: &AppState,
    headers: &HeaderMap,
    uri: &Uri,
    mt: &str,
    rest: &str,
) -> ApiResult<Response> {
    let (dir, state) = app.svc.require()?;
    let slash = rest.ends_with('/');
    let path = rest.strip_suffix('/').unwrap_or(rest).to_string();
    let entry = {
        let (dir, path) = (dir.clone(), path.clone());
        tokio::task::spawn_blocking(move || {
            let e = crate::effects::catalog::project_entry(&dir, &path).ok()?;
            let page = if e.single {
                path.clone()
            } else {
                format!("{path}/{}", crate::effects::catalog::INDEX)
            };
            crate::effects::catalog::check_real_folders(&dir, &page).ok()?;
            Some(e)
        })
        .await
        .ok()
        .flatten()
    };
    let not_found =
        || ApiError::not_found(format!("{path:?} is not an effect page of the project"));
    let Some(entry) = entry else {
        return Err(not_found());
    };
    if entry.single == slash {
        if entry.single {
            return Err(not_found());
        }
        let to = format!(
            "{}/{}",
            uri.path(),
            uri.query().map(|q| format!("?{q}")).unwrap_or_default()
        );
        return Ok((
            axum::http::StatusCode::PERMANENT_REDIRECT,
            [(header::LOCATION, to)],
        )
            .into_response());
    }
    let file = entry.page();
    let text = tokio::task::spawn_blocking(move || crate::effects::catalog::read_page(&file))
        .await
        .map_err(|e| ApiError::internal(format!("reading the effect page failed: {e}")))?
        .map_err(|why| ApiError::invalid(format!("{path}: {why}")))?;
    let p = &state.project;
    let (width, height) = page_size(&Query::of(uri), p)?;
    let config = json!({
        "fps": js_json_number(p.fps),
        "width": width,
        "height": height,
    });
    let html = inject_effect_page(&text, &origin_of(headers), &token_query(mt), &config);
    Ok((
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        html,
    )
        .into_response())
}

/// OVS's build of a checked scene library (`three.js`, …), for the preview's HTML scenes (motion graphics 2, goal 4).
async fn scene_lib(
    State(app): State<AppState>,
    axum::extract::Path(file): axum::extract::Path<String>,
) -> ApiResult<Response> {
    let name = file.strip_suffix(".js").unwrap_or_default();
    if !ovs_render::scene::SCENE_LIBS.contains(&name) {
        return Err(ApiError::not_found(format!("no scene library {file}")));
    }
    let path = app
        .svc
        .scene_runtime()
        .with_file_name("scene-libs")
        .join(&file);
    let js = tokio::fs::read(&path)
        .await
        .map_err(|_| ApiError::not_found(format!("no scene library {file}")))?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        js,
    )
        .into_response())
}

/// JSON with every `<` escaped, safe inside a `<script>`.
fn lit(v: &Value) -> String {
    serde_json::to_string(v)
        .unwrap_or_else(|_| "null".into())
        .replace('<', "\\u003c")
}

/// What a page has in a render and the preview's sandbox takes from it: storage, and pictures it may read.
const PREVIEW: &str = include_str!("preview_page.js");

/// `ovsParts`: where the page has something on it.
const PARTS: &str = include_str!("scene_parts.js");

/// Prepends the preview-page globals to a bundled scene page: absolute asset base, the media-token query suffix (R26),
/// the scene config (C2: the bundle stub mounts with `globalThis.__OVS_CONFIG__`), and a postMessage bridge so the
/// studio (the sandboxed iframe's parent) can call `window.__ovs.seek(frame)` (optionally `setProps` first) and learn
/// when the frame has settled.
pub fn inject_scene_page(
    html: &str,
    asset_base: &str,
    asset_query: &str,
    config: Option<&Value>,
) -> String {
    // A failed first mount (e.g. props the scene did not expect) must not block later setProps/seek calls.
    let bridge = concat!(
        // What goes wrong in the page by itself, for the studio to say. An export fails with any of it (`stops`), except what
        // only the preview's page is refused (its origin is no one's). An address holds the media token: only the file's name.
        "var trouble=function(w){w=String(w);window.parent.postMessage({type:'ovs:trouble',error:w,stops:!/^(Uncaught )?(SecurityError|ResizeObserver loop)/.test(w)},'*')};",
        "var nameOf=function(u){return String(u).split('?')[0].split('/').pop()};",
        "window.addEventListener('error',function(e){",
        "if(e.message)return trouble(e.message+(e.filename?' ('+nameOf(e.filename)+':'+e.lineno+')':''));",
        "var gone=ovsGone(e);if(gone)trouble('Could not load '+gone)},true);",
        "window.addEventListener('unhandledrejection',function(e){trouble(e.reason)});",
        "window.addEventListener('message',function(e){var d=e.data;if(e.source!==window.parent||!d)return;",
        // Where the page's own texts are (the elements that name a prop in data-text), for editing them on the picture.
        "if(d.type==='ovs:texts'){window.parent.postMessage({type:'ovs:texts',id:d.id,texts:Array.prototype.map.call(document.querySelectorAll('[data-text]'),function(el){var r=el.getBoundingClientRect();return{name:el.dataset.text,x:r.x,y:r.y,w:r.width,h:r.height}})},'*');return}",
        // Where it has something at all, for the handles on the picture.
        "if(d.type==='ovs:parts'){window.parent.postMessage({type:'ovs:parts',id:d.id,parts:ovsParts(document,innerWidth,innerHeight)},'*');return}",
        "if(d.type!=='ovs:seek')return;",
        "var done=function(err){window.parent.postMessage({type:'ovs:seeked',id:d.id,frame:d.frame,error:err?String(err):null,forwardOnly:!!(window.__ovs&&window.__ovs.forwardOnly)},'*')};",
        "Promise.resolve(window.__ovsOpened).then(function(){return window.__ovs&&window.__ovs.ready}).catch(function(){}).then(function(){return d.props?window.__ovs.setProps(d.props):0}).then(function(){return window.__ovs.seek(d.frame)}).then(function(){done()},done)});",
    );
    let cfg = config
        .map(|c| format!("globalThis.__OVS_CONFIG__={};", lit(c)))
        .unwrap_or_default();
    let inject = format!(
        "<script>globalThis.__OVS_ASSET_BASE__={};globalThis.__OVS_ASSET_QUERY__={};{cfg}{PREVIEW}{PARTS}{GONE_JS}{bridge}</script>",
        lit(&json!(asset_base)),
        lit(&json!(asset_query)),
    );
    // First in the head (never before the doctype, which would switch the page to quirks mode).
    ovs_render::scene::at_head_start(html, &inject)
}

/// The path the example scenes are played at, in place of a project path.
const EXAMPLES: &str = "__examples__/";

/// `/media/__ovs__/<mt>/<path>`: with `?scene=1` the scene page of `<path>` (a folder without its trailing slash is
/// sent to the one with it, so relative URLs resolve inside it); with `?effect=1` the effect page of `<path>`
/// ([`effect_at_path`]); otherwise the project file, for the page's
/// relative URLs. The token in the path was checked by `auth::authorize`.
async fn scene_at_path(
    State(app): State<AppState>,
    axum::extract::Path((mt, rest)): axum::extract::Path<(String, String)>,
    headers: HeaderMap,
    uri: Uri,
) -> ApiResult<Response> {
    if crate::auth::wants_effect_page(&uri) {
        if crate::auth::wants_scene(&uri) {
            return Err(ApiError::invalid(
                "a page is a scene page (scene=1) or an effect page (effect=1), not both",
            ));
        }
        return effect_at_path(&app, &headers, &uri, &mt, &rest).await;
    }
    if !crate::auth::wants_scene(&uri) {
        return super::media::media_file(&app, &rest, &headers).await;
    }
    let (dir, _) = app.svc.require()?;
    // An example scene played from where OVS keeps it (the text library's tiles).
    if let Some(name) = rest.strip_prefix(EXAMPLES) {
        let books = crate::scene_examples::playbooks_dir();
        let known = crate::scene_examples::list(&books.join("scenes"));
        if !known.iter().any(|c| c["name"] == name) {
            return Err(ApiError::not_found(format!("no example scene {name}")));
        }
        return scene_page_for(
            &app,
            &headers,
            &uri,
            &books,
            format!("scenes/{name}"),
            Some(mt),
        )
        .await;
    }
    let abs = inside_project(&dir, &rest)?;
    if tokio::fs::metadata(&abs).await.is_ok_and(|m| m.is_dir()) && !uri.path().ends_with('/') {
        let to = format!(
            "{}/{}",
            uri.path(),
            uri.query().map(|q| format!("?{q}")).unwrap_or_default()
        );
        return Ok((
            axum::http::StatusCode::PERMANENT_REDIRECT,
            [(header::LOCATION, to)],
        )
            .into_response());
    }
    let src = rest.trim_end_matches('/').to_string();
    scene_page_for(&app, &headers, &uri, &dir, src, Some(mt)).await
}

/// Scene page for the UI preview (R20/R26): bundled scene with asset() resolving to an absolute /media/ URL carrying
/// ?mt=.
async fn scene_page(
    State(app): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
) -> ApiResult<Response> {
    let q = Query::of(&uri);
    let src = q
        .opt_str("src")?
        .ok_or_else(|| ApiError::invalid("src: Required"))?;
    let mt = q.get("mt")?;
    let (dir, _) = app.svc.require()?;
    scene_page_for(&app, &headers, &uri, &dir, src, mt).await
}

/// The frame a page is laid out in: `?size=1080x1920`, a timeline's own, else the project's.
fn page_size(q: &Query, p: &ovs_project::Project) -> ApiResult<(i64, i64)> {
    let Some(size) = q.get("size")? else {
        return Ok((p.width, p.height));
    };
    let side = |s: &str| s.parse::<i64>().ok().filter(|n| (1..=16384).contains(n));
    size.split_once('x')
        .and_then(|(w, h)| Some((side(w)?, side(h)?)))
        .ok_or_else(|| ApiError::invalid("size: <width>x<height>"))
}

async fn scene_page_for(
    app: &AppState,
    headers: &HeaderMap,
    uri: &Uri,
    dir: &std::path::Path,
    src: String,
    mt: Option<String>,
) -> ApiResult<Response> {
    let q = Query::of(uri);
    let duration = q.int("duration", 1, false)?;
    let props_raw = q.get("props")?;
    if let Some(p) = &props_raw
        && p.encode_utf16().count() > 65536
    {
        return Err(ApiError::invalid(
            "props: String must contain at most 65536 character(s)",
        ));
    }
    let (_, state) = app.svc.require()?;
    inside_project(dir, &src)?;
    let props: Map<String, Value> = match props_raw {
        None => Map::new(),
        Some(p) => match serde_json::from_str::<Value>(&p) {
            Ok(Value::Object(m)) => m,
            _ => return Err(ApiError::invalid("props must be a JSON object")),
        },
    };
    // R37: scenes lay out at the size of their timeline; the studio scales the iframe.
    let p = &state.project;
    let (width, height) = page_size(&q, p)?;
    let config = json!({
        "fps": js_json_number(p.fps),
        "width": width,
        "height": height,
        "durationInFrames": duration.unwrap_or(1),
        "props": props,
    });
    let bundle = ovs_render::scene::bundle_scene(dir, &src, app.svc.scene_runtime())
        .await
        .map_err(|e| match e {
            ovs_render::scene::SceneError::MissingTool { .. } => {
                ApiError::missing_tool(e.to_string())
            }
            other => ApiError::new(
                axum::http::StatusCode::BAD_REQUEST,
                "SceneError",
                other.to_string(),
            ),
        })?;
    let origin = origin_of(headers);
    let query = match mt {
        Some(mt) if !mt.is_empty() => token_query(&mt),
        _ => String::new(),
    };
    let html = inject_scene_page(
        &bundle.html,
        &format!("{origin}/media/"),
        &query,
        Some(&config),
    );
    // An HTML scene imports the checked libraries by name.
    let html = match bundle.page_path {
        Some(_) => ovs_render::scene::at_head_start(
            &html,
            &ovs_render::scene::import_map(&format!("{origin}/media/scene-libs/"), &query),
        ),
        None => html,
    };
    let html = match bundle.markup {
        true => ovs_render::scene::opened_when_ready(&html),
        false => html,
    };
    Ok((
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        html,
    )
        .into_response())
}

/// `encodeURIComponent`'s escape set.
const COMPONENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

#[cfg(test)]
mod tests {
    use super::*;

    /// The header is split off as the header parser reads it (a byte order mark and spaces before it), so a `<head>` or
    /// `<html` written in its about is not taken for the page's: what OVS puts in goes into the page's own head.
    #[test]
    fn the_runtime_goes_after_the_header_whatever_it_says() {
        for lead in ["", "\u{feff}", "\u{feff}  \t"] {
            let page = format!(
                "{lead}<!-- ovs-effect: {{\"title\":\"T\",\"about\":\"Puts <head> and <html lang=ko> in.\",\"settings\":[]}} -->\n<!doctype html>\n<html><head><title>x</title></head><body></body></html>"
            );
            let html = inject_effect_page(&page, "http://127.0.0.1:1", "?mt=x", &json!({}));
            let header_end = html.find("-->").unwrap();
            let config = html.find("__OVS_CONFIG__").unwrap();
            let head = html.rfind("<head>").unwrap();
            let title = html.find("<title>").unwrap();
            assert!(
                header_end < head && head < config && config < title,
                "{lead:?}: {html}"
            );
            assert!(
                html.starts_with(&format!("{lead}<!-- ovs-effect:")),
                "{html}"
            );
        }
    }
}
