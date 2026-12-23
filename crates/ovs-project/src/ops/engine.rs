//! The op engine: [`apply`] / [`apply_json`], the rollback journal and inverse building.
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::types::*;
use crate::caption_words::{retext, shift_words, split_words};
use crate::error::{OpError, codes};
use crate::ids::new_id;
use crate::refit;
use crate::schema::{
    Asset, AssetKind, ClipItem, Comment, FrameSize, Item, LookPin, Marker, Schema, Sequence,
    StylePin, TechniquePin, Track, TrackKind, parse_json,
};

/// Applies a batch of typed ops all-or-nothing (see [`apply_json`]).
pub fn apply(
    state: &mut State,
    actor: &Actor,
    ops: &[Op],
    opts: ApplyOpts,
) -> Result<ApplyResult, OpError> {
    let values: Vec<Value> = ops
        .iter()
        .map(|o| serde_json::to_value(o).unwrap_or(Value::Null))
        .collect();
    apply_json(state, actor, &values, opts)
}

/// `ops` with the ids the engine would make filled in (`addTrack.id`, `addItem.item.id`, `splitItem.rightId`,
/// `addMarker.marker.id`, `addComment.comment.id`), so every copy that replays the batch (the studio, a redo) makes
/// the same things. Given ids and malformed ops are left as they are (the engine says what is wrong with them).
pub fn with_ids(ops: &[Value]) -> Vec<Value> {
    ops.iter()
        .map(|op| {
            let mut op = op.clone();
            let Some(o) = op.as_object_mut() else {
                return op;
            };
            let (prefix, key, inner) = match o.get("op").and_then(Value::as_str) {
                Some("addTrack") => ("t", "id", None),
                Some("addItem") => ("i", "id", Some("item")),
                Some("splitItem") => ("i", "rightId", None),
                Some("addMarker") => ("m", "id", Some("marker")),
                Some("addComment") => ("c", "id", Some("comment")),
                _ => return op,
            };
            let target = match inner {
                None => Some(o),
                Some(k) => o.get_mut(k).and_then(Value::as_object_mut),
            };
            if let Some(t) = target
                && nullish(t.get(key))
            {
                t.insert(key.into(), Value::String(new_id(prefix)));
            }
            op
        })
        .collect()
}

/// Applies a batch of wire ops all-or-nothing: on error `state` is left exactly as it was.
pub fn apply_json(
    state: &mut State,
    actor: &Actor,
    ops: &[Value],
    opts: ApplyOpts,
) -> Result<ApplyResult, OpError> {
    let mut ctx = Ctx {
        st: state,
        actor,
        locks: opts.locks,
        journal: Vec::new(),
        index: HashMap::new(),
        dirty: Vec::new(),
        dirty_set: HashSet::new(),
        touched: IndexMap::new(),
        log: IndexMap::new(),
        removed_tracks: HashSet::new(),
    };
    let mut inverses: Vec<Vec<Op>> = Vec::with_capacity(ops.len());
    for (i, op) in ops.iter().enumerate() {
        match ctx.apply_one(op) {
            Ok(inv) => inverses.push(inv),
            Err(mut e) => {
                ctx.rollback();
                e.message = format!("op {i} ({}): {}", op_name(op), e.message);
                return Err(e);
            }
        }
    }
    if let Err(e) = ctx.settle_heard(ops) {
        ctx.rollback();
        return Err(e);
    }
    let inverse = ctx.build_inverse(inverses);
    Ok(ApplyResult {
        inverse,
        touched: ctx.touched,
        dirty_sequences: ctx.dirty,
    })
}

// --- engine --------------------------------------------------------------------------------------------

type R<T> = Result<T, OpError>;

fn invalid(message: impl Into<String>, item: Option<&str>) -> OpError {
    OpError::new(codes::INVALID, message, item)
}
fn not_found(message: impl Into<String>, item: Option<&str>) -> OpError {
    OpError::new(codes::NOT_FOUND, message, item)
}

/// `need(cond, message, item)` of the TS core: Invalid unless `cond`.
macro_rules! need {
    ($cond:expr, $item:expr, $($fmt:tt)+) => {
        if !$cond {
            return Err(invalid(format!($($fmt)+), $item));
        }
    };
}

fn op_name(op: &Value) -> &str {
    op.get("op").and_then(Value::as_str).unwrap_or("unknown")
}

