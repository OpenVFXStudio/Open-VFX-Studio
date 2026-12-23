//! Transitions and fades (stage 3 of the pro editor): which cuts play one, where its window lies, what each of its two
//! pictures looks like at a frame and how loud each sound is.
//!
//! A contract in both languages: this repeats `packages/project/src/cuts.ts` operation for operation (same doubles, only
//! `+ - * /`), and both are pinned by `conformance/keys/cuts.json` and the resolve cases.
//!
//! A transition is stored on the item before the cut (`transition`) and names the item after it. It plays while that
//! item starts exactly where this one ends, on the same track; otherwise it waits. During its window both items are
//! drawn, each as a side: the first runs on past its end, the second starts before its beginning. Where their footage
//! has no more frames the nearest one stands still.
use std::collections::HashMap;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::keys::{Ease, Keyed, ease_at};
use crate::ops::State;
use crate::schema::{
    AssetKind, ClipItem, Issues, Item, PageEffect, Project, Schema, Sequence, SettingValue, Track,
    TrackKind, is_effect_path, is_hex_color, join, num, present, setting_name_issue,
};
use crate::timemap::SpeedMap;

/// The transitions OVS draws itself; any other kind is a transition page's path.
pub const TRANSITION_KINDS: [&str; 6] = ["dissolve", "dip", "push", "wipe", "zoom", "whip"];

/// The longest transition or fade, in frames.
pub const CUT_LENGTH_MAX: i64 = 100_000;

pub type CutSettings = IndexMap<String, SettingValue>;

/// Where a transition lies on its cut (absent = centred on it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CutAlign {
    /// Starts at the cut.
    Start,
    /// Ends at it.
    End,
}

/// The transition on the cut at an item's end. `sound: Some(false)`: the sound cuts hard (absent = it crossfades). A
/// setting left out has its kind's default. TS `TransitionSchema`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub to: String,
    pub kind: String,
    #[serde(deserialize_with = "num::de_int")]
    pub length: i64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub align: Option<CutAlign>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub sound: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub settings: Option<CutSettings>,
}

fn check_length(v: i64, is: &mut Issues, path: &str) {
    is.check(v >= 1, path, "Number must be greater than or equal to 1");
    is.check(
        v <= CUT_LENGTH_MAX,
        path,
        &format!("Number must be less than or equal to {CUT_LENGTH_MAX}"),
    );
}

impl Schema for Transition {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(&self.to, &join(path, "to"));
        is.check(
            is_cut_kind(&self.kind) || is_effect_path(&self.kind),
            &join(path, "kind"),
            &format!(
                "a transition is one of {}, or a transition page's path (effects/<name>.html)",
                TRANSITION_KINDS.join(", ")
            ),
        );
        check_length(self.length, is, &join(path, "length"));
        is.check(
            self.sound != Some(true),
            &join(path, "sound"),
            "Invalid literal value, expected false",
        );
        let st = join(path, "settings");
        for (name, v) in self.settings.iter().flatten() {
            if let Some(m) = setting_name_issue(name) {
                is.check(false, &join(&st, name), m);
            }
            is.check(
                !matches!(v, SettingValue::Num(Keyed::Keys { .. })),
                &join(&st, name),
                "Invalid input",
            );
        }
    }
}

/// The checks of what a clip or a scene carries about its edges.
pub(crate) fn check_edges(item: &Item, is: &mut Issues, path: &str) {
    if let Some(t) = item.transition() {
        t.check(is, &join(path, "transition"));
    }
    let (fade_in, fade_out) = item.fades();
    let (sound_in, sound_out) = item.sound_fades();
    for (name, v) in [
        ("fadeIn", fade_in),
        ("fadeOut", fade_out),
        ("soundFadeIn", sound_in),
        ("soundFadeOut", sound_out),
    ] {
        if let Some(v) = v {
            check_length(v, is, &join(path, name));
        }
    }
}

// --- settings ------------------------------------------------------------------------------------------

/// One setting of a transition OVS draws itself. TS `CutSetting`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CutSetting {
    Number {
        name: &'static str,
        min: f64,
        max: f64,
        default: f64,
    },
    Color {
        name: &'static str,
        default: &'static str,
    },
    Choice {
        name: &'static str,
        options: &'static [&'static str],
        default: &'static str,
    },
}

impl CutSetting {
    pub fn name(&self) -> &'static str {
        match self {
            CutSetting::Number { name, .. }
            | CutSetting::Color { name, .. }
            | CutSetting::Choice { name, .. } => name,
        }
    }
}

