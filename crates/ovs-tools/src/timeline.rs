//! The tools that work on tracks and on many items at once: how a tool finds the track an agent means, and the edits
//! planned with [`ovs_project::plan`] (ripple delete, gaps, moves, duplicate, detach sound). A plan is made here from the
//! sequence as it is now and goes to the core as one batch of ops: one edit, one undo.
mod cuts;

use std::collections::{HashMap, HashSet};

use base64::Engine;
use ovs_project::chapters::{ChapterProblem, chapters_of};
use ovs_project::plan::{self, MoveBy, Plan, Stop, Why, new_track_name};
use ovs_project::{CaptionLook, Item, Project, Sequence, State, TrackKind, parse_json};
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Map, Value, json};

use crate::session::{ToolSession, arg, arg_num, arg_str, enc, fail, frames, json_result};
use crate::{ClientError, Core, CoreError};

#[path = "captions.rs"]
mod captions;
/// Here and not in lib.rs: these plan as the tools below do.
#[path = "copy_settings.rs"]
mod copy_settings;
#[path = "place.rs"]
mod place;
#[path = "replace_clip.rs"]
mod replace_clip;
#[path = "words.rs"]
mod words;

/// How often an edit is planned again when somebody changed the timeline between reading and writing it.
const PLAN_TRIES: usize = 4;

/// The moments on a sheet of `get_frame` that names no `count`.
const SHEET_FRAMES: i64 = 9;

/// How many black gaps an answer names one by one.
const GAPS_TOLD: usize = 5;

/// What every answer about a locked track says to do about it.
const ASK_FIRST: &str = "The user locked it so that nothing on it changes: ask them before you unlock it \
     (set_track with locked: false).";

/// The words for a refusal because of a locked track, or `None` for any other (an item somebody holds names the item).
pub(crate) fn locked_track_text(e: &CoreError) -> Option<String> {
    if e.code != "Locked" || e.item.is_some() {
        return None;
    }
    // `op 0 (addItem): track Music (t3) is locked: unlock it …`
    let (head, _) = e.message.split_once(" is locked: unlock")?;
    let track = &head[head.find("track ")?..];
    Some(format!(
        "Locked: {track} is locked. {ASK_FIRST} Or use another track."
    ))
}

/// A track as the tools name it: its id, its tag (V1 is the backmost video track, A1 the first sound track, C1 the first
/// caption track) and its own name.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TrackRef {
    pub id: String,
    pub tag: String,
    pub name: String,
}

impl TrackRef {
    pub fn json(&self) -> Value {
        json!({ "id": self.id, "tag": self.tag, "name": self.name })
    }

    /// `Dialogue (A2)`, or the tag alone when that is the name.
    pub fn label(&self) -> String {
        if self.name == self.tag {
            self.tag.clone()
        } else {
            format!("{} ({})", self.name, self.tag)
        }
    }

    /// `{track: …}`, for the end of an edit's answer.
    pub fn extra(&self) -> Map<String, Value> {
        Map::from_iter([("track".to_string(), self.json())])
    }
}

pub(crate) fn track_tag(kind: &str, n: usize) -> String {
    let letter = match kind {
        "video" => 'V',
        "audio" => 'A',
        _ => 'C',
    };
    format!("{letter}{n}")
}

/// The tracks `(id, kind, name)`, in the file's order, with their tags. The same rule as the studio's `trackTag`.
fn tagged<'a>(tracks: impl Iterator<Item = (&'a str, &'a str, &'a str)>) -> Vec<TrackRef> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    tracks
        .map(|(id, kind, name)| {
            let n = seen.entry(kind).or_default();
            *n += 1;
            TrackRef {
                id: id.to_string(),
                tag: track_tag(kind, *n),
                name: name.to_string(),
            }
        })
        .collect()
}

pub(crate) fn tracks_of(seq: &Value) -> &[Value] {
    seq["tracks"].as_array().map_or(&[], Vec::as_slice)
}

fn str_at<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

pub(crate) fn track_refs(seq: &Value) -> Vec<TrackRef> {
    tagged(
        tracks_of(seq)
            .iter()
            .map(|t| (str_at(t, "id"), str_at(t, "kind"), str_at(t, "name"))),
    )
}

/// Puts each track's `tag` right after its id.
pub(crate) fn add_tags(seq: &mut Value) {
    let refs = track_refs(seq);
    let tracks = seq["tracks"].as_array_mut().into_iter().flatten();
    for (t, r) in tracks.zip(refs) {
        let Value::Object(old) = t.take() else {
            continue;
        };
        let mut new = Map::from_iter([
            ("id".to_string(), json!(r.id)),
            ("tag".into(), json!(r.tag)),
        ]);
        new.extend(old);
        *t = Value::Object(new);
    }
}

/// Puts `atSec` after the `at` of a marker or a comment.
pub(crate) fn at_sec(v: &mut Value, fps: f64) {
    if let Some(at) = v["at"].as_i64() {
        insert_after(v, "at", [("atSec", json!(sec(at, fps)))]);
    }
}

fn insert_after<const N: usize>(v: &mut Value, key: &str, new: [(&str, Value); N]) {
    let Value::Object(old) = v.take() else {
        return;
    };
    let mut out = Map::new();
    let mut new = Some(new);
    for (k, x) in old {
        let here = k == key;
        out.insert(k, x);
        if here && let Some(new) = new.take() {
            out.extend(new.map(|(k, x)| (k.to_string(), x)));
        }
    }
    *v = Value::Object(out);
}

/// What a sequence says in frames, in seconds too, as every tool but `apply_ops` takes them: `startSec` and `endSec` of
/// every item, `atSec` of markers and comments, and `fps` for the rest (keys, words).
pub(crate) fn add_seconds(seq: &mut Value, fps: f64) {
    let whole = fps.fract() == 0.0;
    let rate = if whole { json!(fps as i64) } else { json!(fps) };
    insert_after(seq, "name", [("fps", rate)]);
    let tracks = seq["tracks"].as_array_mut().into_iter().flatten();
    for item in tracks.flat_map(|t| t["items"].as_array_mut().into_iter().flatten()) {
        // The project's own rule: a clip's length depends on its speed.
        if let Ok(it) = parse_json::<Item>(item.clone()) {
            let (start, end) = (sec(it.start(), fps), sec(it.end(), fps));
            insert_after(
                item,
                "start",
                [("startSec", json!(start)), ("endSec", json!(end))],
            );
        }
    }
    for list in ["markers", "comments"] {
        let list = seq[list].as_array_mut().into_iter().flatten();
        list.for_each(|m| at_sec(m, fps));
    }
}

