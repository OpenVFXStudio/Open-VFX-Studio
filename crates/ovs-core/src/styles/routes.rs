//! The styles API ([`super::store`] on disk, the project's `stylePin` through ops).
//!
//! - `GET /api/styles` → `{styles: [{id, name, version, description, look, change, at}], pin}`: every style's newest
//!   version by name (`look` the file of its first look picture, or null) and this project's pin ([`pin_view`]).
//! - `GET /api/styles/{id}?version=` → one version in full (the newest without `version`), plus `versions: [{version,
//!   change, at, by}]` and `have` ([`have`]: what this PC has of its needs).
//! - `GET /api/styles/{id}/ref/{file}?max=` → a reference picture; with `max` (pixels, 16 to 8192) a PNG at most that
//!   big on its long side, for an agent to look at (ffmpeg: `-max_pixels` 8192², 15 s at most; else 500).
//! - `POST /api/styles` `{name, description?, doc, words?, data?, refs?, needs?, change?, from?, actor?}` → the style.
//!   Each ref is `{asset | path | styleRef: {style, file}, kind?, label?}` ([`refs_of`]); no project is needed except
//!   for an `asset`.
//! - `POST /api/styles/{id}/edit` `{description?, doc?, words?, data?, refs?, needs?, change, actor?}` → the new
//!   version (`refs` the whole new list; a picture the style keeps is `{file}`).
//! - `POST /api/styles/{id}/copy` `{name, version?, …the edit fields, change?, actor?}` → the new style.
//! - `POST /api/styles/{id}/rename` `{name, actor?}` → the style.
//! - `DELETE /api/styles/{id}` `{actor?}` → `{removed}`; an agent gets 403.
//! - `POST /api/styles/{id}/use` `{version?, actor?}` and `POST /api/styles/stop-using` `{actor?}` → `{pin}`: the
//!   project's pin set or removed, one undoable step (`Use style <name>`, `Update style <name>` when it moves to
//!   another version of the same style, `Stop using style <name>`).
//!
//! - `POST /api/styles/{id}/export` `{path, version?, actor?}` → `{path}`: a `.ovsstyle` file written at `path` (a
//!   full path outside the OVS home ending in `.ovsstyle`, any case, else 400; not there yet: 409 `Exists`)
//!   ([`super::share::export`]).
//! - `POST /api/styles/import` `{path, name?, actor?}` → the new style ([`super::share::import`]); a taken name is 409
//!   `StyleExists` with `next`, the first free `<name> (2)`, `<name> (3)`, ….
//!
//! A style that is not there is 404 `StyleNotFound` on every route ([`store::not_found`]); one the open project uses
//! that was deleted is 404 `StyleDeleted` (with its last name) on `GET /api/styles/{id}` and `use`.
//!
//! Create, edit, copy, rename, export and import are refused to agents after the user's Stop (409 `Stopped`). Every
//! save, edit, copy, rename, import and removal sends `{type: "styles", actor, style, what}` (the id
//! touched; `what`: created, edited, copied, renamed, removed or imported).
use std::path::PathBuf;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use indexmap::IndexMap;
use ovs_project::{Actor, ActorKind, AssetKind, StylePin};
use serde_json::{Map, Value, json};

use super::store::{self, Draft, Edit};
use super::{Needs, RefKind, RefSource, Style, StyleFrom};
use crate::errors::{ApiError, ApiResult};
use crate::events::StyleChange;
use crate::routes::{Body, Fields, Query};
use crate::server::AppState;
use crate::service::{ProjectService, default_actor};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/styles", get(list).post(create))
        .route("/api/styles/stop-using", post(stop_using))
        .route("/api/styles/sources", get(sources))
        .route("/api/styles/{id}", get(one).delete(remove))
        .route("/api/styles/{id}/ref/{file}", get(picture))
        .route("/api/styles/{id}/edit", post(edit))
        .route("/api/styles/{id}/copy", post(copy))
        .route("/api/styles/{id}/rename", post(rename))
        .route("/api/styles/{id}/use", post(use_style))
        .route("/api/styles/{id}/export", post(export))
        .route("/api/styles/import", post(import))
}