const FOUR: &[&str] = &["left", "right", "up", "down"];
const EIGHT: &[&str] = &[
    "left",
    "right",
    "up",
    "down",
    "up-left",
    "up-right",
    "down-left",
    "down-right",
];

/// How long the shutter stays open for a transition's own movement, in hundredths of a frame: 50 is a film camera's.
const MOTION_BLUR: CutSetting = CutSetting::Number {
    name: "motionBlur",
    min: 0.0,
    max: 100.0,
    default: 0.0,
};

/// The settings of a kind OVS draws itself (none for others). A direction is the way the pictures (push, whip) or the
/// edge (wipe) move. TS `CUT_SETTINGS`.
pub fn cut_settings(kind: &str) -> &'static [CutSetting] {
    match kind {
        "dip" => &[CutSetting::Color {
            name: "color",
            default: "#000000",
        }],
        "push" => &[
            CutSetting::Choice {
                name: "direction",
                options: FOUR,
                default: "left",
            },
            MOTION_BLUR,
        ],
        "wipe" => &[
            CutSetting::Choice {
                name: "direction",
                options: EIGHT,
                default: "right",
            },
            CutSetting::Number {
                name: "softness",
                min: 0.0,
                max: 100.0,
                default: 0.0,
            },
            MOTION_BLUR,
        ],
        "zoom" => &[
            CutSetting::Number {
                name: "amount",
                min: 10.0,
                max: 300.0,
                default: 80.0,
            },
            MOTION_BLUR,
        ],
        "whip" => &[
            CutSetting::Choice {
                name: "direction",
                options: FOUR,
                default: "left",
            },
            CutSetting::Number {
                name: "blur",
                min: 0.0,
                max: 100.0,
                default: 60.0,
            },
            MOTION_BLUR,
        ],
        _ => &[],
    }
}

pub fn is_cut_kind(kind: &str) -> bool {
    TRANSITION_KINDS.contains(&kind)
}

/// Why a kind cannot take these settings, or `None`. A page's own settings are checked against its header elsewhere. TS
/// `cutSettingsIssue`.
pub fn cut_settings_issue(kind: &str, settings: &CutSettings) -> Option<String> {
    if !is_cut_kind(kind) {
        return None;
    }
    let specs = cut_settings(kind);
    for (name, v) in settings {
        let Some(spec) = specs.iter().find(|s| s.name() == name) else {
            let has = if specs.is_empty() {
                " (it has none)".to_string()
            } else {
                let names: Vec<&str> = specs.iter().map(CutSetting::name).collect();
                format!(" (it has {})", names.join(", "))
            };
            return Some(format!("{kind} has no setting {name}{has}"));
        };
        match spec {
            CutSetting::Number { min, max, .. } => {
                if !matches!(v, SettingValue::Num(Keyed::Num(n)) if n >= min && n <= max) {
                    return Some(format!("{name} must be a number from {min} to {max}"));
                }
            }
            CutSetting::Color { .. } => {
                if !matches!(v, SettingValue::Text(c) if is_hex_color(c)) {
                    return Some(format!("{name} must be a colour like #000000"));
                }
            }
            CutSetting::Choice { options, .. } => {
                if !matches!(v, SettingValue::Text(c) if options.contains(&c.as_str())) {
                    return Some(format!("{name} must be one of {}", options.join(", ")));
                }
            }
        }
    }
    None
}

fn number_of(kind: &str, settings: Option<&CutSettings>, name: &str) -> f64 {
    let spec = cut_settings(kind).iter().find(|s| s.name() == name);
    let Some(CutSetting::Number {
        min, max, default, ..
    }) = spec
    else {
        return 0.0;
    };
    match settings.and_then(|s| s.get(name)) {
        Some(SettingValue::Num(Keyed::Num(v))) => max.min(min.max(*v)),
        _ => *default,
    }
}

fn text_of(kind: &str, settings: Option<&CutSettings>, name: &str) -> String {
    let given = match settings.and_then(|s| s.get(name)) {
        Some(SettingValue::Text(v)) => Some(v.as_str()),
        _ => None,
    };
    match cut_settings(kind).iter().find(|s| s.name() == name) {
        Some(CutSetting::Color { default, .. }) => {
            given.filter(|v| is_hex_color(v)).unwrap_or(default)
        }
        Some(CutSetting::Choice {
            options, default, ..
        }) => given.filter(|v| options.contains(v)).unwrap_or(default),
        _ => "",
    }
    .to_string()
}

// --- which cuts play -----------------------------------------------------------------------------------

