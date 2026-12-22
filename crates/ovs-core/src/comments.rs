//! Comment routes, connected agents and "Send to agent" (port of `comments.ts`).
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::agents::{AGENT_PROMPT, AgentRegistry};
use crate::chat::{ChatHub, PromptOrigin};
use crate::errors::{ApiError, ApiResult};
use crate::events::CoreEvent;
use crate::import::{is_inside_rel, relative, resolve};
use crate::routes::media::inside_dir;
use crate::routes::{Body, Fields, Query, type_name};
use crate::server::AppState;
use crate::service::{ProjectService, default_actor, system_actor};
use crate::settings::{Talk, load_settings};
use axum::extract::{Path as UrlPath, State};
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use ovs_project::{Comment, CommentStatus, Sequence, new_id};
use serde::Serialize;
use serde_json::{Map, Value, json};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/agents", get(agents))
        .route("/api/comments", get(list).post(create))
        .route("/api/comments/{id}/screenshot", get(screenshot))
        .route("/api/comments/{id}/resolve", post(resolve_comment))
        .route("/api/send-to-agent", post(send))
}

type J = ApiResult<Json<Value>>;

/// What "Send to agent" needs besides the project.
#[derive(Clone)]
pub struct AgentDeps {
    pub registry: Arc<AgentRegistry>,
    /// The OVS home (settings.json).
    pub home: PathBuf,
    /// The in-app agent chat (`None`: only connected agents can be sent to).
    pub chat: Option<Arc<ChatHub>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendMode {
    /// The in-app agent, unless the agent setting is `external` (then the connected session).
    Auto,
    /// An agent connected over MCP (the user's own session).
    Connected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendResult {
    /// `chat` (the in-app agent) or `connected`.
    pub via: String,
    pub agent: String,
}

fn sequence_of<'a>(state: &'a ovs_project::State, id: &str) -> ApiResult<&'a Sequence> {
    state
        .sequences
        .get(id)
        .ok_or_else(|| ApiError::not_found(format!("sequence {id} not found")))
}

fn set_status(sequence: &str, id: &str, status: &str) -> Value {
    json!({ "op": "setComment", "sequence": sequence, "comment": id, "patch": { "status": status } })
}

/// Marks `ids` of `sequence` `sent` as the system actor (R35: Ctrl+Z never picks it).
pub(crate) fn mark_sent(svc: &ProjectService, sequence: &str, ids: &[String]) -> ApiResult<()> {
    let ops: Vec<Value> = ids
        .iter()
        .map(|id| set_status(sequence, id, "sent"))
        .collect();
    let n = ids.len();
    let desc = format!("Send {n} comment{} to agent", if n == 1 { "" } else { "s" });
    svc.apply(&ops, &system_actor(), None, Some(&desc), None)?;
    Ok(())
}

/// Hands the sequence's pending comments to an agent. `Auto` prompts the in-app agent chat (started if needed) unless
/// the agent setting is `external`; that, and `Connected`, tell a connected MCP agent (`pending_edits` event; 409
/// `NoAgent` when none). Everything is checked before the comments are marked `sent`; a prompt that still fails hands
/// them back to `pending`.
pub async fn send_to_agent(
    svc: &Arc<ProjectService>,
    deps: &AgentDeps,
    sequence: &str,
    mode: SendMode,
) -> ApiResult<SendResult> {
    let (_, state) = svc.require()?;
    let seq = sequence_of(&state, sequence)?;
    let pending: Vec<String> = seq
        .comments
        .iter()
        .filter(|c| c.status == CommentStatus::Pending)
        .map(|c| c.id.clone())
        .collect();
    if pending.is_empty() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "NothingPending",
            "no pending comments to send",
        ));
    }
    let home = deps.home.clone();
    let settings = tokio::task::spawn_blocking(move || load_settings(&home))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;

    if mode == SendMode::Auto && settings.talk == Talk::Here {
        let chat = deps
            .chat
            .clone()
            .ok_or_else(|| ApiError::internal("the in-app agent chat is not available"))?;
        chat.usable_settings().await?;
        mark_sent(svc, sequence, &pending)?;
        let origin = PromptOrigin::Comments {
            sequence: sequence.to_string(),
            ids: pending.clone(),
        };
        if let Err(e) = chat.prompt(AGENT_PROMPT.to_string(), origin).await {
            hand_back(svc, sequence, &pending);
            return Err(e);
        }
        return Ok(SendResult {
            via: "chat".into(),
            agent: ChatHub::agent_name(&settings),
        });
    }

    // The chat's own tools are connected too, but nobody is talked to there now.
    let agents = deps.registry.list();
    let Some(first) = agents.iter().find(|a| !a.in_app) else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "NoAgent",
            "no agent is connected",
        ));
    };
    mark_sent(svc, sequence, &pending)?;
    svc.emit(&CoreEvent::PendingEdits {
        count: pending.len(),
    });
    Ok(SendResult {
        via: "connected".into(),
        agent: first.client.clone(),
    })
}

