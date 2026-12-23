//! Subtitle files (spec 2026-12-23-subtitle-files in Open-VFX-Studio-dev). The formats are [`ovs_project::subtitles`]'.
//!
//! - `POST /api/subtitles/read {path, encoding?}` → `{name, encoding, sure, lines, first}`: what is in a file; nothing is
//!   changed. `sure: false`: its letters are a guess (`encoding`), and `first`, its first lines, let the person judge.
//! - `POST /api/subtitles/import {path, sequence?, at?, encoding?, actor?, runId?}` → `{tracks, lines, start, end,
//!   encoding, sure, first}`: its lines as captions from frame `at` on, as one edit.
//! - `POST /api/subtitles/export {path, sequence?, tracks?, range?, replace?, actor?}` → `{path, lines}`.
//!
//! A render with `subtitles` writes the same lines beside the video ([`of_video`]).
mod letters;

use std::path::{Path, PathBuf};

use axum::extract::State as AxState;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use ovs_project::subtitles::{
    Cue, SubtitleFormat, SubtitleLine, read_subtitles, subtitle_lines, subtitle_tracks,
    write_subtitles,
};
use ovs_project::{CaptionLook, CaptionPlace, Item, Sequence, State, Track, TrackKind, new_id};
use ovs_render::{LayerKind, LayerSource, Range};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::import::resolve;
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::default_actor;

/// No subtitle file is this big; a video renamed to one is.
const MOST_BYTES: u64 = 10 * 1024 * 1024;
/// The most tracks a file's lines may need: more lines at once than this is no subtitle file.
const MOST_TRACKS: usize = 8;
/// The lines shown before a file is brought in.
const FIRST: usize = 3;
const NAME_LETTERS: usize = 60;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/subtitles/read", post(read))
        .route("/api/subtitles/import", post(import))
        .route("/api/subtitles/export", post(export))
}

/// Whether a file's name says that it holds subtitles.
pub fn is_subtitles(path: &str) -> bool {
    let ext = Path::new(path).extension().unwrap_or_default();
    ["srt", "vtt"].iter().any(|e| ext.eq_ignore_ascii_case(e))
}

/// `file` brings no captions: why.
fn none_in(file: &str, why: &str) -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "NoSubtitles",
        format!("{file} {why}"),
    )
}

struct Read {
    cues: Vec<Cue>,
    encoding: &'static str,
    sure: bool,
}

/// Blocking.
fn read_file(path: &Path, encoding: Option<&str>) -> ApiResult<Read> {
    let name = name_of(path);
    let cannot = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => {
            ApiError::invalid(format!("no such file: {}", path.display()))
        }
        _ => ApiError::invalid(format!("{name} cannot be read: {e}")),
    };
    let none = || none_in(&name, "has no subtitles OVS can read (SRT or WebVTT)");
    let about = std::fs::metadata(path).map_err(cannot)?;
    if !about.is_file() || about.len() > MOST_BYTES {
        return Err(none());
    }
    let bytes = std::fs::read(path).map_err(cannot)?;
    let l = letters::read(&bytes, encoding)?;
    let cues: Vec<Cue> = read_subtitles(&l.text)
        .into_iter()
        .filter(|c| !c.text.is_empty())
        .collect();
    if cues.is_empty() {
        return Err(none());
    }
    Ok(Read {
        cues,
        encoding: l.encoding,
        sure: l.sure,
    })
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
}

/// Lines that tell whether the letters are right: one of digits or English looks the same whatever it is read as.
fn first(cues: &[Cue]) -> Vec<String> {
    let (telling, plain): (Vec<&Cue>, Vec<&Cue>) = cues.iter().partition(|c| !c.text.is_ascii());
    let all = telling.into_iter().chain(plain);
    all.take(FIRST).map(|c| c.text.clone()).collect()
}

async fn read(AxState(app): AxState<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let path = resolve(&app.svc.require()?.0, f.str("path")?);
    let encoding = f.opt_str("encoding")?;
    let name = name_of(&path);
    let r = blocking(move || read_file(&path, encoding.as_deref())).await?;
    let first = first(&r.cues);
    Ok(Json(json!({
        "name": name, "encoding": r.encoding, "sure": r.sure, "lines": r.cues.len(), "first": first,
    })))
}

fn sequence_of<'a>(state: &'a State, id: &str) -> ApiResult<&'a Sequence> {
    let seq = state.sequences.get(id);
    seq.ok_or_else(|| ApiError::not_found(format!("sequence {id} not found")))
}

/// The look for lines that lie over others: without a place set by hand, so that they step aside. `size`: the project's
/// picture.
fn beside(look: &CaptionLook, size: (i64, i64)) -> CaptionLook {
    let place = look.place.unwrap_or(CaptionPlace::Bottom);
    let dy = CaptionLook::fresh_dy(place, size.0, size.1);
    CaptionLook {
        dx: None,
        dy: (dy != 0).then_some(dy),
        ..look.clone()
    }
}