/// A transition that plays: its window `[start, end)` and the cut `at`, in frames of the sequence. TS `Cut`.
#[derive(Debug, Clone, Copy)]
pub struct Cut<'a> {
    pub from: &'a Item,
    pub to: &'a Item,
    pub track: &'a Track,
    pub at: i64,
    pub start: i64,
    pub end: i64,
    pub transition: &'a Transition,
}

/// What an item's two ends do. `into`: the transition it comes in with; `out`: the one it leaves with. TS `Edges`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Edges<'a> {
    pub into: Option<Cut<'a>>,
    pub out: Option<Cut<'a>>,
    pub fade_in: Option<i64>,
    pub fade_out: Option<i64>,
    /// Fades of its sound alone.
    pub sound_in: Option<i64>,
    pub sound_out: Option<i64>,
}

impl Item {
    /// The transition on the cut at a clip's or scene's end.
    pub fn transition(&self) -> Option<&Transition> {
        match self {
            Item::Clip(c) => c.transition.as_ref(),
            Item::Scene(s) => s.transition.as_ref(),
            _ => None,
        }
    }

    /// A clip's or scene's fades (in, out), in frames.
    pub fn fades(&self) -> (Option<i64>, Option<i64>) {
        match self {
            Item::Clip(c) => (c.fade_in, c.fade_out),
            Item::Scene(s) => (s.fade_in, s.fade_out),
            _ => (None, None),
        }
    }

    /// The fades (in, out) of a clip's sound alone, in frames.
    pub fn sound_fades(&self) -> (Option<i64>, Option<i64>) {
        match self {
            Item::Clip(c) => (c.sound_fade_in, c.sound_fade_out),
            _ => (None, None),
        }
    }
}

/// Clips and scenes on a video track, clips on an audio track. TS `canCut`.
pub fn can_cut(kind: TrackKind, item: &Item) -> bool {
    match item {
        Item::Clip(_) => kind != TrackKind::Caption,
        Item::Scene(_) => kind == TrackKind::Video,
        _ => false,
    }
}

/// How many frames of a transition `length` long lie before the cut. TS `framesBefore`.
pub fn frames_before(length: i64, align: Option<CutAlign>) -> i64 {
    match align {
        Some(CutAlign::Start) => 0,
        Some(CutAlign::End) => length,
        None => length / 2,
    }
}

/// The transitions of a track that play, in order. A clip too short for its transitions shortens them: with one at each
/// end neither takes more than half of it, unless the other leaves more. TS `trackCuts`.
pub fn track_cuts(track: &Track) -> Vec<Cut<'_>> {
    struct Want<'a> {
        to: &'a Item,
        t: &'a Transition,
        before: i64,
        after: i64,
    }
    if !track.items.iter().any(|it| it.transition().is_some()) {
        return vec![];
    }
    let room = |len: i64, other: i64| (len / 2).max(len - other);
    let wants: Vec<Option<Want>> = track
        .items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let to = track.items.get(i + 1)?;
            let t = it.transition()?;
            if !can_cut(track.kind, it)
                || !can_cut(track.kind, to)
                || t.to != to.id()
                || to.start() != it.end()
            {
                return None;
            }
            let before = frames_before(t.length, t.align);
            Some(Want {
                to,
                t,
                before,
                after: t.length - before,
            })
        })
        .collect();
    let mut out = vec![];
    for (i, w) in wants.iter().enumerate() {
        let Some(w) = w else { continue };
        let from = &track.items[i];
        let at = from.end();
        let prev = i.checked_sub(1).and_then(|p| wants[p].as_ref());
        let next = wants.get(i + 1).and_then(Option::as_ref);
        let before = w
            .before
            .min(room(at - from.start(), prev.map_or(0, |p| p.after)));
        let after = w.after.min(room(
            w.to.end() - w.to.start(),
            next.map_or(0, |n| n.before),
        ));
        if before + after > 0 {
            out.push(Cut {
                from,
                to: w.to,
                track,
                at,
                start: at - before,
                end: at + after,
                transition: w.t,
            });
        }
    }
    out
}

