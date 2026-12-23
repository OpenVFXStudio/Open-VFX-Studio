//! `/api/speed/*`: the media the studio's preview plays a clip with speed from (spec "Clip speed", stage 2, in
//! Open-VFX-Studio-dev: 2026-12-17-effects-keyframes-speed-design; plan 2026-12-17-clip-speed, Task 11). Shaped like
//! `/api/vfx/preview` (`vfx/preview.rs`): a request answers `{state: "ready", path}` or `{state: "making", job, path}`,
//! one job per file, and the file is served under `/media/<path>`; the studio asks again when the job is done.
//!
//! - `GET /api/speed/reversed?asset=&in=&out=`: the source's frames `[in, out)` backwards, at project fps and the
//!   height of normal proxies ([`crate::import::proxy_height`]: the project's, never above the source's), without sound, H.264 (`cache/reversed/<hash>.mp4`). A reversed clip is then a forward map over it. No H.264
//!   encoder on this machine, or a source with transparency: `{state: "unavailable"}`, and the preview shows the frame
//!   under the playhead.
//! - `GET /api/speed/sound?sequence=&item=`: the clip's sound through its time map, with its tone, or both, the very WAV
//!   the render uses (`cache/speed/<hash>.wav`, [`ovs_render::tone`]), so preview and render sound the same. The studio
//!   may send the clip it plays (`speed` as JSON, `from`, `cut`, `duration`, `in`, `out`, `tone` as JSON): until the
//!   clip here is that one (an edit on its way) the answer is `{state: "making"}` with no job, so an older clip's WAV is never taken for it.
//!   `without=noise`: the clip without its noise tools (`tone` then has none either), to hear it before and after.
//!
//! A job that fails is not started again by the next ask: its file answers `{state: "unavailable", message}` for the
//! rest of the session (other inputs are another file, and are made).
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use ovs_media::{MediaError, ReverseOpts, proxy_encoder_args, reverse_range};
use ovs_project::sound::Tone;
use ovs_project::{AssetKind, Item, Keyed};
use ovs_render::speed_media::touch;
use ovs_render::tone::{ClipSoundReq, clip_sound_path, clip_sound_run};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::errors::{ApiError, ApiResult};
use crate::jobs::{JobError, JobSpec};
use crate::routes::Query;
use crate::server::AppState;
use crate::service::ProjectService;

type J = ApiResult<Json<Value>>;

/// Files of each kind kept in a cache folder (the newest; older ones are made again when asked for).
const KEEP: usize = 24;
/// Bytes of render intermediates (reversed `.mkv`, lossless `utvideo` at source size without NVENC) kept besides the
/// ones in use: the newest that fit. Without a cap 24 of them reach tens of GB on a CPU-only PC.
const KEEP_MKV_BYTES: u64 = 8 << 30;
/// A file in `cache/speed` this young is never pruned (a render that just made it has not read it yet).
const MIN_AGE: Duration = Duration::from_secs(600);
/// The preview job kind (the studio and the tests find them by it).
pub const KIND: &str = "speed-preview";

/// Files whose job failed this session, with why: asked again, they answer `unavailable` instead of a new job each
/// time the studio polls. A file's name is a hash of everything it is made from, so changed inputs are a new file.
static FAILED: LazyLock<Mutex<HashMap<PathBuf, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn failed(dest: &Path) -> Option<Value> {
    let why = FAILED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(dest)
        .cloned()?;
    Some(json!({ "state": "unavailable", "message": why }))
}

fn remember_failure(dest: &Path, why: String) {
    FAILED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(dest.to_path_buf(), why);
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/speed/reversed", get(reversed))
        .route("/api/speed/sound", get(sound))
}

/// [`ovs_render::speed_media::prune_media`]: all but the `keep` newest finished `.ext` files in `dir` not in `in_use`
/// go, and the older ones past `max_bytes`; never one younger than `min_age`, nor one a render holds.
pub(crate) fn prune(
    dir: &Path,
    ext: &str,
    keep: usize,
    max_bytes: u64,
    min_age: Duration,
    in_use: &HashSet<OsString>,
) {
    ovs_render::speed_media::prune_media(dir, ext, keep, max_bytes, min_age, in_use);
}

