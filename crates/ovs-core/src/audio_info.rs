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
//!
//! `POST /api/audio/cut-edges {sequence, ranges: [{start, end}], tracks?, breath?}`: the same ranges (frames; touching ones
//! as one) with each edge at the quietest place near it, for a cut by the words, and `breath` seconds of quiet left at each
//! (ovs-render `cut_edges.rs`). Changes nothing.
//!
//! `GET /api/audio/pauses` and `GET|PUT /api/audio/fillers`: see `pauses.rs` and `fillers.rs`.
use axum::extract::State;
use axum::http::Uri;
use axum::routing::{get, post};
use axum::{Json, Router};
use ovs_project::Item;
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields, Query};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/audio/channels", get(channels))
        .route("/api/audio/ducking", get(ducking))
        .route("/api/audio/beats", get(beats))
        .route("/api/audio/pauses", get(crate::pauses::pauses))
        .route(
            "/api/audio/fillers",
            get(crate::fillers::get).put(crate::fillers::put),
        )
        .route("/api/audio/cut-edges", post(cut_edges))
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

async fn cut_edges(State(app): State<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    #[derive(serde::Deserialize, serde::Serialize)]
    struct Part {
        start: i64,
        end: i64,
    }
    let f = Fields::of(&b)?;
    let id = f
        .opt_str("sequence")?
        .ok_or_else(|| ApiError::invalid("sequence: the sequence to cut is required."))?;
    let bad = |what: &str| ApiError::invalid(format!("{what}: cannot be read"));
    let parts = f.raw("ranges").cloned().unwrap_or_default();
    let parts: Vec<Part> = serde_json::from_value(parts).map_err(|_| bad("ranges"))?;
    let tracks = f.raw("tracks").filter(|t| !t.is_null()).cloned();
    let tracks: Option<Vec<String>> = tracks
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| bad("tracks"))?;
    let breath = f.raw("breath").filter(|b| !b.is_null());
    let breath = breath
        .map(|b| b.as_f64().ok_or_else(|| bad("breath")))
        .transpose()?
        .map(|b| b.clamp(0.0, 5.0));
    let (dir, state) = app.svc.require()?;
    if !state.sequences.contains_key(&id) {
        return Err(ApiError::not_found(format!("sequence {id} not found")));
    }
    let ranges: Vec<(i64, i64)> = parts.iter().map(|p| (p.start, p.end)).collect();
    let tracks = tracks.as_deref();
    let got = ovs_render::cut_edges::word_edges(&state, &id, &ranges, tracks, breath, &dir).await?;
    let got = got.into_iter().map(|(start, end)| Part { start, end });
    Ok(Json(json!({ "ranges": got.collect::<Vec<_>>() })))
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