/// What every item with a transition or a fade does at its ends, by its id. A fade waits while a transition plays at its
/// end. A Subject on top copy (`linkedTo`) with nothing of its own at an end does there what its original does. TS
/// `sequenceEdges`.
pub fn sequence_edges(seq: &Sequence) -> HashMap<&str, Edges<'_>> {
    let mut out: HashMap<&str, Edges> = HashMap::new();
    for cut in seq.tracks.iter().flat_map(track_cuts) {
        out.entry(cut.from.id()).or_default().out = Some(cut);
        out.entry(cut.to.id()).or_default().into = Some(cut);
    }
    let mut copies: Vec<&ClipItem> = vec![];
    for t in &seq.tracks {
        for it in t.items.iter().filter(|it| can_cut(t.kind, it)) {
            let len = it.end() - it.start();
            let (fade_in, fade_out) = it.fades();
            if let Some(f) = fade_in
                && out.get(it.id()).is_none_or(|e| e.into.is_none())
            {
                out.entry(it.id()).or_default().fade_in = Some(f.min(len));
            }
            if let Some(f) = fade_out
                && out.get(it.id()).is_none_or(|e| e.out.is_none())
            {
                out.entry(it.id()).or_default().fade_out = Some(f.min(len));
            }
            let (sound_in, sound_out) = it.sound_fades();
            if sound_in.or(sound_out).is_some() {
                let e = out.entry(it.id()).or_default();
                e.sound_in = sound_in.map(|f| f.min(len));
                e.sound_out = sound_out.map(|f| f.min(len));
            }
            if let Item::Clip(c) = it
                && c.linked_to.as_ref().is_some_and(|o| *o != c.id)
            {
                copies.push(c);
            }
        }
    }
    if copies.is_empty() || out.is_empty() {
        return out;
    }
    let originals: HashMap<&str, &Item> = seq
        .tracks
        .iter()
        .flat_map(|t| &t.items)
        .map(|it| (it.id(), it))
        .collect();
    let own = out.clone();
    for copy in copies {
        let id = copy.linked_to.as_deref().unwrap_or_default();
        let (Some(orig), Some(theirs)) = (originals.get(id), own.get(id)) else {
            continue;
        };
        let mine = own.get(copy.id.as_str()).copied().unwrap_or_default();
        if copy.start == orig.start() && mine.into.is_none() && mine.fade_in.is_none() {
            if theirs.into.is_some() {
                out.entry(&copy.id).or_default().into = theirs.into;
            } else if theirs.fade_in.is_some() {
                out.entry(&copy.id).or_default().fade_in = theirs.fade_in;
            }
        }
        if copy.start + copy.len() == orig.end() && mine.out.is_none() && mine.fade_out.is_none() {
            if theirs.out.is_some() {
                out.entry(&copy.id).or_default().out = theirs.out;
            } else if theirs.fade_out.is_some() {
                out.entry(&copy.id).or_default().fade_out = theirs.fade_out;
            }
        }
    }
    out
}

// --- footage past the edges ----------------------------------------------------------------------------

/// Frames `[from, to)` of a clip's source or a scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Footage {
    pub from: i64,
    pub to: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Picture,
    Sound,
}

fn round(v: f64) -> i64 {
    (v + 0.5).floor() as i64
}

/// The frames an item can show: source frames of a clip (those its mask covers), scene frames of a scene. `None`: no
/// end (a still picture). TS `footage`.
pub fn footage(project: &Project, item: &Item, what: Part) -> Option<Footage> {
    let c = match item {
        Item::Clip(c) => c,
        Item::Scene(s) => {
            return Some(Footage {
                from: 0,
                to: s.r#in + s.duration,
            });
        }
        _ => return None,
    };
    let asset = project.assets.get(&c.asset)?;
    if asset.kind == AssetKind::Image {
        return None;
    }
    let (mut from, mut to) = (0, asset.duration_frames.max(c.out));
    let mask = c.mask.as_ref().filter(|_| what == Part::Picture);
    if let Some(m) = mask.and_then(|m| project.assets.get(&m.asset))
        && let (Some(a), Some(b)) = (m.mask_from_sec, m.mask_to_sec)
    {
        from = c.r#in.min(round(a * project.fps).max(0));
        to = c.out.max(to.min(round(b * project.fps)));
    }
    Some(Footage { from, to })
}

/// The frame of its footage an item shows `t` frames after its start (before it: negative), were there no end to it. TS
/// `footageFrame`.
pub fn footage_frame(item: &Item, t: i64) -> i64 {
    match item {
        Item::Clip(c) => match c.speed_map().and_then(|m| m.try_prepare().ok()) {
            Some(tm) => tm.shown_frame(t as f64),
            None => c.r#in + t,
        },
        Item::Scene(s) => s.r#in + t,
        _ => t,
    }
}

