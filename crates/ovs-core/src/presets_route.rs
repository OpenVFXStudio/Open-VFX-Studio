//! `POST /api/presets/channels {effect, settings, fps}` -> `{channels}`: the keys a built-in preset writes for its
//! settings. The studio asks here whenever a setting changes, so the numbers come from one generator
//! (`ovs_project::presets`). 400 `Invalid` with a sentence when the settings are out of range.
use axum::routing::post;
use axum::{Json, Router};
use ovs_project::presets::preset_channels;
use ovs_project::{PresetKind, PresetSettings};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/presets/channels", post(channels))
}

async fn channels(Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let effect = f.str("effect")?;
    let kind: PresetKind = serde_json::from_value(json!(effect)).map_err(|_| {
        ApiError::invalid(format!(
            "{effect} is not a preset: use shake, zoomPunch, pushIn or flash."
        ))
    })?;
    let fps = b
        .get("fps")
        .and_then(Value::as_f64)
        .ok_or_else(|| ApiError::invalid("fps must be a number."))?;
    if !b.get("settings").is_some_and(Value::is_object) {
        return Err(ApiError::invalid("settings must be an object."));
    }
    let settings: PresetSettings = serde_json::from_value(b["settings"].clone())
        .map_err(|e| ApiError::invalid(format!("{effect}: the settings are not valid ({e}).")))?;
    let channels = preset_channels(kind, &settings, fps).map_err(ApiError::invalid)?;
    Ok(Json(json!({ "channels": channels })))
}
