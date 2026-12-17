//! `/api/speed/*`: the media the studio's preview plays a clip with speed from (spec "Clip speed", stage 2, in
//! Open-VFX-Studio-dev: 2026-12-17-effects-keyframes-speed-design; plan 2026-12-17-clip-speed, Task 11). Shaped like
//! `/api/vfx/preview` (`vfx/preview.rs`): a request answers `{state: "ready", path}` or `{state: "making", job, path}`,
//! one job per file, and the file is served under `/media/<path>`; the studio asks again when the job is done.
//!
//! - `GET /api/speed/reversed?asset=&in=&out=`: the source's frames `[in, out)` backwards, at project fps and 540 p,
//!   without sound, H.264 (`cache/reversed/<hash>.mp4`). A reversed clip is then a forward map over it. No H.264
//!   encoder on this machine: `{state: "unavailable"}`, and the preview shows the frame under the playhead.
//! - `GET /api/speed/sound?sequence=&item=`: the clip's sound through its time map, the very WAV the render uses
//!   (`cache/speed/<hash>.wav`, [`ovs_render::speed_sound`]), so preview and render sound the same.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use ovs_media::{MediaError, ReverseOpts, proxy_encoder_args, reverse_range};
use ovs_project::{AssetKind, Item};
use ovs_render::speed_sound::{SoundReq, speed_sound_path, speed_sound_run};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::errors::{ApiError, ApiResult};
use crate::jobs::{JobError, JobSpec};
use crate::routes::Query;
use crate::server::AppState;
use crate::service::ProjectService;

type J = ApiResult<Json<Value>>;

/// The reversed proxy's height, as normal proxies.
const HEIGHT: u32 = 540;
/// Files of each kind kept in the cache folder (the newest; older ones are made again when asked for).
const KEEP: usize = 24;
/// A file this young is never pruned: a render may be reading it (renders share `cache/speed`).
const MIN_AGE: Duration = Duration::from_secs(600);
/// The preview job kind (the studio and the tests find them by it).
pub const KIND: &str = "speed-preview";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/speed/reversed", get(reversed))
        .route("/api/speed/sound", get(sound))
}