/// How many of the `want` frames before an item's start (`before`), or after its end, its footage has. TS `spare`.
pub fn spare(project: &Project, item: &Item, before: bool, want: i64, what: Part) -> i64 {
    let Some(range) = footage(project, item, what) else {
        return want;
    };
    let len = item.end() - item.start();
    let has = |n: i64| {
        let f = footage_frame(item, if before { -n } else { len - 1 + n });
        f >= range.from && f < range.to
    };
    let (mut lo, mut hi) = (0, want);
    while lo < hi {
        let mid = hi - (hi - lo) / 2;
        if has(mid) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// The frames of a transition for which each picture (the first, the second) stands still, for want of footage past its
/// edge. TS `heldFrames`.
pub fn held_frames(project: &Project, cut: &Cut) -> (i64, i64) {
    let (after, before) = (cut.end - cut.at, cut.at - cut.start);
    (
        after - spare(project, cut.from, false, after, Part::Picture),
        before - spare(project, cut.to, true, before, Part::Picture),
    )
}

/// What a clip plays of its source in all, its transitions included: the frames its picture shows (`in..out` and those
/// past its edges), for the media made ahead of it (a reversed file). TS `pictureReach`.
pub fn picture_reach(state: &State, clip: &ClipItem) -> (i64, i64) {
    let own = (clip.r#in, clip.out);
    edges_in(state, clip, |item, e| {
        let parts = picture_parts(item, e);
        let (Some(a), Some(z)) = (parts.first(), parts.last()) else {
            return own;
        };
        reach(&state.project, item, a.start, z.end, Part::Picture)
    })
    .unwrap_or(own)
}

/// The frames a clip's picture is shown on, its transitions included, counted from the clip's start: `(0, len)` without
/// one, and wider with one.
pub fn picture_span(state: &State, clip: &ClipItem) -> (i64, i64) {
    let own = (0, clip.len());
    edges_in(state, clip, |item, e| {
        let parts = picture_parts(item, e);
        let (Some(a), Some(z)) = (parts.first(), parts.last()) else {
            return own;
        };
        let at = item.start();
        (own.0.min(a.start - at), own.1.max(z.end - at))
    })
    .unwrap_or(own)
}

/// A clip as its sound is made (through its time map, with its tone): its map, length and source frames, with what
/// transitions play past its edges. TS `soundReach`.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundReach {
    pub map: Option<SpeedMap>,
    pub len: i64,
    pub range: (i64, i64),
}

pub fn sound_reach(state: &State, clip: &ClipItem) -> SoundReach {
    let own = SoundReach {
        map: clip.speed_map(),
        len: clip.len(),
        range: (clip.r#in, clip.out),
    };
    let reached = edges_in(state, clip, |item, e| {
        let (start, end, _) = sound_part(&state.project, item, e);
        let (len, before) = (end - start, item.start() - start);
        match &own.map {
            Some(m) => SoundReach {
                map: Some(SpeedMap {
                    cut: m.cut - before,
                    ..m.clone()
                }),
                len,
                range: reach(&state.project, item, start, end, Part::Sound),
            },
            None => SoundReach {
                map: None,
                len,
                range: (clip.r#in - before, clip.r#in - before + len),
            },
        }
    });
    reached.unwrap_or(own)
}

/// The source frames `item` shows on frames `start..end` of its sequence, its own among them.
fn reach(project: &Project, item: &Item, start: i64, end: i64, what: Part) -> (i64, i64) {
    let own = match item {
        Item::Clip(c) => (c.r#in, c.out),
        _ => (0, 0),
    };
    let Some(range) = footage(project, item, what) else {
        return own;
    };
    let at = |frame: i64| footage_frame(item, frame - item.start());
    let (first, mut last) = (at(start), at(end - 1));
    if what == Part::Sound {
        // Sound plays on to where the next frame starts.
        let next = at(end);
        last = if next > last { next - 1 } else { next + 1 };
    }
    [first, last].iter().fold(own, |(lo, hi), f| {
        let f = (*f).clamp(range.from, range.to - 1);
        (lo.min(f), hi.max(f + 1))
    })
}

/// `f` of a clip of the project and what it does at its ends; `None` when it does nothing there.
fn edges_in<T>(state: &State, clip: &ClipItem, f: impl FnOnce(&Item, &Edges) -> T) -> Option<T> {
    let mut found = state
        .sequences
        .values()
        .flat_map(|q| q.tracks.iter().flat_map(|t| &t.items).map(move |i| (q, i)));
    let (seq, item) = found.find(|(_, i)| i.id() == clip.id)?;
    sequence_edges(seq).get(item.id()).map(|e| f(item, e))
}

// --- what a layer carries (ovs-render resolve.rs) --------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CutSide {
    From,
    To,
}

/// A layer that is one side of a transition: drawn alone on a picture the size of the frame, and mixed with the other
/// side (the same `id`) as [`cut_look`] says. The window is in frames of the root timeline. TS `LayerCut`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerCut {
    pub id: String,
    pub side: CutSide,
    pub kind: String,
    pub start: i64,
    pub end: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<CutSettings>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RampDir {
    In,
    Out,
}

/// A layer's picture or sound coming in or going out over `[start, end)` (frames of the root timeline). `cross`: the
/// sound of a transition, which keeps two sounds together about as loud as one. TS `Ramp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ramp {
    pub start: i64,
    pub end: i64,
    pub dir: RampDir,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cross: bool,
}

impl Ramp {
    fn new(start: i64, end: i64, dir: RampDir, cross: bool) -> Self {
        Ramp {
            start,
            end,
            dir,
            cross,
        }
    }
}

/// One stretch of an item's picture: before, in or after its transitions. TS `PicturePart`.
#[derive(Debug, Clone, Copy)]
pub struct PicturePart<'a> {
    pub start: i64,
    pub end: i64,
    pub cut: Option<(Cut<'a>, CutSide)>,
}

/// TS `pictureParts`.
pub fn picture_parts<'a>(item: &Item, e: &Edges<'a>) -> Vec<PicturePart<'a>> {
    let from = e.into.map_or(item.start(), |c| c.end);
    let to = e.out.map_or(item.end(), |c| c.start);
    let mut out = vec![];
    if let Some(c) = e.into {
        out.push(PicturePart {
            start: c.start,
            end: from,
            cut: Some((c, CutSide::To)),
        });
    }
    if to > from {
        out.push(PicturePart {
            start: from,
            end: to,
            cut: None,
        });
    }
    if let Some(c) = e.out {
        out.push(PicturePart {
            start: to,
            end: c.end,
            cut: Some((c, CutSide::From)),
        });
    }
    out
}

/// The picture's fades, in frames of the sequence. TS `pictureRamps`.
pub fn picture_ramps(item: &Item, e: &Edges) -> Vec<Ramp> {
    let (start, end) = (item.start(), item.end());
    let mut out = vec![];
    if let Some(f) = e.fade_in {
        out.push(Ramp::new(start, start + f, RampDir::In, false));
    }
    if let Some(f) = e.fade_out {
        out.push(Ramp::new(end - f, end, RampDir::Out, false));
    }
    out
}

/// Where an item's sound runs (`start`, `end`) and how it comes and goes, in frames of the sequence: past the cut for
/// as long as its footage has sound, and its part of the crossfade ends there. TS `soundPart`.
pub fn sound_part(project: &Project, item: &Item, e: &Edges) -> (i64, i64, Vec<Ramp>) {
    let (mut start, mut end) = (item.start(), item.end());
    let mut ramps = vec![];
    let crosses = |c: &Cut| c.transition.sound != Some(false);
    if let Some(c) = e.into.filter(crosses) {
        start -= spare(project, item, true, c.at - c.start, Part::Sound);
        if c.end > start {
            ramps.push(Ramp::new(start, c.end, RampDir::In, true));
        }
    } else if let Some(f) = e.fade_in.or(e.sound_in) {
        // Its own fade, with the picture, goes before one of the sound alone.
        ramps.push(Ramp::new(start, start + f, RampDir::In, false));
    }
    if let Some(c) = e.out.filter(crosses) {
        end += spare(project, item, false, c.end - c.at, Part::Sound);
        if end > c.start {
            ramps.push(Ramp::new(c.start, end, RampDir::Out, true));
        }
    } else if let Some(f) = e.fade_out.or(e.sound_out) {
        ramps.push(Ramp::new(end - f, end, RampDir::Out, false));
    }
    (start, end, ramps)
}

fn unit(v: f64) -> f64 {
    v.clamp(0.0, 1.0)
}

/// A picture's share of its opacity at `frame`: nothing on the first frame of a fade in and on the last of a fade out. TS
/// `rampOpacity`.
pub fn ramp_opacity(ramps: &[Ramp], frame: f64) -> f64 {
    ramps.iter().fold(1.0, |v, r| {
        let t = match r.dir {
            RampDir::In => frame - r.start as f64,
            RampDir::Out => (r.end - 1) as f64 - frame,
        };
        v * unit(t / (r.end - r.start) as f64)
    })
}

/// A sound's gain at `frame` (fractional): a straight line for a fade, a bowed one for a crossfade. TS `rampGain`.
pub fn ramp_gain(ramps: &[Ramp], frame: f64) -> f64 {
    ramps.iter().fold(1.0, |v, r| {
        let t = match r.dir {
            RampDir::In => frame - r.start as f64,
            RampDir::Out => r.end as f64 - frame,
        };
        let p = unit(t / (r.end - r.start) as f64);
        v * if r.cross {
            1.0 - (1.0 - p) * (1.0 - p)
        } else {
            p
        }
    })
}

// --- how the two pictures are put together -------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CutWash {
    pub color: String,
    #[serde(serialize_with = "num::ser")]
    pub amount: f64,
}