/// The agent did not run: comments still `sent` go back to `pending` so the user can retry (R24: system actor).
/// A comment resolved meanwhile stays resolved; a closed project or a removed sequence is ignored.
pub(crate) fn hand_back(svc: &ProjectService, sequence: &str, ids: &[String]) {
    let Ok((_, state)) = svc.require() else {
        return;
    };
    let Some(seq) = state.sequences.get(sequence) else {
        return;
    };
    let back: Vec<Value> = ids
        .iter()
        .filter(|id| {
            seq.comments
                .iter()
                .any(|c| &c.id == *id && c.status == CommentStatus::Sent)
        })
        .map(|id| set_status(sequence, id, "pending"))
        .collect();
    if !back.is_empty() {
        let _ = svc.apply(
            &back,
            &system_actor(),
            None,
            Some("Agent did not run: comments back to pending"),
            None,
        );
    }
}

fn deps_of(app: &AppState) -> AgentDeps {
    AgentDeps {
        registry: app.agents.clone(),
        home: app.home.clone(),
        chat: Some(app.chat.clone()),
    }
}

async fn agents(State(app): State<AppState>) -> Json<Value> {
    Json(json!({ "agents": app.agents.list() }))
}

/// Every comment of the open project with its sequence id.
fn all_comments(svc: &ProjectService) -> ApiResult<Vec<(String, Comment)>> {
    let (_, state) = svc.require()?;
    Ok(state
        .sequences
        .values()
        .flat_map(|s| s.comments.iter().map(|c| (s.id.clone(), c.clone())))
        .collect())
}

fn with_sequence(seq: &str, c: &Comment) -> Value {
    let mut v = serde_json::to_value(c).unwrap_or(Value::Null);
    if let Value::Object(m) = &mut v {
        m.insert("sequence".into(), json!(seq));
    }
    v
}

/// `z.number()` (required).
fn number(f: &Fields, key: &str) -> ApiResult<Value> {
    match f.raw(key) {
        Some(n @ Value::Number(_)) => Ok(n.clone()),
        None => Err(f.required(key)),
        Some(other) => Err(ApiError::invalid(format!(
            "{}: Expected number, received {}",
            f.path(key),
            type_name(other)
        ))),
    }
}

/// `z.string().nullable().default(null)`.
fn nullable_str(f: &Fields, key: &str) -> ApiResult<Value> {
    match f.raw(key) {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(s @ Value::String(_)) => Ok(s.clone()),
        Some(other) => Err(ApiError::invalid(format!(
            "{}: Expected string, received {}",
            f.path(key),
            type_name(other)
        ))),
    }
}

