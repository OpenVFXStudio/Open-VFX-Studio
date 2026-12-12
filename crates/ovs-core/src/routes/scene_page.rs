//! `GET /media/scene-page`: the studio preview's scene page (R20/R26/C2), port of the scene-page route and
//! `injectScenePage` of `routes.ts`. The sandbox CSP is added by `auth::media_headers` (keyed on this route).
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::{Map, Value, json};

use ovs_render::js::js_json_number;

use super::Query;
use super::media::inside_project;
use crate::errors::{ApiError, ApiResult};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/media/scene-page", get(scene_page))
        .route(crate::auth::SCENE_PATH_ROUTE, get(scene_at_path))
        .route("/media/scene-libs/{file}", get(scene_lib))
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
        "window.addEventListener('message',function(e){var d=e.data;if(e.source!==window.parent||!d||d.type!=='ovs:seek')return;",
        "var done=function(err){window.parent.postMessage({type:'ovs:seeked',id:d.id,frame:d.frame,error:err?String(err):null,forwardOnly:!!(window.__ovs&&window.__ovs.forwardOnly)},'*')};",
        "Promise.resolve(window.__ovs&&window.__ovs.ready).catch(function(){}).then(function(){return d.props?window.__ovs.setProps(d.props):0}).then(function(){return window.__ovs.seek(d.frame)}).then(function(){done()},done)});",
    );
    let cfg = config
        .map(|c| format!("globalThis.__OVS_CONFIG__={};", lit(c)))
        .unwrap_or_default();
    let inject = format!(
        "<script>globalThis.__OVS_ASSET_BASE__={};globalThis.__OVS_ASSET_QUERY__={};{cfg}{bridge}</script>",
        lit(&json!(asset_base)),
        lit(&json!(asset_query)),
    );
    // First in the head (never before the doctype, which would switch the page to quirks mode).
    ovs_render::scene::at_head_start(html, &inject)
}

/// `/media/__ovs__/<mt>/<path>`: with `?scene=1` the scene page of `<path>` (a folder without its trailing slash is
/// sent to the one with it, so relative URLs resolve inside it); otherwise the project file, for the page's
/// relative URLs. The token in the path was checked by `auth::authorize`.
async fn scene_at_path(
    State(app): State<AppState>,
    axum::extract::Path((mt, rest)): axum::extract::Path<(String, String)>,
    headers: HeaderMap,
    uri: Uri,
) -> ApiResult<Response> {
    if !crate::auth::wants_scene_page(&uri) {
        return super::media::media_file(&app, &rest, &headers).await;
    }
    let (dir, _) = app.svc.require()?;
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
    scene_page_for(&app, &headers, &uri, src, Some(mt)).await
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
    scene_page_for(&app, &headers, &uri, src, mt).await
}

async fn scene_page_for(
    app: &AppState,
    headers: &HeaderMap,
    uri: &Uri,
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
    let (dir, state) = app.svc.require()?;
    inside_project(&dir, &src)?;
    let props: Map<String, Value> = match props_raw {
        None => Map::new(),
        Some(p) => match serde_json::from_str::<Value>(&p) {
            Ok(Value::Object(m)) => m,
            _ => return Err(ApiError::invalid("props must be a JSON object")),
        },
    };
    // R37: scenes lay out at the project size; the studio scales the iframe.
    let p = &state.project;
    let config = json!({
        "fps": js_json_number(p.fps),
        "width": p.width,
        "height": p.height,
        "durationInFrames": duration.unwrap_or(1),
        "props": props,
    });
    let bundle = ovs_render::scene::bundle_scene(&dir, &src, app.svc.scene_runtime())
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
    let origin = format!(
        "http://{}",
        headers
            .get(header::HOST)
            .and_then(|h| h.to_str().ok())
            .unwrap_or_default()
    );
    let query = match mt {
        Some(mt) if !mt.is_empty() => format!(
            "?mt={}",
            percent_encoding::utf8_percent_encode(&mt, COMPONENT)
        ),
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