/// How many times its scale each picture of a zoom grows to while the shutter is open.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CutTrail {
    #[serde(serialize_with = "num::ser")]
    pub from: f64,
    #[serde(serialize_with = "num::ser")]
    pub to: f64,
}

/// TS `CutLook`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "how", rename_all = "lowercase")]
pub enum CutLook {
    /// The second picture laid over the first: a transition page drew both, and their transparency says what shows.
    Over,
    /// The second picture over the first with weight `mix`, each scaled about the middle of the frame, then `wash` over
    /// both. `trail`: while the shutter is open each grows from its scale to that times this; it is the mean of the
    /// sizes between ([`trail_steps`]).
    Mix {
        #[serde(serialize_with = "num::ser")]
        mix: f64,
        #[serde(serialize_with = "num::ser")]
        from: f64,
        #[serde(serialize_with = "num::ser")]
        to: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        wash: Option<CutWash>,
        #[serde(skip_serializing_if = "Option::is_none")]
        trail: Option<CutTrail>,
    },
    /// The two pictures side by side, the second one following the first in `direction`, moved on by `shift` of a
    /// frame; `blur`: a Gaussian blur along the way, its sigma as a share of the frame.
    Strip {
        direction: String,
        #[serde(serialize_with = "num::ser")]
        shift: f64,
        #[serde(serialize_with = "num::ser")]
        blur: f64,
    },
    /// The second picture uncovered over the first. With `d` running 0 to 1 across the frame in `direction` (to a
    /// corner: the mean of both ways), it has weight `(edge - d) / soft` held to 0..1, or with `soft` 0 all of it where
    /// `d < edge`.
    Wipe {
        direction: String,
        #[serde(serialize_with = "num::ser")]
        edge: f64,
        #[serde(serialize_with = "num::ser")]
        soft: f64,
    },
}