type J = ApiResult<Json<Value>>;

fn join_err(e: tokio::task::JoinError) -> ApiError {
    ApiError::internal(e.to_string())
}

/// Tells the studio the styles changed, and who changed them (an agent's change brings a toast).
/// Sends `{type: "styles", actor, style, what}`: who changed which style, and how.
fn changed(app: &AppState, actor: &Actor, style: &str, what: StyleChange) {
    app.svc.emit(&crate::events::CoreEvent::Styles {
        actor: Some(actor.clone()),
        style: Some(style.to_string()),
        what: Some(what),
    });
}

/// A body's keys must be among `keys`.
fn only(b: &Value, keys: &[&str], at: &str) -> ApiResult<()> {
    match b
        .as_object()
        .into_iter()
        .flat_map(|o| o.keys())
        .find(|k| !keys.contains(&k.as_str()))
    {
        Some(k) => Err(ApiError::invalid(format!("{at}{k}: Unrecognized key"))),
        None => Ok(()),
    }
}

/// `key` of `b`, unless absent or null.
fn given<'a>(b: &'a Value, key: &str) -> Option<&'a Value> {
    b.get(key).filter(|v| !v.is_null())
}

/// 404 `StyleDeleted` when the open project uses style `id` (which then was deleted), else 404 `StyleNotFound`
/// ([`store::not_found`]): what a route answers for a style that is not there.
fn gone(home: &std::path::Path, svc: &ProjectService, id: &str) -> ApiError {
    let pinned = svc
        .require()
        .ok()
        .and_then(|(_, s)| s.project.style_pin.clone())
        .is_some_and(|p| p.id == id);
    if pinned {
        deleted(home, id)
    } else {
        store::not_found(id)
    }
}

/// 404 `StyleDeleted`: this project uses style `id`, which the user deleted since (named by its last name).
fn deleted(home: &std::path::Path, id: &str) -> ApiError {
    let name = store::retired_name(home, id).unwrap_or_else(|| id.to_string());
    ApiError::new(
        StatusCode::NOT_FOUND,
        "StyleDeleted",
        format!(
            "the style {name} this project uses was deleted: stop using it, or choose another style or save a new one."
        ),
    )
    .with_fields(json!({ "style": id, "name": name, "whyCode": "styleDeleted" }))
}

/// The open project's pin as the API shows it: `{id, name, version, updateAvailable, deleted}` (`name` the style's,
/// else its last name when it was deleted, else its id), or null without a project or a pin.
pub fn pin_view(home: &std::path::Path, svc: &ProjectService) -> Value {
    let Some(p) = svc
        .require()
        .ok()
        .and_then(|(_, s)| s.project.style_pin.clone())
    else {
        return Value::Null;
    };
    match store::get(home, &p.id) {
        Some(s) => json!({
            "id": p.id, "name": s.name, "version": p.version, "updateAvailable": s.version > p.version,
            "deleted": false,
        }),
        None => json!({
            "id": p.id, "name": store::retired_name(home, &p.id).unwrap_or_else(|| p.id.clone()),
            "version": p.version, "updateAvailable": false, "deleted": true,
        }),
    }
}

/// A style as the list shows it.
fn listed(s: &Style) -> Value {
    json!({
        "id": s.id, "name": s.name, "version": s.version, "description": s.description,
        "look": s.refs.iter().find(|r| r.kind == RefKind::Look).map(|r| &r.file),
        "change": s.change, "at": s.at,
    })
}

async fn list(State(app): State<AppState>) -> J {
    let (home, svc) = (app.models.paths.home.clone(), app.svc.clone());
    let out = tokio::task::spawn_blocking(move || {
        let styles: Vec<Value> = store::list(&home).iter().map(listed).collect();
        json!({ "styles": styles, "pin": pin_view(&home, &svc) })
    })
    .await
    .map_err(join_err)?;
    Ok(Json(out))
}

