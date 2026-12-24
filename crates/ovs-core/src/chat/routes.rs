//! HTTP for the in-app agent chat, the agent settings and the agents' API keys.
//!
//! - `GET /api/chat` → `{status, entries}`; `POST /api/chat/prompt {text}`, `/cancel`, `/stop`,
//!   `/permission {requestId, optionId|null}`, `/sign-in {methodId}`.
//! - `GET /api/chat/programs` → `{claude, codex, antigravity}`: what is installed, whether it is signed in, who pays.
//! - `GET /api/chat/models?agent=claude|codex|antigravity` → `{models: [{id, name, model, efforts, effort, recommended, older}]}`: what that program offers this person.
//! - `GET /api/settings` → `{agent, talk, customCommand, autoApproveOvsTools, keys: {anthropic, openai}}`;
//!   `PUT /api/settings` with any of the first four (changing the agent ends the running session; changing where the
//!   user talks, `talk: here|ownApp`, ends nothing).
//!   Also `claudeModel`, `codexModel` and `antigravityModel` (an id of `/api/chat/models`, or null for the recommended
//!   one; changing the chosen agent's ends the running session), and `claudeEffort`, `codexEffort` and
//!   `antigravityEffort` in the same way (one of that model's `efforts`, or null). And `modelQuality` (`best|balanced|fastest`), `engineIdleMinutes` (`5|15|60|0`) and `engineRamShare`
//!   (`0.25|0.5|0.75`): how models are picked and how long the engine keeps its memory. And `recordWithoutAsking`
//!   (an agent's recording skips the user's Allow); a request changing it with an agent `actor` is 403.
//! - `PUT /api/agent-keys/{provider} {key}` / `DELETE` → `{set}`. A key is never returned or written anywhere but the
//!   keychain.
use axum::extract::{Path as UrlPath, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde_json::{Value, json};

use super::{Owner, PromptOrigin, Side};
use crate::agent_link::program::Maker;
use crate::errors::{ApiError, ApiResult};
use crate::models::variants::Quality;
use crate::routes::{Body, Fields, type_name};
use crate::secrets::{PROVIDERS, Secrets};
use crate::server::AppState;
use crate::settings::{
    AgentChoice, ClaudeAuth, IDLE_CHOICES, RAM_SHARE_CHOICES, Settings, Talk, load_settings,
    save_settings,
};

/// The longest key accepted (UTF-16 units, like the other string limits).
pub const MAX_KEY_LEN: usize = 512;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/chat", get(chat))
        .route("/api/chat/programs", get(programs))
        .route("/api/chat/models", get(models))
        .route("/api/chat/prompt", post(prompt))
        .route("/api/chat/cancel", post(cancel))
        .route("/api/chat/stop", post(stop))
        .route("/api/chat/conversations", get(list_conversations))
        .route(
            "/api/chat/conversations/{id}",
            axum::routing::delete(delete_conversation).get(read_conversation),
        )
        .route("/api/chat/new", post(new_conversation))
        .route("/api/chat/open", post(open_conversation))
        .route("/api/chat/permission", post(permission))
        .route("/api/chat/sign-in", post(sign_in))
        .route("/api/control", get(get_control).post(set_control))
        .route("/api/control/claim", post(claim))
        .route("/api/settings", get(get_settings).put(put_settings))
        .route(
            "/api/agent-keys/{provider}",
            put(put_key).delete(delete_key),
        )
}

type J = ApiResult<Json<Value>>;

async fn chat(State(app): State<AppState>) -> J {
    Ok(Json(
        json!({ "status": app.chat.status(), "entries": app.chat.transcript() }),
    ))
}

/// The Claude Code, Codex and Antigravity on this computer ([`crate::agent_link::status`]).
async fn programs(State(app): State<AppState>) -> J {
    let home = app.home.clone();
    let settings = blocking(move || load_settings(&home)).await?;
    let states = crate::agent_link::status::programs(app.chat.deps(), &settings).await;
    Ok(Json(json!(states)))
}