/// The chapter markers of a whole sequence as the text for a YouTube description, and why YouTube would show none of
/// them; `None` when it has no chapters.
pub(crate) fn chapters_told(seq: &Value, fps: f64) -> Option<Value> {
    let seq: Sequence = parse_json(seq.clone()).ok()?;
    let tracks = seq.tracks.iter().filter(|t| !t.muted);
    let end = tracks.flat_map(|t| &t.items).map(Item::end).max()?;
    let found = chapters_of(&seq.markers, fps, 0, end)?;
    let mut out = json!({ "text": found.text });
    if let Some(p) = found.problem {
        out["problem"] = json!(match p {
            ChapterProblem::Few => "YouTube needs three chapters or more.".to_string(),
            ChapterProblem::First => "YouTube needs a chapter at 00:00.".into(),
            ChapterProblem::Name { at } => format!("The chapter at {at} needs a name."),
            ChapterProblem::Short { at } =>
                format!("The chapter at {at} is under 10 seconds, too short for YouTube."),
        });
    }
    Some(out)
}

/// The track `want` names: its id, else its tag, else its name when no other track has it (tags and names in any
/// case). `Err`: a refusal that lists the tracks, so an agent that guessed wrong can pick a real one.
pub(crate) fn find_track(seq: &Value, want: &str) -> Result<TrackRef, String> {
    let refs = track_refs(seq);
    let by_name = || {
        let mut named = refs.iter().filter(|t| t.name.eq_ignore_ascii_case(want));
        named.next().filter(|_| named.next().is_none())
    };
    let found = refs
        .iter()
        .find(|t| t.id == want)
        .or_else(|| refs.iter().find(|t| t.tag.eq_ignore_ascii_case(want)))
        .or_else(by_name);
    found.cloned().ok_or_else(|| {
        let list: Vec<String> = refs
            .iter()
            .zip(tracks_of(seq))
            .map(|(r, t)| {
                let locked = if t["locked"] == true { ", locked" } else { "" };
                format!(
                    "{} {} ({}{locked}, id {})",
                    r.tag,
                    r.name,
                    str_at(t, "kind"),
                    r.id
                )
            })
            .collect();
        format!(
            "NotFound: track {want} not found in sequence {}. Its tracks: {}. add_track makes a new one.",
            str_at(seq, "id"),
            list.join(", ")
        )
    })
}

/// An item's frames `[start, end)`.
fn span(it: &Value) -> (i64, i64) {
    let int = |k: &str| it[k].as_i64().unwrap_or(0);
    let len = it["duration"].as_i64().unwrap_or(int("out") - int("in"));
    (int("start"), int("start") + len)
}

/// The first item of `track` with something in `[lo, hi)`.
fn busy(track: &Value, lo: i64, hi: i64) -> Option<&Value> {
    track["items"].as_array()?.iter().find(|it| {
        let (start, end) = span(it);
        start < hi && end > lo
    })
}

/// Whether a tool may choose this track by itself: not a locked one, nor a hidden one, where nothing shows.
fn open(track: &Value) -> bool {
    track["locked"] != true && track["muted"] != true
}

/// Where a blur over frames `[lo, hi)` goes when no track is given (spec 2026-12-12-hide-track-blur-area): the first
/// video track above every video track with something in that time that is itself free there, not locked and not
/// hidden; `None` when there is none (a new one goes in front of every picture, [`new_track`]).
pub(crate) fn blur_track(seq: &Value, lo: i64, hi: i64) -> Option<TrackRef> {
    let tracks = tracks_of(seq);
    let video = |t: &Value| t["kind"] == "video";
    let from = tracks
        .iter()
        .rposition(|t| video(t) && busy(t, lo, hi).is_some())
        .map_or(0, |i| i + 1);
    let free = |t: &Value| video(t) && open(t) && busy(t, lo, hi).is_none();
    let i = from + tracks[from..].iter().position(free)?;
    track_refs(seq).into_iter().nth(i)
}

/// Where a caption over frames `[lo, hi)` goes when no track is given: the first caption track that is free there, not
/// locked and not hidden; `None` when there is no caption track to use at all (a new one is made). When there are, and
/// each has a caption at that time, a refusal: a new track for every clash would bury the timeline in caption tracks.
pub(crate) fn caption_track(
    seq: &Value,
    lo: i64,
    hi: i64,
    fps: f64,
) -> Result<Option<TrackRef>, String> {
    let mut clash = None;
    for (t, r) in tracks_of(seq).iter().zip(track_refs(seq)) {
        if t["kind"] != "caption" || !open(t) {
            continue;
        }
        match busy(t, lo, hi) {
            None => return Ok(Some(r)),
            Some(it) => {
                clash.get_or_insert((it, r));
            }
        }
    }
    let Some((it, r)) = clash else {
        return Ok(None);
    };
    let (start, end) = span(it);
    Err(format!(
        "Overlap: {} already has the caption {} (\"{}\") from {} to {} s. Change, trim or delete that one, or pick a \
         time after it. Only to show both at once, give track: another caption track (add_track).",
        r.label(),
        str_at(it, "id"),
        str_at(it, "text"),
        sec(start, fps),
        sec(end, fps),
    ))
}

/// A new track: `(the ops that make it, the track)`. A video track goes right after the last video track in the file, so it is
/// in front of every picture and does not cover the captions (as the planned edits put theirs); the others to the end.
/// `size`: the timeline's picture (`size_of`).
pub(crate) fn new_track(
    seq: &Value,
    kind: &str,
    name: Option<&str>,
    size: (i64, i64),
) -> (Vec<Value>, TrackRef) {
    let n = 1 + tracks_of(seq).iter().filter(|t| t["kind"] == kind).count();
    let parsed = serde_json::from_value(json!(kind)).unwrap_or(ovs_project::TrackKind::Video);
    let track = TrackRef {
        id: ovs_project::new_id("t"),
        tag: track_tag(kind, n),
        name: name.map_or_else(|| new_track_name(parsed, n), str::to_string),
    };
    let mut ops = vec![
        json!({ "op": "addTrack", "sequence": seq["id"], "kind": kind, "name": track.name, "id": track.id }),
    ];
    if kind == "caption" {
        // As the studio's: a look, so its lines are drawn alike in the preview and the export.
        ops[0]["patch"] = json!({ "look": CaptionLook::fresh(size.0, size.1) });
    }
    if kind == "video" {
        let tracks = tracks_of(seq);
        let last = tracks.iter().rposition(|t| t["kind"] == kind);
        let at = last.map_or(0, |i| i + 1);
        if at < tracks.len() {
            ops.push(
                json!({ "op": "moveTrack", "sequence": seq["id"], "track": track.id, "index": at }),
            );
        }
    }
    (ops, track)
}

/// The picture of timeline `seq`, in pixels: its own size, else the project's.
pub(crate) fn size_of(project: &Value, seq: &Value) -> (i64, i64) {
    let of = if seq["size"].is_object() {
        &seq["size"]
    } else {
        project
    };
    let side = |k: &str| of[k].as_i64().unwrap_or_default();
    (side("width"), side("height"))
}