/// Prunes the preview's and the render's speed caches: the newest [`KEEP`] of each kind stay, and so does everything a
/// clip with speed in the project would use now. Then the effect cache (stage 3) by the same rules: the spans a clip
/// with page effects on a sequence uses stay, the rest go least recently used first past its byte cap
/// (`ovs_render::effects::prune_effect_cache`). Nothing is deleted while a render is live (it makes or reads these
/// files for as long as it runs); one that starts while this runs holds the files it reads before it looks them up,
/// and each removal re-checks that hold and the file's time under one lock (`prune_media`), so a file it or the preview
/// found meanwhile stays. Called when a project opens and when a render ends.
pub async fn prune_caches(svc: &ProjectService) {
    if svc
        .jobs()
        .list()
        .iter()
        .any(|j| j.kind == "render" && j.state.is_live())
    {
        return;
    }
    let Ok((dir, state)) = svc.require() else {
        return;
    };
    let mut used = ovs_render::speed_media_in_use(&state, &dir)
        .await
        .unwrap_or_default();
    // A reversed proxy a reversed clip of the project would ask for.
    for c in state
        .sequences
        .values()
        .flat_map(|q| &q.tracks)
        .flat_map(|t| &t.items)
        .filter_map(|i| match i {
            Item::Clip(c) => Some(c),
            _ => None,
        })
    {
        if c.speed_map()
            .and_then(|m| m.try_prepare().ok())
            .is_some_and(|tm| tm.reverse())
            && let Some(a) = state.project.assets.get(&c.asset)
        {
            let src = source_of(&dir, &a.path);
            let height = crate::import::proxy_height_of(&dir, state.project.height, a);
            used.insert(dir.join(proxy_rel(
                &c.asset,
                &src,
                ovs_project::cuts::picture_reach(&state, c),
                state.project.fps,
                height,
            )));
        }
    }
    let names: HashSet<OsString> = used
        .iter()
        .filter_map(|p| p.file_name().map(OsString::from))
        .collect();
    let (speed, reversed) = (
        dir.join("cache").join("speed"),
        dir.join("cache").join("reversed"),
    );
    let cache = dir.join("cache");
    tokio::task::spawn_blocking(move || {
        // A crash's half-made files, gigabytes of them for a long clip.
        ovs_media::left::clear_cache(&cache);
        prune(&reversed, "mp4", KEEP, u64::MAX, Duration::ZERO, &names);
        prune(&speed, "wav", KEEP, u64::MAX, MIN_AGE, &names);
        prune(&speed, "mkv", KEEP, KEEP_MKV_BYTES, MIN_AGE, &names);
    })
    .await
    .ok();
    let in_use = ovs_render::effects::effect_spans_in_use(&state, &dir).await;
    ovs_render::effects::prune_effect_cache(&dir, &in_use, false).await;
}

