//! A picture out of the video (spec 2026-12-23-frames in Open-VFX-Studio-dev).
//!
//! - `POST /api/frames/save {sequence?, at, actor?, runId?}` → `{asset, name, path}`: the frame as the export shows it, as
//!   a picture of the project.
//! - `POST /api/frames/hold {item, at, frames?, expect?, sequence?, actor?, runId?}` → `{asset, item, right, touched, rev,
//!   entryId}` (`right`: the clip's part after it; `expect`: the version the clip was seen in): the clip stands still at `at` for `frames` (2 seconds): it is split, a picture of that frame lies between, the rest moves on.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::State as AxState;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use ovs_project::keys::{Key, keys_at};
use ovs_project::{
    ApplyOpts, Asset, AssetKind, ClipItem, Item, Sequence, State, apply_json, new_id, plan,
};
use ovs_render::Range;
use ovs_render::compose::values::{clip_key_time, clip_values_at};
use serde_json::{Map, Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::frame::{FrameReq, render_still};
use crate::import::{probe_asset, queue_media_jobs};
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::{ProjectService, default_actor};

/// Where the pictures lie in the project.
const FOLDER: &str = "media/frames";
const HOLD_SEC: f64 = 2.0;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/frames/save", post(save))
        .route("/api/frames/hold", post(hold))
}

/// `Film 0m12s05.png`: `of`, then where in it (minutes, seconds, frames).
fn file_name(of: &str, at: i64, fps: f64) -> String {
    let plain: String = of
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .take(80)
        .collect();
    let of = match plain.trim().trim_end_matches('.') {
        "" => "video",
        s => s,
    };
    let rate = (fps.round() as i64).max(1);
    let (sec, frame) = (at / rate, at % rate);
    format!("{of} {}m{:02}s{frame:02}.png", sec / 60, sec % 60)
}

/// Writes `png` into the project under the first free name, and its asset.
async fn keep(dir: &Path, fps: f64, name: &str, png: Vec<u8>) -> ApiResult<(PathBuf, Asset)> {
    let first = dir.join(FOLDER).join(name);
    let file = tokio::task::spawn_blocking(move || -> std::io::Result<PathBuf> {
        if let Some(folder) = first.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let file = ovs_render::unique_out_file(&first);
        ovs_disk::write_whole(&file, png)?;
        Ok(file)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::invalid(format!("the picture cannot be written: {e}")))?;
    let asset = probe_asset(dir, fps, &file.to_string_lossy()).await?;
    Ok((file, asset))
}

/// Pictures that belong to no project after all.
async fn forget(files: &[PathBuf]) {
    for f in files {
        let _ = tokio::fs::remove_file(f).await;
    }
}

impl ProjectService {
    fn still_of(&self, dir: &Path, state: Arc<State>, seq: &str, at: i64) -> FrameReq {
        FrameReq {
            project_dir: dir.to_path_buf(),
            state,
            sequence_id: seq.to_string(),
            at,
            width: None,
            scene_runtime: self.scene_runtime.clone(),
            effect_rig: self.frame_rig.clone(),
        }
    }
}

fn sequence_of(state: &State, given: Option<String>) -> ApiResult<&Sequence> {
    let id = given.unwrap_or_else(|| state.project.main_sequence.clone());
    let seq = state.sequences.get(&id);
    seq.ok_or_else(|| ApiError::not_found(format!("sequence {id} not found")))
}

async fn save(AxState(app): AxState<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let run_id = f.opt_str("runId")?;
    let at = f.opt_num("at", Some(0))?.unwrap_or(0.0) as i64;
    let svc = &app.svc;
    svc.may_edit(&actor, None, run_id.as_deref())?;
    let (dir, state) = svc.require()?;
    let seq = sequence_of(&state, f.opt_str("sequence")?)?;
    if at >= ovs_render::sequence_length(&state, &seq.id) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "NothingThere",
            "there is no picture there: the video ends before it",
        ));
    }
    let fps = state.project.fps;
    // Another timeline than the main one is named with it.
    let of = match seq.id == state.project.main_sequence {
        true => state.project.name.clone(),
        false => format!("{} {}", state.project.name, seq.name),
    };
    let png = render_still(svc.still_of(&dir, state.clone(), &seq.id, at), false).await?;
    let (file, asset) = keep(&dir, fps, &file_name(&of, at, fps), png).await?;
    let name = name_of(&file);
    let ops = [json!({ "op": "addAsset", "asset": asset })];
    let run = svc.open_run(run_id.as_deref());
    let what = format!("Import {name}");
    if let Err(e) = svc.apply_in(&dir, &ops, &actor, run.as_deref(), Some(&what)) {
        forget(&[file]).await;
        return Err(e);
    }
    queue_media_jobs(svc, &dir, fps, &asset);
    Ok(Json(
        json!({ "asset": asset.id, "name": name, "path": asset.path }),
    ))
}