/// The ops that put `lanes` on tracks of their own (`name`), or on empty ones there are, and those tracks. The look is
/// that of the first captions there are.
fn import_ops(
    seq: &Sequence,
    lanes: &[Vec<SubtitleLine>],
    name: &str,
    size: (i64, i64),
) -> (Vec<Value>, Vec<String>) {
    let captions = || seq.tracks.iter().filter(|t| t.kind == TrackKind::Caption);
    let look = captions()
        .filter(|t| !t.items.is_empty())
        .find_map(|t| t.look.clone())
        .unwrap_or_else(|| CaptionLook::fresh(size.0, size.1));
    let mut empty = captions().filter(|t| t.items.is_empty() && !t.locked && !t.muted);
    let mut ops = vec![];
    let mut tracks = vec![];
    for (n, lane) in lanes.iter().enumerate() {
        let look = if n == 0 {
            look.clone()
        } else {
            beside(&look, size)
        };
        let track = match empty.next() {
            Some(t) => {
                if t.look.is_none() {
                    ops.push(json!({ "op": "setTrack", "sequence": seq.id, "track": t.id, "patch": { "look": look } }));
                }
                t.id.clone()
            }
            None => {
                let id = new_id("t");
                let name = match n {
                    0 => name.to_string(),
                    n => format!("{name} {}", n + 1),
                };
                ops.push(json!({ "op": "addTrack", "sequence": seq.id, "kind": "caption", "name": name, "id": id, "patch": { "look": look } }));
                id
            }
        };
        for l in lane {
            let item = json!({ "type": "caption", "start": l.start, "duration": l.end - l.start, "text": l.text, "style": "default" });
            ops.push(json!({ "op": "addItem", "sequence": seq.id, "track": track, "item": item }));
        }
        tracks.push(track);
    }
    (ops, tracks)
}

async fn import(AxState(app): AxState<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let given = f.str("path")?;
    let encoding = f.opt_str("encoding")?;
    let at = f.opt_num("at", Some(0))?.unwrap_or(0.0) as i64;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let run_id = f.opt_str("runId")?;
    app.svc.may_edit(&actor, None, None)?;
    let (dir, _) = app.svc.require()?;
    let path = resolve(&dir, &given);
    let file = name_of(&path);
    let stem: String = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .take(NAME_LETTERS)
        .collect();
    let r = blocking(move || read_file(&path, encoding.as_deref())).await?;
    let (_, state) = app.svc.require_in(&dir)?;
    let mut lines = subtitle_lines(&r.cues, state.project.fps);
    for l in &mut lines {
        l.start += at;
        l.end += at;
    }
    let ends = lines.iter().map(|l| l.end).max();
    let (Some(start), Some(end)) = (lines.first().map(|l| l.start), ends) else {
        return Err(none_in(&file, "has no line that shows for a whole frame"));
    };
    let count = lines.len();
    let lanes = subtitle_tracks(lines);
    if lanes.len() > MOST_TRACKS {
        return Err(none_in(
            &file,
            &format!(
                "has {} lines at the same time: that is no subtitle file",
                lanes.len()
            ),
        ));
    }
    let id = f
        .opt_str("sequence")?
        .map_or_else(|| app.svc.open_sequence(), Ok)?;
    let seq = sequence_of(&state, &id)?;
    let size = state.frame_of(&seq.id);
    let size = (size.width, size.height);
    let (ops, tracks) = import_ops(seq, &lanes, &stem, size);
    let run = app.svc.open_run(run_id.as_deref());
    let what = format!("Import {file}");
    let applied = app
        .svc
        .apply_in(&dir, &ops, &actor, run.as_deref(), Some(&what))?;
    Ok(Json(json!({
        "tracks": tracks, "lines": count, "start": start, "end": end, "encoding": r.encoding, "sure": r.sure,
        "first": first(&r.cues), "entryId": applied.entry_id,
    })))
}

fn items_of<'a>(tracks: impl Iterator<Item = &'a Track>) -> Vec<SubtitleLine> {
    let line = |i: &Item| match i {
        Item::Caption(c) => Some(SubtitleLine {
            start: c.start,
            end: c.start + c.duration,
            text: c.text.clone(),
        }),
        _ => None,
    };
    tracks.flat_map(|t| &t.items).filter_map(line).collect()
}