/// The same name, as people mean it.
fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// What this PC has of `s`'s needs: models installed (by id, else by name), looks and techniques by name.
fn have(m: &crate::models::Models, s: &Style) -> Value {
    let recipes = if s.needs.models.iter().any(|n| n.id.is_none()) {
        m.recipes()
    } else {
        vec![]
    };
    let models: Vec<Value> = s
        .needs
        .models
        .iter()
        .map(|n| {
            let installed = match &n.id {
                Some(id) => m.installed(id),
                None => recipes
                    .iter()
                    .filter(|r| same(&r.name, &n.name))
                    .any(|r| m.installed(&r.id)),
            };
            json!({ "name": n.name, "installed": installed })
        })
        .collect();
    let home = &m.paths.home;
    let looks = if s.needs.looks.is_empty() {
        vec![]
    } else {
        crate::looks::store::list(home)
    };
    let techniques = if s.needs.techniques.is_empty() {
        vec![]
    } else {
        crate::techniques::store::list(home)
    };
    json!({
        "models": models,
        "looks": s.needs.looks.iter().map(|n| json!({
            "name": n.name, "have": looks.iter().any(|l| same(&l.name, &n.name)),
        })).collect::<Vec<_>>(),
        "techniques": s.needs.techniques.iter().map(|n| json!({
            "name": n.name, "have": techniques.iter().any(|t| same(&t.name, &n.name)),
        })).collect::<Vec<_>>(),
    })
}

/// One version of a style in full, with every version's line and what this PC has of its needs.
async fn one(State(app): State<AppState>, Path(id): Path<String>, uri: axum::http::Uri) -> J {
    let version = Query::of(&uri).int("version", 1, false)?;
    let (m, svc) = (app.models.clone(), app.svc.clone());
    let out = tokio::task::spawn_blocking(move || {
        let home = &m.paths.home;
        let Some(newest) = store::get(home, &id) else {
            return Err(gone(home, &svc, &id));
        };
        let s = match version {
            Some(n) => u32::try_from(n)
                .ok()
                .and_then(|n| store::get_version(home, &id, n))
                .ok_or_else(|| ApiError::not_found(format!("style {id} has no version {n}")))?,
            None => newest,
        };
        let versions: Vec<Value> = store::versions(home, &id)
            .into_iter()
            .filter_map(|n| store::get_version(home, &id, n))
            .map(|v| json!({ "version": v.version, "change": v.change, "at": v.at, "by": v.by }))
            .collect();
        let mut v = json!(s);
        v["versions"] = json!(versions);
        v["have"] = have(&m, &s);
        Ok::<_, ApiError>(v)
    })
    .await
    .map_err(join_err)??;
    Ok(Json(out))
}

/// A reference picture of a style (a file in its `refs/` named by its hash), else 404. With `?max=<px>` (16 or more;
/// over 8192 is 8192) it comes as a PNG at most that many pixels on its long side, its shape kept and never made bigger
/// ([`small_picture`]), for an agent to look at.
async fn picture(
    State(app): State<AppState>,
    Path((id, file)): Path<(String, String)>,
    uri: axum::http::Uri,
) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse;
    let max = Query::of(&uri).int("max", 16, false)?;
    let content_type = match file.rsplit_once('.').map(|(_, e)| e) {
        Some("png") => "image/png",
        Some("jpg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => return Err(ApiError::not_found(format!("no picture {file}"))),
    };
    let home = app.models.paths.home.clone();
    let path = tokio::task::spawn_blocking(move || {
        store::ref_path(&home, &id, &file)
            .ok_or_else(|| ApiError::not_found(format!("style {id} has no picture {file}")))
    })
    .await
    .map_err(join_err)??;
    let (bytes, content_type) = match max {
        Some(max) => (small_picture(&path, max.min(SMALL_MAX)).await?, "image/png"),
        None => (
            tokio::fs::read(&path)
                .await
                .map_err(|e| ApiError::internal(e.to_string()))?,
            content_type,
        ),
    };
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, content_type),
            (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response())
}