fn name_of(file: &Path) -> String {
    let name = file.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// `v` with everything that has keys standing at its value at key time `k`.
fn settled(v: &Value, k: f64) -> Value {
    match v {
        Value::Object(o) => {
            let keys = o.get("keys").filter(|_| o.len() == 1);
            if let Some(Ok(keys)) = keys.map(|v| serde_json::from_value::<Vec<Key>>(v.clone())) {
                return json!(keys_at(&keys, k));
            }
            Value::Object(o.iter().map(|(n, v)| (n.clone(), settled(v, k))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(|v| settled(v, k)).collect()),
        v => v.clone(),
    }
}

/// The project as big as the clip's file, with nothing in it but what the clip shows of that file: cut out and steadied,
/// not yet coloured, cropped or placed.
fn bare(state: &State, seq: &Sequence, track: usize, clip: &ClipItem, asset: &Asset) -> State {
    let mut st = state.clone();
    let even = |v: Option<f64>, or: i64| v.map_or(or, |v| ((v / 2.0).round() as i64 * 2).max(2));
    st.project.width = even(asset.width, st.project.width);
    st.project.height = even(asset.height, st.project.height);
    let mut c = clip.clone();
    let plain = json!({ "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 });
    c.transform = serde_json::from_value(plain).expect("a transform that does nothing");
    (c.color, c.effects, c.shapes) = (None, None, None);
    (c.transition, c.fade_in, c.fade_out) = (None, None, None);
    let mut only = seq.clone();
    only.tracks = vec![seq.tracks[track].clone()];
    only.tracks[0].items = vec![Item::Clip(c)];
    only.tracks[0].muted = false;
    st.sequences.insert(seq.id.clone(), only);
    st
}

/// The held picture `asset` in the place of `clip`, as that one looks on frame `at`.
fn held(
    state: &State,
    seq: &Sequence,
    clip: &ClipItem,
    at: i64,
    frames: i64,
    asset: &str,
) -> Value {
    let k = clip_key_time(clip, at as f64);
    let clip_json = json!(clip);
    // With the fades, which only the layer knows; in a transition the clip itself, without the other side's part.
    let shown = ovs_render::resolve_timeline(
        state,
        &seq.id,
        Range {
            start: at,
            end: at + 1,
        },
        "",
    );
    let layers = shown.unwrap_or_default();
    let layer = layers
        .iter()
        .find(|l| l.item_id == clip.id && l.cut.is_none());
    let v = match layer {
        Some(l) => ovs_render::values_at(l, at as f64),
        None => clip_values_at(clip, at as f64),
    };
    let mut transform = settled(&clip_json["transform"], k);
    // Shake, zoom punch and push in are in these.
    for (name, v) in [
        ("x", v.x),
        ("y", v.y),
        ("scale", v.scale),
        ("opacity", v.opacity),
    ] {
        transform[name] = json!(v);
    }
    let mut item = json!({
        "id": new_id("i"), "type": "clip", "start": at, "asset": asset, "in": 0, "out": frames, "volumeDb": 0,
        "transform": transform,
    });
    for name in ["color", "shapes"] {
        if let Some(v) = clip_json.get(name) {
            item[name] = settled(v, k);
        }
    }
    let effects = clip_json["effects"].as_array().into_iter().flatten();
    let of_clip = clip.effects.iter().flatten();
    let pages: Vec<Value> = effects
        .zip(of_clip)
        .filter(|(_, e)| e.is_page())
        .map(|(v, _)| settled(v, k))
        .collect();
    if !pages.is_empty() {
        item["effects"] = json!(pages);
    }
    item
}

fn clips(seq: &Sequence) -> impl Iterator<Item = (usize, &ClipItem)> {
    let tracks = seq.tracks.iter().enumerate();
    tracks.flat_map(|(n, t)| {
        t.items.iter().filter_map(move |i| match i {
            Item::Clip(c) => Some((n, c)),
            _ => None,
        })
    })
}

fn no_video(why: String) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "NothingToHold", why)
}

async fn hold(AxState(app): AxState<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let run_id = f.opt_str("runId")?;
    let id = f.str("item")?;
    let at = f.opt_num("at", Some(0))?.unwrap_or(0.0) as i64;
    let svc = &app.svc;
    svc.may_edit(&actor, None, run_id.as_deref())?;
    let (dir, state) = svc.require()?;
    let fps = state.project.fps;
    let two = (HOLD_SEC * fps).round() as i64;
    let frames = f.opt_num("frames", Some(1))?.map_or(two, |n| n as i64);
    let seq = sequence_of(&state, f.opt_str("sequence")?)?;
    let find = |id: &str| clips(seq).find(|(_, c)| c.id == id);
    let mut on = find(&id);
    // A cut-out laid over its own clip: the two are one picture.
    if let Some(of) = on.and_then(|(_, c)| c.linked_to.as_deref()).and_then(find) {
        on = Some(of);
    }
    let Some((track, clip)) = on else {
        let there = seq
            .tracks
            .iter()
            .flat_map(|t| &t.items)
            .any(|i| i.id() == id);
        return Err(match there {
            true => no_video(format!(
                "{id} is no video clip: only a video can stand still"
            )),
            false => ApiError::not_found(format!("item {id} not found")),
        });
    };
    if f.opt_num("expect", Some(0))?
        .is_some_and(|v| v as i64 != clip.version)
    {
        let why = format!("{} has changed since it was read", clip.id);
        return Err(ApiError::new(StatusCode::CONFLICT, "StaleVersion", why)
            .with_item(Some(clip.id.clone())));
    }
    let spans = |c: &ClipItem| c.start <= at && at < c.start + c.len();
    if !spans(clip) {
        return Err(no_video(format!("{id} does not play at that frame")));
    }
    let copies =
        clips(seq).filter(|(_, c)| c.linked_to.as_deref() == Some(clip.id.as_str()) && spans(c));
    let mut pictures = vec![(track, clip)];
    pictures.extend(copies);

    let mut ops: Vec<Value> = vec![];
    let mut files = vec![];
    let mut stills = vec![];
    let mut assets = vec![];
    for (track, c) in &pictures {
        let asset = state.project.assets.get(&c.asset);
        let Some(asset) = asset.filter(|a| a.kind == AssetKind::Video) else {
            forget(&files).await;
            return Err(no_video(format!("{} stands still already", c.id)));
        };
        let cut_out = c.mask.is_some() || c.chroma.is_some() || asset.alpha == Some(true);
        let one = Arc::new(bare(&state, seq, *track, c, asset));
        let of = Path::new(&asset.path).file_stem().unwrap_or_default();
        let name = file_name(&of.to_string_lossy(), at, fps);
        let made = async {
            let png = render_still(svc.still_of(&dir, one, &seq.id, at), cut_out).await?;
            keep(&dir, fps, &name, png).await
        };
        let (file, still) = match made.await {
            Ok(m) => m,
            Err(e) => {
                forget(&files).await;
                return Err(e);
            }
        };
        files.push(file);
        ops.push(json!({ "op": "addAsset", "asset": still }));
        stills.push(
            json!({ "op": "addItem", "sequence": seq.id, "track": seq.tracks[*track].id,
            "item": held(&state, seq, c, at, frames, &still.id) }),
        );
        assets.push(still);
    }
    let done = place(
        &state,
        seq,
        &pictures,
        at,
        frames,
        ops,
        stills.clone(),
        &actor,
    );
    let run = svc.open_run(run_id.as_deref());
    let applied = done.and_then(|(ops, right)| {
        let a = svc.apply_in(&dir, &ops, &actor, run.as_deref(), Some("Freeze frame"))?;
        Ok((a, right))
    });
    let (applied, right) = match applied {
        Ok(a) => a,
        Err(e) => {
            forget(&files).await;
            return Err(e);
        }
    };
    for a in &assets {
        queue_media_jobs(svc, &dir, fps, a);
    }
    Ok(Json(json!({
        "asset": assets[0].id, "item": stills[0]["item"]["id"], "right": right, "entryId": applied.entry_id,
        "touched": applied.touched, "rev": applied.rev,
    })))
}

/// All the ops (`ops` first): the clip and the sound linked to it split at `at`, room for `frames` there, `stills` in it. And
/// the id of the clip's right piece.
#[allow(clippy::too_many_arguments)]
fn place(
    state: &State,
    seq: &Sequence,
    pictures: &[(usize, &ClipItem)],
    at: i64,
    frames: i64,
    mut ops: Vec<Value>,
    stills: Vec<Value>,
    actor: &ovs_project::Actor,
) -> ApiResult<(Vec<Value>, String)> {
    let clip = pictures[0].1;
    let linked = clips(seq).filter(|(_, c)| {
        c.id != clip.id && c.link.is_some() && c.link == clip.link && c.linked_to.is_none()
    });
    let playing = linked.filter(|(_, c)| c.start <= at && at < c.start + c.len());
    let mut own: Vec<String> = vec![];
    for (t, _) in pictures {
        own.push(seq.tracks[*t].id.clone());
    }
    let mut split = |c: &ClipItem| {
        if c.start == at {
            return c.id.clone();
        }
        let id = new_id("i");
        ops.push(json!({ "op": "splitItem", "sequence": seq.id, "item": c.id, "at": at, "rightId": id, "expect": c.version }));
        id
    };
    let right = split(clip);
    for (t, c) in playing {
        split(c);
        own.push(seq.tracks[t].id.clone());
    }
    // The rest moves in the project as the cuts leave it.
    let mut after = state.clone();
    apply_json(&mut after, actor, &ops, ApplyOpts::default()).map_err(ApiError::from_op)?;
    let room = plan::make_room(&after.sequences[&seq.id], at, frames, &own);
    ops.extend(room.ops);
    ops.extend(stills);
    Ok((ops, right))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_named_after_where_it_is_from() {
        assert_eq!(file_name("Film", 365, 30.0), "Film 0m12s05.png");
        assert_eq!(
            file_name("내 영상: 1?", 0, 23.976),
            "내 영상- 1- 0m00s00.png"
        );
        assert_eq!(file_name("...", 1800, 30.0), "video 1m00s00.png");
    }

    #[test]
    fn keys_stand_at_their_value_there() {
        let v = json!({ "x": { "keys": [{ "f": 0, "v": 0 }, { "f": 10, "v": 100 }] }, "scale": 2, "list": [{ "keys": [{ "f": 0, "v": 7 }] }] });
        let s = settled(&v, 5.0);
        assert_eq!(
            (&s["x"], &s["scale"], &s["list"][0]),
            (&json!(50.0), &json!(2), &json!(7.0))
        );
    }
}