/// JS `String(v)` for messages; `None` is `undefined`.
fn js(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

/// `Number.isInteger`.
fn int_of(v: &Value) -> Option<i64> {
    if let Some(i) = v.as_i64() {
        return Some(i);
    }
    let f = v.as_f64()?;
    (f.is_finite() && f.fract() == 0.0 && f.abs() < 9.2e18).then_some(f as i64)
}

/// A non-empty string.
fn str_of(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// `undefined` or `null` (the `??` test).
fn nullish(v: Option<&Value>) -> bool {
    matches!(v, None | Some(Value::Null))
}

/// JS truthiness.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// The id of a linked copy's right half when its original is split: `<rightId>-<copy id>`, which grows with every cut;
/// one past the 64 characters an id may have ends in a hash of the whole (FNV-1a, 32 bits). TS `copyRightId`.
fn copy_right_id(right_id: &str, copy: &str) -> String {
    let id = format!("{right_id}-{copy}");
    if id.chars().count() <= 64 {
        return id;
    }
    let hash = id.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    let start: String = right_id.chars().take(55).collect();
    format!("{start}-{hash:08x}")
}

/// The fields an asset need not have: a null in a `setAsset` patch takes one away. TS `ASSET_OPTIONAL`.
const ASSET_OPTIONAL: [&str; 7] = [
    "missing",
    "role",
    "of",
    "maskFromSec",
    "maskToSec",
    "alpha",
    "marks",
];

fn to_map<T: Serialize>(t: &T) -> Map<String, Value> {
    match serde_json::to_value(t) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// A clip's speed fields ([`crate::timemap`]): `speed`, `speedFrom` and `duration` together (`speedCut` and `smooth`
/// optional), or none.
const SPEED_GROUP: [&str; 5] = ["speed", "speedFrom", "speedCut", "duration", "smooth"];

/// The look a Subject-on-top copy takes from its original as it is. With [`SPEED_GROUP`], taken by the linked-copy
/// rule ([`speed_mirrored`]), these are the TS `LINKED_FIELDS`.
const LOOK_FIELDS: [&str; 3] = ["transform", "color", "effects"];

/// What a clip or scene carries about its edges ([`crate::cuts`]).
const EDGE_FIELDS: [&str; 5] = [
    "transition",
    "fadeIn",
    "fadeOut",
    "soundFadeIn",
    "soundFadeOut",
];

/// A clip with speed with `in`/`out` set to the range its map shows and a `speedCut` of 0 left out (absent = 0).
/// Other items, and clips without speed, come back as they are. TS `inStep`: runs before validation, so it takes raw
/// input, and a map the schema will refuse leaves `in`/`out` for the schema check to name.
fn in_step(mut raw: Map<String, Value>) -> Map<String, Value> {
    if raw.get("type").and_then(Value::as_str) != Some("clip")
        || !raw.contains_key("speed")
        || !raw.contains_key("speedFrom")
    {
        return raw;
    }
    if raw.get("speedCut").and_then(Value::as_f64) == Some(0.0) {
        raw.remove("speedCut");
    }
    // The range is what is being set, so the given one (even a malformed one) does not stop the map being read.
    let mut probe = raw.clone();
    probe.insert("in".into(), Value::from(0));
    probe.insert("out".into(), Value::from(1));
    if let Ok(Item::Clip(c)) = serde_json::from_value::<Item>(Value::Object(probe))
        && c.duration.is_some()
    {
        let c = c.with_shown_range();
        raw.insert("in".into(), Value::from(c.r#in));
        raw.insert("out".into(), Value::from(c.out));
    }
    raw
}

/// [`in_step`] for a clip already read.
fn in_step_clip(mut c: ClipItem) -> ClipItem {
    if c.speed.is_none() || c.speed_from.is_none() {
        return c;
    }
    if c.speed_cut == Some(0) {
        c.speed_cut = None;
    }
    // Without a duration the schema check refuses the clip ("set together"); its range is not read.
    if c.duration.is_some() {
        c = c.with_shown_range();
    }
    c
}

/// [`in_step`] for an item already read.
fn in_step_item(item: Item) -> Item {
    match item {
        Item::Clip(c) => Item::Clip(in_step_clip(c)),
        other => other,
    }
}

/// `cut` as a clip's `speed_cut` (0 is written as absent).
fn speed_cut_of(cut: i64) -> Option<i64> {
    (cut != 0).then_some(cut)
}

/// The two pieces of `item` split at timeline frame `at` (strictly inside it), the right one with id `right_id`. TS
/// `splitPieces`.
fn split_pieces(seq: &Sequence, item: &Item, at: i64, right_id: &str) -> (Item, Item) {
    let end = item.end();
    let mut left = item.clone();
    let mut right = item.clone();
    match (&mut left, &mut right) {
        // Both pieces keep the map (and its keys); the right one starts `at - start` speed frames further into it.
        (Item::Clip(l), Item::Clip(r)) if l.speed.is_some() => {
            let cut = l.speed_cut.unwrap_or(0).saturating_add(at - l.start);
            l.duration = Some(at - l.start);
            (r.start, r.duration, r.speed_cut) = (at, Some(end - at), speed_cut_of(cut));
        }
        (Item::Clip(l), Item::Clip(r)) => {
            let cut = l.r#in + (at - l.start);
            l.out = cut;
            (r.start, r.r#in) = (at, cut);
        }
        (Item::Sequence(l), Item::Sequence(r)) => {
            let cut = l.r#in + (at - l.start);
            l.out = cut;
            (r.start, r.r#in) = (at, cut);
        }
        (Item::Scene(l), Item::Scene(r)) => {
            l.duration = at - l.start;
            (r.start, r.r#in, r.duration) = (at, l.r#in + (at - l.start), end - at);
        }
        (Item::Caption(l), Item::Caption(r)) => {
            l.duration = at - l.start;
            // Each word goes to the piece it is said in, and the text with it; a cut beside all of them leaves both the
            // whole text.
            if let Some(words) = l.words.take() {
                match split_words(&words, at - l.start) {
                    Some((a, b)) => {
                        (l.text, l.words) = (a.0, Some(a.1));
                        (r.text, r.words) = (b.0, Some(b.1));
                    }
                    None => {
                        r.words = Some(shift_words(&words, l.start - at));
                        l.words = Some(words);
                    }
                }
            }
            (r.start, r.duration) = (at, end - at);
        }
        (Item::Blur(l), Item::Blur(r)) => {
            l.duration = at - l.start;
            (r.start, r.duration) = (at, end - at);
        }
        (Item::Adjustment(l), Item::Adjustment(r)) => {
            l.duration = at - l.start;
            (r.start, r.duration) = (at, end - at);
            r.set_in(l.r#in.unwrap_or(0) + (at - l.start));
        }
        _ => unreachable!("left and right are clones of one item"),
    }
    // Each fade, and the transition, stays with the piece whose edge it is on.
    match (&mut left, &mut right) {
        (Item::Clip(l), Item::Clip(r)) => {
            (l.transition, l.fade_out, r.fade_in) = (None, None, None);
            (l.sound_fade_out, r.sound_fade_in) = (None, None);
        }
        (Item::Scene(l), Item::Scene(r)) => {
            (l.transition, l.fade_out, r.fade_in) = (None, None, None);
        }
        _ => {}
    }
    // Both halves of a linked pair split at one frame make two pairs.
    if let Item::Clip(c) = &mut right
        && let Some(link) = &c.link
    {
        c.link = Some(right_link(seq, link, at));
    }
    right.set_id(right_id.to_string());
    (left, right)
}

/// `<link>@<at>`, or with `#2`, `#3`, ... after it: the first that no clip has that starts elsewhere. One that does start
/// at `at` is the partner's right piece, cut just before; one elsewhere is of an earlier cut at the same frame, moved
/// since. TS `rightLink`.
fn right_link(seq: &Sequence, link: &str, at: i64) -> String {
    let items = seq.tracks.iter().flat_map(|t| &t.items);
    let taken: HashSet<&str> = items
        .filter_map(|i| match i {
            Item::Clip(c) if c.start != at => c.link.as_deref(),
            _ => None,
        })
        .collect();
    let first = format!("{link}@{at}");
    let mut out = first.clone();
    let mut n = 1;
    while taken.contains(out.as_str()) {
        n += 1;
        out = format!("{first}#{n}");
    }
    out
}

/// A linked copy with its original's timing (see "Linked copies" in Open-VFX-Studio-dev plans/2026-12-17-clip-speed):
/// a Subject-on-top copy is a cut-out overlay of its original, so it takes the original's `speed`, `speed_from`,
/// `speed_cut`, `duration` and `smooth`, shifted by how much later the copy starts (normally 0): `speed_cut + offset`,
/// `duration - offset`; `in`/`out` are then set by [`in_step_clip`]. An original without speed gives the copy its range
/// from the copy's start (`in + offset`, `out`). Either way the copy ends with its original. A copy that starts where
/// its original has ended cannot follow it: `None`. TS `speedMirrored`.
fn speed_mirrored(copy: &ClipItem, original: &ClipItem) -> Option<ClipItem> {
    let offset = copy.start - original.start;
    let len = original.len().saturating_sub(offset);
    if len < 1 {
        return None;
    }
    let mut c = copy.clone();
    c.smooth = original.smooth;
    match (&original.speed, original.speed_from) {
        (Some(speed), Some(from)) => {
            c.speed = Some(speed.clone());
            c.speed_from = Some(from);
            c.speed_cut = speed_cut_of(original.speed_cut.unwrap_or(0).saturating_add(offset));
            c.duration = Some(len);
        }
        _ => {
            (c.speed, c.speed_from, c.speed_cut, c.duration) = (None, None, None, None);
            (c.r#in, c.out) = (original.r#in.saturating_add(offset), original.out);
        }
    }
    Some(c)
}

/// Whether two clips agree on every field the speed rule writes. TS `sameSpeed`.
fn same_speed(a: &ClipItem, b: &ClipItem) -> bool {
    (
        &a.speed,
        a.speed_from,
        a.speed_cut,
        a.smooth,
        a.duration,
        a.r#in,
        a.out,
    ) == (
        &b.speed,
        b.speed_from,
        b.speed_cut,
        b.smooth,
        b.duration,
        b.r#in,
        b.out,
    )
}

/// Frames from the item's start to the start of the next item on its track (how long it may grow without running
/// into it), or `None` when nothing follows it or the item is not in the sequence. TS `roomAfter`.
pub fn room_after(seq: &Sequence, item: &str) -> Option<i64> {
    for t in &seq.tracks {
        let Some(i) = t.items.iter().position(|x| x.id() == item) else {
            continue;
        };
        return t
            .items
            .get(i + 1)
            .map(|next| next.start() - t.items[i].start());
    }
    None
}

/// `insertAt`: validates an optional insert index for a list of `len`. An index past the end is the end: an undo's index
/// may come from a longer list (others were removed since).
fn insert_at(index: Option<&Value>, len: usize) -> R<usize> {
    let Some(v) = index else { return Ok(len) };
    match int_of(v) {
        Some(i) if i >= 0 => Ok(usize::try_from(i).map_or(len, |i| i.min(len))),
        _ => Err(invalid("index must be an integer, 0 or more", None)),
    }
}

/// The ids of the tracks `(after, before)` which the one at `i` stands, for an inverse that puts it there back. TS
/// `besideOf`.
fn beside_of(tracks: &[Track], i: usize) -> (Option<String>, Option<String>) {
    let id = |t: Option<&Track>| t.map(|t| t.id.clone());
    (
        id(i.checked_sub(1).and_then(|p| tracks.get(p))),
        id(tracks.get(i + 1)),
    )
}

/// Where to insert a track: behind `after`, else in front of `before`, else at `index`. TS `trackPlace`.
fn track_place(tracks: &[Track], o: &Map<String, Value>) -> R<usize> {
    let at = insert_at(o.get("index"), tracks.len())?;
    let find = |k: &str| {
        let id = o.get(k).and_then(Value::as_str)?;
        tracks.iter().position(|t| t.id == id)
    };
    Ok(find("after")
        .map(|i| i + 1)
        .or_else(|| find("before"))
        .unwrap_or(at))
}

/// A side of a frame (TS `sideIssue`). `as_is`: it had this one, whatever it is.
fn side(k: &str, v: Option<&Value>, as_is: bool) -> R<i64> {
    let (min, max) = if as_is {
        (1, i64::MAX)
    } else {
        (refit::SIDE_MIN, refit::SIDE_MAX)
    };
    v.and_then(int_of)
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| {
            let (min, max) = (refit::SIDE_MIN, refit::SIDE_MAX);
            invalid(
                format!("{k} must be a whole number from {min} to {max}"),
                None,
            )
        })
}

fn as_is(o: &Map<String, Value>) -> R<bool> {
    o.get("asIs").map_or(Ok(false), |v| {
        v.as_bool()
            .ok_or_else(|| invalid("asIs must be true or false", None))
    })
}

fn picture_sizes(o: &Map<String, Value>) -> R<refit::PictureSizes> {
    o.get("pictures")
        .map_or(Ok(IndexMap::new()), |v| serde_json::from_value(v.clone()))
        .ok()
        .filter(|p: &refit::PictureSizes| p.values().flatten().all(|n| *n > 0.0))
        .ok_or_else(|| {
            invalid(
                "pictures must give a width and a height for each asset",
                None,
            )
        })
}

/// A sequence with all that lie in it or that it lies in, and so on: they have one size. TS `oneSize`.
fn one_size(sequences: &IndexMap<String, Sequence>, id: &str) -> IndexMap<String, Sequence> {
    let mut group = HashSet::from([id]);
    let mut n = 0;
    while n != group.len() {
        n = group.len();
        for s in sequences.values() {
            for it in s.tracks.iter().flat_map(|t| &t.items) {
                if let Item::Sequence(i) = it
                    && (group.contains(s.id.as_str()) || group.contains(i.sequence.as_str()))
                {
                    group.extend([s.id.as_str(), i.sequence.as_str()]);
                }
            }
        }
    }
    let of =
        |(k, s): (&String, &Sequence)| group.contains(k.as_str()).then(|| (k.clone(), s.clone()));
    sequences.iter().filter_map(of).collect()
}

/// A `setProject` op, checked (TS `projectEditIssue`).
struct ProjectEdit {
    patch: ProjectPatch,
    pictures: refit::PictureSizes,
    as_is: bool,
    durations: IndexMap<String, i64>,
}

fn project_edit(o: &Map<String, Value>) -> R<ProjectEdit> {
    let patch = o
        .get("patch")
        .and_then(Value::as_object)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| invalid("setProject needs a patch: width, height or fps", None))?;
    let as_is = as_is(o)?;
    let given = o.get("durations");
    let mut out = ProjectPatch::default();
    for (k, v) in patch {
        match k.as_str() {
            "width" | "height" => {
                let side = side(k, Some(v), as_is)?;
                if k == "width" {
                    out.width = Some(side);
                } else {
                    out.height = Some(side);
                }
            }
            "fps" => {
                out.fps = v
                    .as_f64()
                    .filter(|n| *n > 0.0 && (given.is_some() || *n <= refit::FPS_MAX));
                need!(
                    out.fps.is_some(),
                    None,
                    "fps must be above 0 and at most {}",
                    refit::FPS_MAX
                );
            }
            _ => return Err(invalid(format!("{k} cannot be set on the project"), None)),
        }
    }
    let pictures = picture_sizes(o)?;
    let wrong = || {
        invalid(
            "durations must give a number of frames for each asset",
            None,
        )
    };
    let mut durations = IndexMap::new();
    if let Some(v) = given {
        for (id, n) in v.as_object().ok_or_else(wrong)? {
            let n = int_of(n).filter(|n| *n >= 0).ok_or_else(wrong)?;
            durations.insert(id.clone(), n);
        }
    }
    Ok(ProjectEdit {
        patch: out,
        pictures,
        as_is,
        durations,
    })
}

/// A locked track's items are not edited. No `item` on the error: the lock is the track's, not one actor's on an item.
fn check_track_lock(t: &Track) -> R<()> {
    if !t.locked {
        return Ok(());
    }
    Err(OpError::new(
        codes::LOCKED,
        format!(
            "track {} ({}) is locked: unlock it with setTrack {{locked: false}} first",
            t.name, t.id
        ),
        None,
    ))
}

/// `track` with a `setTrack` patch applied (its items left out), and the patch that puts back exactly the fields it
/// names. TS `patchedTrack`.
fn patched_track(track: &Track, patch: Option<&Value>) -> R<(Track, TrackPatch)> {
    let Some(patch) = patch.and_then(Value::as_object) else {
        return Err(invalid("setTrack needs a patch", None));
    };
    need!(
        !patch.is_empty(),
        None,
        "setTrack needs at least one field to set"
    );
    let mut next = to_map(&track.with_items(vec![]));
    let mut back = TrackPatch::default();
    for (k, v) in patch {
        match k.as_str() {
            "muted" => back.muted = Some(track.muted),
            "locked" => back.locked = Some(track.locked),
            "solo" => back.solo = Some(track.solo),
            "ripple" => back.ripple = Some(track.ripple),
            "name" => back.name = Some(track.name.clone()),
            "height" => back.height = Some(track.height),
            "color" => back.color = Some(track.color.clone()),
            "group" => back.group = Some(track.group.clone()),
            "volumeDb" => back.volume_db = Some(track.volume_db),
            "pan" => back.pan = Some(track.pan),
            "duck" => back.duck = Some(track.duck.clone()),
            "look" => {
                need!(
                    track.kind == TrackKind::Caption,
                    None,
                    "look cannot be set on a {} track",
                    track.kind.as_str()
                );
                back.look = Some(track.look.clone());
            }
            _ => return Err(invalid(format!("{k} cannot be set on a track"), None)),
        }
        let flag = matches!(k.as_str(), "muted" | "locked" | "solo" | "ripple");
        need!(!flag || v.is_boolean(), None, "{k} must be true or false");
        // Stored as absent: a false flag (`ripple`: a true one), a null height, colour or group.
        let absent = match k.as_str() {
            "locked" | "solo" => v == &Value::Bool(false),
            "ripple" => v == &Value::Bool(true),
            "height" | "color" | "group" | "duck" | "look" => v.is_null(),
            "volumeDb" | "pan" => v.is_null() || v.as_f64() == Some(0.0),
            _ => false,
        };
        if absent {
            next.remove(k);
        } else {
            next.insert(k.clone(), v.clone());
        }
    }
    let next = parse_json(Value::Object(next)).map_err(|e| invalid(format!("track: {e}"), None))?;
    Ok((next, back))
}

/// Whether `other` lies in sequence `id`, in it or in one nested in it. TS `holds`.
pub fn holds(sequences: &IndexMap<String, Sequence>, id: &str, other: &str) -> bool {
    let (mut seen, mut look) = (HashSet::new(), vec![id]);
    while let Some(at) = look.pop() {
        if !seen.insert(at) {
            continue;
        }
        let tracks = sequences.get(at).map_or(&[][..], |s| &s.tracks);
        for it in tracks.iter().flat_map(|t| &t.items) {
            if let Item::Sequence(s) = it {
                if s.sequence == other {
                    return true;
                }
                look.push(&s.sequence);
            }
        }
    }
    false
}

/// First index whose item starts at or after `start` (items sorted by start).
fn lower_bound(items: &[Item], start: i64) -> usize {
    items.partition_point(|it| it.start() < start)
}

fn validated(item: Item, id: &str) -> R<Item> {
    item.validate()
        .map_err(|e| invalid(format!("item {id}: {e}"), Some(id)))?;
    Ok(item)
}

fn item_from(map: Map<String, Value>, id: &str) -> R<Item> {
    parse_json::<Item>(Value::Object(map)).map_err(|e| invalid(format!("item {id}: {e}"), Some(id)))
}

/// R16: which track kinds each item type may live on.
fn check_kind(item: &Item, kind: TrackKind, track_id: &str) -> R<()> {
    let ok = match item {
        Item::Clip(_) => matches!(kind, TrackKind::Video | TrackKind::Audio),
        Item::Scene(_) | Item::Sequence(_) => kind == TrackKind::Video,
        Item::Caption(_) => kind == TrackKind::Caption,
        Item::Blur(_) | Item::Adjustment(_) => kind == TrackKind::Video,
    };
    need!(
        ok,
        Some(item.id()),
        "a {} item cannot go on {} track {track_id}",
        item.type_name(),
        kind.as_str()
    );
    Ok(())
}

/// One journaled primitive mutation; rolled back in reverse order.
enum Undo {
    ItemInserted {
        seq: String,
        track: usize,
        at: usize,
    },
    ItemRemoved {
        seq: String,
        track: usize,
        at: usize,
        item: Box<Item>,
    },
    TrackInserted {
        seq: String,
        at: usize,
    },
    TrackRemoved {
        seq: String,
        at: usize,
        track: Track,
    },
    /// `old`: its fields (no items).
    TrackSet {
        seq: String,
        at: usize,
        old: Track,
    },
    MasterSet {
        seq: String,
        old: Option<f64>,
    },
    SettingsSet(crate::Settings),
    SequenceNamed {
        id: String,
        old: String,
    },
    SequenceSized {
        id: String,
        old: Option<FrameSize>,
    },
    MainSet {
        old: String,
    },
    TrackMoved {
        seq: String,
        from: usize,
        to: usize,
    },
    MarkerInserted {
        seq: String,
        at: usize,
    },
    MarkerRemoved {
        seq: String,
        at: usize,
        marker: Marker,
    },
    MarkerReplaced {
        seq: String,
        at: usize,
        old: Marker,
    },
    CommentInserted {
        seq: String,
        at: usize,
    },
    CommentRemoved {
        seq: String,
        at: usize,
        comment: Comment,
    },
    CommentReplaced {
        seq: String,
        at: usize,
        old: Comment,
    },
    AssetInserted {
        id: String,
    },
    AssetRemoved {
        at: usize,
        id: String,
        asset: Asset,
    },
    AssetReplaced {
        id: String,
        old: Asset,
    },
    /// `old: None` = the look had no pin.
    LookPinReplaced {
        look: String,
        at: Option<usize>,
        old: Option<LookPin>,
    },
    /// `old: None` = the technique had no pin.
    TechniquePinReplaced {
        technique: String,
        at: Option<usize>,
        old: Option<TechniquePin>,
    },
    /// `old: None` = the project had no style pin.
    StylePinReplaced {
        old: Option<StylePin>,
    },
    BinsReplaced {
        old: Vec<crate::bins::Bin>,
    },
    ProjectSet {
        width: i64,
        height: i64,
        fps: f64,
    },
    SequenceInserted {
        id: String,
    },
    SequenceRemoved {
        at: usize,
        id: String,
        seq: Sequence,
    },
    SequenceIdInserted {
        at: usize,
    },
    SequenceIdRemoved {
        at: usize,
        id: String,
    },
}

/// Pre-batch snapshot of an item the batch touched; `before: None` means the batch created it.
struct LogEntry {
    sequence: String,
    before: Option<(String, Item)>,
}

struct Ctx<'a> {
    st: &'a mut State,
    actor: &'a Actor,
    locks: Option<&'a Locks>,
    journal: Vec<Undo>,
    /// Per sequence: itemId -> track position, built lazily; dropped when the sequence's track list changes.
    index: HashMap<String, HashMap<String, usize>>,
    dirty: Vec<String>,
    dirty_set: HashSet<String>,
    touched: Touched,
    log: IndexMap<String, LogEntry>,
    /// (sequence, track) of the tracks the batch removed.
    removed_tracks: HashSet<(String, String)>,
}

/// Builds (if needed) and returns a sequence's item index. Free function so callers can borrow `st` alongside.
fn item_index<'i>(
    index: &'i mut HashMap<String, HashMap<String, usize>>,
    st: &State,
    seq: &str,
) -> &'i mut HashMap<String, usize> {
    index.entry(seq.to_string()).or_insert_with(|| {
        let mut m = HashMap::new();
        if let Some(s) = st.sequences.get(seq) {
            for (ti, t) in s.tracks.iter().enumerate() {
                for it in &t.items {
                    m.insert(it.id().to_string(), ti);
                }
            }
        }
        m
    })
}

impl Ctx<'_> {
    fn rollback(&mut self) {
        let st = &mut *self.st;
        while let Some(u) = self.journal.pop() {
            match u {
                Undo::ItemInserted { seq, track, at } => {
                    st.sequences[&seq].tracks[track].items.remove(at);
                }
                Undo::ItemRemoved {
                    seq,
                    track,
                    at,
                    item,
                } => st.sequences[&seq].tracks[track].items.insert(at, *item),
                Undo::TrackInserted { seq, at } => {
                    st.sequences[&seq].tracks.remove(at);
                }
                Undo::TrackRemoved { seq, at, track } => {
                    st.sequences[&seq].tracks.insert(at, track)
                }
                Undo::TrackSet { seq, at, old } => {
                    let t = &mut st.sequences[&seq].tracks[at];
                    let items = std::mem::take(&mut t.items);
                    *t = Track { items, ..old };
                }
                Undo::MasterSet { seq, old } => st.sequences[&seq].master_db = old,
                Undo::SettingsSet(old) => st.project.settings = old,
                Undo::TrackMoved { seq, from, to } => {
                    let tracks = &mut st.sequences[&seq].tracks;
                    let t = tracks.remove(to);
                    tracks.insert(from, t);
                }
                Undo::MarkerInserted { seq, at } => {
                    st.sequences[&seq].markers.remove(at);
                }
                Undo::MarkerRemoved { seq, at, marker } => {
                    st.sequences[&seq].markers.insert(at, marker)
                }
                Undo::MarkerReplaced { seq, at, old } => st.sequences[&seq].markers[at] = old,
                Undo::CommentInserted { seq, at } => {
                    st.sequences[&seq].comments.remove(at);
                }
                Undo::CommentRemoved { seq, at, comment } => {
                    st.sequences[&seq].comments.insert(at, comment)
                }
                Undo::CommentReplaced { seq, at, old } => st.sequences[&seq].comments[at] = old,
                Undo::AssetInserted { id } => {
                    st.project.assets.shift_remove(&id);
                }
                Undo::AssetRemoved { at, id, asset } => {
                    st.project.assets.shift_insert(at, id, asset);
                }
                Undo::AssetReplaced { id, old } => st.project.assets[&id] = old,
                Undo::LookPinReplaced { look, at, old } => match (old, at) {
                    // Replaced in place: the key is still there, so the order is untouched.
                    (Some(pin), _) if st.project.look_pins.contains_key(&look) => {
                        st.project.look_pins.insert(look, pin);
                    }
                    // Removed: put it back where it was.
                    (Some(pin), at) => {
                        st.project.look_pins.insert(look, pin);
                        if let Some(at) = at {
                            let last = st.project.look_pins.len() - 1;
                            st.project.look_pins.move_index(last, at.min(last));
                        }
                    }
                    (None, _) => {
                        st.project.look_pins.shift_remove(&look);
                    }
                },
                Undo::TechniquePinReplaced { technique, at, old } => match (old, at) {
                    // Replaced in place: the key is still there, so the order is untouched.
                    (Some(pin), _) if st.project.technique_pins.contains_key(&technique) => {
                        st.project.technique_pins.insert(technique, pin);
                    }
                    // Removed: put it back where it was.
                    (Some(pin), at) => {
                        st.project.technique_pins.insert(technique, pin);
                        if let Some(at) = at {
                            let last = st.project.technique_pins.len() - 1;
                            st.project.technique_pins.move_index(last, at.min(last));
                        }
                    }
                    (None, _) => {
                        st.project.technique_pins.shift_remove(&technique);
                    }
                },
                Undo::StylePinReplaced { old } => st.project.style_pin = old,
                Undo::BinsReplaced { old } => st.project.bins = old,
                Undo::ProjectSet { width, height, fps } => {
                    st.project.width = width;
                    st.project.height = height;
                    st.project.fps = fps;
                }
                Undo::SequenceInserted { id } => {
                    st.sequences.shift_remove(&id);
                }
                Undo::SequenceRemoved { at, id, seq } => {
                    st.sequences.shift_insert(at, id, seq);
                }
                Undo::SequenceIdInserted { at } => {
                    st.project.sequence_ids.remove(at);
                }
                Undo::SequenceIdRemoved { at, id } => st.project.sequence_ids.insert(at, id),
                Undo::SequenceNamed { id, old } => st.sequences[&id].name = old,
                Undo::SequenceSized { id, old } => st.sequences[&id].size = old,
                Undo::MainSet { old } => st.project.main_sequence = old,
            }
        }
    }

    fn mark_dirty(&mut self, seq: &str) {
        if self.dirty_set.insert(seq.to_string()) {
            self.dirty.push(seq.to_string());
        }
    }

    fn note(&mut self, sequence: &str, id: &str, before: Option<(String, Item)>) {
        if !self.log.contains_key(id) {
            self.log.insert(
                id.to_string(),
                LogEntry {
                    sequence: sequence.to_string(),
                    before,
                },
            );
        }
    }

    /// `d.seq(id)`: the id of an existing sequence, else NotFound.
    fn seq_id(&self, v: Option<&Value>) -> R<String> {
        match v.and_then(Value::as_str) {
            Some(id) if self.st.sequences.contains_key(id) => Ok(id.to_string()),
            _ => Err(not_found(format!("sequence {} not found", js(v)), None)),
        }
    }

    fn seq(&self, id: &str) -> &Sequence {
        &self.st.sequences[id]
    }

    /// `d.track(seq, trackId)`: position of the first track with that id, else NotFound.
    fn track_idx(&self, seq: &str, v: Option<&Value>) -> R<usize> {
        let found = v
            .and_then(Value::as_str)
            .and_then(|id| self.seq(seq).tracks.iter().position(|t| t.id == id));
        found.ok_or_else(|| not_found(format!("track {} not found in sequence {seq}", js(v)), None))
    }

    /// Locates an item: (track position, item position); `None` when absent.
    fn locate(&mut self, seq: &str, id: &str) -> Option<(usize, usize)> {
        let ti = *item_index(&mut self.index, self.st, seq).get(id)?;
        let ii = self.st.sequences[seq].tracks[ti]
            .items
            .iter()
            .position(|x| x.id() == id)?;
        Some((ti, ii))
    }

    /// True if the id is used by an item anywhere (all sequences).
    fn item_id_taken(&mut self, id: &str) -> bool {
        let seqs: Vec<String> = self.st.sequences.keys().cloned().collect();
        seqs.iter()
            .any(|s| item_index(&mut self.index, self.st, s).contains_key(id))
    }

    fn remove_item(&mut self, seq: &str, track: usize, id: &str, start: i64) -> R<Item> {
        let items = &mut self.st.sequences[seq].tracks[track].items;
        let i = lower_bound(items, start);
        let at = if items.get(i).is_some_and(|x| x.id() == id) {
            i
        } else {
            items
                .iter()
                .position(|x| x.id() == id)
                .ok_or_else(|| not_found(format!("item {id} not found"), Some(id)))?
        };
        let item = items.remove(at);
        self.journal.push(Undo::ItemRemoved {
            seq: seq.to_string(),
            track,
            at,
            item: Box::new(item.clone()),
        });
        item_index(&mut self.index, self.st, seq).remove(id);
        self.mark_dirty(seq);
        Ok(item)
    }

    /// Inserts keeping the track sorted; Overlap if the range is occupied.
    fn insert_item(&mut self, seq: &str, track: usize, item: Item) -> R<()> {
        let id = item.id().to_string();
        if item_index(&mut self.index, self.st, seq).contains_key(&id) {
            return Err(invalid(format!("item id {id} already exists"), Some(&id)));
        }
        let items = &self.st.sequences[seq].tracks[track].items;
        let (start, end) = (item.start(), item.end());
        let i = lower_bound(items, start);
        if let Some(prev) = i.checked_sub(1).map(|p| &items[p])
            && prev.end() > start
        {
            return Err(OpError::new(
                codes::OVERLAP,
                format!("item {id} [{start},{end}) overlaps {}", prev.id()),
                Some(&id),
            ));
        }
        if let Some(next) = items.get(i)
            && next.start() < end
        {
            return Err(OpError::new(
                codes::OVERLAP,
                format!("item {id} [{start},{end}) overlaps {}", next.id()),
                Some(&id),
            ));
        }
        self.st.sequences[seq].tracks[track].items.insert(i, item);
        self.journal.push(Undo::ItemInserted {
            seq: seq.to_string(),
            track,
            at: i,
        });
        item_index(&mut self.index, self.st, seq).insert(id, track);
        self.mark_dirty(seq);
        Ok(())
    }

    fn check_access(&self, expect: Option<i64>, item: &Item) -> R<()> {
        if let Some(holder) = self.locks.and_then(|l| l.get(item.id()))
            && holder != self.actor
        {
            let kind = if holder.kind == ActorKind::Human {
                "human"
            } else {
                "agent"
            };
            return Err(OpError::new(
                codes::LOCKED,
                format!("item {} is locked by {kind} {}", item.id(), holder.name),
                Some(item.id()),
            ));
        }
        if let Some(e) = expect
            && e != item.version()
        {
            return Err(OpError::new(
                codes::STALE_VERSION,
                format!(
                    "item {} is at version {}, you expected {e}",
                    item.id(),
                    item.version()
                ),
                Some(item.id()),
            ));
        }
        Ok(())
    }

    /// Source-range rules for clips and sequence items (media must stay inside the source). `reach`: a clip may show its
    /// source up to there though the file is shorter (one put in its place since), so that it can still be edited.
    fn check_source(&self, seq: &str, item: &Item, reach: i64) -> R<()> {
        let id = item.id();
        match item {
            Item::Clip(c) => {
                let Some(a) = self.st.project.assets.get(&c.asset) else {
                    return Err(not_found(format!("asset {} not found", c.asset), Some(id)));
                };
                need!(
                    c.r#in >= 0,
                    Some(id),
                    "clip {id} in ({}) is before the start of the source",
                    c.r#in
                );
                if let Some(m) = &c.mask {
                    let Some(ma) = self.st.project.assets.get(&m.asset) else {
                        return Err(not_found(
                            format!("mask asset {} not found", m.asset),
                            Some(id),
                        ));
                    };
                    need!(
                        ma.role.as_deref() == Some("mask"),
                        Some(id),
                        "asset {} is not a mask",
                        m.asset
                    );
                    need!(
                        ma.of.as_deref() == Some(c.asset.as_str()),
                        Some(id),
                        "mask {} belongs to another source than {}",
                        m.asset,
                        c.asset
                    );
                }
                // Speed is for footage and sound; a still shows the same picture at any speed.
                if c.speed.is_some() {
                    need!(
                        matches!(a.kind, AssetKind::Video | AssetKind::Audio),
                        Some(id),
                        "clip {id} has speed, but {} is a still image (speed is for video and audio clips)",
                        a.id
                    );
                }
                // Stills have no intrinsic length and may be held for any duration.
                if a.kind != AssetKind::Image {
                    need!(
                        c.out <= a.duration_frames.max(reach),
                        Some(id),
                        "clip {id} out ({}) is past the end of {} ({})",
                        c.out,
                        a.id,
                        a.duration_frames
                    );
                }
            }
            Item::Sequence(s) => {
                if !self.st.sequences.contains_key(&s.sequence) {
                    return Err(not_found(
                        format!("sequence {} not found", s.sequence),
                        Some(id),
                    ));
                }
                need!(
                    s.sequence != seq,
                    Some(id),
                    "sequence item {id} cannot nest its own sequence"
                );
                need!(
                    !holds(&self.st.sequences, &s.sequence, seq),
                    Some(id),
                    "sequence item {id} cannot nest {}: {seq} lies in it",
                    s.sequence
                );
                let size = |id: &str| self.st.project.frame_of(&self.st.sequences[id]);
                let (a, b) = (size(&s.sequence), size(seq));
                need!(
                    a == b,
                    Some(id),
                    "sequence item {id} cannot nest {}: it is {}x{}, and {seq} is {}x{}",
                    s.sequence,
                    a.width,
                    a.height,
                    b.width,
                    b.height
                );
                need!(
                    s.r#in >= 0,
                    Some(id),
                    "sequence item {id} in ({}) is before the start of the source",
                    s.r#in
                );
            }
            _ => {}
        }
        Ok(())
    }

    /// `itemOp`: finds the op's item and checks lock and `expect`. Returns (sequence, track position, item).
    fn item_op(&mut self, o: &Map<String, Value>) -> R<(String, usize, Item, Option<i64>)> {
        let expect = match o.get("expect") {
            None => None,
            Some(v) => Some(int_of(v).ok_or_else(|| invalid("expect must be an integer", None))?),
        };
        let seq = self.seq_id(o.get("sequence"))?;
        let iv = o.get("item");
        let found = iv
            .and_then(Value::as_str)
            .and_then(|id| self.locate(&seq, id));
        let Some((ti, ii)) = found else {
            return Err(not_found(
                format!("item {} not found in sequence {seq}", js(iv)),
                iv.and_then(Value::as_str),
            ));
        };
        let track = &self.seq(&seq).tracks[ti];
        check_track_lock(track)?;
        let item = track.items[ii].clone();
        self.check_access(expect, &item)?;
        Ok((seq, ti, item, expect))
    }

    /// Replaces an item with a changed copy: version+1, re-validated, re-inserted at its (possibly new) place.
    /// A clip with speed gets the range its map shows first ([`in_step_item`]).
    fn replace(&mut self, seq: &str, from: usize, old: Item, mut next: Item, to: usize) -> R<Item> {
        let id = old.id().to_string();
        next.set_id(id.clone());
        next.set_version(old.version() + 1);
        let item = validated(in_step_item(next), &id)?;
        let reach = match (&old, &item) {
            (Item::Clip(was), Item::Clip(c)) if was.asset == c.asset => was.out,
            _ => 0,
        };
        self.check_source(seq, &item, reach)?;
        if to != from {
            let t = &self.seq(seq).tracks[to];
            check_kind(&item, t.kind, &t.id)?;
        }
        let from_id = self.seq(seq).tracks[from].id.clone();
        let (start, version) = (old.start(), item.version());
        self.note(seq, &id, Some((from_id, old)));
        self.remove_item(seq, from, &id, start)?;
        self.insert_item(seq, to, item.clone())?;
        self.touched.insert(id, version);
        Ok(item)
    }

    /// Applies one op and returns the inverse of its non-item effects. Item changes go to `log` instead and
    /// become one coalesced `restoreItems` in [`Ctx::build_inverse`].
    fn apply_one(&mut self, op: &Value) -> R<Vec<Op>> {
        let Some(o) = op.as_object() else {
            return Err(invalid("op must be an object", None));
        };
        match o.get("op").and_then(Value::as_str).unwrap_or("") {
            "addTrack" => self.add_track(o),
            "removeTrack" => self.remove_track(o),
            "setTrack" => self.set_track(o),
            "moveTrack" => self.move_track(o),
            "setMaster" => self.set_master(o),
            "setLoudness" => self.set_loudness(o),
            "addItem" => self.add_item(o),
            "restoreItems" => self.restore_items(o),
            "moveItem" => self.move_item(o),
            "trimItem" => self.trim_item(o),
            "splitItem" => self.split_item(o),
            "deleteItem" => {
                let (seq, ti, item, _) = self.item_op(o)?;
                let track_id = self.seq(&seq).tracks[ti].id.clone();
                let (id, start) = (item.id().to_string(), item.start());
                self.note(&seq, &id, Some((track_id, item)));
                self.remove_item(&seq, ti, &id, start)?;
                self.touched.shift_remove(&id);
                Ok(vec![])
            }
            "setItem" => self.set_item(o),
            "addMarker" => self.add_marker(o),
            "setMarker" => self.set_marker(o),
            "removeMarker" => self.remove_marker(o),
            "addComment" => self.add_comment(o),
            "removeComment" => self.remove_comment(o),
            "setComment" => self.set_comment(o),
            "addAsset" => self.add_asset(o),
            "removeAsset" => self.remove_asset(o),
            "setAsset" => self.set_asset(o),
            "setLookPin" => self.set_look_pin(o),
            "removeLookPin" => self.remove_look_pin(o),
            "setTechniquePin" => self.set_technique_pin(o),
            "removeTechniquePin" => self.remove_technique_pin(o),
            "setStylePin" => self.set_style_pin(o),
            "removeStylePin" => self.remove_style_pin(),
            "editBins" => self.edit_bins(o),
            "setProject" => self.set_project(o),
            "addSequence" => self.add_sequence(o),
            "setSequence" => self.set_sequence(o),
            "removeSequence" => self.remove_sequence(o),
            _ => Err(invalid(format!("unknown op {}", js(o.get("op"))), None)),
        }
    }

    fn add_track(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let seq = self.seq_id(o.get("sequence"))?;
        // Agents guess shapes (a nested `track: {...}`): say the real one instead of a parse error.
        need!(
            o.contains_key("kind") && o.contains_key("name") && !o.contains_key("track"),
            None,
            "addTrack takes kind (video, audio or caption) and name at the top level: {{op: addTrack, sequence, kind, name, id?}}. The add_track tool does this for you"
        );
        let id = if nullish(o.get("id")) {
            Value::String(new_id("t"))
        } else {
            o["id"].clone()
        };
        let Some(id) = str_of(Some(&id)).map(str::to_string) else {
            return Err(invalid("track id must be a non-empty string", None));
        };
        need!(
            !self.seq(&seq).tracks.iter().any(|t| t.id == id),
            None,
            "track {id} already exists"
        );
        // The batch's inverse brings tracks back before it takes any away, so one id cannot be both.
        need!(
            !self.removed_tracks.contains(&(seq.clone(), id.clone())),
            None,
            "track {id} was removed in this batch: give the new one another id"
        );
        let mut raw = Map::new();
        raw.insert("id".into(), Value::String(id.clone()));
        raw.insert("kind".into(), o.get("kind").cloned().unwrap_or(Value::Null));
        raw.insert("name".into(), o.get("name").cloned().unwrap_or(Value::Null));
        raw.insert("muted".into(), Value::Bool(false));
        raw.insert("items".into(), Value::Array(vec![]));
        let mut track: Track =
            parse_json(Value::Object(raw)).map_err(|e| invalid(format!("track: {e}"), None))?;
        if o.contains_key("patch") {
            track = patched_track(&track, o.get("patch"))?.0;
        }
        let locked = track.locked;
        let at = track_place(&self.seq(&seq).tracks, o)?;
        self.st.sequences[&seq].tracks.insert(at, track);
        self.journal.push(Undo::TrackInserted {
            seq: seq.clone(),
            at,
        });
        self.index.remove(&seq);
        self.mark_dirty(&seq);
        let mut inverse = vec![];
        if locked {
            inverse.push(Op::SetTrack {
                sequence: seq.clone(),
                track: id.clone(),
                patch: Box::new(TrackPatch {
                    locked: Some(false),
                    ..Default::default()
                }),
            });
        }
        inverse.push(Op::RemoveTrack {
            sequence: seq,
            track: id,
            items: None,
        });
        Ok(inverse)
    }

    /// Removes a track with its items: they go to `log` like deleted ones, so the inverse adds the track, then
    /// restores them.
    fn remove_track(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let seq = self.seq_id(o.get("sequence"))?;
        let i = self.track_idx(&seq, o.get("track"))?;
        let t = &self.seq(&seq).tracks[i];
        check_track_lock(t)?;
        let bad = || invalid("items must give each item its version", None);
        let mut seen: Option<HashMap<&str, i64>> = None;
        if let Some(v) = o.get("items") {
            for (id, v) in v.as_object().ok_or_else(bad)? {
                let version = int_of(v).ok_or_else(bad)?;
                seen.get_or_insert_default().insert(id, version);
            }
            seen.get_or_insert_default();
        }
        for it in &t.items {
            let version = seen.as_ref().map(|s| s.get(it.id()).copied());
            if version == Some(None) {
                return Err(OpError::new(
                    codes::STALE_VERSION,
                    format!(
                        "item {} came onto track {} ({}) since",
                        it.id(),
                        t.name,
                        t.id
                    ),
                    Some(it.id()),
                ));
            }
            self.check_access(version.flatten(), it)?;
        }
        let (after, before) = beside_of(&self.seq(&seq).tracks, i);
        let t = self.st.sequences[&seq].tracks.remove(i);
        self.index.remove(&seq);
        self.mark_dirty(&seq);
        for it in &t.items {
            self.note(&seq, it.id(), Some((t.id.clone(), it.clone())));
            self.touched.shift_remove(it.id());
        }
        self.removed_tracks.insert((seq.clone(), t.id.clone()));
        let patch = TrackPatch {
            muted: t.muted.then_some(true),
            solo: t.solo.then_some(true),
            ripple: (!t.ripple).then_some(false),
            height: t.height.map(Some),
            color: t.color.clone().map(Some),
            group: t.group.clone().map(Some),
            volume_db: t.volume_db.map(Some),
            pan: t.pan.map(Some),
            duck: t.duck.clone().map(Some),
            look: t.look.clone().map(Some),
            ..Default::default()
        };
        let inv = Op::AddTrack {
            sequence: seq.clone(),
            kind: t.kind,
            name: t.name.clone(),
            id: Some(t.id.clone()),
            patch: (patch != TrackPatch::default()).then(|| Box::new(patch)),
            index: Some(i),
            after,
            before,
        };
        self.journal.push(Undo::TrackRemoved {
            seq,
            at: i,
            track: t,
        });
        Ok(vec![inv])
    }

    fn move_track(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let seq = self.seq_id(o.get("sequence"))?;
        let from = self.track_idx(&seq, o.get("track"))?;
        need!(o.contains_key("index"), None, "moveTrack needs an index");
        // Checked before the track is taken out: nothing below can fail.
        insert_at(o.get("index"), 0)?;
        let (after, before) = beside_of(&self.seq(&seq).tracks, from);
        let tracks = &mut self.st.sequences[&seq].tracks;
        let t = tracks.remove(from);
        let track = t.id.clone();
        let to = track_place(tracks, o).unwrap_or(from);
        tracks.insert(to, t);
        self.journal.push(Undo::TrackMoved {
            seq: seq.clone(),
            from,
            to,
        });
        self.index.remove(&seq);
        self.mark_dirty(&seq);
        Ok(vec![Op::MoveTrack {
            sequence: seq,
            track,
            index: from,
            after,
            before,
        }])
    }

    /// Sets a track's fields; the inverse sets the old values of the same fields back.
    fn set_track(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let seq = self.seq_id(o.get("sequence"))?;
        let ti = self.track_idx(&seq, o.get("track"))?;
        let old = &self.seq(&seq).tracks[ti];
        let id = old.id.clone();
        let (next, back) = patched_track(old, o.get("patch"))?;
        let old = old.with_items(vec![]);
        let t = &mut self.st.sequences[&seq].tracks[ti];
        let items = std::mem::take(&mut t.items);
        *t = Track { items, ..next };
        self.journal.push(Undo::TrackSet {
            seq: seq.clone(),
            at: ti,
            old,
        });
        self.mark_dirty(&seq);
        Ok(vec![Op::SetTrack {
            sequence: seq,
            track: id,
            patch: Box::new(back),
        }])
    }

    /// Sets the sequence's master fader (0 and null: absent); the inverse sets the old one back.
    fn set_master(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let seq = self.seq_id(o.get("sequence"))?;
        let (min, max) = crate::sound::FADER_DB;
        let db = match o.get("volumeDb") {
            Some(Value::Null) => None,
            Some(v) if v.as_f64().is_some_and(|v| (min..=max).contains(&v)) => v.as_f64(),
            _ => {
                return Err(invalid(
                    format!("volumeDb must be a number of decibels from {min} to {max}, or null"),
                    None,
                ));
            }
        };
        let s = &mut self.st.sequences[&seq];
        let old = std::mem::replace(&mut s.master_db, db.filter(|v| *v != 0.0));
        self.journal.push(Undo::MasterSet {
            seq: seq.clone(),
            old,
        });
        self.mark_dirty(&seq);
        Ok(vec![Op::SetMaster {
            sequence: seq,
            volume_db: old,
        }])
    }

    /// Sets the loudness of the export; null: the mix's own.
    fn set_loudness(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let (min, max) = crate::sound::LOUDNESS;
        let lufs = match o.get("lufs") {
            Some(Value::Null) => None,
            Some(v) if v.as_f64().is_some_and(|v| (min..=max).contains(&v)) => v.as_f64(),
            _ => {
                return Err(invalid(
                    format!("lufs must be a number from {min} to {max}, or null"),
                    None,
                ));
            }
        };
        let now = crate::Settings {
            loudness_lufs: lufs.unwrap_or(crate::sound::LOUDNESS_FIRST),
            as_mixed: lufs.is_none().then_some(true),
        };
        let old = std::mem::replace(&mut self.st.project.settings, now);
        let inverse = Op::SetLoudness {
            lufs: old.export_loudness(),
        };
        self.journal.push(Undo::SettingsSet(old));
        Ok(vec![inverse])
    }

    fn add_item(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let seq = self.seq_id(o.get("sequence"))?;
        let ti = self.track_idx(&seq, o.get("track"))?;
        check_track_lock(&self.seq(&seq).tracks[ti])?;
        let Some(raw) = o.get("item").and_then(Value::as_object) else {
            return Err(invalid("addItem needs an item", None));
        };
        let id = if nullish(raw.get("id")) {
            Value::String(new_id("i"))
        } else {
            raw["id"].clone()
        };
        let Some(id) = str_of(Some(&id)).map(str::to_string) else {
            return Err(invalid("item id must be a non-empty string", None));
        };
        if self.item_id_taken(&id) {
            return Err(invalid(format!("item id {id} already exists"), Some(&id)));
        }
        let mut m = raw.clone();
        m.insert("id".into(), Value::String(id.clone()));
        m.insert("version".into(), Value::from(1));
        let item = item_from(in_step(m), &id)?;
        let t = &self.seq(&seq).tracks[ti];
        check_kind(&item, t.kind, &t.id)?;
        self.check_source(&seq, &item, 0)?;
        self.note(&seq, &id, None);
        self.insert_item(&seq, ti, item)?;
        self.touched.insert(id, 1);
        Ok(vec![])
    }

    fn restore_items(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let Some(entries) = o.get("items").and_then(Value::as_array) else {
            return Err(invalid("restoreItems needs an items array", None));
        };
        struct Plan<'v> {
            e: &'v Map<String, Value>,
            id: String,
            seq: String,
            found: Option<(usize, Item)>,
        }
        // Phase 1: check every target, then detach the ones that exist.
        let mut plan: Vec<Plan> = Vec::with_capacity(entries.len());
        let mut seen = HashSet::new();
        for e in entries {
            let Some((e, id)) = e
                .as_object()
                .and_then(|m| str_of(m.get("id")).map(|id| (m, id.to_string())))
            else {
                return Err(invalid("restoreItems entries need an id", None));
            };
            need!(
                seen.insert(id.clone()),
                Some(&id),
                "item {id} appears twice in restoreItems"
            );
            let expect = match e.get("expect") {
                None => None,
                Some(v) => {
                    Some(int_of(v).ok_or_else(|| invalid("expect must be an integer", Some(&id)))?)
                }
            };
            let seq = self.seq_id(e.get("sequence"))?;
            let found = self
                .locate(&seq, &id)
                .map(|(ti, ii)| (ti, self.seq(&seq).tracks[ti].items[ii].clone()));
            if let Some((_, item)) = &found {
                self.check_access(expect, item)?;
                // A put without expect re-creates a deleted item; if the id exists again it is someone else's.
                if expect.is_none() && e.contains_key("put") {
                    return Err(OpError::new(
                        codes::STALE_VERSION,
                        format!(
                            "item {id} was re-created (version {}); it will not be overwritten",
                            item.version()
                        ),
                        Some(&id),
                    ));
                }
            } else if expect.is_some() {
                return Err(not_found(
                    format!("item {id} not found in sequence {seq}"),
                    Some(&id),
                ));
            } else {
                need!(
                    e.contains_key("put"),
                    Some(&id),
                    "item {id} not found in sequence {seq}"
                );
            }
            plan.push(Plan { e, id, seq, found });
        }
        for p in &plan {
            let Some((ti, item)) = &p.found else { continue };
            let track_id = self.seq(&p.seq).tracks[*ti].id.clone();
            self.note(&p.seq, &p.id, Some((track_id, item.clone())));
            self.remove_item(&p.seq, *ti, &p.id, item.start())?;
            self.touched.shift_remove(&p.id);
        }
        // Phase 2: insert snapshots with server-computed versions (R14, R17).
        for p in &plan {
            let put = p.e.get("put");
            if !truthy(put) {
                continue;
            }
            let id = p.id.as_str();
            let put = put.and_then(Value::as_object);
            let snap = put.and_then(|m| m.get("item")).and_then(Value::as_object);
            let (Some(put), Some(snap)) = (put, snap) else {
                return Err(invalid(
                    format!("restoreItems put for {id} must carry item {id}"),
                    Some(id),
                ));
            };
            need!(
                snap.get("id").and_then(Value::as_str) == Some(id),
                Some(id),
                "restoreItems put for {id} must carry item {id}"
            );
            let ti = self.track_idx(&p.seq, put.get("track"))?;
            let base = match &p.found {
                Some((_, item)) => Some(item.version()),
                None => snap.get("version").and_then(int_of),
            };
            let Some(base) = base else {
                return Err(invalid(
                    format!("item {id} snapshot has no version"),
                    Some(id),
                ));
            };
            let mut m = snap.clone();
            m.insert("version".into(), Value::from(base + 1));
            let item = item_from(m, id)?;
            if p.found.is_none() {
                if self.item_id_taken(id) {
                    return Err(invalid(format!("item id {id} already exists"), Some(id)));
                }
                self.note(&p.seq, id, None);
            }
            let t = &self.seq(&p.seq).tracks[ti];
            check_kind(&item, t.kind, &t.id)?;
            // It was so before: an undo is not refused for a file that got shorter since.
            self.check_source(&p.seq, &item, i64::MAX)?;
            let version = item.version();
            self.insert_item(&p.seq, ti, item)?;
            self.touched.insert(id.to_string(), version);
        }
        Ok(vec![])
    }

    fn move_item(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let (seq, ti, item, _) = self.item_op(o)?;
        let start = o.get("start").and_then(int_of).filter(|s| *s >= 0);
        let Some(start) = start else {
            return Err(invalid(
                "start must be a non-negative integer frame",
                Some(item.id()),
            ));
        };
        let to = match o.get("track") {
            None => ti,
            Some(v) => self.track_idx(&seq, Some(v))?,
        };
        check_track_lock(&self.seq(&seq).tracks[to])?;
        let mut next = item.clone();
        next.set_start(start);
        self.replace(&seq, ti, item, next, to)?;
        Ok(vec![])
    }

    fn trim_item(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let (seq, ti, item, _) = self.item_op(o)?;
        let id = item.id().to_string();
        let edge = o.get("edge").and_then(Value::as_str);
        need!(
            edge == Some("start") || edge == Some("end"),
            Some(&id),
            "edge must be 'start' or 'end'"
        );
        let Some(to) = o.get("to").and_then(int_of) else {
            return Err(invalid("to must be an integer frame", Some(&id)));
        };
        need!(
            to >= 0,
            Some(&id),
            "cannot trim {id} to frame {to}: before the timeline start"
        );
        let end = item.end();
        let mut next = item.clone();
        // A clip with speed keeps its map: a trim changes its length, and a start trim the speed frames before its
        // first frame (`speed_cut`), never its keys; `replace` then sets the range it shows.
        if edge == Some("start") {
            need!(to < end, Some(&id), "trim would leave {id} empty");
            match &mut next {
                Item::Clip(c) if c.speed.is_some() => {
                    let cut = c.speed_cut.unwrap_or(0).saturating_add(to - c.start);
                    (c.start, c.duration, c.speed_cut) = (to, Some(end - to), speed_cut_of(cut));
                }
                Item::Clip(c) => (c.r#in, c.start) = (c.r#in + (to - c.start), to),
                Item::Sequence(c) => (c.r#in, c.start) = (c.r#in + (to - c.start), to),
                // Keeps its place in the scene; trimmed back past the scene's beginning, it starts there.
                Item::Scene(c) => {
                    (c.r#in, c.start, c.duration) = ((c.r#in + (to - c.start)).max(0), to, end - to)
                }
                Item::Caption(c) => {
                    c.words = c.words.as_deref().map(|w| shift_words(w, c.start - to));
                    (c.start, c.duration) = (to, end - to);
                }
                Item::Blur(c) => (c.start, c.duration) = (to, end - to),
                Item::Adjustment(c) => {
                    c.set_in(c.r#in.unwrap_or(0) + (to - c.start));
                    (c.start, c.duration) = (to, end - to);
                }
            }
        } else {
            need!(to > item.start(), Some(&id), "trim would leave {id} empty");
            match &mut next {
                Item::Clip(c) if c.speed.is_some() => c.duration = Some(to - c.start),
                Item::Clip(c) => c.out = c.r#in + (to - c.start),
                Item::Sequence(c) => c.out = c.r#in + (to - c.start),
                Item::Scene(c) => c.duration = to - c.start,
                Item::Caption(c) => c.duration = to - c.start,
                Item::Blur(c) => c.duration = to - c.start,
                Item::Adjustment(c) => c.duration = to - c.start,
            }
        }
        self.replace(&seq, ti, item, next, ti)?;
        Ok(vec![])
    }

    fn split_item(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let (seq, ti, item, _) = self.item_op(o)?;
        let id = item.id().to_string();
        let Some(at) = o.get("at").and_then(int_of) else {
            return Err(invalid("at must be an integer frame", Some(&id)));
        };
        let end = item.end();
        need!(
            at > item.start() && at < end,
            Some(&id),
            "split point {at} is not strictly inside {id} [{},{end})",
            item.start()
        );
        let right_id = if nullish(o.get("rightId")) {
            Value::String(new_id("i"))
        } else {
            o["rightId"].clone()
        };
        let Some(right_id) = str_of(Some(&right_id)).map(str::to_string) else {
            return Err(invalid("rightId must be a non-empty string", Some(&id)));
        };
        if self.item_id_taken(&right_id) {
            return Err(invalid(
                format!("item id {right_id} already exists"),
                Some(&right_id),
            ));
        }
        // Subject on top: every copy of a clip that reaches past the split point is split too (or, starting at or after
        // it, moves to the new piece), so each piece keeps its copy. Its right half is named by [`copy_right_id`], so a
        // replay makes the same ids. A copy held by someone else refuses the split, as a speed edit's mirror does. TS
        // `splitItem`.
        let mut copies: Vec<ClipItem> = Vec::new();
        if let Item::Clip(c) = &item {
            for t in &self.seq(&seq).tracks {
                for it in &t.items {
                    if let Item::Clip(k) = it
                        && k.linked_to.as_deref() == Some(c.id.as_str())
                        && k.id != c.id
                        && it.end() > at
                    {
                        check_track_lock(t)?;
                        copies.push(k.clone());
                    }
                }
            }
        }
        for c in &copies {
            self.check_access(None, &Item::Clip(c.clone()))?;
        }
        for c in &copies {
            let cid = copy_right_id(&right_id, &c.id);
            if c.start < at && self.item_id_taken(&cid) {
                return Err(invalid(
                    format!(
                        "item id {cid} already exists, so linked copy {} cannot be split with {id}",
                        c.id
                    ),
                    Some(&cid),
                ));
            }
        }
        let (left, mut right) = split_pieces(self.seq(&seq), &item, at, &right_id);
        right.set_version(1);
        self.replace(&seq, ti, item, left, ti)?;
        let r = validated(in_step_item(right), &right_id)?;
        self.note(&seq, &right_id, None);
        self.insert_item(&seq, ti, r)?;
        self.touched.insert(right_id.clone(), 1);
        for c in copies {
            let Some((cti, _)) = self.locate(&seq, &c.id) else {
                continue;
            };
            if c.start >= at {
                let mut moved = c.clone();
                moved.linked_to = Some(right_id.clone());
                self.replace(&seq, cti, Item::Clip(c), Item::Clip(moved), cti)?;
                continue;
            }
            let cid = copy_right_id(&right_id, &c.id);
            let (cl, cr) = split_pieces(self.seq(&seq), &Item::Clip(c.clone()), at, &cid);
            self.replace(&seq, cti, Item::Clip(c), cl, cti)?;
            let mut cr = in_step_item(cr);
            if let Item::Clip(k) = &mut cr {
                k.linked_to = Some(right_id.clone());
            }
            cr.set_version(1);
            let cr = validated(cr, &cid)?;
            self.note(&seq, &cid, None);
            self.insert_item(&seq, cti, cr)?;
            self.touched.insert(cid, 1);
        }
        Ok(vec![])
    }

    fn set_item(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let (seq, ti, item, _) = self.item_op(o)?;
        let id = item.id().to_string();
        let Some(patch) = o.get("patch").and_then(Value::as_object) else {
            return Err(invalid("setItem needs a patch", Some(&id)));
        };
        let allowed: &[&str] = match item {
            Item::Clip(_) => &[
                "volumeDb",
                "transform",
                "color",
                "effects",
                "mask",
                "chroma",
                "steady",
                "shapes",
                "asset",
                "in",
                "out",
                "audio",
                "linkedTo",
                "link",
                "sound",
                "beats",
                "speed",
                "speedFrom",
                "speedCut",
                "duration",
                "smooth",
                "transition",
                "fadeIn",
                "fadeOut",
                "soundFadeIn",
                "soundFadeOut",
            ],
            Item::Scene(_) => &[
                "transform",
                "props",
                "in",
                "shapes",
                "transition",
                "fadeIn",
                "fadeOut",
            ],
            Item::Caption(_) => &["text", "style", "look", "words"],
            Item::Sequence(_) => &[],
            Item::Blur(_) => &["region", "kind", "strength"],
            Item::Adjustment(_) => &["color", "effects", "shapes"],
        };
        // A new source comes with its range (the old in/out mean nothing in another file).
        let source_keys = ["asset", "in", "out"]
            .iter()
            .filter(|k| patch.contains_key(**k))
            .count();
        need!(
            !matches!(item, Item::Clip(_)) || source_keys == 0 || source_keys == 3,
            Some(&id),
            "asset, in and out are set together"
        );
        let mut next = to_map(&item);
        for (k, v) in patch {
            need!(
                allowed.contains(&k.as_str()),
                Some(&id),
                "{k} cannot be set on a {} item",
                item.type_name()
            );
            if k == "transform" {
                let Some(tp) = v.as_object() else {
                    return Err(invalid("transform patch must be an object", Some(&id)));
                };
                let mut t = next
                    .get("transform")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                t.extend(tp.iter().map(|(k, v)| (k.clone(), v.clone())));
                next.insert("transform".into(), Value::Object(t));
            } else if k == "color" {
                // An object merged shallowly into the current colour block: a null in it takes that field away (and the
                // block with its last one); null removes the block.
                if v.is_null() {
                    next.remove("color");
                } else {
                    let Some(cp) = v.as_object() else {
                        return Err(invalid("color patch must be an object or null", Some(&id)));
                    };
                    let mut c = next
                        .get("color")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    c.extend(cp.iter().map(|(k, v)| (k.clone(), v.clone())));
                    let had = c.len();
                    c.retain(|_, v| !v.is_null());
                    if c.is_empty() && had > 0 {
                        next.remove("color");
                    } else {
                        next.insert("color".into(), Value::Object(c));
                    }
                }
            } else if k == "sound" {
                // Merged like a colour block; a 0, false or null takes a setting off, and no block is left empty.
                need!(
                    v.is_null() || v.is_object(),
                    Some(&id),
                    "sound patch must be an object or null"
                );
                let mut s = next.remove("sound").unwrap_or_default();
                let mut s = std::mem::take(&mut s)
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                match v.as_object() {
                    Some(p) => s.extend(p.iter().map(|(k, v)| (k.clone(), v.clone()))),
                    None => s.clear(),
                }
                s.retain(|_, v| {
                    !v.is_null() && v.as_f64() != Some(0.0) && v != &Value::Bool(false)
                });
                if !s.is_empty() {
                    next.insert("sound".into(), Value::Object(s));
                }
            } else if k == "beats" && (v.is_null() || v == &Value::Bool(false)) {
                next.remove("beats");
            } else if k == "shapes" && v.as_array().is_some_and(Vec::is_empty) {
                next.remove(k);
            } else if v.is_null()
                && (k == "mask"
                    || k == "chroma"
                    || k == "steady"
                    || k == "shapes"
                    || k == "look"
                    || k == "words"
                    || k == "linkedTo"
                    || k == "link"
                    || EDGE_FIELDS.contains(&k.as_str())
                    || (k == "in" && matches!(item, Item::Scene(_)))
                    || SPEED_GROUP.contains(&k.as_str()))
            {
                // null takes an optional field away (a scene's in point: back to its beginning).
                next.remove(k);
            } else {
                next.insert(k.clone(), v.clone());
            }
        }
        if let Item::Caption(old) = &item
            && let (Some(words), Some(text)) =
                (&old.words, patch.get("text").and_then(Value::as_str))
            && !patch.contains_key("words")
        {
            match retext(words, text, old.duration) {
                Some(w) => next.insert("words".into(), json!(w)),
                None => next.remove("words"),
            };
        }
        // A line somebody rewrote or gave a look is theirs, no longer what the model wrote.
        if matches!(item, Item::Caption(_))
            && ["text", "style", "look"]
                .iter()
                .any(|k| patch.contains_key(*k))
        {
            next.remove("heard");
        }
        if let Item::Clip(old) = &item {
            // Speed null takes the whole group off; the clip keeps the range it showed (`in`/`out`), ended at the next
            // item on its track when that is closer (no ripple: a lengthened clip ends at the next one). A linked copy
            // follows the original's new end by the mirror.
            if patch.get("speed").is_some_and(Value::is_null) {
                need!(
                    SPEED_GROUP.iter().all(|k| nullish(patch.get(*k))),
                    Some(&id),
                    "speed null removes speedFrom, speedCut and duration too: leave them out"
                );
                for k in SPEED_GROUP {
                    next.remove(k);
                }
                if old.speed.is_some()
                    && let Some(room) = room_after(self.seq(&seq), &id)
                    && (old.out as i128 - old.r#in as i128) > room as i128
                {
                    next.insert("out".into(), Value::from(old.r#in + room));
                }
            }
            // A new source for a clip with speed: the map moves with the range (`speedFrom` by `in - old in`) unless
            // the patch sets `speedFrom` itself, and the range keeps its length (the map shows as many frames of it).
            if let Some(from) = old.speed_from
                && source_keys == 3
                && next.contains_key("speed")
                && !patch.contains_key("speedFrom")
            {
                let (Some(p_in), Some(p_out)) = (
                    patch.get("in").and_then(int_of),
                    patch.get("out").and_then(int_of),
                ) else {
                    return Err(invalid("in and out must be integer frames", Some(&id)));
                };
                let frames = old.out - old.r#in;
                need!(
                    p_out as i128 - p_in as i128 == frames as i128,
                    Some(&id),
                    "clip {id} has speed: its new source range must keep its length (out - in = {frames})"
                );
                let moved = from as i128 + (p_in as i128 - old.r#in as i128);
                let moved = moved.clamp(i64::MIN as i128, i64::MAX as i128) as i64;
                next.insert("speedFrom".into(), Value::from(moved));
            }
        }
        let next = in_step(next);
        // A clip with speed shows the range its map gives: an in/out the map would overwrite is refused, not ignored.
        if matches!(item, Item::Clip(_)) && source_keys == 3 && next.contains_key("speed") {
            let (want_in, want_out) = (js(patch.get("in")), js(patch.get("out")));
            let (shown_in, shown_out) = (js(next.get("in")), js(next.get("out")));
            need!(
                patch.get("in").and_then(int_of) == next.get("in").and_then(int_of)
                    && patch.get("out").and_then(int_of) == next.get("out").and_then(int_of),
                Some(&id),
                "clip {id} has speed, so in and out are the range its speed shows ({shown_in} to {shown_out} here), not {want_in} to {want_out}: leave speedFrom out to move the map with in"
            );
        }
        let mut next = next;
        next.insert("version".into(), Value::from(item.version() + 1));
        let parsed = item_from(next, &id)?;
        if let Some(t) = parsed
            .transition()
            .filter(|_| patch.contains_key("transition"))
        {
            need!(t.to != id, Some(&id), "a transition leads to another item");
            let issue = t
                .settings
                .as_ref()
                .and_then(|s| crate::cuts::cut_settings_issue(&t.kind, s));
            if let Some(issue) = issue {
                return Err(invalid(format!("transition: {issue}"), Some(&id)));
            }
        }
        let had_speed = matches!(&item, Item::Clip(c) if c.speed.is_some());
        let changed = self.replace(&seq, ti, item, parsed, ti)?;
        // Subject on top: a copy follows its original's look, and its timing on a speed edit (not on a trim, a split
        // or a new source: the copy keeps its own asset and the frames it shows). The mirror is part of this edit, so
        // a copy held by someone else refuses the whole edit, exactly as editing that copy would.
        if let Item::Clip(changed) = &changed {
            let look = LOOK_FIELDS.iter().any(|k| patch.contains_key(*k));
            // A new source (asset, in, out) is not a speed edit, even with speedFrom given (Remove object sends it).
            let speed = (had_speed || changed.speed.is_some())
                && source_keys != 3
                && SPEED_GROUP.iter().any(|k| patch.contains_key(*k));
            if look || speed {
                self.mirror_to_copies(&seq, changed, look, speed)?;
            }
        }
        Ok(vec![])
    }

    /// Gives every clip of the sequence that is `linkedTo` the original the original's linked fields. `look`: the
    /// look fields as they are (absent stays absent), every copy replaced. `speed`: the original's timing by
    /// [`speed_mirrored`] (a copy that starts after the original ends, shows another asset, or whose source cannot
    /// show that range, refuses the edit), and a copy it leaves as it is is not touched. Every copy to change is
    /// lock-checked first, then each one's asset and range, in track order, before any is replaced, so a held copy refuses as Locked. A clip linked
    /// to itself is not its own copy. TS `mirrorToCopies`.
    fn mirror_to_copies(
        &mut self,
        seq: &str,
        original: &ClipItem,
        look: bool,
        speed: bool,
    ) -> R<()> {
        let oid = original.id.as_str();
        let mut changes: Vec<(ClipItem, Option<ClipItem>)> = Vec::new();
        for it in self.seq(seq).tracks.iter().flat_map(|t| t.items.iter()) {
            let Item::Clip(copy) = it else { continue };
            if copy.linked_to.as_deref() != Some(oid) || copy.id == oid {
                continue;
            }
            let mut n = copy.clone();
            if look {
                n.transform = original.transform.clone();
                n.color = original.color.clone();
                n.effects = original.effects.clone();
            }
            let next = if speed {
                speed_mirrored(&n, original).map(in_step_clip)
            } else {
                Some(n)
            };
            if speed && !look && next.as_ref().is_some_and(|n| same_speed(n, copy)) {
                continue;
            }
            changes.push((copy.clone(), next));
        }
        for (copy, _) in &changes {
            if let Some((ti, _)) = self.locate(seq, &copy.id) {
                check_track_lock(&self.seq(seq).tracks[ti])?;
            }
            self.check_access(None, &Item::Clip(copy.clone()))?;
        }
        for (copy, next) in &changes {
            let cid = copy.id.as_str();
            let Some(m) = next else {
                return Err(invalid(
                    format!(
                        "linked copy {cid} starts after {oid} ends, so it cannot follow its speed"
                    ),
                    Some(cid),
                ));
            };
            // The map counts the original's frames: a copy of another asset (the original's source was swapped)
            // cannot take it.
            need!(
                !speed || copy.asset == original.asset,
                Some(cid),
                "linked copy {cid} shows {}, not {} as {oid} does, so it cannot follow its speed",
                copy.asset,
                original.asset
            );
            if speed
                && let Some(a) = self.st.project.assets.get(&copy.asset)
                && a.kind != AssetKind::Image
            {
                need!(
                    m.r#in >= 0 && m.out <= a.duration_frames,
                    Some(cid),
                    "linked copy {cid} cannot follow the speed of {oid}: it would show frames {} to {} of {}, which has {}",
                    m.r#in,
                    m.out,
                    a.id,
                    a.duration_frames
                );
            }
        }
        for (copy, next) in changes {
            let Some((ti, _)) = self.locate(seq, &copy.id) else {
                continue;
            };
            let Some(next) = next else { continue };
            self.replace(seq, ti, Item::Clip(copy), Item::Clip(next), ti)?;
        }
        Ok(())
    }

    fn add_marker(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let seq = self.seq_id(o.get("sequence"))?;
        let Some(raw) = o.get("marker").and_then(Value::as_object) else {
            return Err(invalid("addMarker needs a marker", None));
        };
        let id = if nullish(raw.get("id")) {
            Value::String(new_id("m"))
        } else {
            raw["id"].clone()
        };
        let taken = id
            .as_str()
            .is_some_and(|id| self.seq(&seq).markers.iter().any(|m| m.id == id));
        need!(!taken, None, "marker {} already exists", js(Some(&id)));
        let mut m = raw.clone();
        m.insert("id".into(), id);
        let marker: Marker =
            parse_json(Value::Object(m)).map_err(|e| invalid(format!("marker: {e}"), None))?;
        let at = insert_at(o.get("index"), self.seq(&seq).markers.len())?;
        let mid = marker.id.clone();
        self.st.sequences[&seq].markers.insert(at, marker);
        self.journal.push(Undo::MarkerInserted {
            seq: seq.clone(),
            at,
        });
        self.mark_dirty(&seq);
        Ok(vec![Op::RemoveMarker {
            sequence: seq,
            marker: mid,
        }])
    }

    fn marker_idx(&self, seq: &str, v: Option<&Value>) -> R<usize> {
        let found = v
            .and_then(Value::as_str)
            .and_then(|id| self.seq(seq).markers.iter().position(|m| m.id == id));
        found.ok_or_else(|| not_found(format!("marker {} not found", js(v)), None))
    }

    /// Sets a marker's fields; the inverse sets the old values of the same fields back.
    fn set_marker(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let seq = self.seq_id(o.get("sequence"))?;
        let i = self.marker_idx(&seq, o.get("marker"))?;
        let Some(patch) = o.get("patch").and_then(Value::as_object) else {
            return Err(invalid("setMarker needs a patch", None));
        };
        need!(
            !patch.is_empty(),
            None,
            "setMarker needs at least one field to set"
        );
        let old = self.seq(&seq).markers[i].clone();
        let mut next = to_map(&old);
        let mut back = MarkerPatch::default();
        for (k, v) in patch {
            match k.as_str() {
                "at" => back.at = Some(old.at),
                "label" => back.label = Some(old.label.clone()),
                "kind" => back.kind = Some(old.kind),
                "color" => back.color = Some(old.color.clone()),
                _ => return Err(invalid(format!("{k} cannot be set on a marker"), None)),
            }
            if k == "color" && v.is_null() {
                next.remove(k);
            } else {
                next.insert(k.clone(), v.clone());
            }
        }
        let m: Marker =
            parse_json(Value::Object(next)).map_err(|e| invalid(format!("marker: {e}"), None))?;
        self.st.sequences[&seq].markers[i] = m;
        self.mark_dirty(&seq);
        let marker = old.id.clone();
        self.journal.push(Undo::MarkerReplaced {
            seq: seq.clone(),
            at: i,
            old,
        });
        Ok(vec![Op::SetMarker {
            sequence: seq,
            marker,
            patch: back,
        }])
    }

    fn remove_marker(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let seq = self.seq_id(o.get("sequence"))?;
        let i = self.marker_idx(&seq, o.get("marker"))?;
        let m = self.st.sequences[&seq].markers.remove(i);
        self.mark_dirty(&seq);
        let inv = Op::AddMarker {
            sequence: seq.clone(),
            marker: m.clone().into(),
            index: Some(i),
        };
        self.journal.push(Undo::MarkerRemoved {
            seq,
            at: i,
            marker: m,
        });
        Ok(vec![inv])
    }

    fn add_comment(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let seq = self.seq_id(o.get("sequence"))?;
        let Some(raw) = o.get("comment").and_then(Value::as_object) else {
            return Err(invalid("addComment needs a comment", None));
        };
        let id = if nullish(raw.get("id")) {
            Value::String(new_id("c"))
        } else {
            raw["id"].clone()
        };
        let taken = id
            .as_str()
            .is_some_and(|id| self.seq(&seq).comments.iter().any(|c| c.id == id));
        need!(!taken, None, "comment {} already exists", js(Some(&id)));
        let mut m = raw.clone();
        m.insert("id".into(), id);
        let comment: Comment =
            parse_json(Value::Object(m)).map_err(|e| invalid(format!("comment: {e}"), None))?;
        let at = insert_at(o.get("index"), self.seq(&seq).comments.len())?;
        let cid = comment.id.clone();
        self.st.sequences[&seq].comments.insert(at, comment);
        self.journal.push(Undo::CommentInserted {
            seq: seq.clone(),
            at,
        });
        self.mark_dirty(&seq);
        Ok(vec![Op::RemoveComment {
            sequence: seq,
            comment: cid,
        }])
    }

    fn comment_idx(&self, seq: &str, v: Option<&Value>) -> R<usize> {
        let found = v
            .and_then(Value::as_str)
            .and_then(|id| self.seq(seq).comments.iter().position(|c| c.id == id));
        found.ok_or_else(|| not_found(format!("comment {} not found", js(v)), None))
    }

    fn remove_comment(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let seq = self.seq_id(o.get("sequence"))?;
        let i = self.comment_idx(&seq, o.get("comment"))?;
        let c = self.st.sequences[&seq].comments.remove(i);
        self.mark_dirty(&seq);
        let inv = Op::AddComment {
            sequence: seq.clone(),
            comment: c.clone().into(),
            index: Some(i),
        };
        self.journal.push(Undo::CommentRemoved {
            seq,
            at: i,
            comment: c,
        });
        Ok(vec![inv])
    }

    fn set_comment(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let seq = self.seq_id(o.get("sequence"))?;
        let i = self.comment_idx(&seq, o.get("comment"))?;
        let Some(patch) = o.get("patch").and_then(Value::as_object) else {
            return Err(invalid("setComment needs a patch", None));
        };
        let old = self.seq(&seq).comments[i].clone();
        let mut back = CommentPatch::default();
        for k in patch.keys() {
            match k.as_str() {
                "at" => back.at = Some(old.at),
                "status" => back.status = Some(old.status),
                "resolution" => back.resolution = Some(old.resolution.clone()),
                _ => return Err(invalid(format!("{k} cannot be set on a comment"), None)),
            }
        }
        let mut next = to_map(&old);
        next.extend(patch.iter().map(|(k, v)| (k.clone(), v.clone())));
        let c: Comment =
            parse_json(Value::Object(next)).map_err(|e| invalid(format!("comment: {e}"), None))?;
        self.st.sequences[&seq].comments[i] = c;
        self.mark_dirty(&seq);
        let inv = Op::SetComment {
            sequence: seq.clone(),
            comment: old.id.clone(),
            patch: back,
        };
        self.journal.push(Undo::CommentReplaced { seq, at: i, old });
        Ok(vec![inv])
    }

    fn add_asset(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let Some(raw) = o.get("asset").filter(|v| v.is_object()) else {
            return Err(invalid("addAsset needs an asset", None));
        };
        let a: Asset = parse_json(raw.clone()).map_err(|e| invalid(format!("asset: {e}"), None))?;
        need!(
            !self.st.project.assets.contains_key(&a.id),
            None,
            "asset {} already exists",
            a.id
        );
        let id = a.id.clone();
        self.st.project.assets.insert(id.clone(), a);
        self.journal.push(Undo::AssetInserted { id: id.clone() });
        Ok(vec![Op::RemoveAsset { asset: id }])
    }

    fn remove_asset(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let av = o.get("asset");
        let Some((at, id)) = av.and_then(Value::as_str).and_then(|id| {
            self.st
                .project
                .assets
                .get_index_of(id)
                .map(|i| (i, id.to_string()))
        }) else {
            return Err(not_found(format!("asset {} not found", js(av)), None));
        };
        for s in self.st.sequences.values() {
            for t in &s.tracks {
                for it in &t.items {
                    if let Item::Clip(c) = it {
                        need!(
                            c.asset != id,
                            Some(&c.id),
                            "asset {id} is used by item {}",
                            c.id
                        );
                        need!(
                            c.mask.as_ref().is_none_or(|m| m.asset != id),
                            Some(&c.id),
                            "asset {id} is the mask of item {}",
                            c.id
                        );
                    }
                }
            }
        }
        let Some(a) = self.st.project.assets.shift_remove(&id) else {
            unreachable!("asset {id} was found above")
        };
        self.journal.push(Undo::AssetRemoved {
            at,
            id,
            asset: a.clone(),
        });
        Ok(vec![Op::AddAsset { asset: a }])
    }

    fn set_asset(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let av = o.get("asset");
        let Some(old) = av
            .and_then(Value::as_str)
            .and_then(|id| self.st.project.assets.get(id))
            .cloned()
        else {
            return Err(not_found(format!("asset {} not found", js(av)), None));
        };
        let Some(patch) = o.get("patch").and_then(Value::as_object) else {
            return Err(invalid("setAsset needs a patch", None));
        };
        need!(
            !patch.contains_key("id"),
            None,
            "asset id cannot be changed"
        );
        let mut next = to_map(&old);
        let mut back = Map::new();
        for (k, v) in patch {
            // What the asset lacked is given back as null, which takes it away again. (A key no asset has is
            // `undefined` in TS, which JSON, and so the history, drops.)
            let optional = ASSET_OPTIONAL.contains(&k.as_str());
            match next.get(k) {
                Some(ov) => {
                    back.insert(k.clone(), ov.clone());
                }
                None if optional => {
                    back.insert(k.clone(), Value::Null);
                }
                None => {}
            }
            if optional && v.is_null() {
                next.remove(k);
            } else {
                next.insert(k.clone(), v.clone());
            }
        }
        let a: Asset =
            parse_json(Value::Object(next)).map_err(|e| invalid(format!("asset: {e}"), None))?;
        let id = old.id.clone();
        self.st.project.assets[&id] = a;
        self.journal.push(Undo::AssetReplaced {
            id: id.clone(),
            old,
        });
        Ok(vec![Op::SetAsset {
            asset: id,
            patch: back,
        }])
    }

    fn set_look_pin(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let Some(look) = str_of(o.get("look")).map(str::to_string) else {
            return Err(invalid("setLookPin needs a look id", None));
        };
        let Some(raw) = o.get("pin").filter(|v| v.is_object()) else {
            return Err(invalid("setLookPin needs a pin", None));
        };
        let pin: LookPin =
            parse_json(raw.clone()).map_err(|e| invalid(format!("pin: {e}"), None))?;
        let old = self.st.project.look_pins.get(&look).cloned();
        let at = self.st.project.look_pins.get_index_of(&look);
        self.st.project.look_pins.insert(look.clone(), pin);
        self.journal.push(Undo::LookPinReplaced {
            look: look.clone(),
            at,
            old: old.clone(),
        });
        Ok(vec![match old {
            Some(pin) => Op::SetLookPin { look, pin },
            None => Op::RemoveLookPin { look },
        }])
    }

    fn remove_look_pin(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let Some(look) = str_of(o.get("look")).map(str::to_string) else {
            return Err(invalid("removeLookPin needs a look id", None));
        };
        let Some(at) = self.st.project.look_pins.get_index_of(&look) else {
            return Ok(vec![]);
        };
        let old = self.st.project.look_pins.shift_remove(&look);
        self.journal.push(Undo::LookPinReplaced {
            look: look.clone(),
            at: Some(at),
            old: old.clone(),
        });
        Ok(match old {
            Some(pin) => vec![Op::SetLookPin { look, pin }],
            None => vec![],
        })
    }

    fn set_technique_pin(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let Some(technique) = str_of(o.get("technique")).map(str::to_string) else {
            return Err(invalid("setTechniquePin needs a technique id", None));
        };
        let Some(raw) = o.get("pin").filter(|v| v.is_object()) else {
            return Err(invalid("setTechniquePin needs a pin", None));
        };
        let pin: TechniquePin =
            parse_json(raw.clone()).map_err(|e| invalid(format!("pin: {e}"), None))?;
        let old = self.st.project.technique_pins.get(&technique).cloned();
        let at = self.st.project.technique_pins.get_index_of(&technique);
        self.st
            .project
            .technique_pins
            .insert(technique.clone(), pin);
        self.journal.push(Undo::TechniquePinReplaced {
            technique: technique.clone(),
            at,
            old: old.clone(),
        });
        Ok(vec![match old {
            Some(pin) => Op::SetTechniquePin { technique, pin },
            None => Op::RemoveTechniquePin { technique },
        }])
    }

    fn remove_technique_pin(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let Some(technique) = str_of(o.get("technique")).map(str::to_string) else {
            return Err(invalid("removeTechniquePin needs a technique id", None));
        };
        let Some(at) = self.st.project.technique_pins.get_index_of(&technique) else {
            return Ok(vec![]);
        };
        let old = self.st.project.technique_pins.shift_remove(&technique);
        self.journal.push(Undo::TechniquePinReplaced {
            technique: technique.clone(),
            at: Some(at),
            old: old.clone(),
        });
        Ok(match old {
            Some(pin) => vec![Op::SetTechniquePin { technique, pin }],
            None => vec![],
        })
    }

    fn set_style_pin(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let Some(style) = str_of(o.get("style")) else {
            return Err(invalid("setStylePin needs a style id", None));
        };
        let version = o
            .get("version")
            .and_then(int_of)
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| *v >= 1)
            .ok_or_else(|| invalid("setStylePin needs a version of 1 or more", None))?;
        let pin = StylePin {
            id: style.to_string(),
            version,
        };
        let old = self.st.project.style_pin.replace(pin);
        self.journal
            .push(Undo::StylePinReplaced { old: old.clone() });
        Ok(vec![match old {
            Some(old) => Op::SetStylePin {
                style: old.id,
                version: old.version,
            },
            None => Op::RemoveStylePin,
        }])
    }

    fn remove_style_pin(&mut self) -> R<Vec<Op>> {
        let Some(old) = self.st.project.style_pin.take() else {
            return Ok(vec![]);
        };
        self.journal.push(Undo::StylePinReplaced {
            old: Some(old.clone()),
        });
        Ok(vec![Op::SetStylePin {
            style: old.id,
            version: old.version,
        }])
    }

    fn edit_bins(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let edit: crate::bins::BinEdit = parse_json(Value::Object(o.clone()))
            .map_err(|e| invalid(format!("editBins: {e}"), None))?;
        let (next, back) = crate::bins::edit_bins(&self.st.project.bins, &edit)
            .map_err(|id| not_found(format!("folder {id} not found"), None))?;
        if back == Default::default() {
            return Ok(vec![]);
        }
        let old = std::mem::replace(&mut self.st.project.bins, next);
        self.journal.push(Undo::BinsReplaced { old });
        Ok(vec![Op::EditBins(back)])
    }

    fn set_project(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let e = project_edit(o)?;
        let p = &self.st.project;
        let (from, old_fps) = ((p.width, p.height), p.fps);
        let to = (
            e.patch.width.unwrap_or(from.0),
            e.patch.height.unwrap_or(from.1),
        );
        let fps = e.patch.fps.unwrap_or(old_fps);
        let back = ProjectPatch {
            width: (to.0 != from.0).then_some(from.0),
            height: (to.1 != from.1).then_some(from.1),
            fps: (fps != old_fps).then_some(old_fps),
        };
        if back == ProjectPatch::default() {
            return Ok(vec![]);
        }
        let mut durations = IndexMap::new();
        if fps != old_fps {
            need!(
                refit::nothing_placed(self.st.sequences.values()),
                None,
                "the frame rate can only change while the timeline is empty: every clip, marker and comment sits on a frame number"
            );
            for (id, a) in &mut self.st.project.assets {
                let n = e
                    .durations
                    .get(id)
                    .copied()
                    .unwrap_or_else(|| refit::recount(a.duration_frames, old_fps, fps));
                if n == a.duration_frames {
                    continue;
                }
                durations.insert(id.clone(), a.duration_frames);
                self.journal.push(Undo::AssetReplaced {
                    id: id.clone(),
                    old: a.clone(),
                });
                a.duration_frames = n;
            }
        }
        let resized = to != from;
        let mut looks = vec![];
        if resized {
            if !e.as_is {
                let all = self.st.sequences.iter();
                let group = all.filter(|(_, s)| s.size.is_none());
                let group = group.map(|(k, s)| (k.clone(), s.clone())).collect();
                looks = self.resize(&group, from, to, &e.pictures)?;
            }
            // One whose own size is now the project's has none of its own any more.
            let now = Some(FrameSize {
                width: to.0,
                height: to.1,
            });
            let same = self.st.sequences.values().filter(|s| s.size == now);
            for id in same.map(|s| s.id.clone()).collect::<Vec<_>>() {
                looks.push(self.size_sequence(&id, None));
            }
        }
        self.journal.push(Undo::ProjectSet {
            width: from.0,
            height: from.1,
            fps: old_fps,
        });
        let p = &mut self.st.project;
        (p.width, p.height, p.fps) = (to.0, to.1, fps);
        let mut inverse = vec![Op::SetProject {
            patch: back,
            pictures: None,
            as_is: resized,
            durations: (!durations.is_empty()).then_some(durations),
        }];
        inverse.append(&mut looks);
        Ok(inverse)
    }

    /// Fits what is on `sequences` from one frame into another. Returns what puts the looks of their tracks back; the
    /// items are noted.
    fn resize(
        &mut self,
        sequences: &IndexMap<String, Sequence>,
        from: (i64, i64),
        to: (i64, i64),
        pictures: &refit::PictureSizes,
    ) -> R<Vec<Op>> {
        let mut back = vec![];
        for (seq, at, look) in refit::refit_looks(sequences, from, to) {
            let t = &mut self.st.sequences[&seq].tracks[at];
            let old = t.with_items(vec![]);
            t.look = Some(look);
            back.push(Op::SetTrack {
                sequence: seq.clone(),
                track: old.id.clone(),
                patch: Box::new(TrackPatch {
                    look: Some(old.look.clone()),
                    ..Default::default()
                }),
            });
            self.mark_dirty(&seq);
            self.journal.push(Undo::TrackSet { seq, at, old });
        }
        let assets = &self.st.project.assets;
        for (seq, next) in refit::refit_items(sequences, assets, from, to, pictures) {
            let Some((ti, ii)) = self.locate(&seq, next.id()) else {
                continue;
            };
            let old = self.seq(&seq).tracks[ti].items[ii].clone();
            self.check_access(None, &old)?;
            self.replace(&seq, ti, old, next, ti)?;
        }
        Ok(back)
    }

    /// Gives a sequence a size of its own (or none) and nothing else. Returns what puts it back.
    fn size_sequence(&mut self, id: &str, size: Option<FrameSize>) -> Op {
        let old = std::mem::replace(&mut self.st.sequences[id].size, size);
        self.journal.push(Undo::SequenceSized {
            id: id.to_string(),
            old,
        });
        self.mark_dirty(id);
        Op::SetSequence {
            sequence: id.to_string(),
            patch: SequencePatch {
                size: Some(old),
                ..Default::default()
            },
            pictures: None,
            as_is: true,
        }
    }

    fn add_sequence(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let Some(raw) = o.get("sequence").filter(|v| v.is_object()) else {
            return Err(invalid("addSequence needs a sequence", None));
        };
        let seq: Sequence =
            parse_json(raw.clone()).map_err(|e| invalid(format!("sequence: {e}"), None))?;
        need!(
            !self.st.sequences.contains_key(&seq.id),
            None,
            "sequence {} already exists",
            seq.id
        );
        let at = insert_at(o.get("index"), self.st.project.sequence_ids.len())?;
        let id = seq.id.clone();
        let mut empty = seq.clone();
        for t in &mut empty.tracks {
            t.items.clear();
        }
        empty.size = empty.size.filter(|s| *s != self.st.project.size());
        self.st.sequences.insert(id.clone(), empty);
        self.journal.push(Undo::SequenceInserted { id: id.clone() });
        self.index.remove(&id);
        self.mark_dirty(&id);
        // Insert items through the normal path so overlap, id and source rules hold.
        for t in seq.tracks {
            for it in t.items {
                if self.item_id_taken(it.id()) {
                    return Err(invalid(
                        format!("item id {} already exists", it.id()),
                        Some(it.id()),
                    ));
                }
                check_kind(&it, t.kind, &t.id)?;
                self.check_source(&id, &it, 0)?;
                let ti = self.track_idx(&id, Some(&Value::String(t.id.clone())))?;
                self.insert_item(&id, ti, it)?;
            }
        }
        self.st.project.sequence_ids.insert(at, id.clone());
        self.journal.push(Undo::SequenceIdInserted { at });
        if truthy(o.get("main")) {
            self.set_main(id.clone());
        }
        Ok(vec![Op::RemoveSequence { sequence: id }])
    }

    /// Makes `id` the main sequence.
    fn set_main(&mut self, id: String) {
        let old = std::mem::replace(&mut self.st.project.main_sequence, id);
        self.journal.push(Undo::MainSet { old });
    }

    fn set_sequence(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let id = self.seq_id(o.get("sequence"))?;
        let Some(patch) = o.get("patch").and_then(Value::as_object) else {
            return Err(invalid("setSequence needs a patch", None));
        };
        need!(
            !patch.is_empty(),
            None,
            "setSequence needs at least one field to set"
        );
        let as_is = as_is(o)?;
        let (mut name, mut size) = (None, None);
        for (k, v) in patch {
            match k.as_str() {
                "name" => {
                    let given = v.as_str().filter(|n| !n.trim().is_empty());
                    need!(given.is_some(), None, "a sequence needs a name");
                    name = given;
                }
                "size" if v.is_null() => size = Some(None),
                "size" => {
                    let given = v
                        .as_object()
                        .filter(|s| s.keys().all(|k| k == "width" || k == "height"))
                        .ok_or_else(|| {
                            let want =
                                "size must be a width and a height, or null for the project's";
                            invalid(want, None)
                        })?;
                    size = Some(Some(FrameSize {
                        width: side("width", given.get("width"), as_is)?,
                        height: side("height", given.get("height"), as_is)?,
                    }));
                }
                _ => return Err(invalid(format!("{k} cannot be set on a sequence"), None)),
            }
        }
        let mut inverse = vec![];
        if let Some(name) = name {
            let old = std::mem::replace(&mut self.st.sequences[&id].name, name.to_string());
            self.journal.push(Undo::SequenceNamed {
                id: id.clone(),
                old: old.clone(),
            });
            self.mark_dirty(&id);
            inverse.push(Op::SetSequence {
                sequence: id.clone(),
                patch: SequencePatch {
                    name: Some(old),
                    ..Default::default()
                },
                pictures: None,
                as_is: false,
            });
        }
        let Some(size) = size else {
            return Ok(inverse);
        };
        let pictures = picture_sizes(o)?;
        let whole = self.st.project.size();
        let own = size.filter(|s| *s != whole);
        if as_is {
            inverse.push(self.size_sequence(&id, own));
            return Ok(inverse);
        }
        let from = self.st.project.frame_of(self.seq(&id));
        let to = own.unwrap_or(whole);
        if from == to {
            return Ok(inverse);
        }
        let group = one_size(&self.st.sequences, &id);
        let sides = |s: FrameSize| (s.width, s.height);
        let mut looks = self.resize(&group, sides(from), sides(to), &pictures)?;
        for id in group.keys() {
            inverse.push(self.size_sequence(id, own));
        }
        inverse.append(&mut looks);
        Ok(inverse)
    }

    fn remove_sequence(&mut self, o: &Map<String, Value>) -> R<Vec<Op>> {
        let id = self.seq_id(o.get("sequence"))?;
        let main = id == self.st.project.main_sequence;
        let ids = &self.st.project.sequence_ids;
        let next = ids
            .iter()
            .find(|x| **x != id && self.st.sequences.contains_key(*x));
        let Some(next) = next.cloned() else {
            return Err(invalid("the last sequence cannot be removed", None));
        };
        for other in self.st.sequences.values() {
            for t in &other.tracks {
                for it in &t.items {
                    if let Item::Sequence(s) = it {
                        need!(
                            s.sequence != id,
                            Some(&s.id),
                            "sequence {id} is used by item {}",
                            s.id
                        );
                    }
                }
            }
        }
        for it in self.seq(&id).tracks.iter().flat_map(|t| &t.items) {
            self.check_access(None, it)?;
        }
        let Some((at, _, s)) = self.st.sequences.shift_remove_full(&id) else {
            unreachable!("sequence {id} was found above")
        };
        // Its items go like a removed track's: undo brings them back as items (R14), after the sequence itself.
        let mut empty = s.clone();
        for (t, bare) in s.tracks.iter().zip(&mut empty.tracks) {
            for it in &t.items {
                self.note(&id, it.id(), Some((t.id.clone(), it.clone())));
                self.touched.shift_remove(it.id());
            }
            bare.items.clear();
        }
        self.journal.push(Undo::SequenceRemoved {
            at,
            id: id.clone(),
            seq: s,
        });
        let i = self.st.project.sequence_ids.iter().position(|x| *x == id);
        if let Some(i) = i {
            self.st.project.sequence_ids.remove(i);
            self.journal.push(Undo::SequenceIdRemoved {
                at: i,
                id: id.clone(),
            });
        }
        if main {
            self.set_main(next);
        }
        self.mark_dirty(&id);
        self.index.remove(&id);
        Ok(vec![Op::AddSequence {
            sequence: empty,
            index: i,
            main,
        }])
    }

    /// A line from speech is somebody's own once a batch that touches nothing but captions moves, trims or splits it:
    /// `heard` comes off. Along with clips (a cut, a gap closed, a clip dragged with its captions) it only follows them,
    /// and an undo brings a line back as it was. TS `settleHeard`.
    fn settle_heard(&mut self, ops: &[Value]) -> R<()> {
        if ops.iter().any(|o| op_name(o) == "restoreItems") {
            return Ok(());
        }
        let split = ops.iter().any(|o| op_name(o) == "splitItem");
        let mut theirs = Vec::new();
        for (id, e) in &self.log {
            let before = e.before.as_ref().map(|(_, it)| it);
            // An item of a sequence that is gone is in no index.
            let at = item_index(&mut self.index, self.st, &e.sequence).get(id);
            let now = at.and_then(|&t| {
                let items = &self.st.sequences.get(&e.sequence)?.tracks.get(t)?.items;
                Some((t, items.iter().find(|x| x.id() == id)?))
            });
            let (track, c) = match (now, before) {
                (Some((t, Item::Caption(c))), _) => (t, c),
                (None, None | Some(Item::Caption(_))) => continue,
                _ => return Ok(()),
            };
            let same = match before {
                Some(Item::Caption(b)) => {
                    (b.start, b.duration, &b.text) == (c.start, c.duration, &c.text)
                }
                _ => !split,
            };
            if c.heard.is_some() && !same {
                theirs.push((e.sequence.clone(), track, c.clone()));
            }
        }
        for (seq, track, mut c) in theirs {
            c.heard = None;
            self.remove_item(&seq, track, &c.id, c.start)?;
            self.insert_item(&seq, track, Item::Caption(c))?;
        }
        Ok(())
    }

    /// The batch inverse, in three phases:
    ///  1. reversed inverses that bring context back (tracks, assets, sequences, markers, comments);
    ///  2. one coalesced `restoreItems`: each touched item goes back to its pre-batch snapshot with
    ///     `expect` = its version after the batch; items the batch created are deleted;
    ///  3. reversed inverses that remove context the batch added (tracks, assets, sequences).
    fn build_inverse(&mut self, inverses: Vec<Vec<Op>>) -> Vec<Op> {
        let mut before = Vec::new();
        let mut after = Vec::new();
        for ops in inverses.into_iter().rev() {
            for op in ops {
                match inverse_phase(&op) {
                    InversePhase::After => after.push(op),
                    InversePhase::Before => before.push(op),
                }
            }
        }
        let mut entries = Vec::new();
        for (
            id,
            LogEntry {
                sequence,
                before: snap,
            },
        ) in std::mem::take(&mut self.log)
        {
            let fin = self.touched.get(&id).copied();
            if snap.is_none() && fin.is_none() {
                continue; // created and deleted within the batch
            }
            entries.push(RestoreEntry {
                sequence,
                id,
                expect: fin,
                put: snap.map(|(track, item)| RestorePut { track, item }),
            });
        }
        if !entries.is_empty() {
            before.push(Op::RestoreItems { items: entries });
        }
        before.extend(after);
        before
    }
}
