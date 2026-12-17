//! `POST /api/presets/channels {effect, settings, fps}` -> `{settings, channels}`: the keys a built-in preset writes
//! for its settings. `{effect, at, fps}` (no `settings`) starts from the preset's defaults at key frame `at`, as the
//! agent's add_effect does. The studio asks here when it adds an effect and whenever a setting changes, so the defaults
//! and the numbers come from one generator (`ovs_project::presets`). 400 `Invalid` with a sentence when the settings
//! are out of range.
use axum::routing::post;
use axum::{Json, Router};
use ovs_project::presets::{default_settings, preset_channels};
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
    let settings: PresetSettings = match b.get("settings") {
        None => {
            let at = f.opt_num("at", Some(0))?.ok_or_else(|| {
                ApiError::invalid("Give settings, or at (a key frame) to start from the defaults.")
            })?;
            default_settings(kind, at as i64, fps)
        }
        Some(s) if s.is_object() => serde_json::from_value(s.clone()).map_err(|e| {
            ApiError::invalid(format!("{effect}: the settings are not valid ({e})."))
        })?,
        Some(_) => return Err(ApiError::invalid("settings must be an object.")),
    };
    let channels = preset_channels(kind, &settings, fps).map_err(ApiError::invalid)?;
    Ok(Json(json!({ "settings": settings, "channels": channels })))
}
