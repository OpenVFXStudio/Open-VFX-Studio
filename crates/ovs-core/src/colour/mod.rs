//! Colour in the core (pro editor, stage 4): the project's LUTs, matching a clip's colours to another's, and the
//! scopes' numbers for an agent. The grade itself is part of a clip (`setItem` with a `color` patch).
//!
//! - `GET /api/luts` → `{luts: [{path, title?, size?, error?}]}`: the `.cube` files in the project's `luts/`.
//! - `POST /api/luts {paths, actor?}` → `{luts: [{path, title?, size}]}`: copies `.cube` files into `luts/` (the same
//!   bytes there are reused, other bytes take `<name>-2`). Each is read first; one that cannot be used refuses all.
//! - `GET /api/luts/points?path=` → `{path, title?, size, values}`: what the preview draws, 16-bit levels of red, green
//!   and blue with red changing fastest. The render reads the same ones, so only `ovs_project::grade::Cube` reads files.
//! - `POST /api/colour/match {sequence?, item, to, at?, toAt?}` → `{item, to, at, toAt, color}`: the wheels that bring
//!   clip `item` closest to clip `to` ([`matching`]). `color` is a `setItem` patch (null: at 0); nothing is changed.
//!   `at` and `toAt` are timeline frames (the middle of each clip without them).
//! - `GET /api/colour/scopes?sequence=&at=` → what the scopes show of a composited frame, in numbers ([`scopes`]).
//! - `GET /api/colour/picked?item=&sequence=&at=` → `{png}`: the frame with what the clip's one colour picks shown
//!   ([`picked`]).
pub mod luts;
pub mod matching;
pub mod picked;
pub mod scopes;

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::State;
use axum::http::Uri;
use axum::routing::{get, post};
use axum::{Json, Router};
use ovs_project::grade::{GradeValues, WHEEL_KEYS, grade_at};
use ovs_project::{ClipItem, DEFAULT_TRANSFORM, Item, State as Timeline, TrackKind};
use serde_json::{Map, Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields, Query};
use crate::server::AppState;
use crate::service::default_actor;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/luts", get(list).post(import))
        .route("/api/luts/points", get(points))
        .route("/api/colour/match", post(match_clip))
        .route("/api/colour/scopes", get(read_scopes))
        .route("/api/colour/picked", get(picked::read))
}

type J = ApiResult<Json<Value>>;

/// Runs file work off the async threads.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
}

async fn list(State(app): State<AppState>) -> J {
    let (dir, _) = app.svc.require()?;
    let luts = blocking(move || Ok(luts::list(&dir))).await?;
    Ok(Json(json!({ "luts": luts })))
}

async fn import(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let paths = f.str_array("paths")?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.check_stopped(&actor)?;
    let (dir, _) = app.svc.require()?;
    let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let luts = blocking(move || luts::import(&dir, &paths)).await?;
    Ok(Json(json!({ "luts": luts })))
}

async fn points(State(app): State<AppState>, uri: Uri) -> J {
    let path = Query::of(&uri)
        .opt_str("path")?
        .ok_or_else(|| ApiError::invalid("path is the LUT's project path (luts/<name>.cube)"))?;
    let (dir, _) = app.svc.require()?;
    let out = blocking(move || luts::points(&dir, &path)).await?;
    Ok(Json(out))
}

/// The sequence named, or the open one.
fn sequence(app: &AppState, given: Option<String>) -> ApiResult<String> {
    given.map_or_else(|| app.svc.open_sequence(), Ok)
}

