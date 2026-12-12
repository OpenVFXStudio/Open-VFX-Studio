//! Developer mode (spec: Open-VFX-Studio-dev specs/2026-12-07-developer-mode-design.md): the user develops OVS itself
//! with their agent. Agents are told so (the MCP server's instructions, the in-app agent's guide); the studio gets
//! the version, the source folder, and a restart of the core (the desktop shell starts the new build).
use std::path::{Path, PathBuf};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::server::AppState;
use crate::settings::load_settings;

/// The OVS source the running `ovs` was built from: the repository above its executable, or `None` for an installed
/// app (which carries no source).
pub fn source_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    ovs_media::platform::workspace_root_from(exe.parent()?)
}

/// What agents are told while developer mode is on.
pub fn agent_guidance(source: Option<&Path>) -> String {
    let where_ = match source {
        Some(p) => format!(
            "The OVS source is at {}: work there and follow its CONTRIBUTING.md (tests first; build and check in the \
             running app).",
            p.display()
        ),
        None => "The OVS source is not on this computer (this is an installed OVS), so say so before changing \
                 anything."
            .to_string(),
    };
    format!(
        "Developer mode is on: the user is developing OVS itself with you. When they ask about OVS's own screens, \
         tools or behaviour (a button, a bug, a new feature), that is a change to OVS's code, not to their video. \
         {where_} Use the ovs tools to look at and test the running app. When they ask for something in their video, \
         edit the video with the ovs tools as usual."
    )
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/dev/info", get(info))
        .route("/api/dev/restart", post(restart))
}

async fn info(State(app): State<AppState>) -> ApiResult<Json<Value>> {
    let home = app.home.clone();
    let on = tokio::task::spawn_blocking(move || load_settings(&home).developer_mode)
        .await
        .unwrap_or(false);
    Ok(Json(json!({
        "developerMode": on,
        "version": crate::VERSION,
        "sourceDir": source_dir().map(|p| p.to_string_lossy().into_owned()),
    })))
}

/// The core stops (gracefully); the desktop shell starts a new one from the current build, reopens the project and
/// reloads the studio. Only in developer mode.
async fn restart(State(app): State<AppState>) -> ApiResult<Json<Value>> {
    let home = app.home.clone();
    let on = tokio::task::spawn_blocking(move || load_settings(&home).developer_mode)
        .await
        .unwrap_or(false);
    if !on {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "NotDeveloperMode",
            "Restart core is a developer tool: turn on Settings › Developer › Developer mode first.",
        ));
    }
    let stop = app.shutdown.clone();
    tokio::spawn(async move {
        // Let this answer reach the studio first.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        stop.cancel();
    });
    Ok(Json(json!({ "restarting": true })))
}