/// `?agent=claude|codex|antigravity` → `{ models: [{ id, name, model, efforts, effort, recommended, older }] }`: what that program offers this person; empty when it cannot
/// say ([`crate::agent_link::status::models`]).
async fn models(
    State(app): State<AppState>,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> J {
    let maker = match q.get("agent").map(String::as_str) {
        Some("claude") => Maker::Claude,
        Some("codex") => Maker::Codex,
        Some("antigravity") => Maker::Antigravity,
        other => {
            return Err(ApiError::invalid(format!(
                "agent: Expected 'claude' | 'codex' | 'antigravity', received '{}'",
                other.unwrap_or("")
            )));
        }
    };
    let home = app.home.clone();
    let settings = blocking(move || load_settings(&home)).await?;
    let models = crate::agent_link::status::models(app.chat.deps(), &settings, maker).await;
    Ok(Json(json!({ "models": models })))
}

async fn prompt(State(app): State<AppState>, Body(b): Body) -> J {
    let text = Fields::of(&b)?.str("text")?;
    // The user writing to the agent is the user letting agents go on after Stop.
    app.svc.resume_agents();
    app.chat.prompt(text, PromptOrigin::User).await?;
    Ok(Json(json!({})))
}

async fn cancel(State(app): State<AppState>) -> J {
    app.chat.cancel().await;
    Ok(Json(json!({})))
}

async fn stop(State(app): State<AppState>) -> J {
    app.chat.stop().await;
    Ok(Json(json!({})))
}

/// `{ current, conversations }` of the open project (or the welcome screen).
async fn list_conversations(State(app): State<AppState>) -> J {
    Ok(Json(json!(app.chat.conversations())))
}

/// `{ force? }`: a new conversation; 409 `AgentWorking` while a turn runs unless `force`.
async fn new_conversation(State(app): State<AppState>, Body(b): Body) -> J {
    let force = Fields::of(&b)?.opt_bool("force")?.unwrap_or(false);
    app.chat.new_conversation(force).await?;
    Ok(Json(json!(app.chat.conversations())))
}

/// `{ id, force? }`: opens a past conversation.
async fn open_conversation(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let id = f.str("id")?;
    let force = f.opt_bool("force")?.unwrap_or(false);
    app.chat.open_conversation(&id, force).await?;
    Ok(Json(json!(app.chat.conversations())))
}

/// `{id, title, entries}` of one of this project's conversations, read-only (404 for another's or an unknown id).
async fn read_conversation(
    State(app): State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> J {
    match app.chat.project_conversation(&id) {
        Some((title, entries)) => Ok(Json(
            json!({ "id": id, "title": title, "entries": entries }),
        )),
        None => Err(ApiError::new(
            axum::http::StatusCode::NOT_FOUND,
            "ConversationNotFound",
            format!("there is no conversation {id} in this project."),
        )),
    }
}

/// `{ force? }`: deletes a conversation (the open one leaves a new, empty one).
async fn delete_conversation(
    State(app): State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Body(b): Body,
) -> J {
    let force = Fields::of(&b)?.opt_bool("force")?.unwrap_or(false);
    app.chat.delete_conversation(&id, force).await?;
    Ok(Json(json!(app.chat.conversations())))
}

async fn permission(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let request_id = f.str("requestId")?;
    let option = match f.raw("optionId") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(other) => {
            return Err(ApiError::invalid(format!(
                "optionId: Expected string or null, received {}",
                type_name(other)
            )));
        }
    };
    app.chat
        .answer_permission(&request_id, option.as_deref())
        .await?;
    Ok(Json(json!({})))
}

async fn sign_in(State(app): State<AppState>, Body(b): Body) -> J {
    let method = Fields::of(&b)?.str("methodId")?;
    app.chat.sign_in(&method).await?;
    Ok(Json(json!({})))
}

async fn get_control(State(app): State<AppState>) -> J {
    Ok(Json(json!(app.chat.control())))
}

/// `{owner: "inApp" | "external"}`: the user's answer to an outside agent that wants to edit while the agent in OVS
/// works. `external`: the work here stops and that one goes on; `inApp`: finish here first.
async fn set_control(State(app): State<AppState>, Body(b): Body) -> J {
    let owner = match Fields::of(&b)?.str("owner")?.as_str() {
        "inApp" => Owner::InApp,
        "external" => Owner::External,
        other => {
            return Err(ApiError::invalid(format!(
                "owner: Expected 'inApp' | 'external', received '{other}'"
            )));
        }
    };
    app.chat.set_owner(owner).await;
    if owner == Owner::External {
        // "Stop it" is all of its work: a chain it started stops at its next step, its run being over.
        app.svc.end_runs_on(ovs_project::RunSide::InApp);
    }
    Ok(Json(json!(app.chat.control())))
}

/// `{side: "inApp" | "external", client?}`: an agent is about to edit (the OVS MCP server asks before each edit).
async fn claim(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let side = match f.str("side")?.as_str() {
        "inApp" => Side::InApp,
        "external" => Side::External,
        other => {
            return Err(ApiError::invalid(format!(
                "side: Expected 'inApp' | 'external', received '{other}'"
            )));
        }
    };
    let client = f.opt_str("client")?.unwrap_or_else(|| "agent".into());
    app.chat.claim(side, &client)?;
    Ok(Json(json!(app.chat.control())))
}

/// Blocking work (settings file, keychain) off the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

fn settings_json(s: &Settings, secrets: &dyn Secrets) -> Value {
    let mut v = serde_json::to_value(s).unwrap_or_default();
    let keys: serde_json::Map<String, Value> = PROVIDERS
        .iter()
        .map(|p| (p.to_string(), json!(secrets.get(p).is_some())))
        .collect();
    v["keys"] = Value::Object(keys);
    v
}

async fn get_settings(State(app): State<AppState>) -> J {
    let (home, secrets) = (app.home.clone(), app.secrets.clone());
    Ok(Json(
        blocking(move || settings_json(&load_settings(&home), secrets.as_ref())).await?,
    ))
}

async fn put_settings(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let agent = match f.raw("agent") {
        None => None,
        Some(Value::String(s)) => Some(match s.as_str() {
            "claude" => AgentChoice::Claude,
            "codex" => AgentChoice::Codex,
            "antigravity" => AgentChoice::Antigravity,
            "custom" => AgentChoice::Custom,
            _ => {
                return Err(ApiError::invalid(format!(
                    "agent: Invalid enum value. Expected 'claude' | 'codex' | 'antigravity' | 'custom', received '{s}'"
                )));
            }
        }),
        Some(other) => {
            return Err(ApiError::invalid(format!(
                "agent: Expected string, received {}",
                type_name(other)
            )));
        }
    };
    let talk = match f.raw("talk") {
        None => None,
        Some(Value::String(s)) if s == "here" => Some(Talk::Here),
        Some(Value::String(s)) if s == "ownApp" => Some(Talk::OwnApp),
        Some(other) => {
            return Err(ApiError::invalid(format!(
                "talk: Expected 'here' | 'ownApp', received {other}"
            )));
        }
    };
    let custom = match f.raw("customCommand") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.clone())),
        Some(other) => {
            return Err(ApiError::invalid(format!(
                "customCommand: Expected string or null, received {}",
                type_name(other)
            )));
        }
    };
    let auto = f.opt_bool("autoApproveOvsTools")?;
    let developer = f.opt_bool("developerMode")?;
    let claude_auth = match f.raw("claudeAuth") {
        None => None,
        Some(Value::String(s)) if s == "plan" => Some(ClaudeAuth::Plan),
        Some(Value::String(s)) if s == "apiKey" => Some(ClaudeAuth::ApiKey),
        Some(other) => {
            return Err(ApiError::invalid(format!(
                "claudeAuth: Expected 'plan' | 'apiKey', received {other}"
            )));
        }
    };
    let model = |field: &str| match f.raw(field) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) if crate::agent_link::is_model_id(s) => Ok(Some(Some(s.clone()))),
        Some(other) => Err(ApiError::invalid(format!(
            "{field}: Expected the id of a model or null, received {other}"
        ))),
    };
    let (claude_model, codex_model) = (model("claudeModel")?, model("codexModel")?);
    let antigravity_model = model("antigravityModel")?;
    let effort = |field: &str| match f.raw(field) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) if crate::agent_link::is_effort(s) => Ok(Some(Some(s.clone()))),
        Some(other) => Err(ApiError::invalid(format!(
            "{field}: Expected one of the model's efforts or null, received {other}"
        ))),
    };
    let (claude_effort, codex_effort) = (effort("claudeEffort")?, effort("codexEffort")?);
    let antigravity_effort = effort("antigravityEffort")?;
    let model_quality = match f.raw("modelQuality") {
        None => None,
        Some(Value::String(s)) => Some(match s.as_str() {
            "best" => Quality::Best,
            "balanced" => Quality::Balanced,
            "fastest" => Quality::Fastest,
            _ => {
                return Err(ApiError::invalid(format!(
                    "modelQuality: Expected 'best' | 'balanced' | 'fastest', received '{s}'"
                )));
            }
        }),
        Some(other) => {
            return Err(ApiError::invalid(format!(
                "modelQuality: Expected 'best' | 'balanced' | 'fastest', received {other}"
            )));
        }
    };
    let idle_minutes = match f.raw("engineIdleMinutes") {
        None => None,
        Some(v) => match v.as_u64().and_then(|n| u32::try_from(n).ok()) {
            Some(n) if IDLE_CHOICES.contains(&n) => Some(n),
            _ => {
                return Err(ApiError::invalid(format!(
                    "engineIdleMinutes: Expected 5 | 15 | 60 | 0, received {v}"
                )));
            }
        },
    };
    let ram_share = match f.raw("engineRamShare") {
        None => None,
        Some(v) => match v.as_f64() {
            Some(x) if RAM_SHARE_CHOICES.iter().any(|c| (c - x).abs() < 1e-9) => Some(x),
            _ => {
                return Err(ApiError::invalid(format!(
                    "engineRamShare: Expected 0.25 | 0.5 | 0.75, received {v}"
                )));
            }
        },
    };
    let record_without_asking = f.opt_bool("recordWithoutAsking")?;
    // Only the user lets agents record without asking (the studio sends no actor; an agent names itself).
    if record_without_asking.is_some()
        && f.opt_actor("actor")?
            .is_some_and(|a| a.kind == ovs_project::ActorKind::Agent)
    {
        return Err(ApiError::forbidden(
            "Only the user changes this, in Settings › Recording.",
        ));
    }
    let install_without_asking = f.opt_bool("installWithoutAsking")?;
    let show_adult_addons = f.opt_bool("showAdultAddons")?;
    // Only the user lets agents install without asking and shows adult add-ons (the studio sends no actor; an agent
    // names itself).
    if (show_adult_addons.is_some() || install_without_asking.is_some())
        && f.opt_actor("actor")?
            .is_some_and(|a| a.kind == ovs_project::ActorKind::Agent)
    {
        return Err(ApiError::forbidden(
            "Only the user changes this, in Settings › Models.",
        ));
    }
    let (home, secrets) = (app.home.clone(), app.secrets.clone());
    let (before, after) = blocking(move || -> std::io::Result<(Settings, Settings)> {
        let before = load_settings(&home);
        let mut s = before.clone();
        if let Some(a) = agent {
            s.agent = a;
        }
        if let Some(t) = talk {
            s.talk = t;
        }
        if let Some(c) = custom {
            s.custom_command = c;
        }
        if let Some(a) = auto {
            s.auto_approve_ovs_tools = a;
        }
        if let Some(a) = claude_auth {
            s.claude_auth = a;
        }
        if let Some(m) = claude_model {
            s.claude_model = m;
        }
        if let Some(m) = codex_model {
            s.codex_model = m;
        }
        if let Some(m) = antigravity_model {
            s.antigravity_model = m;
        }
        if let Some(e) = antigravity_effort {
            s.antigravity_effort = e;
        }
        if let Some(e) = claude_effort {
            s.claude_effort = e;
        }
        if let Some(e) = codex_effort {
            s.codex_effort = e;
        }
        if let Some(d) = developer {
            s.developer_mode = d;
        }
        if let Some(q) = model_quality {
            s.model_quality = q;
        }
        if let Some(n) = idle_minutes {
            s.engine_idle_minutes = n;
        }
        if let Some(x) = ram_share {
            s.engine_ram_share = x;
        }
        if let Some(r) = record_without_asking {
            s.record_without_asking = r;
        }
        if let Some(i) = install_without_asking {
            s.install_without_asking = i;
        }
        if let Some(a) = show_adult_addons {
            s.show_adult_addons = a;
        }
        save_settings(&home, &s)?;
        Ok((before, s))
    })
    .await?
    .map_err(|e| ApiError::internal(format!("could not save settings: {e}")))?;
    if before.agent != after.agent
        || before.custom_command != after.custom_command
        || before.claude_auth != after.claude_auth
        || before.model_of(after.agent) != after.model_of(after.agent)
        || before.effort_of(after.agent) != after.effort_of(after.agent)
    {
        app.chat.stop().await;
    }
    Ok(Json(settings_json(&after, secrets.as_ref())))
}