/// The key time of clip `c`, `t` frames after its start.
fn key_time(c: &ClipItem, t: i64) -> f64 {
    match c.speed_map().and_then(|m| m.try_prepare().ok()) {
        Some(m) => m.key_time(t as f64),
        None => (c.r#in + t) as f64,
    }
}

/// Clip `id` of a sequence whose picture can be graded.
fn clip_of(s: &Timeline, seq: &str, id: &str) -> ApiResult<ClipItem> {
    let q = s
        .sequences
        .get(seq)
        .ok_or_else(|| ApiError::not_found(format!("sequence {seq} not found")))?;
    let (track, item) = q
        .tracks
        .iter()
        .find_map(|t| t.items.iter().find(|i| i.id() == id).map(|i| (t, i)))
        .ok_or_else(|| ApiError::not_found(format!("item {id} not found")))?;
    match item {
        Item::Clip(c) if track.kind == TrackKind::Video => Ok(c.clone()),
        _ => Err(ApiError::invalid(format!(
            "{id} is not a video or picture clip: only those have colour"
        ))),
    }
}

/// The picture of `clip` of the sequence `on` alone, `t` frames after its start, as raw rgb24: its colour as it is in
/// `clip`, without its place, mask and effects.
async fn picture(
    app: &AppState,
    dir: &std::path::Path,
    s: &Timeline,
    on: &str,
    clip: &ClipItem,
    t: i64,
) -> ApiResult<Vec<[u8; 3]>> {
    let mut c = clip.clone();
    c.start = 0;
    c.transform = DEFAULT_TRANSFORM;
    (c.effects, c.mask, c.linked_to, c.link) = (None, None, None, None);
    (c.transition, c.fade_in, c.fade_out) = (None, None, None);
    let mut project = s.project.clone();
    // The frame is the picture's own shape, so no bars beside it count as black.
    if let Some(a) = project.assets.get(&c.asset) {
        let file = crate::import::resolve(dir, &a.path);
        let stored = (
            a.width.unwrap_or(0.0) as i64,
            a.height.unwrap_or(0.0) as i64,
        );
        let size = blocking(move || Ok(ovs_media::shown_size(&file))).await?;
        let (w, h) = size.map_or(stored, |(w, h)| (w.into(), h.into()));
        if w > 0 && h > 0 {
            (project.width, project.height) = (w, h);
        }
    }
    // The main one of a project of its own: another may be, and need not have a video track.
    project.main_sequence = on.into();
    project.sequence_ids = vec![on.into()];
    let mut seq = s.sequences[on].clone();
    seq.size = None;
    seq.tracks.retain(|t| t.kind == TrackKind::Video);
    seq.tracks.truncate(1);
    let Some(track) = seq.tracks.first_mut() else {
        return Err(ApiError::invalid("the timeline has no video track"));
    };
    (track.muted, track.solo) = (false, false);
    track.items = vec![Item::Clip(c)];
    app.svc
        .frame_rgb(dir, Arc::new(Timeline::new(project, vec![seq])), on, t, 320)
        .await
}

async fn match_clip(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let (item, to) = (f.str("item")?, f.str("to")?);
    let seq = sequence(&app, f.opt_str("sequence")?)?;
    let (dir, s) = app.svc.require()?;
    if item == to {
        return Err(ApiError::invalid("a clip is matched to another clip"));
    }
    let (mut c, r) = (clip_of(&s, &seq, &item)?, clip_of(&s, &seq, &to)?);
    let local = |c: &ClipItem, at: Option<i64>| match at {
        Some(at) if (c.start..c.start + c.len()).contains(&at) => Ok(at - c.start),
        Some(at) => Err(ApiError::invalid(format!(
            "frame {at} is not in clip {} ({}..{})",
            c.id,
            c.start,
            c.start + c.len()
        ))),
        None => Ok(c.len() / 2),
    };
    // Its wheels would reach only a part of the picture that is measured whole.
    if c.color.as_ref().is_some_and(|c| c.pick.is_some()) {
        return Err(ApiError::invalid(format!(
            "the colour of {item} is kept to one colour: match it first, then pick"
        )));
    }
    let at = |k: &str| -> ApiResult<Option<i64>> { Ok(f.opt_num(k, Some(0))?.map(|v| v as i64)) };
    let (ct, rt) = (local(&c, at("at")?)?, local(&r, at("toAt")?)?);
    // What the wheels work on: the picture after its five basic values; its curves and LUT come after them.
    let after = grade_at(c.color.as_ref(), key_time(&c, ct)).unwrap_or(GradeValues::NEUTRAL);
    if let Some(color) = &mut c.color {
        *color = ovs_project::Color {
            exposure: color.exposure.clone(),
            contrast: color.contrast.clone(),
            saturation: color.saturation.clone(),
            temperature: color.temperature.clone(),
            vibrance: color.vibrance.clone(),
            ..Default::default()
        };
    }
    let lut = match &after.lut {
        Some(l) if after.lut_strength > 0.0 => {
            let (dir, l) = (dir.clone(), l.clone());
            Some(
                blocking(move || {
                    ovs_render::compose::grade::read_lut(&dir, &l).map_err(ApiError::invalid)
                })
                .await?,
            )
        }
        _ => None,
    };
    let mine = picture(&app, &dir, &s, &seq, &c, ct).await?;
    let theirs = picture(&app, &dir, &s, &seq, &r, rt).await?;
    let wheels = blocking(move || Ok(matching::fit(&mine, &theirs, &after, lut.as_ref()))).await?;
    let color: Map<String, Value> = WHEEL_KEYS
        .iter()
        .zip(wheels)
        .map(|(k, v)| (k.to_string(), if v == 0.0 { Value::Null } else { json!(v) }))
        .collect();
    Ok(Json(json!({
        "item": item, "to": to, "at": c.start + ct, "toAt": r.start + rt, "color": color,
    })))
}

async fn read_scopes(State(app): State<AppState>, uri: Uri) -> J {
    let q = Query::of(&uri);
    let seq = sequence(&app, q.opt_str("sequence")?)?;
    let at = q.int("at", 0, true)?.unwrap_or(0);
    let (dir, s) = app.svc.require()?;
    let px = app.svc.frame_rgb(&dir, s, &seq, at, 480).await?;
    let mut out = blocking(move || Ok(scopes::read(&px))).await?;
    out["at"] = json!(at);
    Ok(Json(out))
}