/// Frames as seconds, to the thousandth (enough to come back to the same frame).
pub(crate) fn sec(f: i64, fps: f64) -> f64 {
    (f as f64 / fps * 1000.0).round() / 1000.0
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// The sequence an edit is planned on, as the core has it now.
struct View {
    raw: Value,
    seq: Sequence,
    fps: f64,
    /// The project's picture.
    size: (i64, i64),
    assets: Value,
    tracks: Vec<TrackRef>,
}

impl View {
    /// The project as a plan needs it to try its ops: with this sequence, and an empty one for each that lies in it (their
    /// own content plays no part in an edit of this one).
    fn state(&self, project: &Project) -> State {
        let nested = self.items().filter_map(|(_, it)| match it {
            Item::Sequence(s) => Some(Sequence {
                id: s.sequence.clone(),
                tracks: Vec::new(),
                ..self.seq.clone()
            }),
            _ => None,
        });
        let all = nested.chain([self.seq.clone()]).collect();
        State::new(project.clone(), all)
    }

    fn track(&self, id: &str) -> Option<&TrackRef> {
        self.tracks.iter().find(|t| t.id == id)
    }

    /// `(track, item)` of every item, in the sequence's order.
    fn items(&self) -> impl Iterator<Item = (usize, &Item)> {
        let tracks = self.seq.tracks.iter().enumerate();
        tracks.flat_map(|(i, t)| t.items.iter().map(move |it| (i, it)))
    }

    /// `ids` on unlocked tracks, and those on locked ones as `s1 on Dialogue (A2)`.
    fn unlocked(&self, ids: &[String]) -> (Vec<String>, Vec<String>) {
        let on: HashMap<&str, usize> = self.items().map(|(i, it)| (it.id(), i)).collect();
        let (mut free, mut locked) = (Vec::new(), Vec::new());
        for id in ids {
            match on.get(id.as_str()) {
                Some(&i) if self.seq.tracks[i].locked => {
                    locked.push(format!("{id} on {}", self.tracks[i].label()));
                }
                _ => free.push(id.clone()),
            }
        }
        (free, locked)
    }

    /// The locked tracks with something that starts at `from` or later: a ripple leaves them where they are. Not those
    /// that do not follow cuts anyway.
    fn left_behind(&self, from: i64) -> Option<String> {
        let tracks = self.seq.tracks.iter().zip(&self.tracks);
        let behind: Vec<String> = tracks
            .filter(|(t, _)| t.locked && t.ripple && t.items.iter().any(|it| it.start() >= from))
            .map(|(_, r)| r.label())
            .collect();
        (!behind.is_empty()).then(|| {
            format!(
                "Nothing moved on what the user locked ({}), so it no longer lines up with the rest: tell them.",
                behind.join(", ")
            )
        })
    }

    /// The kind of track the named items are on; `None` when they are on tracks of several kinds.
    fn kind_of(&self, ids: &[String]) -> Option<TrackKind> {
        let on = self
            .items()
            .filter(|(_, it)| ids.iter().any(|id| id == it.id()));
        let mut kinds = on.map(|(row, _)| self.seq.tracks[row].kind);
        let first = kinds.next()?;
        kinds.all(|k| k == first).then_some(first)
    }

    /// What a move of `ids` by `by` did less than asked, and what it did otherwise: the rules of [`plan::move_items`] in
    /// words. Everything stops together at 0 s and at the first and last track; what would land on something goes on to
    /// another track.
    fn short_of(&self, ids: &[String], by: MoveBy, ended: &[Ended]) -> (Vec<String>, Vec<String>) {
        let (mut stopped, mut note) = (Vec::new(), Vec::new());
        let about = || {
            self.items()
                .filter(|(_, it)| ids.iter().any(|id| id == it.id()))
        };
        if let Some((row, first)) = about().min_by_key(|(_, it)| it.start())
            && by.delta < -first.start()
        {
            stopped.push(format!(
                "Moved by {} s, not {}: {} on {} is then at 0 s.",
                sec(-first.start(), self.fps),
                sec(by.delta, self.fps),
                first.id(),
                self.tracks[row].label()
            ));
        }
        for kind in [TrackKind::Video, TrackKind::Audio, TrackKind::Caption] {
            let rows: Vec<usize> = (0..self.seq.tracks.len())
                .filter(|&i| self.seq.tracks[i].kind == kind)
                .collect();
            let place = |row: usize| rows.iter().position(|&r| r == row);
            let mine: Vec<usize> = about().filter_map(|(row, _)| place(row)).collect();
            let (Some(&low), Some(&high)) = (mine.iter().min(), mine.iter().max()) else {
                continue;
            };
            let want = if by.kind.is_none_or(|k| k == kind) {
                by.track_delta
            } else {
                0
            };
            let went = want.clamp(-(low as i64), (rows.len() - 1 - high) as i64);
            if went != want {
                let (end, which) = if want < 0 {
                    (rows[0], "first")
                } else {
                    (rows[rows.len() - 1], "last")
                };
                stopped.push(format!(
                    "Moved by {went} {}, not {want}: {} is the {which}.",
                    if went.abs() == 1 { "track" } else { "tracks" },
                    self.tracks[end].label()
                ));
            }
            let mut taken: Vec<String> = Vec::new();
            let mut now: Vec<String> = Vec::new();
            for e in ended {
                let Some(asked) = place(e.row) else { continue };
                let asked = &self.tracks[rows[(asked as i64 + went) as usize]];
                if asked.id != e.track.id {
                    if !taken.contains(&asked.label()) {
                        taken.push(asked.label());
                    }
                    now.push(format!("{} is on {}", e.item, e.track.label()));
                }
            }
            if !now.is_empty() {
                note.push(format!(
                    "No room for all of them on {} then, so the {} went on together: {}.",
                    taken.join(", "),
                    match kind {
                        TrackKind::Video => "pictures",
                        TrackKind::Audio => "sounds",
                        TrackKind::Caption => "captions",
                    },
                    now.join(", ")
                ));
            }
        }
        (stopped, note)
    }

    /// What a ripple did not do: a gap it could not close, and partners that had no room to go along.
    fn ripple_stopped(&self, plan: &Plan) -> Vec<String> {
        let held = plan.stopped.iter().filter(|s| s.why == Why::Collision);
        let mut out: Vec<String> = held.map(|s| self.held_open(s)).collect();
        let on: HashMap<&str, usize> = self.items().map(|(i, it)| (it.id(), i)).collect();
        let drifted: Vec<String> = plan
            .drifted
            .iter()
            .filter_map(|id| {
                Some(format!(
                    "{id} on {}",
                    self.tracks[*on.get(id.as_str())?].label()
                ))
            })
            .collect();
        if !drifted.is_empty() {
            out.push(format!(
                "No room to go along with what belongs to it, so out of step with it now: {}. Make room there and move \
                 it, or tell the user.",
                drifted.join(", ")
            ));
        }
        out
    }

    /// Why a gap could not close all the way: everything in the way, and what belongs to the edited items apart.
    fn held_open(&self, s: &Stop) -> String {
        let until = |track: &str, item: &str, until: i64| {
            let track = self.track(track);
            format!(
                "{item} on {} runs on until {} s",
                track.map_or_else(String::new, TrackRef::label),
                sec(until, self.fps)
            )
        };
        let mut out = format!("{} s of a gap stayed open: ", sec(s.short, self.fps));
        let Some(held) = &s.held else {
            // An item of the edit itself, or on its track.
            let track = s.track.as_deref().unwrap_or_default();
            let item = s.item.as_deref().unwrap_or("an item");
            out += &match s.until {
                Some(end) => until(track, item, end),
                None => format!(
                    "{item} on {}, which moves with what follows, is at the start of the video already",
                    self.labels(&[track.to_string()])
                ),
            };
            return out + ". Trim or move it, then close_gap.";
        };
        let by = |tracks: &[String]| -> Vec<String> {
            let of = held.by.iter().filter(|h| tracks.contains(&h.track));
            of.map(|h| until(&h.track, &h.item, h.until)).collect()
        };
        let (free, linked) = (by(&held.tracks), by(&held.linked));
        let all: Vec<&str> = free.iter().chain(&linked).map(String::as_str).collect();
        out += &all.join(", ");
        out += ", and what follows on these tracks cannot overlap that.";
        if !linked.is_empty() {
            out += &format!(
                " Linked to what you cut, so cut the same out of it: {}.",
                linked.join(", ")
            );
        }
        if !free.is_empty() {
            out += &format!(
                " Trim or move what should make way; where a track should run on over cuts, as music does, set_track \
                 ripple: false ({}).",
                self.labels(&held.tracks)
            );
        }
        out + " Then close_gap."
    }

    fn labels(&self, tracks: &[String]) -> String {
        let of = tracks.iter().filter_map(|t| self.track(t));
        of.map(TrackRef::label).collect::<Vec<_>>().join(", ")
    }

    /// `{shortened, removed}`: the captions a ripple cut time out of, by id; none when it did not. `named`: what the edit
    /// itself deletes.
    fn captions_cut(&self, plan: &Plan, named: &[String]) -> Option<Value> {
        let ids = |op: &str| -> Vec<&str> {
            let of = plan.ops.iter().filter(|o| o["op"] == op);
            of.map(|o| str_at(o, "item"))
                .filter(|id| !named.iter().any(|n| n == id))
                .collect()
        };
        let mut out = Map::new();
        for (key, ids) in [
            ("shortened", ids("trimItem")),
            ("removed", ids("deleteItem")),
        ] {
            if !ids.is_empty() {
                out.insert(key.into(), json!(ids));
            }
        }
        (!out.is_empty()).then_some(Value::Object(out))
    }

    /// The tracks as they are after `ops` (which may add and place some).
    fn tracks_after(&self, ops: &[Value]) -> Vec<TrackRef> {
        let mut list: Vec<(&str, &str, &str)> = self
            .seq
            .tracks
            .iter()
            .map(|t| (t.id.as_str(), t.kind.as_str(), t.name.as_str()))
            .collect();
        for op in ops {
            match str_at(op, "op") {
                "addTrack" => list.push((str_at(op, "id"), str_at(op, "kind"), str_at(op, "name"))),
                "moveTrack" => {
                    let to = op["index"].as_u64().unwrap_or(0) as usize;
                    if let Some(i) = list.iter().position(|t| t.0 == str_at(op, "track")) {
                        let t = list.remove(i);
                        list.insert(to.min(list.len()), t);
                    }
                }
                _ => {}
            }
        }
        tagged(list.into_iter())
    }
}

/// Where a moved item ended up. `row`: the index of the track it came from.
struct Ended<'a> {
    item: &'a str,
    row: usize,
    start: i64,
    track: &'a TrackRef,
}