/// The largest `?max=` (a larger one is held here).
const SMALL_MAX: i64 = 8192;
/// ffmpeg decodes no picture with more pixels than this (`-max_pixels`, 8192 × 8192).
const SMALL_MAX_PIXELS: i64 = SMALL_MAX * SMALL_MAX;
/// How long ffmpeg may take to make a picture small; it is killed then.
const SMALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// A temporary file, removed when this is dropped: on every way out, a request dropped halfway included.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The picture at `src` as a PNG at most `max` pixels on its long side (never made bigger), made by ffmpeg into a
/// temporary file that is removed after. The picture is another person's file (a style may be imported), so ffmpeg
/// reads it as one picture file of the kind its name says (`image2`, no pattern, only the `file` protocol), decodes
/// none over [`SMALL_MAX_PIXELS`], and is killed after [`SMALL_TIMEOUT`].
async fn small_picture(src: &std::path::Path, max: i64) -> ApiResult<Vec<u8>> {
    let ffmpeg = tokio::task::spawn_blocking(ovs_media::ffmpeg_path)
        .await
        .map_err(join_err)??;
    let out = TempFile(
        std::env::temp_dir().join(format!("ovs-style-ref-{}.png", crate::jobs::random_uuid())),
    );
    let pixels = SMALL_MAX_PIXELS.to_string();
    let mut args: Vec<std::ffi::OsString> = [
        "-y",
        "-hide_banner",
        "-v",
        "error",
        "-max_pixels",
        &pixels,
        "-protocol_whitelist",
        "file",
        "-f",
        "image2",
        "-pattern_type",
        "none",
        "-i",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    args.push(src.as_os_str().to_owned());
    let scale =
        format!("scale=w='min(iw,{max})':h='min(ih,{max})':force_original_aspect_ratio=decrease");
    for a in [
        "-frames:v",
        "1",
        "-vf",
        &scale,
        "-c:v",
        "png",
        "-f",
        "image2",
    ] {
        args.push(a.into());
    }
    args.push(out.0.clone().into_os_string());
    // On expiry the run is dropped, and with it ffmpeg (killed on drop).
    tokio::time::timeout(
        SMALL_TIMEOUT,
        ovs_media::run(&ffmpeg, &args, ovs_media::RunOpts::default()),
    )
    .await
    .map_err(|_| {
        ApiError::internal(format!(
            "ffmpeg took over {} s to make the picture small, and was stopped",
            SMALL_TIMEOUT.as_secs()
        ))
    })??;
    tokio::fs::read(&out.0)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

/// Where a picture of a new version may come from: a style's own pictures (`{file}`) only on an edit or a copy.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kept {
    No,
    Yes,
}

const REF_SOURCES: &[&str] = &["asset", "path", "styleRef", "file"];

/// Reads a picture file for ref `i`: a regular file outside the OVS home, at most 8 MB (its kind is sniffed by the
/// store).
async fn read_picture(app: &AppState, i: usize, file: PathBuf) -> ApiResult<Vec<u8>> {
    let bad = |why: String| ApiError::invalid(format!("refs[{i}]: {why}"));
    for home in [&app.home, &app.models.paths.home] {
        if crate::routes::media::inside_dir(home, &file).await {
            return Err(bad(format!(
                "{} is inside the OVS home folder, which is never read for a picture: copy it elsewhere first",
                file.display()
            )));
        }
    }
    let meta = tokio::fs::metadata(&file)
        .await
        .ok()
        .filter(|m| m.is_file())
        .ok_or_else(|| bad(format!("there is no picture file at {}", file.display())))?;
    if meta.len() > store::MAX_REF_BYTES as u64 {
        return Err(bad(format!(
            "over 8 MB ({} bytes); a picture is at most {} bytes",
            meta.len(),
            store::MAX_REF_BYTES
        )));
    }
    let bytes = tokio::fs::read(&file)
        .await
        .map_err(|e| bad(format!("{} cannot be read ({e})", file.display())))?;
    if bytes.len() > store::MAX_REF_BYTES {
        return Err(bad("over 8 MB".into()));
    }
    Ok(bytes)
}

/// The pictures of a new version from `v` (a list): each `{asset}` (a picture asset of the open project), `{path}` (a
/// picture file anywhere but the OVS home), `{styleRef: {style, file}}` (a picture of a style) or, when `kept`
/// allows, `{file}` (one this style keeps); with `kind` (`look | cast | other`, default `other`) and `label`. 400
/// `refs[<i>]: <why>` for the first bad one.
async fn refs_of(app: &AppState, v: &Value, kept: Kept) -> ApiResult<Vec<RefSource>> {
    let Value::Array(list) = v else {
        return Err(ApiError::invalid("refs: a list of pictures"));
    };
    if list.len() > store::MAX_REFS {
        return Err(ApiError::invalid(format!(
            "refs: at most {} pictures, not {}",
            store::MAX_REFS,
            list.len()
        )));
    }
    let mut out = Vec::with_capacity(list.len());
    for (i, r) in list.iter().enumerate() {
        let at = format!("refs[{i}]");
        let bad = |why: &str| ApiError::invalid(format!("{at}: {why}"));
        let f = Fields::at(r, &at)?;
        only(
            r,
            &["asset", "path", "styleRef", "file", "kind", "label"],
            &format!("{at}."),
        )?;
        let kind = match f.opt_str("kind")?.as_deref() {
            None | Some("other") => RefKind::Other,
            Some("look") => RefKind::Look,
            Some("cast") => RefKind::Cast,
            Some(k) => {
                return Err(bad(&format!("kind {k:?} is not one of look, cast, other")));
            }
        };
        let label = f.opt_str_len("label", 0, None)?.unwrap_or_default();
        let sources: Vec<&str> = REF_SOURCES
            .iter()
            .copied()
            .filter(|k| given(r, k).is_some())
            .collect();
        let source = match sources.as_slice() {
            [one] => *one,
            [] => {
                return Err(bad(
                    "give the picture as asset (a project asset), path (a file) or styleRef (another style's)",
                ));
            }
            _ => {
                return Err(bad(&format!(
                    "one picture each: give only one of {}",
                    sources.join(", ")
                )));
            }
        };
        let bytes = match source {
            "file" => {
                if kept == Kept::No {
                    return Err(bad(
                        "a new style keeps no pictures yet: give a path, an asset or another style's picture \
                         (styleRef)",
                    ));
                }
                out.push(RefSource::Kept {
                    file: f.str("file")?,
                    kind,
                    label,
                });
                continue;
            }
            "path" => {
                let p = PathBuf::from(f.str("path")?);
                if !p.is_absolute() {
                    return Err(bad("path: the full path of a picture file"));
                }
                read_picture(app, i, p).await?
            }
            "asset" => {
                let id = f.str("asset")?;
                let Ok((dir, state)) = app.svc.require() else {
                    return Err(bad(&format!(
                        "the asset {id} needs an open project (give the picture as a path instead)"
                    )));
                };
                let a = state
                    .project
                    .assets
                    .get(&id)
                    .ok_or_else(|| bad(&format!("this project has no asset {id}")))?;
                if a.kind != AssetKind::Image {
                    return Err(bad(&format!("the asset {id} is not a picture")));
                }
                read_picture(app, i, crate::import::resolve(&dir, &a.path)).await?
            }
            _ => {
                let sr = Fields::at(&r["styleRef"], &format!("{at}.styleRef"))?;
                only(
                    &r["styleRef"],
                    &["style", "file"],
                    &format!("{at}.styleRef."),
                )?;
                let (style, file) = (sr.str("style")?, sr.str("file")?);
                let home = app.models.paths.home.clone();
                let (s2, f2) = (style.clone(), file.clone());
                let p = tokio::task::spawn_blocking(move || store::ref_path(&home, &s2, &f2))
                    .await
                    .map_err(join_err)?
                    .ok_or_else(|| bad(&format!("the style {style} has no picture {file}")))?;
                tokio::fs::read(&p)
                    .await
                    .map_err(|e| bad(&format!("the picture {file} cannot be read ({e})")))?
            }
        };
        out.push(RefSource::Bytes { bytes, kind, label });
    }
    Ok(out)
}

/// `words`: `{key: text}`.
fn words_of(b: &Value) -> ApiResult<Option<IndexMap<String, String>>> {
    match given(b, "words") {
        None => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|_| {
            ApiError::invalid("words: an object of named prompt words, each a string")
        }),
    }
}

