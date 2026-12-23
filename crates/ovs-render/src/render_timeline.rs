//! Chunked, resumable timeline render. Port of `packages/render/src/renderTimeline.ts`.
//!
//! Stages: scenes (rendered once each through the scene cache) -> speed media (reversed clips' intermediates, and the
//! sounds of clips with speed) -> effects (each chunk's part of each clip with page effects, through the pump into the
//! effect cache, placed by the chunks in place of the clip's picture) ->
//! video-only chunks -> audio (per-slice PCM WAV,
//! joined losslessly, two-pass loudnorm to -14 LUFS / -1 dBTP once over the joined WAV, R22) -> concat + mux.
//!
//! I7: one work dir per (resolved output, sequence, preset): `<project>/cache/render/<sha>/` holding
//! `manifest.json`, `chunk-0001.mp4`…, `filter-1.txt`…, `audio-0001.wav`…, `filter-audio-1.txt`…,
//! `audio-slices.txt`, `audio-joined.wav`, `audio.m4a` and `chunks.txt` — the same layout and names as the TS core.
//! Each chunk/slice is keyed by a hash of its own layers, source-file stamps and frame range, so an edit re-renders
//! only the chunks it touches. Chunk hashes are not byte-identical to the TS core's (JSON number formatting
//! differs), so a work dir left by the TS core is re-rendered once, never misused.
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use ovs_media::{CancellationToken, RunOpts, rebuilt_filters, run, with_temp_output};
use ovs_project::State;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::captions::{CaptionFile, key_of};
use crate::compose::formats::{Format, VideoCode, audio_code, gif_filters, video_code};
use crate::compose::graph::{
    GraphOptions, Only, Reversed, SpeedFiles, SpeedSound, build_graph_on, effect_use, input_args,
};
use crate::compose::presets::{LoudnessMeasured, Preset, loudness_args_at};
use crate::compose::resolve::{Layer, LayerKind, LayerSource, Range, resolve_timeline};
#[path = "mix_sound.rs"]
pub mod mix_sound;
use crate::duck::{ducking, ducking_in};
use crate::effects::{
    EffectFile, EffectRig, EffectSpanReq, EffectUse, SpanHold, covering, default_effect_pages,
    draw_size, effect_span, effect_span_key, effect_uses, effects_dir, span_req,
};
use crate::js::{js_num, js_round};
use crate::preflight::{preflight_part, sequence_length};
use crate::render_work::{ChunkWork, Meter, RenderWork, SoundWork};
use crate::scene::{
    RenderError, SceneBrowser, SceneRenderReq, prepare_scene, render_prepared, sha,
};
use crate::smooth::{SmoothReq, Smoothed};
use crate::speed_media::{
    MediaHold, ReverseRun, reversed_cached, reversed_file_run, reversed_path,
};
use crate::tone::{ClipSoundReq, clip_sound_cached, clip_sound_files, clip_sound_run};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RenderStage {
    Scenes,
    /// Speed media: reversed clips' intermediates, and the sounds of clips with speed.
    Speed,
    /// Clips with page effects through their pages, into the effect cache (stage 3).
    Effects,
    Video,
    Audio,
    Mux,
}

/// `frac` (0..1) within `stage`; `overall` (0..1) of the whole render, by the work each part is
/// ([`crate::render_work`]), so a render that is mostly scenes gives them most of the bar.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub stage: RenderStage,
    pub frac: f64,
    #[serde(default)]
    pub overall: f64,
}

/// One timeline render (TS `RenderTimelineOpts`).
pub struct TimelineRenderReq {
    pub project_dir: PathBuf,
    /// A snapshot of the project; the render never sees later edits.
    pub state: Arc<State>,
    pub seq_id: String,
    pub preset: Preset,
    /// Never overwritten: an existing file makes the render write `out-2.mp4`, `out-3.mp4`, ….
    pub out_file: PathBuf,
    /// Seconds per video chunk (default 60); boundaries land on multiples of `round(chunk_sec * fps)` frames.
    pub chunk_sec: Option<f64>,
    /// Cancelling kills the running ffmpeg/Chrome children; the render returns [`RenderError::Cancelled`] and leaves
    /// no partial output (finished chunks stay for the next attempt).
    pub cancel: CancellationToken,
    /// Advisory progress: sent with `try_send`, so a full or dropped receiver never stalls or fails the render.
    pub progress: mpsc::Sender<Progress>,
    /// The prebuilt scene runtime for this render's scenes (P6/P35): the caller resolves it (the core passes the same
    /// path its frame previews and scene pages use), so no lookup happens here.
    pub runtime_js: PathBuf,
    /// Only these frames of the sequence ([`part_of`]); `None` for all of it.
    pub range: Option<Range>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderOutput {
    /// The file written (`out_file`, or `out-N.ext` when `out_file` already existed).
    pub out_file: PathBuf,
    pub chunks: u32,
    /// Chunks reused from an earlier render.
    pub resumed: u32,
    /// Scenes drawn in the browser by this render, and scenes taken from the scene cache.
    pub scenes_drawn: u32,
    pub scenes_cached: u32,
    /// Whether this render launched Chrome (only when a scene is not in the cache).
    pub browser_launched: bool,
    /// Spans of clips with page effects drawn by this render, and taken from the effect cache.
    pub effects_drawn: u32,
    pub effects_cached: u32,
    /// Effect host pages this render opened (none when every span was cached).
    pub effect_pages_opened: u32,
}

/// `whole`: the stamp of the piece's file as it was made (its size and time), all of it on the disk. A piece without
/// one was kept by an OVS that did not flush its files, so a power cut may have left it cut short or empty.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Entry {
    index: u32,
    hash: String,
    done: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    whole: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AudioEntry {
    hash: String,
    done: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    whole: Option<String>,
}

/// `manifest.json` (TS `Manifest`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    chunks: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audio_slices: Option<Vec<Entry>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audio: Option<AudioEntry>,
}

impl Manifest {
    fn find(list: &[Entry], i: u32) -> Option<&Entry> {
        list.iter().find(|c| c.index == i)
    }
    /// Replaces entry `i` with a not-done one carrying `hash`, keeping the list sorted by index.
    fn begin(list: &mut Vec<Entry>, i: u32, hash: String) {
        list.retain(|c| c.index != i);
        list.push(Entry {
            index: i,
            hash,
            done: false,
            whole: None,
        });
        list.sort_by_key(|c| c.index);
    }
    /// Entry `i` is made, its file having this stamp.
    fn finish(list: &mut [Entry], i: u32, whole: Option<String>) {
        if let Some(e) = list.iter_mut().find(|c| c.index == i) {
            (e.done, e.whole) = (true, whole);
        }
    }
}

/// Sends progress, measured by the render's work ([`Meter`]).
#[derive(Clone)]
struct Prog(mpsc::Sender<Progress>, Arc<Mutex<Meter>>);
impl Prog {
    fn meter(&self) -> std::sync::MutexGuard<'_, Meter> {
        self.1.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn send(&self, p: Progress) {
        let _ = self.0.try_send(p);
    }
    fn emit(&self, frac: f64, stage: RenderStage) {
        let p = self.meter().stage(stage, frac);
        self.send(p);
    }
    fn scene(&self, k: usize, frac: f64) {
        let p = self.meter().scene(k, frac);
        self.send(p);
    }
    fn chunk(&self, i: usize, frac: f64, stage_frac: f64) {
        let p = self.meter().chunk(i, frac, stage_frac);
        self.send(p);
    }
    fn skip_chunk(&self, i: usize) {
        self.meter().skip_chunk(i);
    }
    fn speed(&self, k: usize, frac: f64) {
        let p = self.meter().speed(k, frac);
        self.send(p);
    }
    fn skip_speed(&self, k: usize) {
        self.meter().skip_speed(k);
    }
    fn effect(&self, k: usize, frac: f64) {
        let p = self.meter().effect(k, frac);
        self.send(p);
    }
    fn skip_effect(&self, k: usize) {
        self.meter().skip_effect(k);
    }
    fn skip_scene(&self, k: usize) {
        self.meter().skip_scene(k);
    }
    fn bundled(&self, n: usize) {
        let p = self.meter().bundled(n);
        self.send(p);
    }
}

/// Frames of scene layers a chunk composes.
fn scene_layer_frames(layers: &[Layer], range: Range) -> u64 {
    layers
        .iter()
        .filter(|l| matches!(l.source, LayerSource::Scene { .. }))
        .map(|l| (l.end.min(range.end) - l.start.max(range.start)).max(0) as u64)
        .sum()
}

/// How much of a chunk drawing its moving masks counts for.
const MASKS_SHARE: f64 = 0.3;

fn check(cancel: &CancellationToken) -> Result<(), RenderError> {
    if cancel.is_cancelled() {
        Err(RenderError::Cancelled)
    } else {
        Ok(())
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, RenderError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| RenderError::Io(std::io::Error::other(e)))
}

fn os<S: Into<OsString>>(s: S) -> OsString {
    s.into()
}

