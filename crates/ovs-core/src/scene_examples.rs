//! `get_scene_example` (motion graphics 2, goal 6): OVS's example scenes, `playbooks/scenes/` (shipped beside the
//! binary as `playbooks/`). Each is a file (`.html`, `.tsx`) or a folder with its `index.html`; its first line says
//! what it is: `ovs-example: {"title", "about", "durationSec", "props"}` in a comment. The test suite renders every
//! one (crates/ovs-render/tests/scene_examples.rs), so what the agent copies works.
use std::path::{Path, PathBuf};

use axum::extract::Path as UrlPath;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Map, Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/scene-examples", get(list_route))
        .route("/api/scene-examples/{name}", get(one_route))
        .route("/api/scene-examples/{name}/use", post(use_route))
}

/// The playbooks folder: shipped beside the binary as `playbooks/`, in development the workspace's.
pub fn playbooks_dir() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf));
    crate::resolve_resource(
        None,
        exe_dir.as_deref(),
        "playbooks",
        "playbooks",
        |p| p.is_dir(),
        ovs_media::platform::workspace_root_from,
    )
}

/// `<playbooks>/scenes`, the example scenes.
pub fn examples_dir() -> PathBuf {
    playbooks_dir().join("scenes")
}

/// The example's main file: the file itself, or a folder's `index.html`.
fn main_file(entry: &Path) -> PathBuf {
    if entry.is_dir() {
        entry.join("index.html")
    } else {
        entry.to_path_buf()
    }
}

/// `{name, kind, title, about, durationSec, props}` of one example, or `None` when it is not one.
fn card(entry: &Path) -> Option<Value> {
    let name = entry.file_name()?.to_string_lossy().into_owned();
    let kind = if entry.is_dir() {
        "folder"
    } else if name.ends_with(".html") {
        "html"
    } else if name.ends_with(".tsx") || name.ends_with(".jsx") {
        "react"
    } else {
        return None;
    };
    let text = std::fs::read_to_string(main_file(entry)).ok()?;
    let first = text.lines().next()?;
    let meta = first
        .split_once("ovs-example:")?
        .1
        .trim()
        .trim_end_matches("-->")
        .trim();
    let Value::Object(meta) = serde_json::from_str::<Value>(meta).ok()? else {
        return None;
    };
    let mut out = Map::new();
    out.insert("name".into(), json!(name));
    out.insert("kind".into(), json!(kind));
    for k in ["title", "about", "durationSec", "props"] {
        out.insert(k.into(), meta.get(k).cloned().unwrap_or(Value::Null));
    }
    // A template of the text library: the props a person changes as controls (`fields`), and its words by language.
    for k in ["library", "fields", "ko", "i18n"] {
        if let Some(v) = meta.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    Some(Value::Object(out))
}

/// Every example, by name.
pub fn list(dir: &Path) -> Vec<Value> {
    let mut out: Vec<Value> = std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(|e| e.ok())
                .filter_map(|e| card(&e.path()))
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    out
}

/// One example with its source: `files` maps each file name to its text (a folder: every file in it).
pub fn one(dir: &Path, name: &str) -> Option<Value> {
    // Only a name the list has: never a path.
    let known = list(dir).into_iter().find(|c| c["name"] == name)?;
    let entry = dir.join(name);
    let mut files = Map::new();
    if entry.is_dir() {
        for e in std::fs::read_dir(&entry).ok()?.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.is_file()
                && let Ok(text) = std::fs::read_to_string(&p)
            {
                files.insert(e.file_name().to_string_lossy().into_owned(), json!(text));
            }
        }
    } else {
        files.insert(
            name.to_string(),
            json!(std::fs::read_to_string(&entry).ok()?),
        );
    }
    let mut v = known;
    v["files"] = Value::Object(files);
    Some(v)
}

/// Puts an example into the project as it is, and answers its card with `src`, the scene to add: its own name under
/// `scenes/`, or `<name>-2` and on when that one is there and was changed. A copy as OVS made it is used again.
pub fn use_in(project: &Path, examples: &Path, name: &str) -> std::io::Result<Option<Value>> {
    let Some(mut card) = one(examples, name) else {
        return Ok(None);
    };
    let files = match card.as_object_mut().and_then(|c| c.remove("files")) {
        Some(Value::Object(files)) => files,
        _ => return Ok(None),
    };
    let folder = card["kind"] == "folder";
    let (stem, ext) = match name.rsplit_once('.').filter(|_| !folder) {
        Some((stem, ext)) => (stem, format!(".{ext}")),
        None => (name, String::new()),
    };
    for n in 1.. {
        let to = match n {
            1 => name.to_string(),
            n => format!("{stem}-{n}{ext}"),
        };
        let at = project.join("scenes").join(&to);
        let path = |file: &str| if folder { at.join(file) } else { at.clone() };
        if !at.exists() {
            for (file, text) in &files {
                let text = text.as_str().unwrap_or_default();
                ovs_disk::write_whole(&path(file), text.as_bytes())?;
            }
        } else if !files.iter().all(|(file, text)| {
            std::fs::read_to_string(path(file)).is_ok_and(|now| Some(now.as_str()) == text.as_str())
        }) {
            continue;
        }
        card["src"] = json!(format!("scenes/{to}"));
        return Ok(Some(card));
    }
    Ok(None)
}

async fn use_route(
    State(app): State<AppState>,
    UrlPath(name): UrlPath<String>,
) -> ApiResult<Json<Value>> {
    let (dir, _) = app.svc.require()?;
    let n = name.clone();
    tokio::task::spawn_blocking(move || use_in(&dir, &examples_dir(), &n))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(format!("the scene could not be written: {e}")))?
        .map(Json)
        .ok_or_else(|| no_example(&name))
}

fn no_example(name: &str) -> ApiError {
    ApiError::not_found(format!(
        "no example scene {name}: get_scene_example without a name lists them"
    ))
}

async fn list_route() -> ApiResult<Json<Value>> {
    let v = tokio::task::spawn_blocking(|| list(&examples_dir()))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "examples": v })))
}

async fn one_route(UrlPath(name): UrlPath<String>) -> ApiResult<Json<Value>> {
    let n = name.clone();
    tokio::task::spawn_blocking(move || one(&examples_dir(), &n))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map(Json)
        .ok_or_else(|| no_example(&name))
}