/// The widest whip blur, a share of the frame: three sigmas of it never reach past the two pictures.
const WHIP_BLUR: f64 = 0.08;

/// The blur of a strip whose way goes `at` while the shutter is open: a Gaussian as wide as the mean of all its
/// positions is (a box of the way it goes: its length by the root of 12), together with a blur of its `own`.
fn way_blur(at: &dyn Fn(f64) -> f64, p: f64, open: f64, own: f64) -> f64 {
    let way = at(p + open) - at(p - open);
    // Three sigmas never reach past the two pictures.
    (own * own + (way * way) / 12.0)
        .sqrt()
        .min(at(p).min(1.0 - at(p)) / 3.0)
}

/// How the mean of a picture's sizes from 1 to `trail` is made: it is laid half over itself scaled by the first, what
/// that makes half over itself scaled by the second, and so on: 16 sizes in four steps. TS `trailSteps`.
pub fn trail_steps(trail: f64) -> [f64; 4] {
    [1.0, 2.0, 4.0, 8.0].map(|n| trail.powf(n / 15.0))
}

/// How far a transition has come on `frame` of its window `[start, end)`: the middle of the frame, never 0 or 1. TS
/// `cutProgress`.
pub fn cut_progress(start: i64, end: i64, frame: f64) -> f64 {
    unit((frame - start as f64 + 0.5) / (end - start) as f64)
}

/// How the two pictures of a transition OVS draws itself are put together at `p` of 0..1. A page's path is drawn by the
/// page; until then it dissolves. TS `cutLook`.
pub fn cut_look(kind: &str, settings: Option<&CutSettings>, p: f64) -> CutLook {
    cut_look_in(kind, settings, p, 0.0)
}