/// Deletes all but the `keep` newest finished `.ext` files in `dir` (a file being written, or younger than `min_age`,
/// is left alone).
pub(crate) fn prune(dir: &Path, ext: &str, keep: usize, min_age: Duration) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let suffix = format!(".{ext}");
    let now = SystemTime::now();
    let mut done: Vec<(SystemTime, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            n.ends_with(&suffix) && !n.contains(".part")
        })
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    done.sort_by_key(|d| std::cmp::Reverse(d.0));
    for (at, p) in done.into_iter().skip(keep) {
        if now.duration_since(at).is_ok_and(|age| age >= min_age) {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn key_of(parts: &[&str]) -> String {
    let h = Sha256::digest(parts.join("|"));
    h.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// A file's identity for a cache key: its size and modification time.
fn stamp(p: &Path) -> String {
    let Ok(m) = std::fs::metadata(p) else {
        return "missing".into();
    };
    let t = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!("{}|{t}", m.len())
}

/// The live job with this label (one job per file), if any.
fn live_job(svc: &ProjectService, label: &str) -> Option<String> {
    svc.jobs()
        .list()
        .into_iter()
        .find(|j| j.kind == KIND && j.label == label && j.state.is_live())
        .map(|j| j.id)
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `?asset=&in=&out=` → the reversed proxy of source frames `[in, out)`.
async fn reversed(State(app): State<AppState>, uri: axum::http::Uri) -> J {
    let q = Query::of(&uri);
    let asset = q
        .opt_str("asset")?
        .ok_or_else(|| ApiError::invalid("asset: Required"))?;
    let from = q.int("in", 0, true)?.unwrap_or(0);
    let to = q.int("out", 0, true)?.unwrap_or(0);
    if to <= from {
        return Err(ApiError::invalid(format!(
            "out: must be above in ({from}), not {to}"
        )));
    }
    Ok(Json(ask_reversed(&app.svc, &asset, from, to).await?))
}

async fn ask_reversed(svc: &Arc<ProjectService>, id: &str, from: i64, to: i64) -> ApiResult<Value> {
    let (dir, state) = svc.require()?;
    let a = state
        .project
        .assets
        .get(id)
        .ok_or_else(|| ApiError::not_found(format!("asset {id} not found")))?;
    if a.kind != AssetKind::Video {
        return Err(ApiError::invalid(format!("asset: {id} is not a video")));
    }
    if to > a.duration_frames {
        return Err(ApiError::invalid(format!(
            "out: {to} is past the end of {id} ({} frames)",
            a.duration_frames
        )));
    }
    let fps = state.project.fps;
    let src = crate::import::resolve(&dir, &a.path);
    let key = key_of(&[
        "speed-reversed-proxy-1",
        id,
        &stamp(&src),
        &format!("{from}-{to}"),
        &fps.to_string(),
        &HEIGHT.to_string(),
    ]);
    let rel = format!("cache/reversed/{key}.mp4");
    let dest = dir.join(&rel);
    if dest.is_file() {
        return Ok(json!({ "state": "ready", "path": rel }));
    }
    let label = format!("Reversed preview {key}");
    if let Some(job) = live_job(svc, &label) {
        return Ok(json!({ "state": "making", "job": job, "path": rel }));
    }
    // Never libx264 (not in OVS's ffmpeg): the machine's H.264 encoder, or no proxy.
    let encoder = ovs_media::detect_encoders()
        .await
        .map_err(|e| ApiError::invalid(e.to_string()))?
        .h264;
    // A source with transparency has no H.264 form (the preview shows the frame under the playhead too).
    if encoder.is_empty() || a.alpha == Some(true) {
        let why = if a.alpha == Some(true) {
            "a clip with transparency has no reversed preview"
        } else {
            "this computer has no H.264 encoder for a reversed preview"
        };
        return Ok(json!({ "state": "unavailable", "message": why }));
    }
    let quality: Vec<String> = proxy_encoder_args(&encoder)
        .map_err(|e| ApiError::invalid(e.to_string()))?
        .into_iter()
        .skip(2)
        .chain(["-g".to_string(), "15".to_string()])
        .collect();
    let subject = file_name(&src);
    let job = svc.jobs().add(
        JobSpec::new(KIND, label, true, move |ctx| async move {
            let mut opts = ReverseOpts::new(fps);
            opts.height = Some(HEIGHT);
            opts.encoder = Some(encoder);
            opts.quality_args = quality;
            opts.cancel = Some(ctx.cancel_token());
            let c = ctx.clone();
            opts.on_progress = Some(Box::new(move |f| c.progress(f)));
            match reverse_range(&src, from, to - from, &dest, opts).await {
                Ok(()) => {}
                Err(MediaError::Cancelled) => return Err(JobError::Cancelled),
                // Another maker (a second window) finished the same file first.
                Err(_) if dest.is_file() => {}
                Err(e) => return Err(JobError::failed(e)),
            }
            if let Some(d) = dest.parent() {
                prune(d, "mp4", KEEP, Duration::ZERO);
            }
            Ok(json!({ "path": dest.to_string_lossy() }))
        })
        .with_size((to - from) as f64)
        .about(subject),
    );
    Ok(json!({ "state": "making", "job": job.id, "path": rel }))
}

/// `?sequence=&item=` → the clip's speed sound.
async fn sound(State(app): State<AppState>, uri: axum::http::Uri) -> J {
    let q = Query::of(&uri);
    let sequence = q
        .opt_str("sequence")?
        .ok_or_else(|| ApiError::invalid("sequence: Required"))?;
    let item = q
        .opt_str("item")?
        .ok_or_else(|| ApiError::invalid("item: Required"))?;
    Ok(Json(ask_sound(&app.svc, &sequence, &item)?))
}

fn ask_sound(svc: &Arc<ProjectService>, sequence: &str, item: &str) -> ApiResult<Value> {
    let found = svc.find_item(sequence, item)?;
    let Item::Clip(c) = found.item else {
        return Err(ApiError::invalid(format!(
            "item: {item} is not a video or sound clip"
        )));
    };
    let map = c
        .speed_map()
        .ok_or_else(|| ApiError::invalid(format!("item: {item} has no speed")))?;
    let (dir, state) = svc.require()?;
    let a = state
        .project
        .assets
        .get(&c.asset)
        .ok_or_else(|| ApiError::not_found(format!("asset {} not found", c.asset)))?;
    if !a.has_audio {
        return Err(ApiError::invalid(format!(
            "item: {item} has no sound to play at its speed"
        )));
    }
    let src = crate::import::resolve(&dir, &a.path);
    let req = SoundReq {
        src: src.clone(),
        map,
        len: c.len(),
        fps: state.project.fps,
        sample_rate: ovs_render::compose::graph::SAMPLE_RATE,
        range: (c.r#in, c.out),
    };
    // The render's file: the same request, the same cache key.
    let dest = speed_sound_path(&req, &dir).map_err(|e| ApiError::invalid(format!("item: {e}")))?;
    let rel = dest
        .strip_prefix(&dir)
        .map(|r| r.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| dest.to_string_lossy().into_owned());
    if dest.is_file() {
        return Ok(json!({ "state": "ready", "path": rel }));
    }
    let label = format!("Speed sound {}", file_name(&dest));
    if let Some(job) = live_job(svc, &label) {
        return Ok(json!({ "state": "making", "job": job, "path": rel }));
    }
    let len = req.len;
    let project_dir = dir.clone();
    let job = svc.jobs().add(
        JobSpec::new(KIND, label, false, move |ctx| async move {
            let cancel = ctx.cancel_token();
            let c = ctx.clone();
            let made = tokio::select! {
                f = speed_sound_run(&req, &project_dir, Some(Box::new(move |f| c.progress(f)))) => f,
                () = cancel.cancelled() => return Err(JobError::Cancelled),
            };
            let file = match made {
                Ok(f) => f,
                // Another maker (a render) finished the same file first.
                Err(_) if dest.is_file() => dest.clone(),
                Err(e) => return Err(JobError::failed(e)),
            };
            if let Some(d) = file.parent() {
                prune(d, "wav", KEEP, MIN_AGE);
            }
            Ok(json!({ "path": file.to_string_lossy() }))
        })
        .with_size(len as f64)
        .about(file_name(&src)),
    );
    Ok(json!({ "state": "making", "job": job.id, "path": rel }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_keeps_the_newest_finished_files_of_its_kind() {
        let d = std::env::temp_dir().join(format!("ovs-prune-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let t0 = SystemTime::now() - Duration::from_secs(1000);
        for (i, n) in ["a.wav", "b.wav", "c.wav", "d.mkv", "e.part-1.wav"]
            .iter()
            .enumerate()
        {
            let f = std::fs::File::create(d.join(n)).unwrap();
            f.set_modified(t0 + Duration::from_secs(i as u64)).unwrap();
        }
        // The two newest (b, c) stay; the part file and the other kind are not touched.
        prune(&d, "wav", 2, Duration::from_secs(10));
        let mut left: Vec<String> = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .map(|e| file_name(&e.path()))
            .collect();
        left.sort();
        assert_eq!(left, ["b.wav", "c.wav", "d.mkv", "e.part-1.wav"]);
        // Nothing older than the limit is deleted when all are younger than the minimum age.
        prune(&d, "wav", 0, Duration::from_secs(100_000));
        assert!(d.join("b.wav").is_file());
        prune(&d, "wav", 0, Duration::ZERO);
        assert!(!d.join("b.wav").is_file() && d.join("d.mkv").is_file());
        let _ = std::fs::remove_dir_all(&d);
    }
}
