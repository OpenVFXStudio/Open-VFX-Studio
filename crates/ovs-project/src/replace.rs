//! Exchange a clip's file: the clip keeps its place, length, look, keys, volume and edges; what belonged to the old
//! picture (a found mask and its cut-out, steadying, removed noise) goes (port of `packages/project/src/replace.ts`, where
//! the rules are written down; both are pinned by `conformance/plan/plan-cases.json`).
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::keys::{Handle, Key, Keyed};
use crate::plan::{Plan, Stop, Why, with_linked};
use crate::schema::{Asset, AssetKind, ClipItem, Item, Sequence, Track, TrackKind};
use crate::settings::keys_moved;
use crate::timemap::{SPEED_MIN, SpeedMap, TimeMap, is_reverse};

/// What is taken off since it belonged to the old picture or sound, in the order it is said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Taken {
    Mask,
    Cutout,
    Steady,
    Noise,
}

/// What to do when the new file has too few frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenShort {
    /// The clip ends with the file.
    Cut,
    /// The file is played slower, over the clip's length.
    Slow,
}

/// The file has `have` frames of the `need` the clip shows. `slow`: it can be slowed down to fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Short {
    pub need: i64,
    pub have: i64,
    pub slow: bool,
}

/// What the plan tells beside its ops.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Said {
    /// Nothing is done: the file cannot be shown there (no picture on a picture clip, no sound on a sound clip).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unfit: bool,
    /// Nothing is done: the file is too short and nobody said what to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short: Option<Short>,
    /// The frame of the new file the clip starts at.
    pub from: i64,
    pub taken: Vec<Taken>,
    /// A drawn mask kept a path made on the old picture.
    pub paths: bool,
    /// Linked clips that stayed as they are.
    pub stayed: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct ReplaceOpts {
    /// The clips linked to it that play the same file go along.
    pub linked: bool,
    /// The frame of the new file to start at; none: the same moment in a file as long as the old one, else its beginning.
    pub from: Option<i64>,
    pub short: Option<WhenShort>,
}

impl Default for ReplaceOpts {
    fn default() -> Self {
        ReplaceOpts {
            linked: true,
            from: None,
            short: None,
        }
    }
}

/// Two files are versions of one shot when their lengths are this near (frames).
const SAME_LENGTH: i64 = 2;

/// What a clip can show of a file: a picture on a video track (unless it was a sound there), else sound.
pub fn fits_clip(track: TrackKind, file: &Asset, old: Option<&Asset>) -> bool {
    if track == TrackKind::Video && old.is_none_or(|o| o.kind != AssetKind::Audio) {
        return file.kind != AssetKind::Audio;
    }
    file.kind == AssetKind::Audio || (file.kind == AssetKind::Video && file.has_audio)
}

fn scaled(k: &Keyed, by: f64) -> Keyed {
    let handle = |h: Option<Handle>| h.map(|h| Handle { v: h.v * by, ..h });
    match k {
        Keyed::Num(v) => Keyed::Num(v * by),
        Keyed::Keys { keys } => Keyed::Keys {
            keys: keys
                .iter()
                .map(|k| Key {
                    v: k.v * by,
                    r#in: handle(k.r#in),
                    out: handle(k.out),
                    ..*k
                })
                .collect(),
        },
    }
}

fn least(k: Option<&Keyed>) -> f64 {
    match k {
        None => 1.0,
        Some(Keyed::Num(v)) => v.abs(),
        Some(Keyed::Keys { keys }) => keys.iter().map(|k| k.v.abs()).fold(f64::INFINITY, f64::min),
    }
}

/// Down to four places: the slowed file never runs out before the clip does.
fn share(have: i64, need: i64) -> f64 {
    ((have as f64 / need as f64) * 10000.0).floor() / 10000.0
}

/// JavaScript's `Math.round`: half goes up.
fn round(v: f64) -> i64 {
    (v + 0.5).floor() as i64
}