/// An edit that was planned and made.
struct Done {
    view: View,
    plan: Plan,
    /// The core's answer; null when there was nothing to do.
    answer: Value,
}

impl Done {
    /// `{rev, entryId}`, the start of an answer.
    fn head(&self) -> Map<String, Value> {
        let keys = ["rev", "entryId"].into_iter();
        keys.filter_map(|k| Some((k.to_string(), self.answer.get(k)?.clone())))
            .collect()
    }

    fn ops(&self, op: &str) -> usize {
        self.plan.ops.iter().filter(|o| o["op"] == op).count()
    }

    /// `{moved: {items, markers, comments}}`: how much a ripple took along.
    fn moved(&self) -> Value {
        let items: HashSet<&str> = self
            .plan
            .ops
            .iter()
            .filter(|o| o["op"] == "moveItem")
            .map(|o| str_at(o, "item"))
            .collect();
        json!({ "items": items.len(), "markers": self.ops("setMarker"), "comments": self.ops("setComment") })
    }

    /// The new items by id: `(track label, startSec)`.
    fn placed(&self) -> HashMap<&str, (String, f64)> {
        let tracks = self.view.tracks_after(&self.plan.ops);
        let label = |id: &str| {
            let t = tracks.iter().find(|t| t.id == id);
            t.map_or_else(|| id.to_string(), TrackRef::label)
        };
        let added = self.plan.ops.iter().filter(|o| o["op"] == "addItem");
        added
            .map(|o| {
                let at = sec(o["item"]["start"].as_i64().unwrap_or(0), self.view.fps);
                (str_at(&o["item"], "id"), (label(str_at(o, "track")), at))
            })
            .collect()
    }

    /// The ids of what it made: the items first, then new tracks.
    fn created(&self) -> Vec<Value> {
        let tracks = self.plan.ops.iter().filter(|o| o["op"] == "addTrack");
        let items = self.plan.created.iter().map(|id| json!(id));
        items.chain(tracks.map(|o| o["id"].clone())).collect()
    }
}

/// `{key: "sentence sentence"}`, when there are any.
fn say(out: &mut Map<String, Value>, key: &str, said: Vec<String>) {
    if !said.is_empty() {
        out.insert(key.into(), json!(said.join(" ")));
    }
}

pub(crate) fn ids_of(a: &Map<String, Value>, k: &str) -> Vec<String> {
    let list = a.get(k).and_then(Value::as_array).into_iter().flatten();
    list.filter_map(Value::as_str).map(str::to_string).collect()
}

/// `linked` (default true): also the clips linked to the ones given.
fn with_partners(a: &Map<String, Value>, seq: &Sequence, ids: &[String]) -> Vec<String> {
    if a.get("linked") == Some(&Value::Bool(false)) {
        plan::with_copies(seq, ids)
    } else {
        plan::with_linked(seq, ids)
    }
}

type Tool<T> = Result<Result<T, CallToolResult>, ClientError>;

impl ToolSession {
    /// The sequence as the core has it.
    pub(crate) async fn sequence<C: Core>(&self, c: &C, seq: &str) -> Result<Value, ClientError> {
        c.request("GET", &format!("/api/sequence/{}", enc(seq)), None)
            .await
    }

