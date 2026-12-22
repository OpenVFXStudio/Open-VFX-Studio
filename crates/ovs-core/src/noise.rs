//! `/api/noise`: what the Noise section of the Sound tab says about a clip (plan 2026-12-23-pro-denoise in
//! Open-VFX-Studio-dev).
//!
//! `GET /api/noise?sequence=&item=` → `{unsteady}`: true when the noise under the clip's sound comes and goes, which the
//! filter behind "Hum and hiss" cannot take out. Null until the sound has been measured (it is when a sound with that
//! tool is made) and never a guess: see [`ovs_media::SoundProfile::unsteady`].
use std::path::PathBuf;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use ovs_project::{ClipItem, Item};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::routes::Query;
use crate::server::AppState;
use crate::service::ProjectService;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/noise", get(status))
}

/// A clip with sound, and its source as the render names it.
struct Heard {
    clip: ClipItem,
    src: PathBuf,
    dir: PathBuf,
}

fn heard(svc: &ProjectService, sequence: &str, item: &str) -> ApiResult<Heard> {
    let found = svc.find_item(sequence, item)?;
    let Item::Clip(clip) = found.item else {
        return Err(ApiError::invalid(format!(
            "item: {item} is not a video or sound clip."
        )));
    };
    let (dir, state) = svc.require()?;
    let a = state
        .project
        .assets
        .get(&clip.asset)
        .ok_or_else(|| ApiError::not_found(format!("asset {} not found", clip.asset)))?;
    if !a.has_audio {
        return Err(ApiError::invalid(format!("item: {item} has no sound.")));
    }
    let src = PathBuf::from(ovs_render::join_path(&dir.to_string_lossy(), &a.path));
    Ok(Heard { clip, src, dir })
}

async fn status(State(app): State<AppState>, uri: axum::http::Uri) -> ApiResult<Json<Value>> {
    let q = Query::of(&uri);
    let sequence = q
        .opt_str("sequence")?
        .ok_or_else(|| ApiError::invalid("sequence: the sequence of the clip is required."))?;
    let item = q
        .opt_str("item")?
        .ok_or_else(|| ApiError::invalid("item: the clip to look at is required."))?;
    let h = heard(&app.svc, &sequence, &item)?;
    let known = ovs_render::tone::known_profile(&h.src, &h.dir).await;
    Ok(Json(json!({ "unsteady": known.map(|p| p.unsteady()) })))
}