fn length(c: &ClipItem) -> i64 {
    c.duration.unwrap_or(c.out - c.r#in)
}

/// The clip with `file` in it from frame `from`, `by` as fast as it was. Shorter only when the file ends first.
/// `None` for a speed that cannot be worked out.
fn shown(c: &ClipItem, file: &Asset, from: i64, by: f64) -> Option<ClipItem> {
    let len = length(c);
    let mut next = c.clone();
    next.asset = file.id.clone();
    (next.speed, next.speed_from, next.speed_cut, next.duration) = (None, None, None, None);
    if file.kind == AssetKind::Image {
        (next.r#in, next.out) = (0, len);
        return Some(next);
    }
    let total = file.duration_frames;
    if c.speed.is_none() && by == 1.0 {
        (next.r#in, next.out) = (from, total.min(from + len));
        return Some(next);
    }
    // The map starts again at the clip's first frame.
    let cut = c.speed_cut.unwrap_or(0);
    let its = match &c.speed {
        None => Keyed::Num(1.0),
        Some(Keyed::Num(v)) => Keyed::Num(*v),
        Some(Keyed::Keys { keys }) => Keyed::Keys {
            keys: keys.iter().map(|k| Key { f: k.f - cut, ..*k }).collect(),
        },
    };
    let speed = if by == 1.0 { its } else { scaled(&its, by) };
    let rev = is_reverse(&speed);
    let room = total - from;
    let have = if by == 1.0 {
        room.min(c.out - c.r#in)
    } else {
        room
    };
    let map_at = |at: i64| -> Option<TimeMap> {
        SpeedMap {
            speed: speed.clone(),
            from: at,
            cut: 0,
        }
        .try_prepare()
        .ok()
    };
    let inside = |m: &TimeMap, n: i64| {
        let (a, b) = m.shown_range(n);
        a >= 0 && b <= total
    };
    let mut start = if rev { from + have } else { from };
    let mut map = map_at(start)?;
    let mut duration = len;
    if !inside(&map, len) {
        // The map begins on a whole frame now: a frame over the file's end is taken from before its start.
        let (a, b) = map.shown_range(len);
        let over = if rev { start - a } else { start - (b - total) };
        let moved = ((0..=total).contains(&over) && (over - start).abs() <= 1)
            .then(|| map_at(over))
            .flatten()
            .filter(|m| inside(m, len));
        if let Some(m) = moved {
            (start, map) = (over, m);
        } else {
            let (mut lo, mut hi) = (1, len);
            while lo < hi {
                let mid = lo + (hi - lo + 1) / 2;
                if inside(&map, mid) {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            duration = lo;
        }
    }
    (next.r#in, next.out) = map.shown_range(duration);
    next.speed = Some(speed);
    next.speed_from = Some(start);
    next.duration = Some(duration);
    Some(next)
}

fn locked(track: &Track) -> Plan {
    Plan {
        stopped: Some(Stop {
            why: Why::Locked,
            track: Some(track.id.clone()),
            held: None,
            item: None,
            until: None,
            short: 0,
        }),
        ..Plan::default()
    }
}

/// Puts `file` in clip `id` and, with `linked`, in the clips linked to it that play the same file.
pub fn replace_clip<'a>(
    seq: &Sequence,
    id: &str,
    file: &Asset,
    o: ReplaceOpts,
    assets: &dyn Fn(&str) -> Option<&'a Asset>,
) -> (Plan, Said) {
    let mut said = Said::default();
    let all: Vec<(&Track, &ClipItem)> = seq
        .tracks
        .iter()
        .flat_map(|t| {
            t.items.iter().filter_map(move |i| match i {
                Item::Clip(c) => Some((t, c)),
                _ => None,
            })
        })
        .collect();
    let named = |id: &str| all.iter().copied().find(|(_, c)| c.id == id);
    let Some(on) = named(id) else {
        return (Plan::default(), said);
    };
    // On the cut-out in front: the picture it was cut from is meant.
    let (track, c) = on.1.linked_to.as_deref().and_then(named).unwrap_or(on);
    let old = assets(&c.asset);
    if !fits_clip(track.kind, file, old) {
        said.unfit = true;
        return (Plan::default(), said);
    }
    if track.locked {
        return (locked(track), said);
    }
    let group = if o.linked {
        with_linked(seq, std::slice::from_ref(&c.id))
    } else {
        vec![]
    };
    let (going, stayed): (Vec<_>, Vec<_>) = all
        .iter()
        .copied()
        .filter(|(_, p)| {
            p.id != c.id && p.linked_to.is_none() && p.asset == c.asset && group.contains(&p.id)
        })
        .partition(|(t, _)| !t.locked && fits_clip(t.kind, file, old));
    said.stayed = stayed.iter().map(|(_, p)| p.id.clone()).collect();

    let still = file.kind == AssetKind::Image;
    let total = file.duration_frames;
    let need = if still { length(c) } else { c.out - c.r#in };
    let mut start = 0;
    if !still {
        // A linked sound that begins before the picture needs that much of the file before it.
        let before = going.iter().map(|(_, p)| c.r#in - p.r#in).max();
        let before = before.unwrap_or(0).max(0);
        let same = old.is_some_and(|a| {
            a.kind != AssetKind::Image && (a.duration_frames - total).abs() <= SAME_LENGTH
        });
        let moment = if same { c.r#in } else { 0 };
        let wanted = o.from.unwrap_or(moment.min((total - need).max(0)));
        start = wanted.max(before).min((total - 1).max(0));
    }
    said.from = start;
    let have = if still { need } else { need.min(total - start) };
    let mut by = 1.0;
    if have < need {
        let k = share(have, need);
        let slow = have > 0 && least(c.speed.as_ref()) * k >= SPEED_MIN;
        if have < 1 || o.short.is_none() || (o.short == Some(WhenShort::Slow) && !slow) {
            said.short = Some(Short { need, have, slow });
            return (Plan::default(), said);
        }
        if o.short == Some(WhenShort::Slow) {
            by = k;
        }
    }

    let mut plan = Plan::default();
    for (track, item) in std::iter::once((track, c)).chain(going) {
        let its = start + round((item.r#in - c.r#in) as f64 * by);
        // The file has nothing for it as far from the picture as it is.
        if !still && !(0..total).contains(&its) {
            said.stayed.push(item.id.clone());
            continue;
        }
        let Some(next) = shown(item, file, its, by) else {
            said.stayed.push(item.id.clone());
            continue;
        };
        // The cut-out in front was cut from the old picture. Gone first: it follows the clip's edits.
        for (on, copy) in all.iter().filter(|_| track.kind == TrackKind::Video) {
            if copy.linked_to.as_deref() != Some(item.id.as_str()) || copy.id == item.id {
                continue;
            }
            if on.locked {
                return (locked(on), said);
            }
            said.taken.push(Taken::Cutout);
            plan.ops
                .push(json!({ "op": "deleteItem", "sequence": seq.id, "item": copy.id }));
        }
        let mut expect = item.version;
        let mut patch = Map::new();
        patch.insert("asset".into(), json!(next.asset));
        patch.insert("in".into(), json!(next.r#in));
        patch.insert("out".into(), json!(next.out));
        if next.speed.is_some() {
            patch.insert("speed".into(), json!(next.speed));
            patch.insert("speedFrom".into(), json!(next.speed_from));
            patch.insert("duration".into(), json!(next.duration));
            if item.speed_cut.is_some() {
                patch.insert("speedCut".into(), Value::Null);
            }
        } else if item.speed.is_some() {
            // A still has no speed: off first, then the picture.
            plan.ops.push(json!({ "op": "setItem", "sequence": seq.id, "item": item.id, "patch": { "speed": null }, "expect": expect }));
            expect += 1;
        }
        patch.extend(keys_moved(item, &next));
        if item.mask.is_some() {
            said.taken.push(Taken::Mask);
            patch.insert("mask".into(), Value::Null);
        }
        if item.steady.is_some() {
            said.taken.push(Taken::Steady);
            patch.insert("steady".into(), Value::Null);
        }
        let was = serde_json::to_value(item).unwrap_or_default();
        if was["sound"]["clean"].as_f64().is_some_and(|v| v != 0.0) {
            said.taken.push(Taken::Noise);
            patch.insert("sound".into(), json!({ "clean": 0, "oneVoice": null }));
        }
        let shapes = was["shapes"].as_array().into_iter().flatten();
        said.paths |= shapes
            .flat_map(|s| ["x", "y", "w", "h", "rotation"].map(|n| s[n].get("keys").is_some()))
            .any(|keyed| keyed);
        plan.ops.push(json!({ "op": "setItem", "sequence": seq.id, "item": item.id, "patch": patch, "expect": expect }));
    }
    said.taken.sort();
    said.taken.dedup();
    (plan, said)
}