/// The `NewComment` zod schema: `at` int >= 0; `text` default ''; `region` {x,y,w,h} | null; `drawing`, `screenshot`
/// string | null; `itemIds` string[] default []; `author` optional string. Unknown keys are dropped.
fn new_comment(f: &Fields) -> ApiResult<Map<String, Value>> {
    let at = f.opt_num("at", Some(0))?.ok_or_else(|| f.required("at"))?;
    let text = f.opt_str_len("text", 0, None)?.unwrap_or_default();
    let region = match f.raw("region") {
        None | Some(Value::Null) => Value::Null,
        Some(v) => {
            let r = Fields::at(v, &f.path("region"))?;
            json!({ "x": number(&r, "x")?, "y": number(&r, "y")?, "w": number(&r, "w")?, "h": number(&r, "h")? })
        }
    };
    let drawing = nullable_str(f, "drawing")?;
    let item_ids = match f.raw("itemIds") {
        None => Vec::new(),
        Some(Value::Array(a)) => {
            let mut out = Vec::new();
            for (i, v) in a.iter().enumerate() {
                match v {
                    Value::String(s) => out.push(json!(s)),
                    other => {
                        return Err(ApiError::invalid(format!(
                            "{}.{i}: Expected string, received {}",
                            f.path("itemIds"),
                            type_name(other)
                        )));
                    }
                }
            }
            out
        }
        Some(other) => {
            return Err(ApiError::invalid(format!(
                "{}: Expected array, received {}",
                f.path("itemIds"),
                type_name(other)
            )));
        }
    };
    let screenshot = nullable_str(f, "screenshot")?;
    let author = f.opt_str_len("author", 0, None)?;
    let mut m = Map::new();
    m.insert("at".into(), json!(at as i64));
    m.insert("text".into(), json!(text));
    m.insert("region".into(), region);
    m.insert("drawing".into(), drawing);
    m.insert("itemIds".into(), Value::Array(item_ids));
    m.insert("screenshot".into(), screenshot);
    if let Some(a) = author {
        m.insert("author".into(), json!(a));
    }
    Ok(m)
}

async fn create(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let sequence = f.str("sequence")?;
    let mut comment = match f.raw("comment") {
        Some(v) => new_comment(&Fields::at(v, "comment")?)?,
        None => return Err(f.required("comment")),
    };
    let capture = f.opt_bool("captureFrame")?.unwrap_or(false);
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let id = new_id("c");
    // captureFrame: the agent's get_pending_edits reads this PNG later. A failed render (no ffmpeg, bad scene) must
    // not lose the comment, so the screenshot just stays null.
    let mut shot_file: Option<PathBuf> = None;
    if capture && comment["screenshot"].is_null() {
        let at = comment["at"].as_i64().unwrap_or(0);
        if let Ok(png) = app.svc.frame(&sequence, at, Some(640)).await
            && let Ok((dir, _)) = app.svc.require()
        {
            let rel = format!("cache/comments/{id}.png");
            let file = dir.join("cache").join("comments").join(format!("{id}.png"));
            let to = file.clone();
            let written =
                tokio::task::spawn_blocking(move || ovs_disk::write_whole(&to, png)).await;
            if matches!(written, Ok(Ok(()))) {
                comment.insert("screenshot".into(), json!(rel));
                shot_file = Some(file);
            }
        }
    }
    if !comment.contains_key("author") {
        comment.insert("author".into(), json!(actor.name));
    }
    comment.insert("id".into(), json!(id));
    comment.insert("status".into(), json!("pending"));
    comment.insert("resolution".into(), Value::Null);
    comment.insert("createdAt".into(), json!(ovs_project::history::now_iso()));
    let op = json!({ "op": "addComment", "sequence": sequence, "comment": comment });
    if let Err(mut e) = app.svc.apply(&[op], &actor, None, None, None) {
        if let Some(file) = shot_file {
            let _ = tokio::fs::remove_file(file).await;
        }
        if e.status == StatusCode::CONFLICT && e.code == "NotFound" {
            e.status = StatusCode::NOT_FOUND;
        }
        return Err(e);
    }
    let (_, state) = app.svc.require()?;
    let created = sequence_of(&state, &sequence)?
        .comments
        .iter()
        .find(|c| c.id == id)
        .cloned();
    Ok(Json(json!({ "comment": created })))
}

async fn list(State(app): State<AppState>, uri: Uri) -> J {
    let q = Query::of(&uri);
    let status = match q.get("status")?.as_deref() {
        None => None,
        Some(s @ ("pending" | "sent" | "resolved")) => Some(s.to_string()),
        Some(other) => {
            return Err(ApiError::invalid(format!(
                "status: Invalid enum value. Expected 'pending' | 'sent' | 'resolved', received '{other}'"
            )));
        }
    };
    let sequence = q.opt_str("sequence")?;
    let out: Vec<Value> = all_comments(&app.svc)?
        .iter()
        .filter(|(s, c)| {
            status
                .as_deref()
                .is_none_or(|st| json!(c.status) == json!(st))
                && sequence.as_deref().is_none_or(|q| q == s)
        })
        .map(|(s, c)| with_sequence(s, c))
        .collect();
    let mut v = json!({ "comments": out });
    // An agent reads these first after a channel event: tell it when the user pressed Stop.
    if let Some(s) = app.svc.agent_work().stopped {
        v["stopped"] = json!({ "by": s.by, "at": s.at });
    }
    Ok(Json(v))
}

