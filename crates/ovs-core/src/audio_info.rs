//! What the studio asks about sound.
//!
//! `GET /api/audio/ducking?sequence=`: where the tracks that step back under speech do, in this sequence and those nested
//! in it (`{sequence: {track: [[frame, dB], …]}}`, ovs-render `duck.rs`): the render's own numbers.
//!
//! `GET /api/audio/beats?asset=`: the beats of a file, `{bpm, beats: [seconds]}` (bpm 0 and none when it has no steady
//! beat). With `?sequence=&item=` a clip's: `{bpm, frames: [timeline frames]}`.
//!
//! `GET /api/audio/channels?asset=`: how many channels a file's sound has, for the preview's levels. The render spreads
//! one channel over left and right at -3 dB each; a browser plays it at full level on both sides.
use axum::extract::State;
use axum::http::Uri;
use axum::routing::get;
use axum::{Json, Router};
use ovs_project::Item;
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::routes::Query;
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/audio/channels", get(channels))
        .route("/api/audio/ducking", get(ducking))
        .route("/api/audio/beats", get(beats))
        .route("/api/audio/pauses", get(crate::pauses::pauses))
        .merge(crate::audio_mix::router())
}

async fn ducking(State(app): State<AppState>, uri: Uri) -> ApiResult<Json<Value>> {
    let id = Query::of(&uri)
        .opt_str("sequence")?
        .ok_or_else(|| ApiError::invalid("sequence: the sequence to read is required."))?;
    let (dir, state) = app.svc.require()?;
    if !state.sequences.contains_key(&id) {
        return Err(ApiError::not_found(format!("sequence {id} not found")));
    }
    Ok(Json(json!(
        ovs_render::duck::ducking(&state, &id, &dir).await?
    )))
}

async fn beats(State(app): State<AppState>, uri: Uri) -> ApiResult<Json<Value>> {
    let q = Query::of(&uri);
    let (dir, state) = app.svc.require()?;
    let clip = match q.opt_str("item")? {
        Some(id) => {
            let seq = match q.opt_str("sequence")? {
                Some(s) => s,
                None => app.svc.sequence_of(&id)?,
            };
            let item = (state.sequences.get(&seq).into_iter())
                .flat_map(|s| &s.tracks)
                .flat_map(|t| &t.items)
                .find(|i| i.id() == id)
                .ok_or_else(|| ApiError::not_found(format!("item {id} not found")))?;
            let Item::Clip(c) = item else {
                return Err(ApiError::invalid(format!("{id} is not a clip")));
            };
            Some(c)
        }
        None => None,
    };
    let id = match clip {
        Some(c) => c.asset.clone(),
        None => q
            .opt_str("asset")?
            .ok_or_else(|| ApiError::invalid("asset: the file to read is required."))?,
    };
    let asset = state
        .project
        .assets
        .get(&id)
        .ok_or_else(|| ApiError::not_found(format!("asset {id} not found")))?;
    let found = if asset.has_audio {
        ovs_render::beats::beats_of(&crate::import::resolve(&dir, &asset.path), &dir).await?
    } else {
        ovs_media::Beats::default()
    };
    Ok(Json(match clip {
        Some(c) => {
            json!({"bpm": found.bpm, "frames": ovs_render::beats::beat_frames(c, &found.beats, state.project.fps)})
        }
        None => json!(found),
    }))
}

async fn channels(State(app): State<AppState>, uri: Uri) -> ApiResult<Json<Value>> {
    let id = Query::of(&uri)
        .opt_str("asset")?
        .ok_or_else(|| ApiError::invalid("asset: the file to read is required."))?;
    let (dir, state) = app.svc.require()?;
    let asset = state
        .project
        .assets
        .get(&id)
        .ok_or_else(|| ApiError::not_found(format!("asset {id} not found")))?;
    let file = crate::import::resolve(&dir, &asset.path);
    let n = ovs_media::channels(&file).await?;
    Ok(Json(json!({ "channels": n })))
}