/// Prunes once job `id` (a render) is no longer live: a render makes a speed clip's WAV and reversed intermediate
/// without any preview job (a constant forward clip, an agent-only session), so its end is when those caches grow.
/// [`prune_caches`] still waits for every other render to end.
pub fn prune_when_ended(svc: &Arc<ProjectService>, id: String) {
    // Subscribed before the first look, so an end in between is not missed.
    let mut rx = svc.jobs().subscribe();
    let weak = Arc::downgrade(svc);
    fn ended(weak: &std::sync::Weak<ProjectService>, id: &str) -> bool {
        weak.upgrade()
            .is_none_or(|s| s.jobs().get(id).is_none_or(|j| !j.state.is_live()))
    }
    tokio::spawn(async move {
        if !ended(&weak, &id) {
            loop {
                match rx.recv().await {
                    Ok(j) if j.id == id && !j.state.is_live() => break,
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        if ended(&weak, &id) {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                }
            }
        }
        if let Some(s) = weak.upgrade() {
            prune_caches(&s).await;
        }
    });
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

/// The media file of an asset as the render names it (`<project>/<path>` with forward slashes), so a cache key made
/// here is the one the render makes.
fn source_of(dir: &Path, asset_path: &str) -> PathBuf {
    PathBuf::from(ovs_render::join_path(&dir.to_string_lossy(), asset_path))
}

/// Project-relative path of the reversed proxy of `src`'s frames `[from, to)` at `height`.
fn proxy_rel(asset: &str, src: &Path, (from, to): (i64, i64), fps: f64, height: u32) -> String {
    let key = key_of(&[
        "speed-reversed-proxy-4",
        asset,
        &stamp(src),
        &format!("{from}-{to}"),
        &fps.to_string(),
        &height.to_string(),
    ]);
    format!("cache/reversed/{key}.mp4")
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// An encoder's proxy arguments without their leading `-c:v <encoder>` pair (the reverse routine adds its own).
fn without_codec(args: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "-c:v" {
            it.next();
        } else {
            out.push(a);
        }
    }
    out
}

/// `?asset=&in=&out=` → the reversed proxy of source frames `[in, out)`.
async fn reversed(State(app): State<AppState>, uri: axum::http::Uri) -> J {
    let q = Query::of(&uri);
    let asset = q
        .opt_str("asset")?
        .ok_or_else(|| ApiError::invalid("asset: the video asset to reverse is required."))?;
    let from = q.int("in", 0, true)?.unwrap_or(0);
    let to = q.int("out", 0, true)?.unwrap_or(0);
    if to <= from {
        return Err(ApiError::invalid(format!(
            "out: the range must end after it starts at frame {from}, but out is {to}."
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
        return Err(ApiError::invalid(format!(
            "asset: {id} is not a video, so it has no reversed preview."
        )));
    }
    if to > a.duration_frames {
        return Err(ApiError::invalid(format!(
            "out: frame {to} is past the end of {id}, which has {} frames.",
            a.duration_frames
        )));
    }
    let fps = state.project.fps;
    let src = source_of(&dir, &a.path);
    let height = crate::import::proxy_height_of(&dir, state.project.height, a);
    let rel = proxy_rel(id, &src, (from, to), fps, height);
    let dest = dir.join(&rel);
    if dest.is_file() {
        touch(&dest);
        return Ok(json!({ "state": "ready", "path": rel }));
    }
    if let Some(no) = failed(&dest) {
        return Ok(no);
    }
    // Never libx264 (not in OVS's ffmpeg): the machine's H.264 encoder, or no proxy. Found before the job check, so
    // two requests at once reach the unique add the same way.
    let stored = (a.width.unwrap_or(16.0), a.height.unwrap_or(9.0));
    let shown = ovs_media::shown_size(&src).map_or(stored, |(w, h)| (w.into(), h.into()));
    let shape = shown.0 / shown.1.max(1.0);
    let width = (f64::from(height) * shape).round() as u32;
    let encoder = match ovs_media::h264_for(width, height).await {
        Err(MediaError::NoEncoder) => String::new(),
        found => found.map_err(|e| {
            ApiError::internal(format!(
                "OVS could not look up this computer's video encoders: {e}"
            ))
        })?,
    };
    // A source with transparency has no H.264 form (the preview shows the frame under the playhead too).
    if encoder.is_empty() || a.alpha == Some(true) {
        let why = if a.alpha == Some(true) {
            "A clip with transparency has no reversed preview."
        } else {
            "This computer has no H.264 encoder for a reversed preview."
        };
        return Ok(json!({ "state": "unavailable", "message": why }));
    }
    let quality: Vec<String> =
        without_codec(proxy_encoder_args(&encoder, width, height).map_err(|e| {
            ApiError::internal(format!("OVS has no preview settings for {encoder}: {e}"))
        })?)
        .into_iter()
        .chain(["-g".to_string(), "15".to_string()])
        .collect();
    let label = format!("Reversed preview {}", file_name(&dest));
    let weak = Arc::downgrade(svc);
    let subject = file_name(&src);
    let (job, _) = svc.jobs().add_unique(
        JobSpec::new(KIND, label, true, move |ctx| async move {
            let mut opts = ReverseOpts::new(fps);
            opts.height = Some(height);
            opts.encoder = Some(encoder);
            opts.quality_args = quality;
            opts.to_play = true;
            opts.cancel = Some(ctx.cancel_token());
            let c = ctx.clone();
            opts.on_progress = Some(Box::new(move |f| c.progress(f)));
            match reverse_range(&src, from, to - from, &dest, opts).await {
                Ok(()) => {}
                Err(MediaError::Cancelled) => return Err(JobError::Cancelled),
                // Another maker (a second window) finished the same file first.
                Err(_) if dest.is_file() => {}
                Err(e) => {
                    remember_failure(
                        &dest,
                        format!("OVS could not make the reversed preview of this clip: {e}"),
                    );
                    return Err(JobError::failed(e));
                }
            }
            if let Some(s) = weak.upgrade() {
                prune_caches(&s).await;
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
        .ok_or_else(|| ApiError::invalid("sequence: the sequence of the clip is required."))?;
    let item = q
        .opt_str("item")?
        .ok_or_else(|| ApiError::invalid("item: the clip to make the sound of is required."))?;
    let want = Wanted::of(&q)?;
    Ok(Json(ask_sound(&app.svc, &sequence, &item, &want)?))
}

/// The clip as the studio plays it (each field optional, null for a clip without one): what the sound it asks for must
/// be made from.
#[derive(Default)]
struct Wanted {
    speed: Option<Option<Keyed>>,
    from: Option<i64>,
    cut: Option<i64>,
    duration: Option<i64>,
    range: (Option<i64>, Option<i64>),
    tone: Option<Option<Tone>>,
    /// `without=noise`: the clip as it is without its noise tools, to compare.
    without_noise: bool,
}

impl Wanted {
    fn of(q: &Query) -> ApiResult<Wanted> {
        let speed = match q.get("speed")? {
            None => None,
            Some(s) => Some(serde_json::from_str::<Option<Keyed>>(&s).map_err(|e| {
                ApiError::invalid(format!(
                    "speed: the clip's speed must be a number or {{\"keys\": [...]}} as JSON, but it is {s:?} ({e})."
                ))
            })?),
        };
        Ok(Wanted {
            speed,
            from: q.int("from", i64::MIN, false)?,
            cut: q.int("cut", i64::MIN, false)?,
            duration: q.int("duration", 1, false)?,
            range: (q.int("in", 0, false)?, q.int("out", 0, false)?),
            tone: match q.get("tone")? {
                None => None,
                Some(s) => Some(serde_json::from_str::<Option<Tone>>(&s).map_err(|e| {
                    ApiError::invalid(format!(
                        "tone: the clip's tone must be its settings as JSON, but it is {s:?} ({e})."
                    ))
                })?),
            },
            without_noise: q.opt_str("without")?.as_deref() == Some("noise"),
        })
    }

    /// Whether the clip (map, length, shown range, tone) is what was asked for, field by field.
    fn matches(&self, req: &ClipSoundReq) -> bool {
        let map = req.map.as_ref();
        (self.speed.as_ref()).is_none_or(|s| s.as_ref() == map.map(|m| &m.speed))
            && self.from.is_none_or(|f| map.is_some_and(|m| f == m.from))
            && self.cut.is_none_or(|c| map.is_some_and(|m| c == m.cut))
            && self.duration.is_none_or(|d| d == req.len)
            && self.range.0.is_none_or(|i| i == req.range.0)
            && self.range.1.is_none_or(|o| o == req.range.1)
            && self.tone.is_none_or(|t| t == req.tone)
    }

    /// Whether what was asked for is more than the clip here has: a setting the studio made that is on its way.
    fn ahead(&self) -> bool {
        matches!(self.speed, Some(Some(_))) || matches!(self.tone, Some(Some(_)))
    }
}

fn ask_sound(
    svc: &Arc<ProjectService>,
    sequence: &str,
    item: &str,
    want: &Wanted,
) -> ApiResult<Value> {
    let found = svc.find_item(sequence, item)?;
    let Item::Clip(c) = found.item else {
        return Err(ApiError::invalid(format!(
            "item: {item} is not a video or sound clip."
        )));
    };
    let (dir, state) = svc.require()?;
    let a = state
        .project
        .assets
        .get(&c.asset)
        .ok_or_else(|| ApiError::not_found(format!("asset {} not found", c.asset)))?;
    if !a.has_audio {
        return Err(ApiError::invalid(format!("item: {item} has no sound.")));
    }
    let src = source_of(&dir, &a.path);
    let mut heard = c.clone();
    if want.without_noise
        && let Some(s) = &mut heard.sound
    {
        s.tone = s.tone.without_noise().unwrap_or_default();
    }
    let req = match ClipSoundReq::of(&state, &heard, src.clone()) {
        Some(r) if want.matches(&r) => r.played(&dir),
        None if !want.ahead() => {
            return Err(ApiError::invalid(format!(
                "item: {item} has no speed and no tone: its sound is its source's."
            )));
        }
        // The studio's edit has not reached this project yet: it asks again.
        _ => return Ok(json!({ "state": "making" })),
    };
    // The render's file: the same request, the same cache key.
    let dest = clip_sound_path(&req, &dir)
        .map_err(|e| ApiError::invalid(format!("item: the sound of {item} cannot be made: {e}")))?;
    let rel = dest
        .strip_prefix(&dir)
        .map(|r| r.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| dest.to_string_lossy().into_owned());
    if dest.is_file() {
        touch(&dest);
        return Ok(json!({ "state": "ready", "path": rel }));
    }
    if let Some(no) = failed(&dest) {
        return Ok(no);
    }
    let label = match &req.map {
        Some(_) => format!("Speed sound {}", file_name(&dest)),
        None => format!("Clip sound {}", file_name(&dest)),
    };
    let len = req.len;
    let project_dir = dir.clone();
    let weak = Arc::downgrade(svc);
    let (job, _) = svc.jobs().add_unique(
        JobSpec::new(KIND, label, false, move |ctx| async move {
            let cancel = ctx.cancel_token();
            let c = ctx.clone();
            let made = tokio::select! {
                f = clip_sound_run(&req, &project_dir, Some(Box::new(move |f| c.progress(f)))) => f,
                () = cancel.cancelled() => return Err(JobError::Cancelled),
            };
            let file = match made {
                Ok(f) => f,
                // Another maker (a render) finished the same file first.
                Err(_) if dest.is_file() => dest.clone(),
                Err(e) => {
                    remember_failure(
                        &dest,
                        format!("OVS could not make the sound of this clip: {e}"),
                    );
                    return Err(JobError::failed(e));
                }
            };
            if let Some(s) = weak.upgrade() {
                prune_caches(&s).await;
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
    fn prune_keeps_the_newest_finished_files_of_its_kind_and_whatever_is_in_use() {
        let d = std::env::temp_dir().join(format!("ovs-prune-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let t0 = SystemTime::now() - Duration::from_secs(1000);
        for (i, n) in ["a.wav", "b.wav", "c.wav", "d.mkv", "e.part-1.wav", "f.wav"]
            .iter()
            .enumerate()
        {
            let f = std::fs::File::create(d.join(n)).unwrap();
            f.set_modified(t0 + Duration::from_secs(i as u64)).unwrap();
        }
        let used: HashSet<OsString> = ["a.wav".into()].into();
        // a is the oldest but in use; of the rest the two newest (c, f) stay.
        prune(&d, "wav", 2, u64::MAX, Duration::from_secs(10), &used);
        let mut left: Vec<String> = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .map(|e| file_name(&e.path()))
            .collect();
        left.sort();
        assert_eq!(left, ["a.wav", "c.wav", "d.mkv", "e.part-1.wav", "f.wav"]);
        // Nothing is deleted while every file is younger than the minimum age.
        prune(&d, "wav", 0, u64::MAX, Duration::from_secs(100_000), &used);
        assert!(d.join("c.wav").is_file());
        prune(&d, "wav", 0, u64::MAX, Duration::ZERO, &used);
        assert!(d.join("a.wav").is_file());
        assert!(!d.join("c.wav").is_file() && d.join("d.mkv").is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Reversed intermediates without NVENC are lossless and big: the newest are kept by total size too.
    #[test]
    fn prune_keeps_the_newest_files_within_a_total_size() {
        let d = std::env::temp_dir().join(format!("ovs-prune-bytes-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let t0 = SystemTime::now() - Duration::from_secs(1000);
        for (i, n) in ["a.mkv", "b.mkv", "c.mkv", "d.mkv"].iter().enumerate() {
            std::fs::write(d.join(n), [0u8; 10]).unwrap();
            let f = std::fs::File::options()
                .write(true)
                .open(d.join(n))
                .unwrap();
            f.set_modified(t0 + Duration::from_secs(i as u64)).unwrap();
        }
        let used: HashSet<OsString> = ["a.mkv".into()].into();
        // Ten kept by count, but 25 bytes: the two newest of the others (d, c) fit; b goes; a is in use.
        prune(&d, "mkv", 10, 25, Duration::from_secs(10), &used);
        let mut left: Vec<String> = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .map(|e| file_name(&e.path()))
            .collect();
        left.sort();
        assert_eq!(left, ["a.mkv", "c.mkv", "d.mkv"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_codec_pair_is_taken_out_by_name() {
        let a = ["-c:v", "h264_nvenc", "-preset", "p4", "-cq", "28"].map(String::from);
        assert_eq!(
            without_codec(a.to_vec()),
            ["-preset", "p4", "-cq", "28"].map(String::from)
        );
        // Not by position.
        let b = ["-preset", "x", "-c:v", "h264_mf"].map(String::from);
        assert_eq!(
            without_codec(b.to_vec()),
            ["-preset", "x"].map(String::from)
        );
    }
}