/// The file a comment's screenshot names, if it stays inside the project: lexically (no `..`, not absolute) and
/// after resolving links (a junction or symlink under the project that points outside is refused). Blocking-free.
pub async fn screenshot_file(dir: &Path, rel: &str) -> Result<PathBuf, ScreenshotError> {
    let file = resolve(dir, rel);
    let r = relative(dir, &file);
    if r.is_empty() || !is_inside_rel(&r) || rel.contains('\0') {
        return Err(ScreenshotError::Outside);
    }
    if tokio::fs::canonicalize(&file).await.is_err() {
        return Err(ScreenshotError::Missing);
    }
    if !inside_dir(dir, &file).await {
        return Err(ScreenshotError::Outside);
    }
    Ok(file)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenshotError {
    Outside,
    Missing,
}

/// R37: the frame the user saw when commenting (captured at comment time), for get_pending_edits.
async fn screenshot(
    State(app): State<AppState>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult<Response> {
    let found = all_comments(&app.svc)?
        .into_iter()
        .find(|(_, c)| c.id == id);
    let Some((_, c)) = found else {
        return Err(ApiError::not_found(format!("comment {id} not found")));
    };
    let none = || ApiError::not_found(format!("comment {id} has no screenshot"));
    let Some(rel) = c.screenshot else {
        return Err(none());
    };
    let (dir, _) = app.svc.require()?;
    let missing = || ApiError::not_found(format!("comment {id} screenshot is missing"));
    let file = match screenshot_file(&dir, &rel).await {
        Ok(f) => f,
        Err(ScreenshotError::Outside) => return Err(none()),
        Err(ScreenshotError::Missing) => return Err(missing()),
    };
    let png = tokio::fs::read(&file).await.map_err(|_| missing())?;
    Ok(([(header::CONTENT_TYPE, "image/png")], png).into_response())
}

async fn resolve_comment(
    State(app): State<AppState>,
    UrlPath(id): UrlPath<String>,
    Body(b): Body,
) -> J {
    let f = Fields::of(&b)?;
    let resolution = f.any_str("resolution")?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let found = all_comments(&app.svc)?
        .into_iter()
        .find(|(_, c)| c.id == id);
    let Some((sequence, _)) = found else {
        return Err(ApiError::not_found(format!("comment {id} not found")));
    };
    let op = json!({ "op": "setComment", "sequence": sequence, "comment": id, "patch": { "status": "resolved", "resolution": resolution } });
    if let Err(mut e) = app.svc.apply(&[op], &actor, None, None, None) {
        if e.code != "NoProject" {
            e.status = StatusCode::CONFLICT;
        }
        return Err(e);
    }
    let (_, state) = app.svc.require()?;
    let c = sequence_of(&state, &sequence)?
        .comments
        .iter()
        .find(|c| c.id == id)
        .cloned();
    Ok(Json(json!({ "comment": c })))
}

async fn send(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let sequence = f.str("sequence")?;
    let mode = match f.raw("mode") {
        None => SendMode::Auto,
        Some(Value::String(s)) if s == "auto" => SendMode::Auto,
        Some(Value::String(s)) if s == "connected" => SendMode::Connected,
        Some(other) => {
            return Err(ApiError::invalid(format!(
                "mode: Invalid enum value. Expected 'auto' | 'connected', received {}",
                match other {
                    Value::String(s) => format!("'{s}'"),
                    v => v.to_string(),
                }
            )));
        }
    };
    f.opt_actor("actor")?;
    let r = send_to_agent(&app.svc, &deps_of(&app), &sequence, mode).await?;
    Ok(Json(json!(r)))
}