/// Node's `path.resolve`: absolute, with `.` and `..` folded lexically.
fn resolve_abs(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// `out.mp4` -> `out-2.mp4`, `out-3.mp4`… so an existing file is never overwritten.
pub async fn unique_out_file(out_file: &Path) -> PathBuf {
    let exists = |p: PathBuf| async move { tokio::fs::try_exists(&p).await.unwrap_or(false) };
    if !exists(out_file.to_path_buf()).await {
        return out_file.to_path_buf();
    }
    let ext = out_file
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let stem = out_file.with_extension("");
    for n in 2.. {
        let mut name = stem.clone().into_os_string();
        name.push(format!("-{n}{ext}"));
        let candidate = PathBuf::from(name);
        if !exists(candidate.clone()).await {
            return candidate;
        }
    }
    unreachable!("an unbounded range always finds a free name")
}

/// The frames of a `total`-frame sequence that a render of `range` makes: an end past the sequence's is its end. An
/// error (words for the user) when the range holds nothing of it.
pub fn part_of(range: Range, total: i64) -> Result<Range, String> {
    if range.start < 0 || range.end <= range.start {
        return Err(format!(
            "the range {} to {} holds no frames",
            range.start, range.end
        ));
    }
    if range.start >= total {
        return Err(format!(
            "the range starts at frame {}, after the video's end ({total} frames)",
            range.start
        ));
    }
    Ok(Range {
        start: range.start,
        end: range.end.min(total),
    })
}

/// `12.5s`, `1m02.5s`, `1h02m03s`: a time in a file name.
fn name_time(frame: i64, fps: f64) -> String {
    let c = js_round(frame as f64 / fps * 100.0) as i64;
    let (h, m, s, c) = (c / 360_000, c / 6000 % 60, c / 100 % 60, c % 100);
    let s = if h + m > 0 {
        format!("{s:02}")
    } else {
        s.to_string()
    };
    let part = if c == 0 {
        String::new()
    } else {
        format!(".{c:02}").trim_end_matches('0').to_string()
    };
    match (h, m) {
        (0, 0) => format!("{s}{part}s"),
        (0, _) => format!("{m}m{s}{part}s"),
        _ => format!("{h}h{m:02}m{s}{part}s"),
    }
}

/// `12.5s-20s`: the part of a video a render makes, in a name.
pub fn part_times(range: Range, fps: f64) -> String {
    format!(
        "{}-{}",
        name_time(range.start, fps),
        name_time(range.end, fps)
    )
}

/// `out.mp4` -> `out-part-12.5s-20s.mp4`: the name of a file that holds only `range` of a video. A name that says it
/// already stays.
pub fn part_file(out_file: &Path, range: Range, fps: f64) -> PathBuf {
    let mark = format!("-part-{}", part_times(range, fps));
    let stem = out_file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if stem.ends_with(&mark) {
        return out_file.to_path_buf();
    }
    let ext = out_file
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    out_file.with_file_name(format!("{stem}{mark}{ext}"))
}

/// The loudness block printed by `loudnorm=…:print_format=json` (the last `{…}` in ffmpeg's stderr). `None` when
/// absent or not finite (silent input measures `-inf`: nothing to normalise).
pub fn parse_loudness(stderr: &str) -> Option<LoudnessMeasured> {
    let end = stderr.rfind('}')?;
    let start = stderr[..end].rfind('{')?;
    let j: serde_json::Map<String, Value> = serde_json::from_str(&stderr[start..=end]).ok()?;
    let num = |k: &str| -> f64 {
        match j.get(k) {
            Some(Value::String(s)) => s.trim().parse().unwrap_or(f64::NAN),
            Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
            _ => f64::NAN,
        }
    };
    let m = LoudnessMeasured {
        i: num("input_i"),
        tp: num("input_tp"),
        lra: num("input_lra"),
        thresh: num("input_thresh"),
        offset: num("target_offset"),
    };
    [m.i, m.tp, m.lra, m.thresh, m.offset]
        .iter()
        .all(|v| v.is_finite())
        .then_some(m)
}

/// mtime+size of each distinct source file, so replaced media at the same path invalidates the hash. Blocking.
fn stamp_files(layers: &[Layer]) -> String {
    let mut files: Vec<&str> = layers
        .iter()
        .filter_map(|l| match &l.source {
            LayerSource::File { file, .. } => Some(file.as_str()),
            _ => None,
        })
        .collect();
    files.sort_unstable();
    files.dedup();
    files
        .into_iter()
        .map(|f| match std::fs::metadata(f) {
            Ok(m) => {
                let ms = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as f64 * 1e3 + d.subsec_nanos() as f64 / 1e6)
                    .unwrap_or(0.0);
                format!("{f}:{}:{}", m.len(), js_num(ms))
            }
            Err(_) => f.to_string(),
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn hash(parts: &[&str]) -> String {
    sha(&parts.iter().map(|s| s.as_bytes()).collect::<Vec<_>>())
}

struct SceneJob {
    item_id: String,
    src: String,
    props: serde_json::Map<String, Value>,
    duration_frames: i64,
    frames: i64,
    /// The frames the whole sequence shows of it, when the render is a part that shows fewer: a file with these is
    /// taken when the cache has one.
    whole_frames: Option<i64>,
}

struct ChunkPlan {
    range: Range,
    video: Vec<Layer>,
    /// `JSON.stringify(layers)` + `stampFiles(layers)` of the video layers.
    video_key: (String, String),
    audio: Vec<Layer>,
    audio_hash: String,
}

struct Plan {
    /// Frames the render makes.
    total: i64,
    scenes: Vec<SceneJob>,
    chunks: Vec<ChunkPlan>,
}

/// The video chunks of a `total`-frame sequence: `chunk_frames` long, except where more than `max_layers` of the
/// `spans` (each video layer's `[start, end)` in frames) meet in one chunk; such a chunk is halved until it holds
/// `max_layers` or fewer, never below `min_frames`.
pub fn chunk_ranges(
    total: i64,
    chunk_frames: i64,
    spans: &[(i64, i64)],
    max_layers: usize,
    min_frames: i64,
) -> Vec<Range> {
    fn cut(r: Range, spans: &[(i64, i64)], max: usize, min: i64, out: &mut Vec<Range>) {
        let n = spans
            .iter()
            .filter(|(s, e)| *s < r.end && *e > r.start)
            .count();
        if n <= max || r.end - r.start < 2 * min {
            out.push(r);
            return;
        }
        let mid = r.start + (r.end - r.start) / 2;
        cut(
            Range {
                start: r.start,
                end: mid,
            },
            spans,
            max,
            min,
            out,
        );
        cut(
            Range {
                start: mid,
                end: r.end,
            },
            spans,
            max,
            min,
            out,
        );
    }
    let chunk_frames = chunk_frames.max(1);
    let mut out = vec![];
    for i in 0..(total + chunk_frames - 1) / chunk_frames {
        let r = Range {
            start: i * chunk_frames,
            end: total.min((i + 1) * chunk_frames),
        };
        cut(r, spans, max_layers, min_frames.max(1), &mut out);
    }
    out
}

/// More video layers than this in one chunk and the chunk is cut shorter (see [`chunk_ranges`]). An ffmpeg graph
/// runs every layer of its chunk on every frame, whether it shows or not: 650 name blurs and 50 clips in one
/// 60-second chunk ran over 5 s a frame, the same layers in short chunks a few frames a second.
const MAX_CHUNK_LAYERS: usize = 24;

/// Each scene item renders once, long enough for its longest use in `layers` (insertion order, like the TS Map).
fn scene_jobs(layers: &[Layer], fps: f64) -> Vec<SceneJob> {
    let mut scenes: Vec<SceneJob> = vec![];
    for l in layers {
        let LayerSource::Scene {
            scene,
            props,
            in_sec,
            duration_frames,
        } = &l.source
        else {
            continue;
        };
        if l.kind != LayerKind::Video {
            continue;
        }
        let frames = js_round(in_sec * fps) as i64 + (l.end - l.start);
        // A scene that stands still past its end (a transition) has no more frames than it has.
        let frames = l.hold.map_or(frames, |h| frames.clamp(1, h.to));
        match scenes.iter_mut().find(|s| s.item_id == l.item_id) {
            Some(prev) if prev.frames >= frames => {}
            Some(prev) => {
                prev.frames = frames;
                prev.src = scene.clone();
                prev.props = props.clone();
                prev.duration_frames = duration_frames.unwrap_or(0);
            }
            None => scenes.push(SceneJob {
                item_id: l.item_id.clone(),
                src: scene.clone(),
                props: props.clone(),
                duration_frames: duration_frames.unwrap_or(0),
                frames,
                whole_frames: None,
            }),
        }
    }
    scenes
}

/// Resolves `part` of the timeline and every chunk of it, and hashes what can be hashed before scenes render. Blocking.
fn plan(
    state: &State,
    seq_id: &str,
    project_dir: &str,
    chunk_sec: f64,
    part: Range,
) -> Result<Plan, RenderError> {
    let fps = state.project.fps;
    let total = part.end - part.start;
    let chunk_frames = (js_round(chunk_sec * fps) as i64).max(1);
    let all = resolve_timeline(state, seq_id, part, project_dir)?;
    let mut scenes = scene_jobs(&all, fps);
    let whole = Range {
        start: 0,
        end: sequence_length(state, seq_id),
    };
    if part != whole && !scenes.is_empty() {
        let all = scene_jobs(&resolve_timeline(state, seq_id, whole, project_dir)?, fps);
        for s in &mut scenes {
            s.whole_frames = all
                .iter()
                .find(|w| w.item_id == s.item_id)
                .map(|w| w.frames)
                .filter(|f| *f > s.frames);
        }
    }

    let sample_rate = state.project.sample_rate.to_string();
    let fps_s = js_num(fps);
    let spans: Vec<(i64, i64)> = all
        .iter()
        .filter(|l| l.kind != LayerKind::Audio)
        .flat_map(|l| {
            // An adjustment clip counts as three: each one splits the picture so far, and every split ffmpeg has to run
            // doubles its work of asking for frames (1080p, 3 s: 8 in a chunk took 2 s, 16 took 4, 22 took 64).
            let n = if l.kind == LayerKind::Adjustment {
                3
            } else {
                1
            };
            std::iter::repeat_n((l.start - part.start, l.end - part.start), n)
        })
        .collect();
    // Never shorter than a second: each chunk is one more ffmpeg start and one more file to join.
    let min_frames = (js_round(fps) as i64).max(1);
    let ranges = chunk_ranges(total, chunk_frames, &spans, MAX_CHUNK_LAYERS, min_frames);
    let mut chunks = Vec::with_capacity(ranges.len());
    for r in ranges {
        let range = Range {
            start: r.start + part.start,
            end: r.end + part.start,
        };
        let layers = if all.is_empty() {
            vec![]
        } else {
            resolve_timeline(state, seq_id, range, project_dir)?
        };
        let (audio, video): (Vec<Layer>, Vec<Layer>) =
            layers.into_iter().partition(|l| l.kind == LayerKind::Audio);
        let r = format!("{}-{}", range.start, range.end);
        let video_key = (
            serde_json::to_string(&video).unwrap_or_default(),
            stamp_files(&video),
        );
        let audio_hash = hash(&[
            &serde_json::to_string(&audio).unwrap_or_default(),
            &stamp_files(&audio),
            &r,
            &sample_rate,
            &fps_s,
            // How sound is read: slices and a mix from before it kept its place in its file are not taken.
            ovs_media::KEEP_PLACE,
        ]);
        chunks.push(ChunkPlan {
            range,
            video,
            video_key,
            audio,
            audio_hash,
        });
    }
    Ok(Plan {
        total,
        scenes,
        chunks,
    })
}

/// A clip of the project by item id (any sequence).
fn find_clip<'a>(state: &'a State, id: &str) -> Option<&'a ovs_project::ClipItem> {
    state
        .sequences
        .values()
        .flat_map(|q| &q.tracks)
        .flat_map(|t| &t.items)
        .find_map(|i| match i {
            ovs_project::Item::Clip(c) if c.id == id => Some(c),
            _ => None,
        })
}

/// One reversed intermediate a render makes: frames `range` of `src` backwards, its file frame `j` being source frame
/// `end - 1 - j`.
pub(crate) struct ReverseJob {
    pub(crate) src: String,
    pub(crate) range: (i64, i64),
    pub(crate) end: i64,
    pub(crate) alpha: bool,
}

/// The reversed intermediates of reversed clip `c` read from `src` (its alpha kept when `alpha`): its shown range
/// `in..out` (more of it with a transition: [`ovs_project::cuts::picture_reach`]), and the part of that range its mask (`file`, covering source frames `window`) covers, as mask frames.
/// The render makes them ([`speed_jobs`]); pruning ([`speed_media_in_use`]) and effect spans (`effects::uses`) name
/// them by the same paths.
pub(crate) fn clip_reverses(
    (from, to): (i64, i64),
    src: &str,
    alpha: bool,
    mask: Option<(&str, crate::compose::resolve::MaskWindow)>,
) -> (ReverseJob, Option<ReverseJob>) {
    let clip = ReverseJob {
        src: src.to_string(),
        range: (from, to),
        end: to,
        alpha,
    };
    let mask = mask.and_then(|(file, w)| {
        w.within((from, to)).map(|(a, b)| ReverseJob {
            src: file.to_string(),
            range: (a - w.from, b - w.from),
            end: b,
            alpha: false,
        })
    });
    (clip, mask)
}

impl ReverseJob {
    fn frames(&self) -> u64 {
        (self.range.1 - self.range.0).max(0) as u64
    }
}

/// A reversed clip's intermediates: its shown range `in..out`, and the part of it its mask covers, reversed with it.
struct SpeedJob {
    item: String,
    /// Not of a smooth clip, which is turned round in its own file.
    clip: Option<ReverseJob>,
    mask: Option<ReverseJob>,
    smooth: Option<Smoothed>,
}

impl SpeedJob {
    fn reverses(&self) -> impl Iterator<Item = &ReverseJob> {
        self.clip.iter().chain(&self.mask)
    }
}

/// Speed media to make ([`GraphOptions::speed_files`]): for each reversed clip that shows more than one frame in some
/// chunk (one frame is read from the source directly); and where that of a smooth clip is. A reversed layer whose clip
/// cannot be found, or that has no media file, is refused here rather than later as a missing intermediate. Blocking.
fn speed_jobs(
    chunks: &[ChunkPlan],
    state: &State,
    project_dir: &Path,
) -> Result<Vec<SpeedJob>, RenderError> {
    let fps = state.project.fps;
    let reversed =
        |l: &Layer| l.end - l.start > 1 && l.time_map().is_some_and(|tm| tm.reverse());
    let smooth = |l: &Layer| {
        l.speed.is_some() && find_clip(state, &l.item_id).is_some_and(|c| c.smooth.is_some())
    };
    let mut layers: Vec<&Layer> = chunks
        .iter()
        .flat_map(|c| &c.video)
        .filter(|l| reversed(l) || smooth(l))
        .collect();
    // Of a clip's layers one that is read backwards, if any is.
    layers.sort_by_key(|l| (&l.item_id, !reversed(l)));
    layers.dedup_by(|a, b| a.item_id == b.item_id);
    layers
        .into_iter()
        .map(|l| {
            let LayerSource::File { file, asset_id, .. } = &l.source else {
                return Err(RenderError::BadRequest(format!(
                    "the reversed clip {} has no media file to reverse",
                    l.item_id
                )));
            };
            let Some(c) = find_clip(state, &l.item_id) else {
                return Err(RenderError::BadRequest(format!(
                    "the reversed clip {} is not in the project",
                    l.item_id
                )));
            };
            let alpha = state
                .project
                .assets
                .get(asset_id)
                .is_some_and(|a| a.alpha == Some(true));
            let wanted = SmoothReq::on(state, c, &project_dir.to_string_lossy());
            let smooth = match wanted {
                Some(r) => Some(r.find(project_dir)?.ok_or_else(|| {
                    RenderError::BadRequest(format!(
                        "the pictures between those of the smooth clip {} are not made",
                        l.item_id
                    ))
                })?),
                None => None,
            };
            let (clip, mask) = if reversed(l) {
                let (clip, mask) = clip_reverses(
                    ovs_project::cuts::picture_reach(state, c),
                    file,
                    alpha,
                    l.mask.as_ref().map(|m| (m.file.as_str(), m.window(fps))),
                );
                (Some(clip).filter(|_| smooth.is_none()), mask)
            } else {
                (None, None)
            };
            Ok(SpeedJob {
                item: l.item_id.clone(),
                clip,
                mask,
                smooth,
            })
        })
        .collect()
}

/// Makes the speed media (or finds it in the cache), reverse `k` of all the jobs' reverses reporting its pieces as
/// progress.
async fn speed_files(
    jobs: &[SpeedJob],
    fps: f64,
    project_dir: &Path,
    cancel: &CancellationToken,
    prog: &Prog,
) -> Result<HashMap<String, SpeedFiles>, RenderError> {
    let mut out = HashMap::new();
    let mut k = 0;
    for job in jobs {
        let mut made = vec![];
        for r in job.reverses() {
            check(cancel)?;
            let p = prog.clone();
            let run = ReverseRun {
                cancel: Some(cancel.clone()),
                on_progress: Some(Box::new(move |f| p.speed(k, f))),
            };
            let file =
                reversed_file_run(Path::new(&r.src), r.range, fps, r.alpha, project_dir, run)
                    .await?;
            prog.speed(k, 1.0);
            k += 1;
            made.push(Reversed {
                file: path_string(file),
                end: r.end,
            });
        }
        let mut made = made.into_iter();
        let clip = job.clip.as_ref().and_then(|_| made.next());
        out.insert(
            job.item.clone(),
            SpeedFiles {
                clip,
                mask: made.next(),
                smooth: job.smooth.clone(),
            },
        );
    }
    Ok(out)
}

/// One sound a render makes ([`GraphOptions::speed_sounds`]): the clip's sound through its whole map, with its tone.
struct SoundJob {
    item: String,
    req: ClipSoundReq,
}

/// Whether a layer reads the sound made for its clip, not its source's.
fn own_sound(l: &Layer) -> bool {
    l.speed.is_some() || l.tone.is_some()
}

/// Clip sounds to make: for each clip with speed or a tone that has a sound layer in some chunk (every speed, constant, ramp or
/// reverse), from its source over its whole length, at the graph's sample rate (no resample in the mix). A layer whose source has no sound
/// needs none (the graph skips it). One whose clip cannot be found, or that has no media file, is refused by name.
fn sound_jobs(chunks: &[ChunkPlan], state: &State) -> Result<Vec<SoundJob>, RenderError> {
    let mut layers: Vec<&Layer> = chunks
        .iter()
        .flat_map(|c| &c.audio)
        .filter(|l| own_sound(l))
        .collect();
    layers.sort_by(|a, b| a.item_id.cmp(&b.item_id));
    layers.dedup_by(|a, b| a.item_id == b.item_id);
    let mut jobs = vec![];
    for l in layers {
        let what = if l.speed.is_some() { "speed" } else { "a tone" };
        let LayerSource::File {
            file, has_audio, ..
        } = &l.source
        else {
            return Err(RenderError::BadRequest(format!(
                "the clip {} with {what} has no media file to take its sound from",
                l.item_id
            )));
        };
        if !has_audio {
            continue;
        }
        let Some(req) = find_clip(state, &l.item_id)
            .and_then(|c| ClipSoundReq::of(state, c, PathBuf::from(file)))
        else {
            return Err(RenderError::BadRequest(format!(
                "the clip {} with {what} is not in the project",
                l.item_id
            )));
        };
        jobs.push(SoundJob {
            item: l.item_id.clone(),
            req,
        });
    }
    Ok(jobs)
}

/// Makes the speed sounds (or finds them in the cache), sound `j` being speed media `first + j` of the progress.
async fn speed_sounds(
    jobs: &[SoundJob],
    first: usize,
    project_dir: &Path,
    cancel: &CancellationToken,
    prog: &Prog,
) -> Result<HashMap<String, SpeedSound>, RenderError> {
    let mut out = HashMap::new();
    for (j, job) in jobs.iter().enumerate() {
        check(cancel)?;
        prog.speed(first + j, 0.0);
        let p = prog.clone();
        // Dropping the future on cancel kills its ffmpeg and removes its work folder.
        let file = tokio::select! {
            f = clip_sound_run(&job.req, project_dir, Some(Box::new(move |f| p.speed(first + j, f)))) => f?,
            () = cancel.cancelled() => return Err(RenderError::Cancelled),
        };
        prog.speed(first + j, 1.0);
        out.insert(
            job.item.clone(),
            SpeedSound {
                file: path_string(file),
                cut: job.req.cut(),
            },
        );
    }
    Ok(out)
}

/// One span a render asks the pump for: chunk `chunk`'s part of the use `key` of a clip with page effects, in clip
/// frames. Only at the render's own chunk starts (a span decoded from another frame can pick other source frames than
/// the plain render when the source's fps is not the project's; a cached span that holds it is still read).
struct EffectJob {
    chunk: usize,
    key: String,
    span: (i64, i64),
    /// The clip's chain of pages (their paths, in order): spans of one chain draw on the same pages.
    chain: String,
}

/// The order spans are drawn in: by chain of pages, then each clip's spans together and in order. The rig keeps a
/// chain's pages between its spans and closes other chains' to make room, and Chrome opens and closes pages slowly
/// while it draws (a median 21 s an open, up to 68 s, in a 16-minute episode whose chain changed at almost every span
/// in clip order: 50 opens, and the one past the 30 s command timeout failed the render).
fn sort_effect_jobs(jobs: &mut [EffectJob]) {
    jobs.sort_by(|a, b| {
        a.chain
            .cmp(&b.chain)
            .then_with(|| a.key.cmp(&b.key))
            .then(a.chunk.cmp(&b.chunk))
    });
}

/// The effect spans of the chunks: one per chunk and use of a clip with page effects, one chain's spans together and
/// each clip's in order (its chain's pages stay open from one to the next).
fn effect_jobs(
    chunks: &[ChunkPlan],
    uses: &HashMap<String, EffectUse>,
) -> Result<Vec<EffectJob>, RenderError> {
    let mut jobs: Vec<EffectJob> = vec![];
    for (i, c) in chunks.iter().enumerate() {
        for l in c
            .video
            .iter()
            .filter(|l| l.kind == LayerKind::Video && l.made_first())
        {
            let key = effect_use(l);
            let Some(u) = uses.get(&key) else {
                return Err(RenderError::BadRequest(format!(
                    "the clip {} with page effects is not on the sequence",
                    l.item_id
                )));
            };
            let span = (l.start - u.clip_start, l.end - u.clip_start);
            match jobs.iter_mut().find(|j| j.chunk == i && j.key == key) {
                Some(j) => j.span = (j.span.0.min(span.0), j.span.1.max(span.1)),
                None => jobs.push(EffectJob {
                    chunk: i,
                    key,
                    span,
                    chain: l
                        .pages
                        .iter()
                        .map(|p| p.effect.as_str())
                        .collect::<Vec<_>>()
                        .join("|"),
                }),
            }
        }
    }
    sort_effect_jobs(&mut jobs);
    Ok(jobs)
}

/// Effect spans drawn at once: each takes its share of the rig's pages.
const EFFECT_SPANS_AT_ONCE: usize = 2;

/// Whether the effect cache holds `req`'s span already. Its key is held in use first (`held`, kept by the render until
/// it ends), so pruning cannot take the span between this look and the chunks that place it.
async fn effect_cached(req: &EffectSpanReq, held: &mut SpanHold) -> Result<bool, RenderError> {
    let key = effect_span_key(req).await?;
    let (dir, span, cs) = (effects_dir(&req.project_dir), req.span, req.clip_start);
    held.hold(&dir, &key);
    blocking(move || covering(&dir, &key, span, cs).is_some()).await
}

/// How many times the effects stage starts a fresh Chrome for the spans Chrome failed on.
const CHROME_RESTARTS: usize = 2;

/// Whether `e` is Chrome failing (a page it would not open, a command it never answered, the browser gone), not an
/// effect page's own error: drawn again in a fresh Chrome, the span may well work.
fn chrome_failed(e: &RenderError) -> bool {
    matches!(e, RenderError::Browser(_))
}

/// Draws `items` (index, request) with `draw`, `at_once` at a time. The ones Chrome failed on ([`chrome_failed`])
/// are drawn again, `again` making each one's copy and `fresh` moving them to a new Chrome, at most
/// [`CHROME_RESTARTS`] times; any other error ends it. A fresh Chrome, because the one that stalled stays stalled:
/// while effect pages drew, Chrome left page opens and closes unanswered for minutes (a 16-minute episode,
/// 2026-12-21) while it still answered other commands. Drawn spans are kept (each is its own file in the effect cache).
async fn with_chrome_restarts<T, R, Fut>(
    items: Vec<(usize, T)>,
    at_once: usize,
    again: impl Fn(&T) -> T,
    mut fresh: impl FnMut(Vec<(usize, T)>) -> Vec<(usize, T)>,
    draw: impl Fn(usize, T) -> Fut,
) -> Result<Vec<(usize, R)>, RenderError>
where
    Fut: std::future::Future<Output = Result<R, RenderError>>,
{
    use futures::StreamExt;
    let mut done = Vec::with_capacity(items.len());
    let mut todo = items;
    for round in 0..=CHROME_RESTARTS {
        let mut failed = vec![];
        {
            let running = futures::stream::iter(todo.into_iter().map(|(k, item)| {
                let copy = again(&item);
                let d = draw(k, item);
                async move { (k, copy, d.await) }
            }))
            .buffer_unordered(at_once.max(1));
            futures::pin_mut!(running);
            while let Some((k, copy, r)) = running.next().await {
                match r {
                    Ok(v) => done.push((k, v)),
                    Err(e) if round < CHROME_RESTARTS && chrome_failed(&e) => {
                        failed.push((k, copy))
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        if failed.is_empty() {
            break;
        }
        failed.sort_by_key(|(k, _)| *k);
        todo = fresh(failed);
    }
    Ok(done)
}

/// Draws (or takes from the effect cache) every effect span, `at_once` at a time; span `k` reports its progress as
/// effect `k` of the meter. Each chunk's spans by use key. Spans Chrome failed on are drawn again in a fresh Chrome
/// (a new rig of `budget` pages; [`with_chrome_restarts`]); the rig used last is given back for the render to close.
async fn effect_files(
    reqs: Vec<EffectSpanReq>,
    jobs: &[EffectJob],
    chunks: usize,
    at_once: usize,
    prog: &Prog,
    rig: Arc<EffectRig>,
    budget: usize,
) -> Result<(Vec<HashMap<String, EffectFile>>, Arc<EffectRig>), RenderError> {
    let mut files = vec![HashMap::new(); chunks];
    let latest = Mutex::new(rig);
    let made = with_chrome_restarts(
        reqs.into_iter().enumerate().collect(),
        at_once,
        EffectSpanReq::again,
        |failed: Vec<(usize, EffectSpanReq)>| {
            // The stalled Chrome goes once nothing holds its rig any more (its drop kills it).
            let rig = Arc::new(EffectRig::new(budget));
            *latest.lock().unwrap_or_else(|p| p.into_inner()) = rig.clone();
            failed
                .into_iter()
                .map(|(k, mut r)| {
                    r.rig = rig.clone();
                    (k, r)
                })
                .collect()
        },
        |k, mut req: EffectSpanReq| {
            let p = prog.clone();
            req.progress = Some(Box::new(move |f| p.effect(k, f)));
            effect_span(req)
        },
    )
    .await?;
    for (k, f) in made {
        prog.effect(k, 1.0);
        files[jobs[k].chunk].insert(jobs[k].key.clone(), f);
    }
    let rig = latest.into_inner().unwrap_or_else(|p| p.into_inner());
    Ok((files, rig))
}

/// The stamp of a piece's file.
async fn stamp_of(file: &Path) -> Result<Option<String>, RenderError> {
    let f = file.to_path_buf();
    blocking(move || crate::scene::file_stamp(&f)).await
}

/// An error unless the finished video has all its pictures and its sound: ffmpeg skips a piece it cannot read and still
/// calls the join a success. (Sound is rounded to its codec's frames.)
async fn all_there(file: &Path, frames: i64, fps: f64) -> Result<(), RenderError> {
    let has = ovs_media::frame_count(file).await?;
    let sec = frames as f64 / fps;
    let short = if has != frames.max(0) as u64 {
        format!("{has} of its {frames} frames")
    } else {
        match ovs_media::sound_seconds(file).await? {
            Some(s) if s < sec - 0.2 => format!("{s:.1} of its {sec:.1} seconds of sound"),
            _ => return Ok(()),
        }
    };
    Err(RenderError::Ffmpeg(format!(
        "the finished video had only {short}, so it was not kept. A part kept from an earlier render was damaged; \
         they are all made again when you render again"
    )))
}

/// What a chunk's hash takes from a speed cache file it reads: its size. The file is named by a hash of all it is made
/// from, and every cache hit moves its time (least recently used pruning), so its time would make every chunk new.
fn cached_size(p: &Path) -> Option<u64> {
    std::fs::metadata(p).ok().map(|m| m.len())
}

fn path_string(p: PathBuf) -> String {
    p.to_string_lossy().into_owned()
}

async fn read_manifest(file: &Path) -> Manifest {
    match tokio::fs::read(file).await {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_default(),
        Err(_) => Manifest::default(),
    }
}

async fn save_manifest(file: &Path, m: &Manifest) -> Result<(), RenderError> {
    let text = serde_json::to_string_pretty(m).map_err(std::io::Error::other)?;
    tokio::fs::write(file, text).await?;
    Ok(())
}

/// Runs ffmpeg writing `dest` through a temp file (removed on failure or cancellation).
async fn ffmpeg_to(
    ffmpeg: &Path,
    dest: &Path,
    args: Vec<OsString>,
    opts: RunOpts,
) -> Result<(), RenderError> {
    with_temp_output(dest, |tmp| async move {
        let mut a = args;
        a.push(tmp.into_os_string());
        let r = run(ffmpeg, &a, opts).await?;
        in_time(&r.stderr, &a)
    })
    .await
}

/// ffmpeg calls it a success when a source changed its format part-way and it built its filters again there: every
/// layer or sound then started over, in the wrong place. Pictures are read so that this cannot happen
/// ([`ovs_media::KEEP_FILTERS`]); sounds cannot be, so such a render fails, saying why. A change before anything was
/// written (a decoder settling on its format) does no harm: times that go back show that it did.
fn in_time(stderr: &str, args: &[OsString]) -> Result<(), RenderError> {
    let kind = match rebuilt_filters(stderr) {
        Some("sound") if !stderr.contains("Non-monotonic DTS") => return Ok(()),
        Some(kind) => kind,
        None => return Ok(()),
    };
    let mut files: Vec<String> = args
        .windows(2)
        .filter(|w| w[0] == "-i")
        .filter_map(|w| Path::new(&w[1]).file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .collect();
    files.sort();
    files.dedup();
    Err(RenderError::Ffmpeg(format!(
        "the {kind} of a source changes its format part-way (for sound, from mono to stereo for example), which would \
         put what follows in the wrong place. Convert that file to one format, then render again. It is one of: {}",
        files.join(", ")
    )))
}

/// Renders a sequence in resumable chunks: scenes -> video-only chunks -> one loudness-normalised audio file ->
/// concat + mux. Re-running with the same project content, preset and `out_file` skips chunks whose hash matches.
pub async fn render_timeline(req: TimelineRenderReq) -> Result<RenderOutput, RenderError> {
    let TimelineRenderReq {
        project_dir,
        state,
        seq_id,
        preset,
        out_file,
        chunk_sec,
        cancel,
        progress,
        runtime_js,
        range,
    } = req;
    check(&cancel)?;
    let dir_str = project_dir.to_string_lossy().into_owned();
    let fps = state.project.fps;
    let (project_w, project_h) = (state.project.width, state.project.height);
    let sample_rate = state.project.sample_rate;
    // Transparent sources (and their proxies) are decoded keeping alpha.
    let alpha_files = crate::compose::resolve::alpha_files(&state.project, &dir_str);

    let total = sequence_length(&state, &seq_id);
    let whole = Range {
        start: 0,
        end: total,
    };
    let part = match range {
        // (An empty sequence is the preflight's to refuse.)
        Some(r) if total > 0 => part_of(r, total).map_err(RenderError::BadRequest)?,
        _ => whole,
    };
    let pre = {
        let (s, q, d) = (state.clone(), seq_id.clone(), dir_str.clone());
        blocking(move || preflight_part(&s, &q, &d, part)).await?
    };
    if !pre.errors.is_empty() {
        let what: Vec<String> = pre.errors.iter().map(ToString::to_string).collect();
        return Err(RenderError::Preflight {
            message: format!("Preflight failed: {}", what.join("; ")),
            errors: pre.errors,
        });
    }
    // Its encoder on this PC, where the format has several.
    let enc = match preset.format {
        Format::H264 => ovs_media::pick_h264(&ovs_media::detect_encoders().await?).to_string(),
        Format::H265 => ovs_media::detect_hevc().await?,
        _ => String::new(),
    };
    if enc.is_empty() && matches!(preset.format, Format::H264 | Format::H265) {
        return Err(ovs_media::MediaError::NoEncoder.into());
    }
    let code = if preset.format.has_picture() {
        video_code(&preset, &enc).map_err(|e| RenderError::Ffmpeg(e.to_string()))?
    } else {
        VideoCode {
            args: vec![],
            slower: 0,
        }
    };
    let ffmpeg = blocking(ovs_media::ffmpeg_path).await??;
    let mut plan = {
        let (s, q, d) = (state.clone(), seq_id.clone(), dir_str.clone());
        let cs = chunk_sec.unwrap_or(60.0);
        blocking(move || plan(&s, &q, &d, cs, part)).await??
    };
    // Sound only: no scene, reversed clip, effect or picture is made. No sound: none of its parts.
    if !preset.format.has_picture() {
        plan.scenes.clear();
        plan.chunks.iter_mut().for_each(|c| c.video.clear());
    }
    if !preset.format.has_sound() {
        plan.chunks.iter_mut().for_each(|c| c.audio.clear());
    }
    let chunk_count = plan.chunks.len() as u32;
    let luts = crate::compose::grade::luts_of(plan.chunks.iter().flat_map(|c| &c.video));
    let lut_files = crate::compose::grade::lut_files(luts, &project_dir).await?;
    // Collected first: a closure held by a future that is waited on makes the caller's future not `Send`-provable.
    let clips: Vec<_> = plan.chunks.iter().flat_map(|c| &c.video).collect();
    let readings = crate::compose::matrix::readings(clips).await?;
    // Speed media to make, and which of it the cache already holds (no work).
    let speed = speed_jobs(&plan.chunks, &state, &project_dir)?;
    // The speed media this render reads, held in use from before it is first looked up until the render ends (dropped
    // with it): pruning leaves it alone.
    let mut speed_held = MediaHold::default();
    for s in speed.iter().filter_map(|j| j.smooth.as_ref()) {
        speed_held.hold(Path::new(&s.file));
    }
    let mut speed_cached = vec![];
    for r in speed.iter().flat_map(SpeedJob::reverses) {
        let src = Path::new(&r.src);
        speed_held.hold(&reversed_path(src, r.range, fps, r.alpha, &project_dir).await?);
        speed_cached.push(reversed_cached(src, r.range, fps, r.alpha, &project_dir).await?);
    }
    // Then the speed sounds, after the reverses in the stage's numbering.
    let reverses = speed_cached.len();
    let sounds = sound_jobs(&plan.chunks, &state)?;
    for s in &sounds {
        for f in clip_sound_files(&s.req, &project_dir)? {
            speed_held.hold(&f);
        }
        speed_cached.push(clip_sound_cached(&s.req, &project_dir).await?);
    }
    let n = chunk_count as f64;
    // The spans of clips with page effects, and which of them the effect cache holds already (no work). Their pages
    // draw at the size the clip shows at in the output when that is smaller than the project and every page is written
    // for it (`effects::effect_draw_size`), else at the project size; the rig opens its browser only for a span that
    // is not cached.
    let uses = {
        let (s, q, d) = (state.clone(), seq_id.clone(), dir_str.clone());
        blocking(move || effect_uses(&s, &q, &d)).await??
    };
    let effect_jobs = effect_jobs(&plan.chunks, &uses)?;
    let mut draws = Vec::with_capacity(effect_jobs.len());
    for j in &effect_jobs {
        check(&cancel)?;
        let out = Some((preset.width, preset.height));
        draws.push(draw_size(&state, &project_dir, &uses[&j.key], j.span, out).await);
    }
    // Pages per render and the estimate go by the largest frame drawn.
    let (effect_w, effect_h) = draws
        .iter()
        .map(|&(w, h, _)| (w, h))
        .max_by_key(|&(w, h)| u64::from(w) * u64::from(h))
        .unwrap_or((project_w.max(1) as u32, project_h.max(1) as u32));
    let effect_budget = if effect_jobs.is_empty() {
        1
    } else {
        blocking(move || default_effect_pages(effect_w, effect_h)).await? as usize
    };
    let rig = Arc::new(EffectRig::new(effect_budget));
    let mut effect_reqs = Vec::with_capacity(effect_jobs.len());
    let mut effects_cached = vec![];
    // The spans this render places, held in use until it ends (dropped with it): pruning leaves them alone.
    let mut effects_held = SpanHold::default();
    for (j, &draw) in effect_jobs.iter().zip(&draws) {
        check(&cancel)?;
        let req = span_req(
            &rig,
            &state,
            &project_dir,
            &uses[&j.key],
            j.span,
            false,
            Some(draw),
            1,
            &cancel,
        )
        .await?;
        effects_cached.push(effect_cached(&req, &mut effects_held).await?);
        effect_reqs.push(req);
    }
    // Two spans at once when there are that many to draw, each with its share of the pages. The last one to draw asks
    // for the whole budget: it takes every page free when it starts (all of them when the others are done).
    let to_draw = effects_cached.iter().filter(|c| !**c).count();
    let at_once = EFFECT_SPANS_AT_ONCE.min(to_draw).max(1);
    let last = effects_cached.iter().rposition(|c| !*c);
    for (k, r) in effect_reqs.iter_mut().enumerate() {
        r.pages = if Some(k) == last {
            effect_budget
        } else {
            (effect_budget / at_once).max(1)
        };
    }

    // Every scene is bundled and checked against the cache first, so the work left (the scenes the cache lacks) is
    // known before any is drawn; bundling is counted, so a slow one still moves the bar.
    let work = RenderWork {
        scene_frames: plan.scenes.iter().map(|s| s.frames.max(0) as u64).collect(),
        speed_frames: speed
            .iter()
            .flat_map(SpeedJob::reverses)
            .map(ReverseJob::frames)
            .collect(),
        sounds: sounds
            .iter()
            .map(|s| SoundWork {
                frames: s.req.len.max(0) as u64,
                ramp: (s.req.map.as_ref())
                    .is_some_and(|m| matches!(m.speed, ovs_project::Keyed::Keys { .. })),
            })
            .collect(),
        effect_frames: effect_jobs
            .iter()
            .map(|j| (j.span.1 - j.span.0).max(0) as u64)
            .collect(),
        effect_pages: effect_budget as u32,
        effect_size: (effect_w, effect_h),
        chunks: plan
            .chunks
            .iter()
            .map(|c| ChunkWork {
                frames: (c.range.end - c.range.start).max(0) as u64 * code.slower,
                scene_frames: scene_layer_frames(&c.video, c.range),
            })
            .collect(),
        total_frames: plan.total.max(0) as u64,
    };
    let prog = Prog(progress, Arc::new(Mutex::new(Meter::new(work))));
    for (k, _) in speed_cached.iter().enumerate().filter(|(_, c)| **c) {
        prog.skip_speed(k);
    }
    for (k, _) in effects_cached.iter().enumerate().filter(|(_, c)| **c) {
        prog.skip_effect(k);
    }
    prog.emit(0.0, RenderStage::Scenes);
    let mut prepared = Vec::with_capacity(plan.scenes.len());
    for (k, s) in plan.scenes.iter().enumerate() {
        check(&cancel)?;
        let request = |frames: i64| {
            // R37: lay out at the project size; the preset size is reached by scaling.
            let mut r = SceneRenderReq::new(
                &project_dir,
                s.src.clone(),
                fps,
                project_w as u32,
                project_h as u32,
                s.duration_frames.max(s.whole_frames.unwrap_or(s.frames)) as u32,
            );
            r.out_width = preset.width;
            r.out_height = preset.height;
            r.frames = Some(frames as u32);
            r.props = Value::Object(s.props.clone());
            r.cancel = Some(cancel.clone());
            r.runtime_js = Some(runtime_js.clone());
            r
        };
        let mut p = prepare_scene(request(s.whole_frames.unwrap_or(s.frames))).await?;
        let mut cached = p.is_cached().await;
        if !cached && s.whole_frames.is_some() {
            p = prepare_scene(request(s.frames)).await?;
            cached = p.is_cached().await;
        }
        if cached {
            prog.skip_scene(k);
        }
        prog.bundled(k + 1);
        prepared.push((s, p, cached));
    }

    // 1. Scenes (cached by render_scene). One shared Chrome, launched only when a scene is not in the cache;
    // dropping it (error, cancel) kills it.
    let mut scene_files: HashMap<String, String> = HashMap::new();
    let (mut scenes_drawn, mut scenes_cached) = (0u32, 0u32);
    let browser_launched = prepared.iter().any(|(_, _, cached)| !cached);
    if !prepared.is_empty() {
        let browser = if browser_launched {
            tokio::select! {
                b = SceneBrowser::launch() => Some(Arc::new(b?)),
                () = cancel.cancelled() => return Err(RenderError::Cancelled),
            }
        } else {
            None
        };
        let result: Result<(), RenderError> = async {
            for (k, (s, mut p, cached)) in prepared.into_iter().enumerate() {
                check(&cancel)?;
                if let Some(b) = &browser {
                    p.set_browser(b.clone());
                }
                if !cached {
                    let pr = prog.clone();
                    p.set_progress(Box::new(move |f| pr.scene(k, f)));
                }
                let out = render_prepared(p).await?;
                // A scene counted as work can come from the cache after all (an earlier item of the same scene just
                // filled it): its share is done now, not at the stage's end.
                if !cached {
                    prog.scene(k, 1.0);
                }
                if out.cached {
                    scenes_cached += 1;
                } else {
                    scenes_drawn += 1;
                }
                scene_files.insert(
                    s.item_id.clone(),
                    out.out_file.to_string_lossy().into_owned(),
                );
            }
            Ok(())
        }
        .await;
        match browser.map(Arc::try_unwrap) {
            Some(Ok(b)) => b.close().await,
            Some(Err(b)) => drop(b),
            None => {}
        }
        result?;
    }
    // 1a. The captions with a look, each drawn once (cached by draw_captions), and those at the same time clear of each
    // other, by where they are in the whole timeline, so none jumps at a chunk's border.
    let caption_sizes = crate::captions::CaptionSizes {
        width: project_w as u32,
        height: project_h as u32,
        out_width: preset.width,
        out_height: preset.height,
    };
    for c in &mut plan.chunks {
        if crate::caption_plain::wrap_plain(&mut c.video, caption_sizes) {
            // Not the chunk an earlier render kept, whose captions ran off the picture.
            c.video_key.0.push_str("wrapped");
        }
    }
    let stack = {
        let (s, q) = (state.clone(), seq_id.clone());
        blocking(move || crate::caption_stack::CaptionStack::of(&s, &q, caption_sizes)).await??
    };
    let caption_files = crate::captions::draw_captions(
        (plan.chunks.iter().flat_map(|c| &c.video))
            .chain(stack.needed(plan.chunks.iter().flat_map(|c| &c.video))),
        &project_dir,
        caption_sizes,
        &runtime_js,
        &cancel,
    )
    .await?;
    let shifts = stack.shifts(&caption_files);
    let moved: Vec<Vec<i64>> = (plan.chunks.iter_mut())
        .map(|c| shifts.apply(&mut c.video))
        .collect();
    prog.emit(1.0, RenderStage::Scenes);

    // 1b. Speed media (before the chunks, which read it).
    prog.emit(0.0, RenderStage::Speed);
    let speed_files = speed_files(&speed, fps, &project_dir, &cancel, &prog).await?;
    let speed_sounds = speed_sounds(&sounds, reverses, &project_dir, &cancel, &prog).await?;
    prog.emit(1.0, RenderStage::Speed);
    // Where the ducked tracks step back (nothing to read without one).
    let ducking = ducking(&state, &seq_id, &project_dir).await?;

    // 1c. Effects (before the chunks, which place them). Dropping the rig (error, cancel) kills its browser.
    let (chunk_effects, rig) = if effect_jobs.is_empty() {
        (vec![HashMap::new(); plan.chunks.len()], rig)
    } else {
        prog.emit(0.0, RenderStage::Effects);
        let made = effect_files(
            effect_reqs,
            &effect_jobs,
            plan.chunks.len(),
            at_once,
            &prog,
            rig,
            effect_budget,
        )
        .await?;
        prog.emit(1.0, RenderStage::Effects);
        made
    };
    let effect_pages_opened = rig.workers_opened() as u32;
    if let Ok(r) = Arc::try_unwrap(rig) {
        r.close().await;
    }

    let done = |out_file, resumed| RenderOutput {
        out_file,
        chunks: chunk_count,
        resumed,
        scenes_drawn,
        scenes_cached,
        browser_launched,
        effects_drawn: effects_cached.iter().filter(|c| !**c).count() as u32,
        effects_cached: effects_cached.iter().filter(|c| **c).count() as u32,
        effect_pages_opened,
    };

    // I7: one work dir per (output, sequence, preset, and the part when it is one); content is covered by the
    // per-chunk/slice hashes.
    let abs_out = resolve_abs(&out_file);
    let out_s = abs_out.to_string_lossy();
    let part_s = format!("{}-{}", part.start, part.end);
    let mut made: Vec<&str> = vec![&out_s, &seq_id, preset.id];
    if part != whole {
        made.push(&part_s);
    }
    // Another format's chunks are other files. (H.264 keeps the folder it always had.)
    if preset.format != Format::H264 {
        made.push(preset.format.id());
    }
    if preset.alpha {
        made.push("alpha");
    }
    let dir = project_dir.join("cache").join("render").join(hash(&made));
    tokio::fs::create_dir_all(&dir).await?;
    let manifest_file = dir.join("manifest.json");
    let mut manifest = read_manifest(&manifest_file).await;
    let chunk_name = |i: u32| format!("chunk-{:04}.{}", i + 1, preset.format.chunk_ext());
    let graph = |layers: &[Layer],
                 range: Range,
                 w: f64,
                 h: f64,
                 only: Only,
                 effect_files: &HashMap<String, EffectFile>| {
        build_graph_on(
            layers,
            &GraphOptions {
                fps,
                width: w,
                height: h,
                range,
                use_proxies: false,
                scene_files: scene_files.clone(),
                project_width: Some(project_w as f64),
                project_height: Some(project_h as f64),
                sample_rate: None,
                font_file: None,
                only: Some(only),
                alpha_files: alpha_files.clone(),
                speed_files: speed_files.clone(),
                speed_sounds: speed_sounds.clone(),
                effect_files: effect_files.clone(),
                readings: readings.clone(),
                ducking: ducking.clone(),
                lut_files: lut_files.clone(),
                caption_files: caption_files.clone(),
            },
            preset.alpha,
        )
    };
    let size = format!("{}x{}@{}", preset.width, preset.height, js_num(fps));
    let video_args = &code.args;

    // 2. Video chunks.
    let mut resumed = 0;
    prog.emit(0.0, RenderStage::Video);
    let drawn = plan.chunks.iter().filter(|_| preset.format.has_picture());
    for (i, c) in drawn.enumerate() {
        let i = i as u32;
        check(&cancel)?;
        // Each scene's file and its stamp: a scene drawn again under the same cache key (a file it loads changed on
        // disk) is a new file there, so the chunks showing it are made again.
        let scene_used: Vec<Option<(String, Option<String>)>> = c
            .video
            .iter()
            .filter(|l| matches!(l.source, LayerSource::Scene { .. }))
            .map(|l| {
                scene_files
                    .get(&l.item_id)
                    .map(|f| (f.clone(), crate::scene::file_stamp(Path::new(f))))
            })
            .collect();
        // Likewise the reversed intermediates it reads.
        let speed_used: Vec<(String, Option<u64>)> = c
            .video
            .iter()
            .filter_map(|l| speed_files.get(&l.item_id))
            .flat_map(|f| {
                let reversed = f.clip.iter().chain(&f.mask).map(|r| &r.file);
                reversed.chain(f.smooth.iter().map(|s| &s.file))
            })
            .map(|file| (file.clone(), cached_size(Path::new(file))))
            .collect();
        let range_s = format!("{}-{}", c.range.start, c.range.end);
        let (args_s, scenes_s) = (
            video_args.join(" "),
            serde_json::to_string(&scene_used).unwrap_or_default(),
        );
        let mut parts: Vec<&str> = vec![
            &c.video_key.0,
            &c.video_key.1,
            &range_s,
            preset.id,
            // The encoder's arguments, its quality among them: a chunk of another quality is not reused.
            &args_s,
            &size,
            &scenes_s,
            // How it is made: a chunk from before its sources were read with KEEP_FILTERS may show layers out of time.
            // "bt709-1": one from before every chunk was BT.709 is made again.
            "in-time-1",
            "bt709-1",
        ];
        // Only when there are any, so a chunk without them keeps its hash (and an earlier render's file).
        let speed_s = serde_json::to_string(&speed_used).unwrap_or_default();
        if !speed_used.is_empty() {
            parts.push(&speed_s);
        }
        // Likewise the LUTs it shows, each named by its contents.
        let luts_used: Vec<&String> = c
            .video
            .iter()
            .flat_map(crate::compose::grade::names_of)
            .filter_map(|name| lut_files.get(&name))
            .filter_map(|f| lut_files.values().find(|v| *v == f))
            .collect();
        let luts_s = serde_json::to_string(&luts_used).unwrap_or_default();
        if !luts_used.is_empty() {
            parts.push(&luts_s);
        }
        // Likewise the effect spans it places: each span's file (its key and frames) and its `.json` (what its pages
        // loaded), not their times, which every cache hit moves.
        let mut effect_used: Vec<(&String, String, Option<String>)> = chunk_effects[i as usize]
            .iter()
            .map(|(k, f)| {
                let json = std::fs::read_to_string(Path::new(&f.file).with_extension("json")).ok();
                (k, f.file.clone(), json)
            })
            .collect();
        effect_used.sort();
        let effect_s = serde_json::to_string(&effect_used).unwrap_or_default();
        if !effect_used.is_empty() {
            parts.push(&effect_s);
        }
        // Likewise the captions drawn for it: the file's name says how each was drawn.
        let captions_used: Vec<&CaptionFile> = c
            .video
            .iter()
            .filter_map(|l| caption_files.get(&key_of(&l.source)?))
            .collect();
        let captions_s = serde_json::to_string(&captions_used).unwrap_or_default();
        if !captions_used.is_empty() {
            parts.push(&captions_s);
        }
        // And how far they were moved for each other.
        let moved_s = format!("captions moved {:?}", moved[i as usize]);
        if !moved[i as usize].is_empty() {
            parts.push(&moved_s);
        }
        let h = hash(&parts);
        let file = dir.join(chunk_name(i));
        let frames = c.range.end - c.range.start;
        // Kept from an earlier render, and whole: as it was made, else (another file, or one from an OVS that did not
        // flush it) with all its frames, counted once.
        let kept = match Manifest::find(&manifest.chunks, i).filter(|p| p.done && p.hash == h) {
            Some(p) => {
                let now = stamp_of(&file).await?;
                let known = now.is_some() && p.whole == now;
                let whole = known
                    || (now.is_some()
                        && ovs_media::frame_count(&file)
                            .await
                            .is_ok_and(|n| n == frames as u64));
                if whole && !known {
                    Manifest::finish(&mut manifest.chunks, i, now);
                    save_manifest(&manifest_file, &manifest).await?;
                }
                whole
            }
            None => false,
        };
        if kept {
            resumed += 1;
            prog.skip_chunk(i as usize);
            prog.chunk(i as usize, 1.0, (i + 1) as f64 / n);
            continue;
        }
        Manifest::begin(&mut manifest.chunks, i, h);
        save_manifest(&manifest_file, &manifest).await?;

        let g = graph(
            &c.video,
            c.range,
            preset.width as f64,
            preset.height as f64,
            Only::Video,
            &chunk_effects[i as usize],
        )?;
        let script = dir.join(format!("filter-{}.txt", i + 1));
        tokio::fs::write(&script, &g.filter).await?;
        // The pictures of the drawn masks it reads; they go when the chunk is made.
        let masks = g.masks.clone();
        // One that moves is drawn picture by picture, which takes its share of the chunk's time.
        let moving = masks.iter().any(|m| m.frames.len() > 1);
        let from = if moving { MASKS_SHARE } else { 0.0 };
        let (p, stop) = (prog.clone(), cancel.clone());
        let written = tokio::task::spawn_blocking(move || {
            crate::compose::shapes::write_all_with(&masks, |f| {
                if stop.is_cancelled() {
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
                if moving {
                    let f = f * MASKS_SHARE;
                    p.chunk(i as usize, f, (i as f64 + f) / n);
                }
                Ok(())
            })
        })
        .await
        .map_err(|e| RenderError::Io(std::io::Error::other(e)))?;
        check(&cancel)?;
        let _masks = written?;
        let mut args: Vec<OsString> = vec![os("-y"), os("-hide_banner")];
        args.extend(input_args(&g.inputs));
        args.extend([os("-/filter_complex"), script.into_os_string()]);
        args.extend([os("-map"), os(&g.video_out), os("-an")]);
        args.extend(video_args.iter().map(os));
        args.extend([os("-frames:v"), os(frames.to_string())]);
        let p = prog.clone();
        let opts = RunOpts {
            on_progress: Some(Box::new(move |f: f64| {
                let f = from + f.min(0.99) * (1.0 - from);
                p.chunk(i as usize, f, (i as f64 + f) / n)
            })),
            duration_sec: Some(frames as f64 / fps),
            cancel: Some(cancel.clone()),
            ..Default::default()
        };
        ffmpeg_to(&ffmpeg, &file, args, opts).await?;
        let whole = stamp_of(&file).await?;
        Manifest::finish(&mut manifest.chunks, i, whole);
        save_manifest(&manifest_file, &manifest).await?;
        prog.chunk(i as usize, 1.0, (i + 1) as f64 / n);
    }

    if preset.format == Format::Gif {
        let out_file = gif(
            &preset,
            &ffmpeg,
            &dir,
            &out_file,
            chunk_count,
            plan.total,
            fps,
            &cancel,
            &prog,
        )
        .await?;
        return Ok(done(out_file, resumed));
    }

    // 3. Audio (R22): per-slice PCM WAV -> lossless join -> two-pass loudnorm once over the joined WAV.
    let (audio_name, audio_args) = audio_code(&preset);
    let audio_file = dir.join(audio_name);
    let joined = dir.join("audio-joined.wav");
    let slice_name = |i: u32| format!("audio-{:04}.wav", i + 1);
    let sr = sample_rate.to_string();
    prog.emit(0.0, RenderStage::Audio);
    let mut slices = manifest.audio_slices.take().unwrap_or_default();
    let mut slice_hashes: Vec<String> = vec![];
    for (i, c) in plan.chunks.iter().enumerate() {
        let i = i as u32;
        check(&cancel)?;
        // A slice with a sound of a clip with speed: how it is made ("speed-sound-1", so slices made before speed had
        // its sound are not reused) and the speed sounds it reads, as the chunks do their reversed intermediates. Only
        // then, so a slice without speed keeps its hash (and an earlier render's file).
        let mut slice_hash = if c.audio.iter().any(own_sound) {
            let sounds_used: Vec<(String, Option<u64>)> = c
                .audio
                .iter()
                .filter(|l| own_sound(l))
                .filter_map(|l| speed_sounds.get(&l.item_id))
                .map(|s| (s.file.clone(), cached_size(Path::new(&s.file))))
                .collect();
            let used = serde_json::to_string(&sounds_used).unwrap_or_default();
            hash(&[&c.audio_hash, "speed-sound-1", &used])
        } else {
            c.audio_hash.clone()
        };
        // Likewise a slice with a track that steps back under speech: where it does in this slice.
        if c.audio.iter().any(|l| !l.ducks.is_empty()) {
            let points = serde_json::to_string(&ducking_in(&c.audio, &ducking)).unwrap_or_default();
            slice_hash = hash(&[&slice_hash, "duck-1", &points]);
        }
        let file = dir.join(slice_name(i));
        // Only as it was made (`whole`): zeros in sound are silence, which no count shows. So a slice from before
        // slices were flushed is made again, and with it any from before a layer kept its time ("in-time-1" above).
        let now = stamp_of(&file).await?;
        let fresh = now.is_some()
            && Manifest::find(&slices, i)
                .is_some_and(|p| p.done && p.hash == slice_hash && p.whole == now);
        if !fresh {
            Manifest::begin(&mut slices, i, slice_hash.clone());
            manifest.audio_slices = Some(slices.clone());
            save_manifest(&manifest_file, &manifest).await?;
            let g = graph(&c.audio, c.range, 16.0, 16.0, Only::Audio, &HashMap::new())?;
            let script = dir.join(format!("filter-audio-{}.txt", i + 1));
            tokio::fs::write(&script, &g.filter).await?;
            let mut args: Vec<OsString> = vec![os("-y"), os("-hide_banner")];
            args.extend(g.inputs.iter().flatten().map(os));
            args.extend([os("-/filter_complex"), script.into_os_string()]);
            args.extend([
                os("-map"),
                os(&g.audio_out),
                os("-c:a"),
                os("pcm_f32le"),
                os("-ar"),
                os(&sr),
            ]);
            let opts = RunOpts {
                cancel: Some(cancel.clone()),
                ..Default::default()
            };
            ffmpeg_to(&ffmpeg, &file, args, opts).await?;
            let whole = stamp_of(&file).await?;
            Manifest::finish(&mut slices, i, whole);
            manifest.audio_slices = Some(slices.clone());
            save_manifest(&manifest_file, &manifest).await?;
        }
        slice_hashes.push(slice_hash);
        prog.emit((i + 1) as f64 / n * 0.5, RenderStage::Audio);
    }
    manifest.audio_slices = Some(slices);
    // The project's loudness, or the mix as it is.
    let lufs = state.project.settings.export_loudness();
    let norm = |m: Option<&LoudnessMeasured>| lufs.map(|l| loudness_args_at(l, m));
    let first_pass = norm(None).unwrap_or_else(|| "as-mixed".into());
    let audio_hash = match preset.format {
        Format::H264 | Format::H265 => hash(&[&slice_hashes.join(","), &first_pass, &sr]),
        // (Its encoder arguments: a sound-only file has a quality of its own.)
        _ => hash(&[
            &slice_hashes.join(","),
            &first_pass,
            &sr,
            &audio_args.join(" "),
        ]),
    };
    let now = stamp_of(&audio_file).await?;
    let audio_fresh = now.is_some()
        && manifest
            .audio
            .as_ref()
            .is_some_and(|a| a.done && a.hash == audio_hash && a.whole == now);
    if !audio_fresh {
        check(&cancel)?;
        manifest.audio = Some(AudioEntry {
            hash: audio_hash,
            done: false,
            whole: None,
        });
        save_manifest(&manifest_file, &manifest).await?;
        let wav_list = dir.join("audio-slices.txt");
        let list: String = (0..chunk_count)
            .map(|i| format!("file '{}'\n", slice_name(i)))
            .collect();
        tokio::fs::write(&wav_list, list).await?;
        let args = vec![
            os("-y"),
            os("-hide_banner"),
            os("-f"),
            os("concat"),
            os("-safe"),
            os("0"),
            os("-i"),
            wav_list.into_os_string(),
            os("-c"),
            os("copy"),
        ];
        let opts = RunOpts {
            cancel: Some(cancel.clone()),
            ..Default::default()
        };
        ffmpeg_to(&ffmpeg, &joined, args, opts).await?;

        let duration_sec = plan.total as f64 / fps;
        let mut measured = None;
        if lufs.is_some() {
            let p = prog.clone();
            let pass1 = run(
                &ffmpeg,
                &[
                    os("-hide_banner"),
                    os("-i"),
                    joined.clone().into_os_string(),
                    os("-af"),
                    os(format!("{first_pass}:print_format=json")),
                    os("-f"),
                    os("null"),
                    os("-"),
                ],
                RunOpts {
                    on_progress: Some(Box::new(move |f: f64| {
                        p.emit(0.5 + f * 0.25, RenderStage::Audio)
                    })),
                    duration_sec: Some(duration_sec),
                    cancel: Some(cancel.clone()),
                    ..Default::default()
                },
            )
            .await?;
            measured = parse_loudness(&pass1.stderr);
        }
        let af = match (&measured, norm(measured.as_ref())) {
            (Some(_), Some(args)) => format!("{args},aresample={sr}"),
            _ => format!("aresample={sr}"),
        };
        let mut args = vec![
            os("-y"),
            os("-hide_banner"),
            os("-i"),
            joined.clone().into_os_string(),
            os("-af"),
            os(af),
        ];
        args.extend(audio_args.iter().map(os));
        let p = prog.clone();
        let opts = RunOpts {
            on_progress: Some(Box::new(move |f: f64| {
                p.emit(0.75 + f * 0.25, RenderStage::Audio)
            })),
            duration_sec: Some(duration_sec),
            cancel: Some(cancel.clone()),
            ..Default::default()
        };
        ffmpeg_to(&ffmpeg, &audio_file, args, opts).await?;
        let whole = stamp_of(&audio_file).await?;
        if let Some(a) = manifest.audio.as_mut() {
            (a.done, a.whole) = (true, whole);
        }
        save_manifest(&manifest_file, &manifest).await?;
    }
    prog.emit(1.0, RenderStage::Audio);

    // 4. Concat demuxer (-c copy) + mux the audio.
    check(&cancel)?;
    prog.emit(0.0, RenderStage::Mux);
    if let Some(parent) = abs_out.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let final_out = unique_out_file(&out_file).await;
    if !preset.format.has_picture() {
        // The sound is the file: nothing to join it to.
        let mut args = vec![
            os("-y"),
            os("-hide_banner"),
            os("-i"),
            audio_file.into_os_string(),
        ];
        args.extend(["-map", "0:a:0", "-c", "copy"].map(os));
        args.extend(match preset.format {
            Format::Wav => ["-rf64", "auto"].map(os),
            _ => ["-movflags", "+faststart"].map(os),
        });
        let opts = RunOpts {
            cancel: Some(cancel.clone()),
            ..Default::default()
        };
        ffmpeg_to(&ffmpeg, &final_out, args, opts).await?;
        prog.emit(1.0, RenderStage::Mux);
        return Ok(done(final_out, resumed));
    }
    let list = dir.join("chunks.txt");
    let text: String = (0..chunk_count)
        .map(|i| format!("file '{}'\n", chunk_name(i)))
        .collect();
    tokio::fs::write(&list, text).await?;
    let mut args = vec![
        os("-y"),
        os("-hide_banner"),
        os("-f"),
        os("concat"),
        os("-safe"),
        os("0"),
        os("-i"),
        list.into_os_string(),
        os("-i"),
        audio_file.into_os_string(),
        os("-map"),
        os("0:v:0"),
        os("-map"),
        os("1:a:0"),
        os("-c"),
        os("copy"),
        os("-movflags"),
        os("+faststart"),
    ];
    if preset.format == Format::H265 {
        args.extend(["-tag:v", "hvc1"].map(os));
    }
    let opts = RunOpts {
        cancel: Some(cancel.clone()),
        ..Default::default()
    };
    with_temp_output(&final_out, |tmp| async move {
        let mut a = args;
        a.push(tmp.clone().into_os_string());
        let r = run(&ffmpeg, &a, opts).await?;
        in_time(&r.stderr, &a)?;
        let there = all_there(&tmp, plan.total, fps).await;
        if there.is_err() {
            // Some piece is not what the manifest says: none of them is trusted again.
            let _ = tokio::fs::remove_file(&manifest_file).await;
        }
        there
    })
    .await?;
    prog.emit(1.0, RenderStage::Mux);
    Ok(done(final_out, resumed))
}

/// Joins a GIF's lossless chunks and writes it: one palette chosen over all of it, then the picture drawn with that.
/// Its progress takes the place of the sound's, which it has none of.
#[allow(clippy::too_many_arguments)]
async fn gif(
    preset: &Preset,
    ffmpeg: &Path,
    dir: &Path,
    out_file: &Path,
    chunks: u32,
    frames: i64,
    fps: f64,
    cancel: &CancellationToken,
    prog: &Prog,
) -> Result<PathBuf, RenderError> {
    check(cancel)?;
    let list = dir.join("chunks.txt");
    let text: String = (1..=chunks)
        .map(|i| format!("file 'chunk-{i:04}.{}'\n", preset.format.chunk_ext()))
        .collect();
    tokio::fs::write(&list, text).await?;
    let (choose, draw) = gif_filters(preset, fps);
    let palette = dir.join("palette.png");
    let run = |from: f64| {
        let p = prog.clone();
        RunOpts {
            on_progress: Some(Box::new(move |f: f64| {
                p.emit(from + f.min(1.0) * 0.5, RenderStage::Audio)
            })),
            duration_sec: Some(frames as f64 / fps),
            cancel: Some(cancel.clone()),
            ..Default::default()
        }
    };
    let mut args: Vec<OsString> = ["-y", "-hide_banner", "-f", "concat", "-safe", "0", "-i"]
        .map(os)
        .to_vec();
    args.push(list.into_os_string());
    let mut first = args.clone();
    first.extend([os("-vf"), os(choose), os("-frames:v"), os("1")]);
    first.extend(["-update", "1"].map(os));
    ffmpeg_to(ffmpeg, &palette, first, run(0.0)).await?;
    if let Some(parent) = resolve_abs(out_file).parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let out = unique_out_file(out_file).await;
    args.extend([os("-i"), palette.into_os_string()]);
    args.extend([os("-lavfi"), os(draw), os("-loop"), os("0")]);
    ffmpeg_to(ffmpeg, &out, args, run(0.5)).await?;
    prog.emit(1.0, RenderStage::Mux);
    Ok(out)
}

/// Every speed file (reversed intermediates and sound WAVs under `<project>/cache/speed`) that a clip with speed on
/// any sequence of `state` would use in a render now: what cache pruning must leave alone. Worked out from the same
/// requests the render makes (same paths, ranges and cache keys), over every speed clip whether or not a given render
/// reads it (a superset is safe).
pub async fn speed_media_in_use(
    state: &State,
    project_dir: &Path,
) -> Result<std::collections::HashSet<PathBuf>, RenderError> {
    let dir_str = project_dir.to_string_lossy().into_owned();
    let fps = state.project.fps;
    let mut used = std::collections::HashSet::new();
    let clips = state
        .sequences
        .values()
        .flat_map(|q| &q.tracks)
        .flat_map(|t| &t.items)
        .filter_map(|i| match i {
            ovs_project::Item::Clip(c) => Some(c),
            _ => None,
        });
    for c in clips {
        let Some(a) = state.project.assets.get(&c.asset) else {
            continue;
        };
        let src = crate::compose::resolve::join_path(&dir_str, &a.path);
        if a.has_audio
            && let Some(req) = ClipSoundReq::of(state, c, PathBuf::from(&src))
        {
            let req = req.played(project_dir);
            used.extend(clip_sound_files(&req, project_dir).unwrap_or_default());
        }
        let Some(map) = c.speed_map() else { continue };
        if let Some(s) = crate::smooth::smoothed(state, c, project_dir) {
            used.insert(PathBuf::from(s.file));
        }
        if !map.try_prepare().is_ok_and(|tm| tm.reverse()) || c.out <= c.r#in {
            continue;
        }
        // Its own and its mask's intermediates (the part of the mask the clip's range covers, reversed with it).
        let mask = c
            .mask
            .as_ref()
            .and_then(|m| state.project.assets.get(&m.asset))
            .map(|ma| {
                let (from_sec, to_sec) = (
                    ma.mask_from_sec.unwrap_or(0.0),
                    ma.mask_to_sec.unwrap_or(0.0),
                );
                let window = crate::compose::resolve::MaskWindow {
                    from: js_round(from_sec * fps) as i64,
                    to: (to_sec > from_sec).then(|| js_round(to_sec * fps) as i64),
                };
                (
                    crate::compose::resolve::join_path(&dir_str, &ma.path),
                    window,
                )
            });
        let (clip, mask) = clip_reverses(
            ovs_project::cuts::picture_reach(state, c),
            &src,
            a.alpha == Some(true),
            mask.as_ref().map(|(f, w)| (f.as_str(), *w)),
        );
        for r in std::iter::once(&clip).chain(&mask) {
            if let Ok(p) = crate::speed_media::reversed_path(
                Path::new(&r.src),
                r.range,
                fps,
                r.alpha,
                project_dir,
            )
            .await
            {
                used.insert(p);
            }
        }
    }
    Ok(used)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spans of one chain of pages are drawn one after another (IRL Tonight ep01, 2026-12-21): in clip order the chain
    /// changed at almost every span, so each span closed the other chain's pages and opened its own (50 page opens),
    /// and Chrome, busy drawing, took a median 21 s and up to 68 s to open a page.
    /// Chrome stopped answering page opens for minutes while effect pages drew (a 16-minute episode, 2026-12-21): the
    /// spans it failed on are drawn again in a fresh Chrome, the spans already drawn are kept.
    #[tokio::test]
    async fn spans_chrome_failed_on_are_drawn_again_in_a_fresh_chrome() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let rigs = AtomicUsize::new(0);
        let tries = Arc::new(Mutex::new(Vec::<(usize, String)>::new()));
        let t = tries.clone();
        let got = with_chrome_restarts(
            vec![
                (0, "a@0".to_string()),
                (1, "b@0".to_string()),
                (2, "c@0".to_string()),
            ],
            2,
            |s: &String| s.clone(),
            |items: Vec<(usize, String)>| {
                let n = rigs.fetch_add(1, Ordering::SeqCst) + 1;
                items
                    .into_iter()
                    .map(|(k, s)| (k, format!("{}@{n}", &s[..1])))
                    .collect()
            },
            move |k: usize, s: String| {
                t.lock().unwrap().push((k, s.clone()));
                async move {
                    if s == "b@0" {
                        Err(RenderError::Browser(
                            "cannot open a page: Request timed out.".into(),
                        ))
                    } else {
                        Ok(s)
                    }
                }
            },
        )
        .await
        .unwrap();
        let mut got = got;
        got.sort();
        assert_eq!(
            got,
            vec![(0, "a@0".into()), (1, "b@1".into()), (2, "c@0".into())]
        );
        assert_eq!(rigs.load(Ordering::SeqCst), 1, "one fresh Chrome");
        assert_eq!(tries.lock().unwrap().len(), 4, "a and c once, b twice");
    }

    #[tokio::test]
    async fn an_effect_error_fails_at_once_and_chrome_is_restarted_twice_at_most() {
        // An effect page's own error (a broken page) is no Chrome stall: it fails the render as before.
        let r = with_chrome_restarts(
            vec![(0, "a".to_string())],
            1,
            |s: &String| s.clone(),
            |items: Vec<(usize, String)>| {
                panic!("no fresh Chrome for an effect's error: {items:?}")
            },
            |_k: usize, _s: String| async {
                Err::<String, _>(RenderError::Effect {
                    path: "effects/x.html".into(),
                    frame: Some(3),
                    message: "boom".into(),
                })
            },
        )
        .await;
        assert!(matches!(r, Err(RenderError::Effect { .. })), "{r:?}");
        // Chrome failing every time: two fresh ones, then the error.
        let fresh = std::sync::atomic::AtomicUsize::new(0);
        let r = with_chrome_restarts(
            vec![(0, "a".to_string())],
            1,
            |s: &String| s.clone(),
            |items: Vec<(usize, String)>| {
                fresh.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                items
            },
            |_k: usize, _s: String| async { Err::<String, _>(RenderError::Browser("hung".into())) },
        )
        .await;
        assert!(matches!(r, Err(RenderError::Browser(_))), "{r:?}");
        assert_eq!(
            fresh.load(std::sync::atomic::Ordering::SeqCst),
            CHROME_RESTARTS
        );
    }

    #[test]
    fn effect_spans_of_one_chain_are_drawn_together_each_clip_in_order() {
        let job = |chain: &str, key: &str, chunk: usize| EffectJob {
            chunk,
            key: key.into(),
            span: (0, 10),
            chain: chain.into(),
        };
        let mut jobs = vec![
            job("soft-cut", "a", 0),
            job("whip-pan", "b", 0),
            job("soft-cut", "c", 1),
            job("whip-pan", "b", 1),
            job("soft-cut", "a", 1),
        ];
        sort_effect_jobs(&mut jobs);
        let order: Vec<(&str, &str, usize)> = jobs
            .iter()
            .map(|j| (j.chain.as_str(), j.key.as_str(), j.chunk))
            .collect();
        assert_eq!(
            order,
            vec![
                ("soft-cut", "a", 0),
                ("soft-cut", "a", 1),
                ("soft-cut", "c", 1),
                ("whip-pan", "b", 0),
                ("whip-pan", "b", 1),
            ]
        );
    }

    #[test]
    fn parse_loudness_reads_the_last_json_block_and_rejects_silence() {
        let err = "[Parsed_loudnorm_0 @ 0x1] \n{\n\t\"input_i\" : \"-23.54\",\n\t\"input_tp\" : \"-5.00\",\n\t\"input_lra\" : \"0.10\",\n\t\"input_thresh\" : \"-33.6\",\n\t\"output_i\" : \"-14.0\",\n\t\"target_offset\" : \"0.12\"\n}\n";
        let m = parse_loudness(err).unwrap();
        assert_eq!(
            (m.i, m.tp, m.lra, m.thresh, m.offset),
            (-23.54, -5.0, 0.1, -33.6, 0.12)
        );
        let silent = err.replace("-23.54", "-inf");
        assert!(parse_loudness(&silent).is_none());
        assert!(parse_loudness("no json here").is_none());
    }

    #[test]
    fn manifest_round_trips_the_ts_shape() {
        let ts = r#"{"chunks":[{"index":1,"hash":"b","done":true},{"index":0,"hash":"a","done":false}],"audioSlices":[{"index":0,"hash":"s","done":true}],"audio":{"hash":"h","done":true}}"#;
        let mut m: Manifest = serde_json::from_str(ts).unwrap();
        Manifest::begin(&mut m.chunks, 0, "a2".into());
        Manifest::finish(&mut m.chunks, 0, None);
        let v: Value = serde_json::to_value(&m).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"chunks":[{"index":0,"hash":"a2","done":true},{"index":1,"hash":"b","done":true}],"audioSlices":[{"index":0,"hash":"s","done":true}],"audio":{"hash":"h","done":true}})
        );
        let empty: Value = serde_json::to_value(Manifest::default()).unwrap();
        assert_eq!(empty, serde_json::json!({"chunks": []}));
    }

    #[test]
    fn a_reversed_layer_whose_clip_is_gone_is_refused_by_name() {
        let (project, sequence) = ovs_project::create_project("t", Default::default());
        let state = State::new(project, vec![sequence]);
        let layer: Layer = serde_json::from_value(serde_json::json!({
            "kind": "video", "z": 0, "start": 0, "end": 10, "itemId": "gone",
            "source": {"file": "a.mp4", "assetId": "a", "proxy": null, "inSec": 0, "hasAudio": false, "assetKind": "video"},
            "transform": ovs_project::DEFAULT_TRANSFORM, "volumeDb": 0,
            "speed": {"speed": -1, "from": 10, "cut": 0}
        }))
        .unwrap();
        let chunk = ChunkPlan {
            range: Range { start: 0, end: 10 },
            video: vec![layer],
            video_key: Default::default(),
            audio: vec![],
            audio_hash: String::new(),
        };
        let Err(e) = speed_jobs(&[chunk], &state, Path::new("")) else {
            panic!("refused")
        };
        assert_eq!(
            e.to_string(),
            "the reversed clip gone is not in the project"
        );
    }

    #[test]
    fn speed_sounds_are_planned_for_every_speed_with_sound() {
        let (project, sequence) = ovs_project::create_project("t", Default::default());
        let state = State::new(project, vec![sequence]);
        let sound = |id: &str, speed: serde_json::Value, has_audio: bool| -> Layer {
            serde_json::from_value(serde_json::json!({
                "kind": "audio", "z": 0, "start": 0, "end": 10, "itemId": id,
                "source": {"file": "a.wav", "assetId": "a", "proxy": null, "inSec": 0, "hasAudio": has_audio, "assetKind": "audio"},
                "transform": ovs_project::DEFAULT_TRANSFORM, "volumeDb": 0,
                "speed": {"speed": speed, "from": 10, "cut": 0}
            }))
            .unwrap()
        };
        let chunk = |audio: Vec<Layer>| ChunkPlan {
            range: Range { start: 0, end: 10 },
            video: vec![],
            video_key: Default::default(),
            audio,
            audio_hash: String::new(),
        };
        // A source without sound needs none.
        let jobs = sound_jobs(
            &[chunk(vec![
                sound("mute", serde_json::json!(2), false),
                sound("mute too", serde_json::json!(-1), false),
            ])],
            &state,
        )
        .unwrap();
        assert!(jobs.is_empty());
        // Every speed with sound is planned (a constant one too): one whose clip is not in the project is refused by name.
        for speed in [serde_json::json!(2), serde_json::json!(-1)] {
            let Err(e) = sound_jobs(&[chunk(vec![sound("gone", speed, true)])], &state) else {
                panic!("refused")
            };
            assert_eq!(
                e.to_string(),
                "the clip gone with speed is not in the project"
            );
        }
    }

    #[test]
    fn resolve_abs_folds_dot_segments() {
        let base = std::env::current_dir().unwrap();
        assert_eq!(
            resolve_abs(Path::new("a/./b/../c.mp4")),
            base.join("a").join("c.mp4")
        );
    }
}