/// `data`: a JSON object.
fn data_of(b: &Value) -> ApiResult<Option<Map<String, Value>>> {
    match given(b, "data") {
        None => Ok(None),
        Some(Value::Object(o)) => Ok(Some(o.clone())),
        Some(_) => Err(ApiError::invalid("data: a JSON object")),
    }
}

/// `needs`: `{models: [{id?, name, why}], looks: [{name, why}], techniques: [{name, what}], voices: [{name, what}]}`.
fn needs_of(b: &Value) -> ApiResult<Option<Needs>> {
    match given(b, "needs") {
        None => Ok(None),
        Some(v) => {
            only(v, &["models", "looks", "techniques", "voices"], "needs.")?;
            serde_json::from_value(v.clone()).map(Some).map_err(|e| {
                ApiError::invalid(format!(
                    "needs: {{models: [{{id?, name, why}}], looks: [{{name, why}}], techniques: [{{name, what}}], \
                     voices: [{{name, what}}]}} ({e})"
                ))
            })
        }
    }
}

/// An optional string that may be empty (null is absent).
fn text_of(b: &Value, key: &str) -> ApiResult<Option<String>> {
    match given(b, key) {
        None => Ok(None),
        Some(_) => Fields::of(b)?.opt_str_len(key, 0, None),
    }
}

