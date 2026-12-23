//! OpenTimelineIO export: port of `packages/project/src/otio.ts` (pure, no IO). Schema names follow OTIO's JSON
//! serialization; markers use Marker.2. Times are RationalTime at the project fps.
use std::collections::HashMap;

use serde_json::{Value, json};

use crate::keys::Keyed;
use crate::ops::State;
use crate::schema::{ClipItem, Item, MarkerKind, Sequence, Track, TrackKind};

#[derive(Debug, Clone, Default)]
pub struct OtioOptions {
    /// Rendered .mov per scene: keyed by scene item id (preferred) or by scene src. Absolute paths or URLs.
    pub scene_files: HashMap<String, String>,
    /// Resolves relative asset paths; absolute paths and URLs are used as given.
    pub project_dir: Option<String>,
}

/// Why a sequence cannot be exported (same messages as the TS core).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct OtioError(pub String);

type R<T> = Result<T, OtioError>;

fn err<T>(m: String) -> R<T> {
    Err(OtioError(m))
}

/// `/^[A-Za-z][A-Za-z0-9+.-]+:\/\//`
fn is_url(p: &str) -> bool {
    let b = p.as_bytes();
    if b.is_empty() || !b[0].is_ascii_alphabetic() {
        return false;
    }
    let n = b[1..]
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'.' | b'-'))
        .count();
    n >= 1 && p[1 + n..].starts_with("://")
}

fn slashes(p: &str) -> String {
    p.replace('\\', "/")
}

/// `/^[A-Za-z]:\//` on an already slashed path.
fn drive_abs(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/'
}

fn is_abs(p: &str) -> bool {
    drive_abs(&slashes(p)) || p.starts_with('/') || p.starts_with('\\')
}