/// The lines a subtitle file of the video has: those it shows, also in the timelines inside it. When all captions of the
/// timeline are hidden, those: hiding them is how a video is made without words in its picture.
fn shown(state: &State, seq: &Sequence) -> ApiResult<Vec<SubtitleLine>> {
    let whole = Range {
        start: 0,
        end: ovs_render::sequence_length(state, &seq.id),
    };
    let layers = ovs_render::resolve_timeline(state, &seq.id, whole, "")
        .map_err(|e| ApiError::invalid(e.to_string()))?;
    let line = |l: ovs_render::Layer| match (l.kind, l.source) {
        (LayerKind::Caption, LayerSource::Text { text, .. }) => Some(SubtitleLine {
            start: l.start,
            end: l.end,
            text,
        }),
        _ => None,
    };
    let lines: Vec<SubtitleLine> = layers.into_iter().filter_map(line).collect();
    if !lines.is_empty() {
        return Ok(lines);
    }
    Ok(items_of(
        seq.tracks.iter().filter(|t| t.kind == TrackKind::Caption),
    ))
}

/// What lies in `[from, to)`, counted from there.
fn within(lines: Vec<SubtitleLine>, from: i64, to: i64) -> Vec<SubtitleLine> {
    let cut = |l: SubtitleLine| SubtitleLine {
        start: l.start.max(from) - from,
        end: l.end.min(to) - from,
        text: l.text,
    };
    let lines = lines.into_iter().map(cut);
    lines
        .filter(|l| l.end > l.start && !l.text.trim().is_empty())
        .collect()
}

/// The subtitle file of a video, or of the part `[from, to)` of it. None when nothing is said there.
pub(crate) fn of_video(
    state: &State,
    seq: &str,
    part: Option<(i64, i64)>,
) -> ApiResult<Option<String>> {
    let seq = sequence_of(state, seq)?;
    let (from, to) = part.unwrap_or((0, i64::MAX));
    let lines = within(shown(state, seq)?, from, to);
    let text = || write_subtitles(&lines, state.project.fps, SubtitleFormat::Srt);
    Ok((!lines.is_empty()).then(text))
}

/// The subtitle file that lies beside a video.
pub(crate) fn beside_video(video: &Path) -> PathBuf {
    video.with_extension("srt")
}

/// `out`, or its first `-2`, `-3`, … for which neither the video nor its subtitle file is there: the two have one name.
/// Blocking.
pub(crate) fn free_pair(out: &Path) -> PathBuf {
    let ext = out.extension().unwrap_or_default().to_string_lossy();
    let stem = out.file_stem().unwrap_or_default().to_string_lossy();
    let taken = |p: &Path| p.exists() || beside_video(p).exists();
    let mut p = out.to_path_buf();
    for n in 2.. {
        if !taken(&p) {
            break;
        }
        p = out.with_file_name(format!("{stem}-{n}.{ext}"));
    }
    p
}

async fn export(AxState(app): AxState<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let given = f.str("path")?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.check_stopped(&actor)?;
    let (dir, state) = app.svc.require()?;
    let id = f
        .opt_str("sequence")?
        .map_or_else(|| app.svc.open_sequence(), Ok)?;
    let seq = sequence_of(&state, &id)?;
    let mut out = resolve(&dir, &given);
    let format = match out.extension().map(|e| e.to_ascii_lowercase()) {
        Some(e) if e == "vtt" => SubtitleFormat::Vtt,
        Some(e) if e == "srt" => SubtitleFormat::Srt,
        _ => {
            let mut name = out.into_os_string();
            name.push(".srt");
            out = name.into();
            SubtitleFormat::Srt
        }
    };
    let lines = match b.get("tracks").filter(|t| !t.is_null()) {
        None => shown(&state, seq)?,
        Some(_) => {
            let ids = f.str_array("tracks")?;
            for id in &ids {
                let there = |t: &Track| t.id == *id && t.kind == TrackKind::Caption;
                if !seq.tracks.iter().any(there) {
                    return Err(ApiError::invalid(format!(
                        "tracks: {id} is no caption track there"
                    )));
                }
            }
            items_of(seq.tracks.iter().filter(|t| ids.contains(&t.id)))
        }
    };
    let range = crate::routes::api::range_of(&f)?;
    let (from, to) = range.map_or((0, i64::MAX), |r| (r.r#in, r.out));
    let lines = within(lines, from, to);
    if lines.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "NoCaptions",
            "there are no captions to write there",
        ));
    }
    let text = write_subtitles(&lines, state.project.fps, format);
    // Only what the person said yes to in the system's own dialog is written over.
    let replace = f.opt_bool("replace")?.unwrap_or(false);
    let cannot = |e: std::io::Error| ApiError::invalid(format!("the file cannot be written: {e}"));
    let path = if replace {
        blocking(move || {
            ovs_disk::write_whole(&out, text).map_err(cannot)?;
            Ok(out)
        })
        .await?
    } else {
        crate::export_otio::write_unique(&out, &text)
            .await
            .map_err(cannot)?
    };
    Ok(Json(
        json!({ "path": path.to_string_lossy(), "lines": lines.len() }),
    ))
}