/// [`cut_look`] with its motion blur; `frame`: how far the transition comes within one frame. TS `cutLook` with a
/// `frame`.
pub fn cut_look_in(kind: &str, settings: Option<&CutSettings>, p: f64, frame: f64) -> CutLook {
    // The movement goes on while the shutter is open: from `p - open` to `p + open`.
    let open = number_of(kind, settings, "motionBlur") / 200.0 * frame;
    match kind {
        "dip" => {
            let amount = if p < 0.5 { 2.0 * p } else { 2.0 - 2.0 * p };
            CutLook::Mix {
                mix: if p < 0.5 { 0.0 } else { 1.0 },
                from: 1.0,
                to: 1.0,
                wash: Some(CutWash {
                    color: text_of(kind, settings, "color"),
                    amount,
                }),
                trail: None,
            }
        }
        "push" => {
            let at = |q: f64| q * q * (3.0 - 2.0 * q);
            CutLook::Strip {
                direction: text_of(kind, settings, "direction"),
                shift: at(p),
                blur: if open > 0.0 {
                    way_blur(&at, p, open, 0.0)
                } else {
                    0.0
                },
            }
        }
        "wipe" => {
            let soft = number_of(kind, settings, "softness") / 100.0;
            // The mean of an edge on its way is a soft one; with a soft edge of its own the two spreads add up.
            let way = 2.0 * open * (1.0 + soft);
            let wide = if open > 0.0 {
                (soft * soft + way * way).sqrt()
            } else {
                soft
            };
            CutLook::Wipe {
                direction: text_of(kind, settings, "direction"),
                edge: p * (1.0 + soft) + (wide - soft) / 2.0,
                soft: wide,
            }
        }
        "zoom" => {
            let k = number_of(kind, settings, "amount") / 100.0;
            let m = unit((p - 0.3) / 0.4);
            let at = |q: f64| 1.0 + k * q * q;
            // Each from its smaller scale: a picture drawn at that covers whatever the larger ones show.
            let (from, to) = (at(p - open), at(1.0 - p - open));
            CutLook::Mix {
                mix: m * m * (3.0 - 2.0 * m),
                from,
                to,
                wash: None,
                trail: (open > 0.0).then(|| CutTrail {
                    from: at(p + open) / from,
                    to: at(1.0 - p + open) / to,
                }),
            }
        }
        "whip" => {
            let shift = ease_at(Ease::InOut, p);
            let own = (number_of(kind, settings, "blur") / 100.0)
                * WHIP_BLUR
                * 4.0
                * shift
                * (1.0 - shift);
            CutLook::Strip {
                direction: text_of(kind, settings, "direction"),
                shift,
                blur: if open > 0.0 {
                    way_blur(&|q| ease_at(Ease::InOut, q), p, open, own)
                } else {
                    own
                },
            }
        }
        "dissolve" => CutLook::Mix {
            mix: p,
            from: 1.0,
            to: 1.0,
            wash: None,
            trail: None,
        },
        // A page's path: it has drawn its two pictures itself ([`LayerCut::page`]).
        _ => CutLook::Over,
    }
}

impl LayerCut {
    pub fn look(&self, frame: f64) -> CutLook {
        cut_look_in(
            &self.kind,
            self.settings.as_ref(),
            cut_progress(self.start, self.end, frame),
            1.0 / (self.end - self.start) as f64,
        )
    }

    /// Whether a transition page draws the two pictures.
    pub fn is_page(&self) -> bool {
        !is_cut_kind(&self.kind)
    }

    /// The transition page as the last effect page of each clip's chain while the transition plays: an ordinary effect
    /// page that has a number setting `progress` and a choice `side`, which OVS sets ([`Self::page_props`]). TS
    /// `cutPage`.
    pub fn page(&self) -> Option<PageEffect> {
        self.is_page().then(|| PageEffect {
            id: "transition".into(),
            effect: self.kind.clone(),
            on: true,
            settings: self.settings.clone().unwrap_or_default(),
        })
    }

    /// What a transition page is told on `frame`: how far the transition has come, and which of the two pictures it has.
    /// TS `cutPageProps`.
    pub fn page_props(&self, frame: f64) -> [(&'static str, serde_json::Value); 2] {
        let progress = cut_progress(self.start, self.end, frame);
        let side = match self.side {
            CutSide::From => "from",
            CutSide::To => "to",
        };
        [
            ("progress", crate::effect_page::js_value(progress)),
            ("side", side.into()),
        ]
    }

    /// How much larger a side's picture is drawn at `frame` (a zoom). TS `cutScale`.
    pub fn scale(&self, frame: f64) -> f64 {
        if self.kind != "zoom" {
            return 1.0;
        }
        match (self.look(frame), self.side) {
            (CutLook::Mix { from, .. }, CutSide::From) => from,
            (CutLook::Mix { to, .. }, CutSide::To) => to,
            _ => 1.0,
        }
    }
}