    /// `get_frame` of several moments: the ones named (`atSecs`), or `count` evenly over a part of the sequence, its first
    /// and last frame among them. One picture, and the times in words for a reader who cannot make them out on it.
    pub(crate) async fn frame_sheet<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
        seq: &str,
        fps: f64,
    ) -> Result<CallToolResult, ClientError> {
        if a.contains_key("picked") {
            return Ok(fail("Invalid: picked goes with atSec, one moment."));
        }
        let part = ["startSec", "endSec", "count"]
            .iter()
            .any(|k| a.contains_key(*k));
        let at: Vec<i64> = match a.get("atSecs").and_then(Value::as_array) {
            Some(_) if part => {
                return Ok(fail(
                    "Invalid: give atSecs, or startSec, endSec and count, not both.",
                ));
            }
            Some(list) => list
                .iter()
                .filter_map(Value::as_f64)
                .map(|s| frames(s, fps))
                .collect(),
            None if part => {
                let from = frames(arg_num(a, "startSec").unwrap_or(0.0), fps);
                let end = match arg_num(a, "endSec") {
                    Some(s) => frames(s, fps),
                    None => {
                        let s: Sequence = parse_json(self.sequence(c, seq).await?)
                            .map_err(|e| ClientError::Other(e.to_string()))?;
                        let items = s.tracks.iter().flat_map(|t| &t.items);
                        items.map(ovs_project::Item::end).max().unwrap_or(0)
                    }
                };
                let last = end - 1;
                if last < from {
                    return Ok(fail(format!(
                        "Invalid: nothing between {} and {} s.",
                        sec(from, fps),
                        sec(end, fps)
                    )));
                }
                let n = arg_num(a, "count").map_or(SHEET_FRAMES, |n| n as i64);
                let mut at: Vec<i64> = (0..n)
                    .map(|i| from + ((last - from) * i + (n - 1) / 2) / (n - 1).max(1))
                    .collect();
                at.dedup();
                at
            }
            None => {
                return Ok(fail(
                    "Invalid: give atSec (one moment), atSecs (several), or startSec, endSec and count (a part).",
                ));
            }
        };
        let list: Vec<String> = at.iter().map(i64::to_string).collect();
        let path = format!(
            "/api/frame/sheet?sequence={}&at={}",
            enc(seq),
            list.join(",")
        );
        let jpg = c.bytes(&path).await?;
        let times: Vec<f64> = at.iter().map(|&f| sec(f, fps)).collect();
        Ok(CallToolResult::success(vec![
            ContentBlock::image(
                base64::engine::general_purpose::STANDARD.encode(jpg),
                "image/jpeg",
            ),
            ContentBlock::text(
                json!({ "atSecs": times, "order": "left to right, then down" }).to_string(),
            ),
        ]))
    }

    /// Where the finished video would be black because no clip or scene lies there, within `part` seconds: a note for
    /// the end of an answer, or `None` when there is nothing to say (or the sequence could not be read: a note never
    /// makes a call fail). `seq`: a timeline's id, else the open one.
    pub(crate) async fn black_gaps<C: Core>(
        &self,
        c: &C,
        seq: Option<String>,
        part: (f64, f64),
    ) -> Option<Value> {
        let (fps, main) = self.fps_info(c).await.ok()?;
        let seq = self.sequence(c, &seq.unwrap_or(main)).await.ok()?;
        let seq: Sequence = parse_json(seq).ok()?;
        let found: Vec<(f64, f64)> = ovs_project::black_gaps(&seq)
            .into_iter()
            .map(|(s, e)| (sec(s, fps).max(part.0), sec(e, fps).min(part.1)))
            .filter(|(s, e)| e > s)
            .collect();
        if found.is_empty() {
            return None;
        }
        let first = found.iter().take(GAPS_TOLD);
        let first: Vec<Value> = first
            .map(|(s, e)| json!({ "startSec": s, "endSec": e }))
            .collect();
        let mut out = json!({ "gaps": first });
        if found.len() > GAPS_TOLD {
            out["more"] = json!(found.len() - GAPS_TOLD);
        }
        out["note"] = json!(
            "No clip or scene lies there, so the video is black. If it is not meant: close_gap, or a longer clip."
        );
        Some(out)
    }

    /// The track `arg` names in `seq` ([`find_track`]).
    pub(crate) async fn track_of<C: Core>(&self, c: &C, seq: &str, arg: &Value) -> Tool<TrackRef> {
        let sq = self.sequence(c, seq).await?;
        Ok(find_track(&sq, arg.as_str().unwrap_or_default()).map_err(fail))
    }

    /// The sequence a call is about: its `sequence`, else the main one.
    pub(crate) async fn sequence_arg<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<String, ClientError> {
        match arg_str(a, "sequence").filter(|s| !s.is_empty()) {
            Some(s) => Ok(s),
            None => Ok(self.fps_info(c).await?.1),
        }
    }

    async fn view<C: Core>(&self, c: &C, a: &Map<String, Value>) -> Result<View, ClientError> {
        let mut p = self.project(c).await?;
        let id = arg_str(a, "sequence").filter(|s| !s.is_empty());
        let id = id.unwrap_or_else(|| str_at(&p, "mainSequence").to_string());
        let raw = self.sequence(c, &id).await?;
        let seq = parse_json::<Sequence>(raw.clone())
            .map_err(|e| ClientError::Other(format!("the sequence cannot be read: {e:?}")))?;
        Ok(View {
            tracks: track_refs(&raw),
            fps: p["fps"].as_f64().unwrap_or(30.0),
            size: size_of(&p, &raw),
            assets: p["assets"].take(),
            raw,
            seq,
        })
    }

    /// Plans an edit on the sequence as it is now, and makes it. `make` gives the plan and the items it is about (those
    /// named, and what comes along with them); an edit is refused when the user changed one of these after this session
    /// last saw it. What only moves out of the way may have changed: the plan takes it as it is, and this session goes
    /// on not having seen that change, so its next edit of that item is refused as stale. Planned again when the timeline
    /// changes on the way.
    async fn planned<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
        named: &[String],
        make: impl Fn(&View) -> Result<(Plan, Vec<String>), String>,
    ) -> Tool<Done> {
        let seen = self.seen();
        let mut tries = 0;
        loop {
            let view = self.view(c, a).await?;
            let versions: HashMap<&str, i64> = view
                .items()
                .map(|(_, it)| (it.id(), it.version()))
                .collect();
            let changed = |id: &str| {
                let (then, now) = (seen.get(id).and_then(Value::as_i64), versions.get(id));
                then.is_some_and(|then| now.is_some_and(|&now| now != then))
            };
            let missing: Vec<&str> = named
                .iter()
                .map(String::as_str)
                .filter(|id| !versions.contains_key(id))
                .collect();
            if !missing.is_empty() {
                return Ok(Err(fail(format!(
                    "NotFound: no item {} in sequence {}; get_timeline lists the items.",
                    missing.join(", "),
                    view.seq.id
                ))));
            }
            let (plan, about) = match make(&view) {
                Ok(p) => p,
                Err(e) => return Ok(Err(fail(e))),
            };
            let stale: Vec<String> = about.into_iter().filter(|id| changed(id)).collect();
            if !stale.is_empty() {
                self.forget_items(&stale);
                return Ok(Err(fail(format!(
                    "The user changed {} since you last looked; call get_timeline and try again.",
                    stale.join(", ")
                ))));
            }
            if plan.ops.is_empty() {
                let answer = Value::Null;
                return Ok(Ok(Done { view, plan, answer }));
            }
            tries += 1;
            match self.post_ops(c, a, plan.ops.clone()).await {
                Ok(Ok(answer)) => {
                    let unseen = seen.iter().filter(|(id, _)| changed(id));
                    self.note_versions(unseen.map(|(id, v)| (id.clone(), v.clone())));
                    return Ok(Ok(Done { view, plan, answer }));
                }
                Ok(Err(e)) => return Ok(Err(e)),
                Err(ClientError::Core(e))
                    if tries < PLAN_TRIES
                        && matches!(e.code.as_str(), "StaleVersion" | "Overlap" | "NotFound") => {}
                Err(e) => return Err(e),
            }
        }
    }

    pub(crate) async fn ripple_delete<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let items = ids_of(a, "items");
        let made = self.planned(c, a, &items, |v| {
            let all = with_partners(a, &v.seq, &items);
            let (free, locked) = v.unlocked(&all);
            if free.is_empty() {
                return Err(format!(
                    "Locked: nothing was deleted: {}. {ASK_FIRST}",
                    locked.join(", ")
                ));
            }
            Ok((plan::ripple_delete(&v.seq, &free), free))
        });
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        let v = &done.view;
        let (free, locked) = v.unlocked(&with_partners(a, &v.seq, &items));
        let gone: Vec<&str> = done
            .plan
            .ops
            .iter()
            .filter(|o| o["op"] == "deleteItem")
            .map(|o| str_at(o, "item"))
            .filter(|id| free.iter().any(|f| f == id))
            .collect();
        let mut out = done.head();
        out.insert("deleted".into(), json!(gone));
        out.insert("closedSec".into(), json!(sec(-done.plan.shifted, v.fps)));
        out.insert("moved".into(), done.moved());
        if let Some(cut) = v.captions_cut(&done.plan, &free) {
            out.insert("captions".into(), cut);
        }
        let mut stopped = Vec::new();
        if !locked.is_empty() {
            stopped.push(format!("Not deleted: {}. {ASK_FIRST}", locked.join(", ")));
        }
        stopped.extend(v.ripple_stopped(&done.plan));
        say(&mut out, "stopped", stopped);
        let first = v
            .items()
            .filter(|(_, it)| gone.contains(&it.id()))
            .map(|(_, it)| it.start())
            .min();
        let behind = first
            .filter(|_| done.plan.shifted != 0)
            .and_then(|f| v.left_behind(f));
        say(&mut out, "note", behind.into_iter().collect());
        Ok(json_result(&Value::Object(out)))
    }

    pub(crate) async fn close_gap<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let want = arg_str(a, "track").unwrap_or_default();
        let frame = |v: &View| frames(arg_num(a, "atSec").unwrap_or(0.0), v.fps);
        let made = self.planned(c, a, &[], |v| {
            let r = find_track(&v.raw, &want)?;
            let at = frame(v);
            let plan = plan::close_gap(&v.seq, &r.id, at);
            if !plan.ops.is_empty() {
                return Ok((plan, vec![]));
            }
            let s = |f: i64| sec(f, v.fps);
            Err(match &plan.stopped {
                Some(Stop {
                    why: Why::Locked, ..
                }) => {
                    format!(
                        "Locked: nothing moved: {} is locked. {ASK_FIRST}",
                        r.label()
                    )
                }
                Some(stop) => format!("Overlap: Nothing moved. {}", v.held_open(stop)),
                None => {
                    let track = v.seq.tracks.iter().find(|t| t.id == r.id);
                    let mut items = track.into_iter().flat_map(|t| &t.items);
                    match items.find(|it| it.end() > at) {
                        Some(it) => format!(
                            "Invalid: no gap at {} s on {}: {} is there from {} to {} s.",
                            s(at),
                            r.label(),
                            it.id(),
                            s(it.start()),
                            s(it.end())
                        ),
                        None => format!("Invalid: Nothing follows {} s on {}.", s(at), r.label()),
                    }
                }
            })
        });
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        let v = &done.view;
        let mut out = done.head();
        out.insert("closedSec".into(), json!(sec(-done.plan.shifted, v.fps)));
        out.insert("moved".into(), done.moved());
        if let Ok(r) = find_track(&v.raw, &want) {
            out.insert("track".into(), r.json());
        }
        if let Some(cut) = v.captions_cut(&done.plan, &[]) {
            out.insert("captions".into(), cut);
        }
        say(&mut out, "stopped", v.ripple_stopped(&done.plan));
        let behind = v.left_behind(frame(v));
        say(&mut out, "note", behind.into_iter().collect());
        Ok(json_result(&Value::Object(out)))
    }

    pub(crate) async fn move_items<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let items = ids_of(a, "items");
        let by = |v: &View| MoveBy {
            delta: frames(arg_num(a, "bySec").unwrap_or(0.0), v.fps),
            track_delta: arg_num(a, "byTracks").unwrap_or(0.0) as i64,
            kind: v.kind_of(&items),
            keep_tracks: false,
        };
        let made = self.planned(c, a, &items, |v| {
            let (free, locked) = v.unlocked(&with_partners(a, &v.seq, &items));
            if free.is_empty() {
                return Err(format!(
                    "Locked: nothing moved: {}. {ASK_FIRST}",
                    locked.join(", ")
                ));
            }
            let by = by(v);
            if by.delta == 0 && by.track_delta == 0 {
                return Err(
                    "Invalid: bySec is less than a frame and byTracks is 0: nothing to move."
                        .to_string(),
                );
            }
            let mut new_id = ovs_project::new_id;
            let plan = plan::move_items(&v.seq, &free, by, &mut new_id);
            if plan.ops.is_empty() {
                let (stopped, _) = v.short_of(&free, by, &[]);
                return Err(format!("Invalid: Nothing moved. {}", stopped.join(" ")));
            }
            Ok((plan, free))
        });
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        let v = &done.view;
        let (free, locked) = v.unlocked(&with_partners(a, &v.seq, &items));
        // Where each one ended up: the last of its moves (one may step aside on the way), and the last track named.
        let after = v.tracks_after(&done.plan.ops);
        let mut last: HashMap<&str, (i64, Option<&str>)> = HashMap::new();
        for o in done.plan.ops.iter().filter(|o| o["op"] == "moveItem") {
            let l = last.entry(str_at(o, "item")).or_default();
            *l = (
                o["start"].as_i64().unwrap_or(0),
                o["track"].as_str().or(l.1),
            );
        }
        let ended: Vec<Ended> = v
            .items()
            .filter_map(|(row, it)| {
                let &(start, track) = last.get(it.id())?;
                let id = track.unwrap_or(&v.seq.tracks[row].id);
                Some(Ended {
                    item: it.id(),
                    row,
                    start,
                    track: after.iter().find(|t| t.id == id)?,
                })
            })
            .collect();
        let moved: Vec<Value> = ended
            .iter()
            .map(|e| {
                json!({ "item": e.item, "track": e.track.label(), "startSec": sec(e.start, v.fps) })
            })
            .collect();
        let mut out = done.head();
        out.insert("items".into(), json!(moved));
        let created = done.created();
        if !created.is_empty() {
            out.insert("created".into(), json!(created));
        }
        let (short, note) = v.short_of(&free, by(v), &ended);
        let mut stopped = Vec::new();
        if !locked.is_empty() {
            stopped.push(format!("Not moved: {}. {ASK_FIRST}", locked.join(", ")));
        }
        stopped.extend(short);
        say(&mut out, "stopped", stopped);
        say(&mut out, "note", note);
        Ok(json_result(&Value::Object(out)))
    }

    pub(crate) async fn insert_gap<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let given = a.contains_key("tracks").then(|| ids_of(a, "tracks"));
        let frame = |v: &View, k: &str| frames(arg_num(a, k).unwrap_or(0.0), v.fps);
        // The named tracks, the unlocked ones first; `None`: every track.
        let rows = |v: &View| -> Result<Option<[Vec<TrackRef>; 2]>, String> {
            let Some(given) = &given else { return Ok(None) };
            let mut out = [Vec::new(), Vec::new()];
            for want in given {
                let r = find_track(&v.raw, want)?;
                let locked = v.seq.tracks.iter().any(|t| t.id == r.id && t.locked);
                out[usize::from(locked)].push(r);
            }
            Ok(Some(out))
        };
        let labels = |l: &[TrackRef]| {
            let l: Vec<String> = l.iter().map(TrackRef::label).collect();
            l.join(", ")
        };
        let made = self.planned(c, a, &[], |v| {
            let named = rows(v)?;
            if let Some([free, locked]) = &named
                && free.is_empty()
            {
                return Err(format!(
                    "Locked: nothing moved: {} is locked. {ASK_FIRST}",
                    labels(locked)
                ));
            }
            let ids: Option<Vec<String>> =
                named.map(|[free, _]| free.into_iter().map(|t| t.id).collect());
            let (at, length) = (frame(v, "atSec"), frame(v, "durationSec").max(1));
            Ok((plan::insert_gap(&v.seq, at, length, ids.as_deref()), vec![]))
        });
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        let v = &done.view;
        let named = match rows(v) {
            Ok(n) => n,
            Err(e) => return Ok(fail(e)),
        };
        let at = frame(v, "atSec");
        let mut out = done.head();
        out.insert("moved".into(), done.moved());
        if let Some([free, _]) = &named {
            let free: Vec<Value> = free.iter().map(TrackRef::json).collect();
            out.insert("tracks".into(), json!(free));
        }
        let mut stopped = v.ripple_stopped(&done.plan);
        if let Some([_, locked]) = &named
            && !locked.is_empty()
        {
            stopped.push(format!("Nothing moved on {}. {ASK_FIRST}", labels(locked)));
        }
        say(&mut out, "stopped", stopped);
        let mut note = Vec::new();
        if done.plan.ops.is_empty() {
            note.push(format!(
                "Nothing starts at {} s or later there, so nothing had to move.",
                sec(at, v.fps)
            ));
        }
        let covered = |i: usize| match &named {
            Some([free, _]) => free.iter().any(|t| t.id == v.seq.tracks[i].id),
            None => !v.seq.tracks[i].locked && v.seq.tracks[i].ripple,
        };
        let through: Vec<String> = v
            .items()
            .filter(|(i, it)| covered(*i) && it.start() < at && it.end() > at)
            .map(|(i, it)| format!("{} on {}", it.id(), v.tracks[i].label()))
            .collect();
        if !through.is_empty() {
            note.push(format!(
                "Running through {} s and left whole where it is: {}. To open it there too, undo this, split_item there \
                 first, then insert_gap.",
                sec(at, v.fps),
                through.join(", ")
            ));
        }
        if named.is_none() && done.plan.shifted != 0 {
            note.extend(v.left_behind(at));
        }
        say(&mut out, "note", note);
        Ok(json_result(&Value::Object(out)))
    }

    pub(crate) async fn duplicate_items<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let items = ids_of(a, "items");
        let made = self.planned(c, a, &items, |v| {
            let all = with_partners(a, &v.seq, &items);
            let mut new_id = ovs_project::new_id;
            Ok((plan::duplicate_items(&v.seq, &all, &mut new_id), vec![]))
        });
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        let v = &done.view;
        let all: HashSet<String> = with_partners(a, &v.seq, &items).into_iter().collect();
        let placed = done.placed();
        // The new ids are in the sequence's order, as the items they were made from are here.
        let from = v
            .items()
            .map(|(_, it)| it.id())
            .filter(|id| all.contains(*id));
        let copies: Vec<Value> = from
            .zip(&done.plan.created)
            .map(|(from, id)| {
                let (track, at) = &placed[id.as_str()];
                json!({ "from": from, "item": id, "track": track, "startSec": at })
            })
            .collect();
        let mut out = done.head();
        out.insert("copies".into(), json!(copies));
        out.insert("created".into(), json!(done.created()));
        Ok(json_result(&Value::Object(out)))
    }

    pub(crate) async fn detach_audio<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let items = ids_of(a, "items");
        let has_audio = |v: &View, id: &str| {
            v.assets[id]["kind"] == "video" && v.assets[id]["hasAudio"] == true
        };
        // Why a clip on an unlocked track is passed over.
        let why_not = |v: &View, id: &str| -> Option<&'static str> {
            let (i, it) = v.items().find(|(_, it)| it.id() == id)?;
            match it {
                _ if v.seq.tracks[i].kind != TrackKind::Video => Some("it is not on a video track"),
                Item::Clip(k) if k.audio == Some(false) => {
                    Some("its sound is off or detached already")
                }
                Item::Clip(k) if has_audio(v, &k.asset) => None,
                _ => Some("it has no sound"),
            }
        };
        let skipped = |v: &View, free: &[String]| -> Vec<Value> {
            let why = |id: &String| Some(json!({ "item": id, "why": why_not(v, id)? }));
            free.iter().filter_map(why).collect()
        };
        let made = self.planned(c, a, &items, |v| {
            let (free, locked) = v.unlocked(&items);
            let mut new_id = ovs_project::new_id;
            let p = plan::detach_audio(&v.seq, &free, |id| has_audio(v, id), &mut new_id);
            if !p.ops.is_empty() {
                return Ok((p, free));
            }
            let mut why: Vec<String> = skipped(v, &free)
                .iter()
                .map(|s| format!("{}: {}.", str_at(s, "item"), str_at(s, "why")))
                .collect();
            if !locked.is_empty() {
                why.push(format!("Locked: {}. {ASK_FIRST}", locked.join(", ")));
            }
            Err(format!("No sound was detached. {}", why.join(" ")))
        });
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        let v = &done.view;
        let (free, locked) = v.unlocked(&items);
        let placed = done.placed();
        // Clip by clip: its setItem, then its sound's addItem.
        let clips = done.plan.ops.iter().filter(|o| o["op"] == "setItem");
        let sound: Vec<Value> = clips
            .zip(&done.plan.created)
            .map(|(o, id)| {
                let (track, at) = &placed[id.as_str()];
                json!({ "clip": o["item"], "item": id, "track": track, "startSec": at })
            })
            .collect();
        let mut out = done.head();
        out.insert("sound".into(), json!(sound));
        out.insert("created".into(), json!(done.created()));
        let skipped = skipped(v, &free);
        if !skipped.is_empty() {
            out.insert("skipped".into(), json!(skipped));
        }
        if !locked.is_empty() {
            let text = format!("Not detached: {}. {ASK_FIRST}", locked.join(", "));
            say(&mut out, "stopped", vec![text]);
        }
        Ok(json_result(&Value::Object(out)))
    }

    /// `set_track`: the switches and the labels of a track.
    pub(crate) async fn set_track<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let flag = |k: &str| a.get(k).and_then(Value::as_bool);
        let mut patch = Map::new();
        // `hidden` (video, caption) and `muted` (audio) are the same switch: the track's `muted`.
        match (flag("hidden"), flag("muted")) {
            (Some(h), Some(m)) if h != m => {
                return Ok(fail(
                    "Invalid: hidden and muted are the same switch; give one of them.",
                ));
            }
            (Some(v), _) | (None, Some(v)) => {
                patch.insert("muted".into(), json!(v));
            }
            (None, None) => {}
        }
        for k in [
            "name", "locked", "solo", "ripple", "color", "group", "volumeDb", "pan",
        ] {
            if let Some(v) = a.get(k) {
                patch.insert(k.into(), v.clone());
            }
        }
        if patch.is_empty() {
            return Ok(fail(
                "Invalid: give what to set: hidden, muted, solo, volumeDb, pan, locked, ripple, name, color or group.",
            ));
        }
        let seq = self.sequence_arg(c, a).await?;
        let mut track = match self.track_of(c, &seq, &arg(a, "track")).await? {
            Ok(t) => t,
            Err(e) => return Ok(e),
        };
        let op = json!({"op": "setTrack", "sequence": seq, "track": track.id, "patch": patch});
        if let Some(n) = arg_str(a, "name") {
            track.name = n;
        }
        self.apply_with(c, a, vec![op], track.extra()).await
    }

    /// `move_track`: to `position` among the tracks of its kind, 1 being V1, A1 or C1.
    pub(crate) async fn move_track<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let seq = self.sequence_arg(c, a).await?;
        let sq = self.sequence(c, &seq).await?;
        let mut track = match find_track(&sq, &arg_str(a, "track").unwrap_or_default()) {
            Ok(t) => t,
            Err(e) => return Ok(fail(e)),
        };
        let tracks = tracks_of(&sq);
        let kind = tracks.iter().find(|t| t["id"] == track.id.as_str());
        let kind = kind.map_or("", |t| str_at(t, "kind"));
        let rest: Vec<&Value> = tracks
            .iter()
            .filter(|t| t["id"] != track.id.as_str())
            .collect();
        // Where the others of its kind are once it is taken out.
        let same: Vec<usize> = (0..rest.len())
            .filter(|&i| rest[i]["kind"] == kind)
            .collect();
        let want = arg_num(a, "position").unwrap_or(1.0) as usize;
        let place = want.clamp(1, same.len() + 1) - 1;
        let index = match (same.get(place), same.last()) {
            (Some(&i), _) => i,
            (None, Some(&last)) => last + 1,
            // The only one of its kind stays.
            (None, None) => tracks
                .iter()
                .position(|t| t["id"] == track.id.as_str())
                .unwrap_or(0),
        };
        let op = json!({"op": "moveTrack", "sequence": seq, "track": track.id, "index": index});
        track.tag = track_tag(kind, place + 1);
        self.apply_with(c, a, vec![op], track.extra()).await
    }

    /// `delete_track`: with what is on it only when the call says so, and only what the agent has seen: an item the user
    /// put on it or changed since stays, and the track with it.
    pub(crate) async fn delete_track<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let seq = self.sequence_arg(c, a).await?;
        let sq = self.sequence(c, &seq).await?;
        let track = match find_track(&sq, &arg_str(a, "track").unwrap_or_default()) {
            Ok(t) => t,
            Err(e) => return Ok(fail(e)),
        };
        let on_it: Vec<(&str, &Value)> = tracks_of(&sq)
            .iter()
            .find(|t| t["id"] == track.id.as_str())
            .and_then(|t| t["items"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|i| Some((i["id"].as_str()?, &i["version"])))
            .collect();
        let items = on_it.len();
        if items > 0 && a.get("withItems") != Some(&Value::Bool(true)) {
            return Ok(fail(format!(
                "Invalid: {} has {} on it. Move them first, or give withItems: true to delete them with it.",
                track.label(),
                plural(items, "item")
            )));
        }
        // The items as the agent saw them; one it did not see among them is new to it, and the core refuses. Nothing seen
        // yet: as they are now.
        let seen: Map<String, Value> = on_it
            .iter()
            .filter_map(|(id, _)| Some((id.to_string(), self.seen_version(id)?)))
            .collect();
        let now = || on_it.iter().map(|(id, v)| (id.to_string(), (*v).clone()));
        let versions = if seen.is_empty() {
            now().collect()
        } else {
            seen
        };
        let op =
            json!({"op": "removeTrack", "sequence": seq, "track": track.id, "items": versions});
        self.apply_with(c, a, vec![op], track.extra()).await
    }

    /// `set_marker`: the fields given, the others stay.
    pub(crate) async fn set_marker<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let (fps, main) = self.fps_info(c).await?;
        let seq = arg_str(a, "sequence").filter(|s| !s.is_empty());
        let mut patch = Map::new();
        if let Some(s) = arg_num(a, "atSec") {
            patch.insert("at".into(), json!(frames(s, fps)));
        }
        for k in ["label", "kind", "color"] {
            if let Some(v) = a.get(k) {
                patch.insert(k.into(), v.clone());
            }
        }
        if patch.is_empty() {
            return Ok(fail(
                "Invalid: give what to change: atSec, label, kind or color.",
            ));
        }
        let op = json!({"op": "setMarker", "sequence": seq.unwrap_or(main), "marker": arg(a, "marker"), "patch": patch});
        self.apply(c, a, vec![op]).await
    }
}
