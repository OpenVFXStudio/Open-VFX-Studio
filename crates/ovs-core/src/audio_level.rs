//! `POST /api/audio/loudness {items? | track?, sequence?}`: each clip's loudness over the part it plays (EBU R128
//! integrated LUFS and true peak), with its current volume. Read-only: an agent's `level_audio` sets clip volumes
//! from it when the user asks for even sound (generated voice lines came out up to 19 dB apart). Clips are measured
//! a few at a time; what has no sound, or is not a clip, is listed in `skipped` with why.
use std::path::PathBuf;

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use futures::stream::{self, StreamExt};
use ovs_project::{AssetKind, Item, Key, Keyed};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/audio/loudness", post(loudness))
}

/// A clip to measure: its file and the seconds of it the clip plays.
struct Span {
    item: String,
    path: PathBuf,
    from: f64,
    len: f64,
    /// The clip's volume; for a keyed one its loudest key (the level it plays at when fully up).
    volume_db: f64,
    /// The clip as it was measured: `level_audio` changes no other.
    version: i64,
    /// A keyed volume's keys: `level_audio` moves them all by one dB difference, keeping the fade.
    keys: Option<Vec<Key>>,
}

async fn loudness(State(app): State<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let items = if b.get("items").is_some() {
        Some(f.str_array("items")?)
    } else {
        None
    };
    let track = f.opt_str("track")?;
    let sequence = f.opt_str("sequence")?;
    if items.is_none() == track.is_none() {
        return Err(ApiError::invalid("give items (clip ids) or a track"));
    }
    let (dir, state) = app.svc.require()?;
    let seq_id = match (sequence, items.as_ref().and_then(|i| i.first())) {
        (Some(s), _) => s,
        (None, Some(item)) => app.svc.sequence_of(item)?,
        (None, None) => app.svc.open_sequence()?,
    };
    let seq = state
        .sequences
        .get(&seq_id)
        .ok_or_else(|| ApiError::not_found(format!("sequence {seq_id} not found")))?;
    let fps = state.project.fps;
    let mut spans = Vec::new();
    let mut skipped = Vec::new();
    let mut found = Vec::new();
    for t in &seq.tracks {
        let on_track =
            track.as_deref() == Some(t.id.as_str()) || track.as_deref() == Some(t.name.as_str());
        for it in &t.items {
            let wanted = on_track
                || items
                    .as_ref()
                    .is_some_and(|w| w.iter().any(|x| x == it.id()));
            if !wanted {
                continue;
            }
            found.push(it.id().to_string());
            let Item::Clip(c) = it else {
                if items.is_some() {
                    skipped.push(
                        json!({ "item": it.id(), "why": "not a clip (no sound of its own)" }),
                    );
                }
                continue;
            };
            let Some(a) = state.project.assets.get(&c.asset) else {
                skipped.push(json!({ "item": c.id, "why": "its media is not in the project" }));
                continue;
            };
            if !(a.kind == AssetKind::Audio || a.has_audio) {
                skipped.push(json!({ "item": c.id, "why": "no sound" }));
                continue;
            }
            spans.push(Span {
                item: c.id.clone(),
                version: it.version(),
                path: crate::import::resolve(&dir, &a.path),
                from: c.r#in as f64 / fps,
                len: (c.out - c.r#in) as f64 / fps,
                volume_db: match &c.volume_db {
                    Keyed::Keys { keys } if !keys.is_empty() => {
                        keys.iter().map(|k| k.v).fold(f64::NEG_INFINITY, f64::max)
                    }
                    v => v.value(),
                },
                keys: match &c.volume_db {
                    Keyed::Keys { keys } if !keys.is_empty() => Some(keys.clone()),
                    _ => None,
                },
            });
        }
    }
    for id in items.iter().flatten() {
        if !found.contains(id) {
            skipped.push(json!({ "item": id, "why": "not found" }));
        }
    }
    let measured: Vec<Value> = stream::iter(spans)
        .map(|s| async move {
            match ovs_media::measure_loudness_span(&s.path, Some((s.from, s.len))).await {
                Ok(l) => {
                    let mut m = json!({
                        "item": s.item, "lufs": l.integrated, "truePeak": l.true_peak, "volumeDb": s.volume_db,
                        "version": s.version,
                    });
                    if let Some(k) = &s.keys {
                        m["keys"] = json!(k);
                    }
                    Ok(m)
                }
                Err(e) => Err(json!({ "item": s.item, "why": e.to_string() })),
            }
        })
        .buffered(4)
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .filter_map(|r| r.map_err(|e| skipped.push(e)).ok())
        .collect();
    Ok(Json(
        json!({ "sequence": seq_id, "items": measured, "skipped": skipped }),
    ))
}