/// `encodeURI(s)` with `?` and `#` also escaped.
fn encode(s: &str) -> String {
    const KEEP: &[u8] = b";,/:@&=+$-_.!~*'()";
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || KEEP.contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Pure file URL for an absolute path (Windows drive paths and POSIX).
pub fn file_url(p: &str) -> String {
    if is_url(p) {
        return p.to_string();
    }
    let mut s = slashes(p);
    if drive_abs(&s) {
        s = format!("/{s}");
    } else if s.starts_with("//") {
        return format!("file:{}", encode(&s));
    }
    format!("file://{}", encode(&s))
}

/// A JS number: integral values print without a fraction.
fn num(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 9.0e15 {
        json!(v as i64)
    } else {
        json!(v)
    }
}

fn rt(value: i64, rate: f64) -> Value {
    json!({ "OTIO_SCHEMA": "RationalTime.1", "rate": num(rate), "value": value })
}

fn tr(start: i64, dur: i64, rate: f64) -> Value {
    json!({ "OTIO_SCHEMA": "TimeRange.1", "start_time": rt(start, rate), "duration": rt(dur, rate) })
}

fn marker(name: &str, at: i64, dur: i64, rate: f64, color: &str, kind: &str) -> Value {
    json!({ "OTIO_SCHEMA": "Marker.2", "name": name, "color": color, "comment": "", "marked_range": tr(at, dur, rate), "metadata": { "ovs": { "kind": kind } } })
}

fn reference(target: &str, available: Value) -> Value {
    json!({ "OTIO_SCHEMA": "ExternalReference.1", "name": "", "target_url": file_url(target), "available_range": available, "metadata": {} })
}

/// A clip's speed in OTIO, as (effects, fields for `metadata.ovs`): a constant speed is a LinearTimeWarp; a ramp has
/// no OTIO form, so its fields stay in `metadata.ovs`. TS `speedOf`; see "Calls made in this plan" in
/// Open-VFX-Studio-dev (plans/2026-12-17-clip-speed).
fn speed_of(c: &ClipItem) -> (Value, Vec<(&'static str, Value)>) {
    match &c.speed {
        None => (json!([]), Vec::new()),
        Some(Keyed::Num(s)) => (
            json!([{ "OTIO_SCHEMA": "LinearTimeWarp.1", "name": "", "effect_name": "LinearTimeWarp", "time_scalar": num(*s), "metadata": {} }]),
            Vec::new(),
        ),
        Some(ramp) => {
            let mut ovs = vec![("speed", json!(ramp)), ("speedFrom", json!(c.speed_from))];
            if let Some(cut) = c.speed_cut {
                ovs.push(("speedCut", json!(cut)));
            }
            (json!([]), ovs)
        }
    }
}

/// A track's fields OTIO has no place for, for `metadata.ovs` (absent when not set).
fn track_fields(t: &Track) -> Vec<(&'static str, Value)> {
    let mut out = vec![];
    if t.locked {
        out.push(("locked", json!(true)));
    }
    if t.solo {
        out.push(("solo", json!(true)));
    }
    if !t.ripple {
        out.push(("ripple", json!(false)));
    }
    if let Some(h) = t.height {
        out.push(("height", json!(h)));
    }
    if let Some(c) = &t.color {
        out.push(("color", json!(c)));
    }
    if let Some(g) = &t.group {
        out.push(("group", json!(g)));
    }
    out
}

fn last_segment(p: &str) -> String {
    slashes(p).rsplit('/').next().unwrap_or("").to_string()
}

struct Ctx<'a> {
    state: &'a State,
    opts: &'a OtioOptions,
    rate: f64,
}

impl Ctx<'_> {
    fn sequence_markers(&self, seq: &Sequence) -> Vec<Value> {
        let rate = self.rate;
        let mut out: Vec<(i64, Value)> = seq
            .markers
            .iter()
            .map(|m| {
                let (color, kind) = match m.kind {
                    MarkerKind::Chapter => ("GREEN", "chapter"),
                    MarkerKind::Marker => ("RED", "marker"),
                };
                let mut v = marker(&m.label, m.at, 0, rate, color, kind);
                // OTIO's marker colours are names, so the exact one rides in the metadata.
                if let Some(c) = &m.color {
                    v["metadata"]["ovs"]["color"] = json!(c);
                }
                (m.at, v)
            })
            .collect();
        for t in &seq.tracks {
            if t.muted {
                continue;
            }
            for it in &t.items {
                if let Item::Caption(c) = it {
                    out.push((
                        c.start,
                        marker(&c.text, c.start, c.duration, rate, "CYAN", "caption"),
                    ));
                }
            }
        }
        out.sort_by_key(|(at, _)| *at); // stable, like Array.prototype.sort
        out.into_iter().map(|(_, v)| v).collect()
    }

    fn stack_of(&self, seq: &Sequence, name: &str, range: Value, trail: &[String]) -> R<Value> {
        let children = seq
            .tracks
            .iter()
            .filter(|t| t.kind != TrackKind::Caption)
            .map(|t| self.track_of(t, trail))
            .collect::<R<Vec<_>>>()?;
        Ok(
            json!({ "OTIO_SCHEMA": "Stack.1", "name": name, "source_range": range, "effects": [], "markers": self.sequence_markers(seq), "enabled": true, "children": children, "metadata": { "ovs": { "sequence": seq.id } } }),
        )
    }

    fn item_of(&self, item: &Item, trail: &[String]) -> R<Option<Value>> {
        let rate = self.rate;
        Ok(Some(match item {
            Item::Caption(_) => return Ok(None), // becomes a marker
            Item::Blur(_) | Item::Adjustment(_) => return Ok(None), // OTIO has no such effect
            Item::Clip(c) => {
                let Some(asset) = self.state.project.assets.get(&c.asset) else {
                    return err(format!(
                        "clip {} references unknown asset {}",
                        c.id, c.asset
                    ));
                };
                let p = match self.opts.project_dir.as_deref().filter(|d| !d.is_empty()) {
                    Some(dir) if !is_abs(&asset.path) && !is_url(&asset.path) => format!(
                        "{}/{}",
                        slashes(dir).trim_end_matches('/'),
                        slashes(&asset.path)
                    ),
                    _ => asset.path.clone(),
                };
                if asset.duration_frames > 0 && c.out > asset.duration_frames {
                    return err(format!(
                        "clip {} out ({}) exceeds asset {} length ({})",
                        c.id, c.out, c.asset, asset.duration_frames
                    ));
                }
                let avail = if asset.duration_frames > 0 {
                    tr(0, asset.duration_frames, rate)
                } else {
                    Value::Null
                };
                let (effects, speed) = speed_of(c);
                let mut ovs = json!({ "item": c.id, "volumeDb": num(c.volume_db.value()) });
                for (k, v) in speed {
                    ovs[k] = v;
                }
                if let Some(link) = &c.link {
                    ovs["link"] = json!(link);
                }
                json!({ "OTIO_SCHEMA": "Clip.1", "name": last_segment(&asset.path), "source_range": tr(c.r#in, c.len(), rate), "media_reference": reference(&p, avail), "effects": effects, "markers": [], "enabled": true, "metadata": { "ovs": ovs } })
            }
            Item::Scene(s) => {
                let Some(file) = self
                    .opts
                    .scene_files
                    .get(&s.id)
                    .or_else(|| self.opts.scene_files.get(&s.src))
                else {
                    return err(format!("scene {} ({}) has no rendered file", s.id, s.src));
                };
                json!({ "OTIO_SCHEMA": "Clip.1", "name": last_segment(&s.src), "source_range": tr(0, s.duration, rate), "media_reference": reference(file, tr(0, s.duration, rate)), "effects": [], "markers": [], "enabled": true, "metadata": { "ovs": { "item": s.id, "scene": s.src } } })
            }
            Item::Sequence(n) => {
                let Some(inner) = self.state.sequences.get(&n.sequence) else {
                    return err(format!(
                        "sequence item {} references unknown sequence {}",
                        n.id, n.sequence
                    ));
                };
                if trail.contains(&inner.id) {
                    return err(format!("sequence {} contains itself", inner.id));
                }
                let mut t = trail.to_vec();
                t.push(inner.id.clone());
                let mut stack =
                    self.stack_of(inner, &inner.name, tr(n.r#in, n.out - n.r#in, rate), &t)?;
                stack["metadata"] = json!({ "ovs": { "item": n.id, "sequence": inner.id } });
                stack
            }
        }))
    }

    fn track_of(&self, track: &Track, trail: &[String]) -> R<Value> {
        let rate = self.rate;
        let mut children = Vec::new();
        let mut cursor = 0;
        let mut items: Vec<&Item> = track.items.iter().collect();
        items.sort_by_key(|i| i.start());
        for it in items {
            let Some(c) = self.item_of(it, trail)? else {
                continue;
            };
            if it.start() < cursor {
                return err(format!(
                    "items overlap on track {}: {} starts at {} before {}",
                    track.name,
                    it.id(),
                    it.start(),
                    cursor
                ));
            }
            if it.start() > cursor {
                children.push(json!({ "OTIO_SCHEMA": "Gap.1", "name": "", "source_range": tr(0, it.start() - cursor, rate), "effects": [], "markers": [], "enabled": true, "metadata": {} }));
            }
            children.push(c);
            cursor = it.end();
        }
        let kind = if track.kind == TrackKind::Audio {
            "Audio"
        } else {
            "Video"
        };
        let mut ovs = json!({ "track": track.id });
        for (k, v) in track_fields(track) {
            ovs[k] = v;
        }
        Ok(
            json!({ "OTIO_SCHEMA": "Track.1", "name": track.name, "source_range": null, "effects": [], "markers": [], "enabled": !track.muted, "kind": kind, "children": children, "metadata": { "ovs": ovs } }),
        )
    }
}

/// Builds the OTIO JSON object for one sequence (`toOtio`). Fails if a scene has no rendered file in
/// `opts.scene_files`, a clip references an unknown asset or runs past it, items overlap, or a nested sequence is
/// unknown or contains itself.
pub fn to_otio(state: &State, sequence_id: &str, opts: &OtioOptions) -> Result<Value, OtioError> {
    let project = &state.project;
    let Some(seq) = state.sequences.get(sequence_id) else {
        return err(format!("sequence {sequence_id} not found"));
    };
    let size = project.frame_of(seq);
    let ctx = Ctx {
        state,
        opts,
        rate: project.fps,
    };
    let stack = ctx.stack_of(seq, "tracks", Value::Null, std::slice::from_ref(&seq.id))?;
    Ok(
        json!({ "OTIO_SCHEMA": "Timeline.1", "name": format!("{} - {}", project.name, seq.name), "global_start_time": rt(0, project.fps), "tracks": stack, "metadata": { "ovs": { "project": project.id, "fps": num(project.fps), "width": size.width, "height": size.height } } }),
    )
}
