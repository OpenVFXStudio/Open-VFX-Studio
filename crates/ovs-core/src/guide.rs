//! `get_guide`: the agent guide's topics (`playbooks/guide/<topic>.md`, shipped beside the binary as `playbooks/`). The
//! main guide (`playbooks/AGENTS.md`, also the Claude Code skill) stays short and names the topics; agents read one
//! before that kind of work. One source for Claude Code, Codex and the in-app agent. Each file's first line says what
//! it is: `<!-- ovs-guide: {"title", "about"} -->`.
use std::path::{Path, PathBuf};

use axum::extract::Path as UrlPath;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/guide", get(list_route))
        .route("/api/guide/{topic}", get(one_route))
}

/// `<playbooks>/guide`.
pub fn guide_dir() -> PathBuf {
    crate::scene_examples::examples_dir()
        .parent()
        .map(|p| p.join("guide"))
        .unwrap_or_default()
}

/// A topic file's `{title, about}` and its text without the header line.
fn read(file: &Path) -> Option<(Value, String)> {
    let text = std::fs::read_to_string(file).ok()?.replace("\r\n", "\n");
    let (first, rest) = text.split_once('\n')?;
    let meta = first
        .split_once("ovs-guide:")?
        .1
        .trim()
        .trim_end_matches("-->")
        .trim();
    let meta: Value = serde_json::from_str(meta).ok()?;
    meta.get("title")?.as_str()?;
    Some((meta, rest.trim_start().to_string()))
}

/// Every topic: `{name, title, about}`, by name.
pub fn list(dir: &Path) -> Vec<Value> {
    let mut out: Vec<Value> = std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(|e| e.ok())
                .filter_map(|e| {
                    let p = e.path();
                    let name = p.file_name()?.to_str()?.strip_suffix(".md")?.to_string();
                    let (meta, _) = read(&p)?;
                    Some(json!({ "name": name, "title": meta["title"], "about": meta["about"] }))
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    out
}

/// One topic with its text; only a name the list has (never a path).
pub fn one(dir: &Path, topic: &str) -> Option<Value> {
    let mut card = list(dir).into_iter().find(|t| t["name"] == topic)?;
    let (_, text) = read(&dir.join(format!("{topic}.md")))?;
    card["text"] = json!(text);
    Some(card)
}

async fn list_route() -> ApiResult<Json<Value>> {
    let v = tokio::task::spawn_blocking(|| list(&guide_dir()))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "topics": v })))
}

async fn one_route(UrlPath(topic): UrlPath<String>) -> ApiResult<Json<Value>> {
    let t = topic.clone();
    tokio::task::spawn_blocking(move || one(&guide_dir(), &t))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map(Json)
        .ok_or_else(|| {
            ApiError::not_found(format!(
                "no guide topic {topic}: get_guide without a topic lists them"
            ))
        })
}
