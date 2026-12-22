//! Agents at work (spec: agent chains): while an agent run is open the user's project edits wait, and Stop ends all
//! agent work at once. Stop is a state agents can read: their edits and new runs are refused with a message that
//! says why, and reads carry `stopped` until the user lets agents edit again.
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use serde_json::{Value, json};

use crate::errors::ApiResult;
use crate::routes::{Body, Fields};
use crate::server::AppState;

/// What an agent is told when the user has pressed Stop.
pub use ovs_tools::STOPPED_TEXT;

/// The user pressed Stop: who, when (ms), and the runs it ended.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stopped {
    pub by: String,
    pub at: i64,
    pub runs: Vec<String>,
}

/// An agent run in progress in this core.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Editing {
    /// The agent's name.
    pub actor: String,
    pub run_id: String,
    pub description: String,
    pub since_sec: f64,
    /// Where the agent is: the chat in OVS, or its own app. Absent when it did not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<ovs_project::RunSide>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentWork {
    pub editing: Vec<Editing>,
    pub stopped: Option<Stopped>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/agent-work", get(read))
        .route("/api/agent-work/stop", post(stop))
        .route("/api/agent-work/resume", post(resume))
}

type J = ApiResult<Json<Value>>;

async fn read(State(app): State<AppState>) -> J {
    Ok(Json(json!(app.svc.agent_work())))
}

/// Ends every agent run, stops the in-app agent's turn and every chain.
async fn stop(State(app): State<AppState>, Body(b): Body) -> J {
    let by = Fields::of(&b)?
        .opt_str("by")?
        .unwrap_or_else(|| "user".to_string());
    let stopped = app.svc.stop_agents(&by)?;
    app.svc.jobs().cancel_kind("chain");
    app.chat.cancel().await;
    Ok(Json(json!({ "stopped": stopped })))
}

async fn resume(State(app): State<AppState>) -> J {
    app.svc.resume_agents();
    Ok(Json(json!(app.svc.agent_work())))
}