/// The actor of a write (the user when none is given), refused after the user's Stop when it is an agent.
fn writer(app: &AppState, b: &Value) -> ApiResult<Actor> {
    let actor = Fields::of(b)?
        .opt_actor("actor")?
        .unwrap_or_else(default_actor);
    app.svc.check_stopped(&actor)?;
    Ok(actor)
}

const EDIT_FIELDS: &[&str] = &[
    "description",
    "doc",
    "words",
    "data",
    "refs",
    "needs",
    "change",
    "actor",
];

/// The fields of an edit or a copy (`change` as given, maybe empty).
async fn edit_of(app: &AppState, b: &Value, by: &Actor) -> ApiResult<Edit> {
    let refs = match given(b, "refs") {
        Some(v) => Some(refs_of(app, v, Kept::Yes).await?),
        None => None,
    };
    Ok(Edit {
        description: text_of(b, "description")?,
        doc: text_of(b, "doc")?,
        words: words_of(b)?,
        data: data_of(b)?,
        refs,
        needs: needs_of(b)?,
        change: text_of(b, "change")?.unwrap_or_default(),
        from: None,
        by: Some(by.clone()),
    })
}

async fn create(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    only(
        &b,
        &[
            "name",
            "description",
            "doc",
            "words",
            "data",
            "refs",
            "needs",
            "change",
            "from",
            "actor",
        ],
        "",
    )?;
    let actor = writer(&app, &b)?;
    let name = f.str("name")?;
    let doc = f.str("doc")?;
    let from: Option<StyleFrom> = match given(&b, "from") {
        None => None,
        Some(v) => Some(serde_json::from_value(v.clone()).map_err(|e| {
            ApiError::invalid(format!(
                "from: {{project?: {{name, dir}}, import?: {{file}}}} ({e})"
            ))
        })?),
    };
    let refs = match given(&b, "refs") {
        Some(v) => refs_of(&app, v, Kept::No).await?,
        None => vec![],
    };
    let draft = Draft {
        description: text_of(&b, "description")?,
        doc,
        words: words_of(&b)?.unwrap_or_default(),
        data: data_of(&b)?,
        refs,
        needs: needs_of(&b)?.unwrap_or_default(),
        change: text_of(&b, "change")?,
        from,
        by: Some(actor.clone()),
    };
    let home = app.models.paths.home.clone();
    let s = tokio::task::spawn_blocking(move || store::create(&home, &name, draft))
        .await
        .map_err(join_err)??;
    changed(&app, &actor, &s.id, StyleChange::Created);
    Ok(Json(json!(s)))
}