fn provider_of(p: &str) -> ApiResult<&'static str> {
    PROVIDERS.iter().copied().find(|x| *x == p).ok_or_else(|| {
        ApiError::invalid(format!(
            "provider: Expected 'anthropic' | 'openai', received '{p}'"
        ))
    })
}

async fn put_key(
    State(app): State<AppState>,
    UrlPath(provider): UrlPath<String>,
    Body(b): Body,
) -> J {
    let provider = provider_of(&provider)?;
    let f = Fields::of(&b)?;
    let key = f
        .opt_str_len("key", 0, None)?
        .ok_or_else(|| f.required("key"))?
        .trim()
        .to_string();
    if key.is_empty() {
        return Err(ApiError::invalid("key: Required"));
    }
    if key.encode_utf16().count() > MAX_KEY_LEN {
        return Err(ApiError::invalid(format!(
            "key: String must contain at most {MAX_KEY_LEN} character(s)"
        )));
    }
    let secrets = app.secrets.clone();
    blocking(move || secrets.set(provider, &key))
        .await?
        .map_err(|e| ApiError::internal(format!("could not save the key in the keychain: {e}")))?;
    // Saving a Claude key is choosing to pay with it (the key is unused on the plan).
    if provider == "anthropic" {
        let home = app.home.clone();
        blocking(move || -> std::io::Result<()> {
            let mut s = load_settings(&home);
            s.claude_auth = ClaudeAuth::ApiKey;
            save_settings(&home, &s)
        })
        .await?
        .map_err(|e| ApiError::internal(format!("could not save settings: {e}")))?;
    }
    // A running agent only sees a new key after a restart.
    app.chat.restart_keeping_queue().await;
    Ok(Json(json!({ "set": true })))
}

async fn delete_key(State(app): State<AppState>, UrlPath(provider): UrlPath<String>) -> J {
    let provider = provider_of(&provider)?;
    let secrets = app.secrets.clone();
    blocking(move || secrets.delete(provider))
        .await?
        .map_err(|e| ApiError::internal(format!("could not remove the key: {e}")))?;
    Ok(Json(json!({ "set": false })))
}