/// 404 `StyleNotFound` unless there is a style `id`: checked before an edit's or a copy's pictures are read.
async fn must_exist(app: &AppState, id: &str) -> ApiResult<()> {
    let (h, i) = (app.models.paths.home.clone(), id.to_string());
    match tokio::task::spawn_blocking(move || store::get(&h, &i))
        .await
        .map_err(join_err)?
    {
        Some(_) => Ok(()),
        None => Err(store::not_found(id)),
    }
}

async fn edit(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    Fields::of(&b)?;
    only(&b, EDIT_FIELDS, "")?;
    let actor = writer(&app, &b)?;
    let home = app.models.paths.home.clone();
    must_exist(&app, &id).await?;
    let e = edit_of(&app, &b, &actor).await?;
    let s = tokio::task::spawn_blocking(move || store::edit(&home, &id, e))
        .await
        .map_err(join_err)??;
    changed(&app, &actor, &s.id, StyleChange::Edited);
    Ok(Json(json!(s)))
}

async fn copy(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let mut keys = EDIT_FIELDS.to_vec();
    keys.extend(["name", "version"]);
    only(&b, &keys, "")?;
    let actor = writer(&app, &b)?;
    let name = f.str("name")?;
    let version = f
        .opt_num("version", Some(1))?
        .map(|n| u32::try_from(n as i64).unwrap_or(u32::MAX));
    must_exist(&app, &id).await?;
    let e = edit_of(&app, &b, &actor).await?;
    let home = app.models.paths.home.clone();
    let s = tokio::task::spawn_blocking(move || store::copy(&home, &id, version, &name, e))
        .await
        .map_err(join_err)??;
    changed(&app, &actor, &s.id, StyleChange::Copied);
    Ok(Json(json!(s)))
}

async fn rename(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    only(&b, &["name", "actor"], "")?;
    let actor = writer(&app, &b)?;
    let name = f.str("name")?;
    let home = app.models.paths.home.clone();
    let s = tokio::task::spawn_blocking(move || store::rename(&home, &id, &name))
        .await
        .map_err(join_err)??;
    changed(&app, &actor, &s.id, StyleChange::Renamed);
    Ok(Json(json!(s)))
}

/// Only the user deletes styles: an agent is refused.
async fn remove(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    only(&b, &["actor"], "")?;
    let actor = Fields::of(&b)?
        .opt_actor("actor")?
        .unwrap_or_else(default_actor);
    if actor.kind == ActorKind::Agent {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Forbidden",
            "Only the user deletes styles (in Settings › Styles).",
        ));
    }
    let home = app.models.paths.home.clone();
    let rid = id.clone();
    tokio::task::spawn_blocking(move || store::remove(&home, &rid))
        .await
        .map_err(join_err)??;
    changed(&app, &actor, &id, StyleChange::Removed);
    Ok(Json(json!({ "removed": id })))
}

/// Pins the open project to a version of style `id` (the newest by default), one undoable step; nothing changes
/// when it is pinned there already.
async fn use_style(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    only(&b, &["version", "actor"], "")?;
    let actor = writer(&app, &b)?;
    let version = f
        .opt_num("version", Some(1))?
        .map(|n| u32::try_from(n as i64).unwrap_or(u32::MAX));
    let (home, svc) = (app.models.paths.home.clone(), app.svc.clone());
    let out = tokio::task::spawn_blocking(move || {
        let (_, state) = svc.require()?;
        let current = state.project.style_pin.clone();
        let Some(newest) = store::get(&home, &id) else {
            return Err(gone(&home, &svc, &id));
        };
        let target = match version {
            Some(n) => store::get_version(&home, &id, n).ok_or_else(|| {
                ApiError::not_found(format!("the style {} has no version {n}", newest.name))
            })?,
            None => newest,
        };
        let want = StylePin {
            id: id.clone(),
            version: target.version,
        };
        if current.as_ref() != Some(&want) {
            let what = if current.as_ref().is_some_and(|p| p.id == id) {
                "Update"
            } else {
                "Use"
            };
            svc.apply(
                &[json!({ "op": "setStylePin", "style": id, "version": target.version })],
                &actor,
                None,
                Some(&format!("{what} style {}", target.name)),
                None,
            )?;
        }
        Ok::<_, ApiError>(json!({ "pin": pin_view(&home, &svc) }))
    })
    .await
    .map_err(join_err)??;
    Ok(Json(out))
}

/// What the open project offers for "save as style" ([`super::sources::gather`]).
async fn sources(State(app): State<AppState>) -> J {
    let (home, svc, chat) = (
        app.models.paths.home.clone(),
        app.svc.clone(),
        app.chat.clone(),
    );
    let out = tokio::task::spawn_blocking(move || super::sources::gather(&home, &svc, &chat))
        .await
        .map_err(join_err)??;
    Ok(Json(out))
}

/// Removes the open project's pin, one undoable step; nothing changes when there is none.
async fn stop_using(State(app): State<AppState>, Body(b): Body) -> J {
    Fields::of(&b)?;
    only(&b, &["actor"], "")?;
    let actor = writer(&app, &b)?;
    let (home, svc) = (app.models.paths.home.clone(), app.svc.clone());
    let out = tokio::task::spawn_blocking(move || {
        let (_, state) = svc.require()?;
        if let Some(p) = &state.project.style_pin {
            let name = store::get(&home, &p.id)
                .map(|s| s.name)
                .or_else(|| store::retired_name(&home, &p.id))
                .unwrap_or_else(|| p.id.clone());
            svc.apply(
                &[json!({ "op": "removeStylePin" })],
                &actor,
                None,
                Some(&format!("Stop using style {name}")),
                None,
            )?;
        }
        Ok::<_, ApiError>(json!({ "pin": pin_view(&home, &svc) }))
    })
    .await
    .map_err(join_err)??;
    Ok(Json(out))
}

/// `key` of `b`: a full path outside the OVS home. For a file to `write` its folder is checked (the file is not there
/// yet), else the file itself.
async fn outside_home(app: &AppState, b: &Value, key: &str, write: bool) -> ApiResult<PathBuf> {
    let p = PathBuf::from(Fields::of(b)?.str(key)?);
    if !p.is_absolute() {
        return Err(ApiError::invalid(format!(
            "{key}: the full path of a .ovsstyle file"
        )));
    }
    let at = if write {
        p.parent().map(PathBuf::from).unwrap_or_else(|| p.clone())
    } else {
        p.clone()
    };
    for home in [&app.home, &app.models.paths.home] {
        if crate::routes::media::inside_dir(home, &at).await {
            return Err(ApiError::invalid(format!(
                "{key}: {} is inside the OVS home folder; choose a place outside it",
                p.display()
            )));
        }
    }
    Ok(p)
}

/// Writes a version of style `id` as a `.ovsstyle` file; a read of the store, so no event.
async fn export(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    only(&b, &["path", "version", "actor"], "")?;
    writer(&app, &b)?;
    let version = f
        .opt_num("version", Some(1))?
        .map(|n| u32::try_from(n as i64).unwrap_or(u32::MAX));
    let dest = outside_home(&app, &b, "path", true).await?;
    let home = app.models.paths.home.clone();
    let out = tokio::task::spawn_blocking(move || super::share::export(&home, &id, version, &dest))
        .await
        .map_err(join_err)??;
    Ok(Json(json!({ "path": out })))
}

/// Makes a new style from a `.ovsstyle` file.
async fn import(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    only(&b, &["path", "name", "actor"], "")?;
    let actor = writer(&app, &b)?;
    let name = f.opt_str("name")?;
    let src = outside_home(&app, &b, "path", false).await?;
    let home = app.models.paths.home.clone();
    let by = actor.clone();
    let s = tokio::task::spawn_blocking(move || super::share::import(&home, &src, name, Some(by)))
        .await
        .map_err(join_err)??;
    changed(&app, &actor, &s.id, StyleChange::Imported);
    Ok(Json(json!(s)))
}
