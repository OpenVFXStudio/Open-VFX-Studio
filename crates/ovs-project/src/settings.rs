//! Paste settings: what one clip has (place, colour, effects, sound, speed) put on others, as one plan of `setItem` ops
//! (port of `packages/project/src/settings.ts`, where the rules are written down; both are pinned by
//! `conformance/plan/plan-cases.json`).
use std::collections::HashSet;

use serde_json::{Map, Value, json};

use crate::grade::WHEEL_KEYS;
use crate::keys::{Ease, Key, Keyed, add_key_at, item_key_frame};
use crate::ops::room_after;
use crate::pick::PICK_KEYS;
use crate::plan::{Plan, Stop, Why};
use crate::schema::{AssetKind, ClipItem, Item, Sequence, TrackKind};
use crate::timemap::TimeMap;

/// The parts of a clip's settings, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Setting {
    Place,
    Opacity,
    Crop,
    Color,
    Effects,
    Masks,
    Sound,
    Fades,
    Speed,
}

use Setting::*;

impl Setting {
    pub const ALL: [Setting; 9] = [
        Place, Opacity, Crop, Color, Effects, Masks, Sound, Fades, Speed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Place => "place",
            Opacity => "opacity",
            Crop => "crop",
            Color => "color",
            Effects => "effects",
            Masks => "masks",
            Sound => "sound",
            Fades => "fades",
            Speed => "speed",
        }
    }

    pub fn named(name: &str) -> Option<Setting> {
        Setting::ALL.into_iter().find(|s| s.as_str() == name)
    }

    /// The transform fields of the part, each with what it is when absent.
    fn transform(self) -> Vec<(&'static str, Value)> {
        match self {
            Place => vec![
                ("x", json!(0)),
                ("y", json!(0)),
                ("scale", json!(1)),
                ("rotation", json!(0)),
                ("scaleX", json!(1)),
                ("scaleY", json!(1)),
                ("anchorX", json!(0)),
                ("anchorY", json!(0)),
                ("flipX", json!(false)),
                ("flipY", json!(false)),
            ],
            Opacity => vec![("opacity", json!(1)), ("blend", json!("normal"))],
            Crop => ["cropLeft", "cropRight", "cropTop", "cropBottom"]
                .map(|k| (k, json!(0)))
                .to_vec(),
            _ => vec![],
        }
    }
}

/// A copied item: `track` is the kind of track it is on, `at` where in it a plain value is read (frames from its start;
/// `None` or outside it: its middle).
#[derive(Debug, Clone)]
pub struct SettingsFrom {
    pub item: Item,
    pub track: TrackKind,
    pub at: Option<i64>,
}

/// What the plan asks about an asset: its kind and whether it has sound.
pub type AssetOf<'a> = &'a dyn Fn(&str) -> Option<(AssetKind, bool)>;

const BASIC: [&str; 5] = [
    "exposure",
    "contrast",
    "saturation",
    "temperature",
    "vibrance",
];
const CURVES: [&str; 4] = ["curve", "curveR", "curveG", "curveB"];
const SOUND_FIELDS: [&str; 7] = ["pan", "low", "mid", "high", "even", "clarity", "denoise"];

fn color_fields() -> impl Iterator<Item = &'static str> {
    BASIC
        .into_iter()
        .chain(WHEEL_KEYS)
        .chain(CURVES)
        .chain(["lut", "lutStrength"])
        .chain(PICK_KEYS)
}

/// Whether the item can have that part at all.
pub fn takes(item: &Item, track: TrackKind, part: Setting, asset: AssetOf) -> bool {
    let clip = match item {
        Item::Clip(c) => Some(c),
        _ => None,
    };
    let file = clip.and_then(|c| asset(&c.asset));
    let picture =
        track == TrackKind::Video && file.is_some_and(|(kind, _)| kind != AssetKind::Audio);
    let scene = matches!(item, Item::Scene(_));
    let adjustment = matches!(item, Item::Adjustment(_));
    match part {
        Place | Opacity | Crop => picture || scene,
        Color | Effects => picture || adjustment,
        Masks => picture || scene || adjustment,
        Sound => {
            clip.is_some_and(|c| c.audio != Some(false))
                && file.is_some_and(|(kind, has_audio)| kind == AssetKind::Audio || has_audio)
        }
        Fades => clip.is_some() || scene,
        Speed => file.is_some_and(|(kind, _)| kind != AssetKind::Image),
    }
}

/// Whether the item (as JSON) has anything of that part: a value that is not the one it starts with.
fn has_part(it: &Value, part: Setting) -> bool {
    match part {
        Place | Opacity | Crop => part.transform().iter().any(|(k, plain)| {
            it["transform"]
                .get(*k)
                .is_some_and(|v| !same_plain(v, plain))
        }),
        Color => it.get("color").is_some(),
        Effects => it["effects"].as_array().is_some_and(|e| !e.is_empty()),
        Masks => it.get("chroma").is_some() || it.get("shapes").is_some(),
        Sound => {
            it["volumeDb"].as_f64() != Some(0.0)
                || SOUND_FIELDS
                    .iter()
                    .any(|k| it["sound"][k].as_f64().unwrap_or(0.0) != 0.0)
        }
        Fades => it.get("fadeIn").is_some() || it.get("fadeOut").is_some(),
        Speed => it.get("speed").is_some(),
    }
}

/// The same number, whether written 1 or 1.0, or the same value.
fn same_plain(v: &Value, plain: &Value) -> bool {
    match (v.as_f64(), plain.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => v == plain,
    }
}

fn to_json(item: &Item) -> Value {
    serde_json::to_value(item).unwrap_or_default()
}

/// The copied item each part comes from: the first that has something of it. A part none has is not in the answer.
pub fn settings_of(from: &[SettingsFrom], asset: AssetOf) -> Vec<(Setting, usize)> {
    let raw: Vec<Value> = from.iter().map(|f| to_json(&f.item)).collect();
    Setting::ALL
        .into_iter()
        .filter_map(|part| {
            let i = from
                .iter()
                .zip(&raw)
                .position(|(f, v)| takes(&f.item, f.track, part, asset) && has_part(v, part))?;
            Some((part, i))
        })
        .collect()
}

/// Keys whose frames run backwards (one of the two clips plays in reverse), put in order, the motion between them kept.
/// A held value holds up to the frame before the next key, so it is written as a key there.
fn turned(keys: &[Key]) -> Vec<Key> {
    let mut out = Vec::with_capacity(keys.len());
    for (i, k) in keys.iter().enumerate().rev() {
        let before = i.checked_sub(1).map(|b| &keys[b]);
        let ease = before.and_then(|b| b.ease);
        out.push(Key {
            f: k.f,
            v: k.v,
            ease: ease.map(|e| match e {
                Ease::In => Ease::Out,
                Ease::Out => Ease::In,
                e => e,
            }),
            r#in: k.out,
            out: k.r#in,
        });
        if let Some(b) = before.filter(|b| ease == Some(Ease::Hold) && k.f + 1 < b.f) {
            out.push(Key {
                f: k.f + 1,
                v: b.v,
                ease: Some(Ease::Hold),
                ..Key::default()
            });
        }
    }
    out
}

/// Moves key times of one item onto another, both as they lie on the timeline.
struct Moved<'a> {
    from: &'a Item,
    to: &'a Item,
    /// `from`'s time map, when it has speed.
    map: Option<TimeMap>,
    /// Both play one source frame a frame: a shift is exact, for keys outside what is shown too.
    shift: Option<i64>,
    last: i64,
}

impl<'a> Moved<'a> {
    fn new(from: &'a Item, to: &'a Item) -> Moved<'a> {
        let sped = |i: &Item| matches!(i, Item::Clip(c) if c.speed.is_some());
        let map = match from {
            Item::Clip(c) => c.speed_map().and_then(|m| m.try_prepare().ok()),
            _ => None,
        };
        Moved {
            from,
            to,
            map,
            shift: (!sped(from) && !sped(to))
                .then(|| item_key_frame(to, 0) - item_key_frame(from, 0)),
            last: from.end() - from.start() - 1,
        }
    }

    /// The first and the last key time the old one shows.
    fn ends(&self) -> (i64, i64) {
        (
            item_key_frame(self.from, 0),
            item_key_frame(self.from, self.last),
        )
    }

    /// The key time on the new clip of key time `f`, which the old one shows (else its nearest end).
    fn at(&self, f: i64) -> i64 {
        if let Some(d) = self.shift {
            return f + d;
        }
        let (a, b) = self.ends();
        let on = match &self.map {
            Some(m) => m.timeline_of_key(self.last + 1, f),
            None => Some(f - a),
        };
        let cut = match on {
            Some(t) => t.clamp(0, self.last),
            None if (f - a).abs() <= (f - b).abs() => 0,
            None => self.last,
        };
        item_key_frame(self.to, cut)
    }

    fn keys(&self, list: &[Key]) -> Vec<Key> {
        if let Some(d) = self.shift {
            return list.iter().map(|k| Key { f: k.f + d, ..*k }).collect();
        }
        let (a, b) = self.ends();
        let (lo, hi) = (a.min(b), a.max(b));
        // What it shows and no more: a curve that goes on outside gets a key at that end, so that it is the same up to
        // there.
        let mut whole = list.to_vec();
        if list.iter().any(|k| k.f < lo) {
            whole = add_key_at(&whole, lo);
        }
        if list.iter().any(|k| k.f > hi) {
            whole = add_key_at(&whole, hi);
        }
        let mut shown: Vec<Key> = whole
            .into_iter()
            .filter(|k| (lo..=hi).contains(&k.f))
            .map(|k| Key {
                f: self.at(k.f),
                ..k
            })
            .collect();
        if shown.len() > 1 && shown[0].f > shown[shown.len() - 1].f {
            shown = turned(&shown);
        }
        // A slow clip has several frames of the timeline on one of its source: the later key counts.
        (0..shown.len())
            .filter(|i| shown.get(i + 1).is_none_or(|next| next.f != shown[*i].f))
            .map(|i| shown[i])
            .collect()
    }
}

/// Half up at four places after the point, in both languages.
fn tidy(v: f64) -> f64 {
    (v * 10000.0 + 0.5).floor() / 10000.0
}

/// One copied item's values on their way to another.
struct Values<'a> {
    moved: Moved<'a>,
    /// Its key time where a plain value is read.
    k: f64,
    keys: bool,
}

impl Values<'_> {
    fn num(&self, v: &Value) -> Value {
        if v.get("keys").is_none() {
            return v.clone();
        }
        match serde_json::from_value::<Keyed>(v.clone()) {
            Ok(Keyed::Keys { keys }) if self.keys => json!({ "keys": self.moved.keys(&keys) }),
            Ok(keyed) => json!(Keyed::Num(tidy(keyed.at(self.k)))),
            Err(_) => v.clone(),
        }
    }

    fn all(&self, o: &Value) -> Value {
        let o = o.as_object().into_iter().flatten();
        Value::Object(o.map(|(n, v)| (n.clone(), self.num(v))).collect())
    }

    fn effect(&self, e: &Value) -> Value {
        let mut e = e.clone();
        if is_page(&e) {
            e["settings"] = self.all(&e["settings"]);
            return e;
        }
        // A built-in look is made of its keys: they come along either way.
        let at = e["settings"]["at"].as_i64().unwrap_or(0);
        let length = e["settings"]["length"].as_i64().unwrap_or(1);
        let (a, b) = (self.moved.at(at), self.moved.at(at + length));
        e["settings"]["at"] = json!(a.min(b));
        e["settings"]["length"] = json!((b - a).abs().max(1));
        for (_, list) in e["channels"].as_object_mut().into_iter().flatten() {
            if let Ok(keys) = serde_json::from_value::<Vec<Key>>(list.clone()) {
                *list = json!(self.moved.keys(&keys));
            }
        }
        e
    }
}

fn is_page(e: &Value) -> bool {
    e["effect"].as_str().is_some_and(|n| n.contains('/'))
}

/// The clip's own keys on `to`, the same clip with another file or speed: a patch of what has keys.
pub(crate) fn keys_moved(clip: &ClipItem, to: &ClipItem) -> Map<String, Value> {
    let (from, to) = (Item::Clip(clip.clone()), Item::Clip(to.clone()));
    let moved = Moved::new(&from, &to);
    let mut patch = Map::new();
    if moved.shift == Some(0) {
        return patch;
    }
    let v = Values {
        moved,
        k: 0.0,
        keys: true,
    };
    let was = to_json(&from);
    let keyed = |o: &Value| -> Map<String, Value> {
        let o = o.as_object().into_iter().flatten();
        o.filter(|(_, x)| x.get("keys").is_some())
            .map(|(n, x)| (n.clone(), v.num(x)))
            .collect()
    };
    for block in ["transform", "color"] {
        let has = keyed(&was[block]);
        if !has.is_empty() {
            patch.insert(block.into(), Value::Object(has));
        }
    }
    if was["volumeDb"].get("keys").is_some() {
        patch.insert("volumeDb".into(), v.num(&was["volumeDb"]));
    }
    if let Some(list) = was["effects"].as_array().filter(|l| !l.is_empty()) {
        let list: Vec<Value> = list.iter().map(|e| v.effect(e)).collect();
        patch.insert("effects".into(), json!(list));
    }
    if let Some(list) = was["shapes"].as_array()
        && list.iter().any(|s| !keyed(s).is_empty())
    {
        let list: Vec<Value> = list.iter().map(|s| v.all(s)).collect();
        patch.insert("shapes".into(), json!(list));
    }
    patch
}

/// The plan's patch for one item: everything in one `setItem`, so that a Subject-on-top copy follows in the same op.
/// `None` for a speed the clip cannot have.
fn patch_for(
    target: &Item,
    sources: &[(Setting, &SettingsFrom)],
    keys: bool,
    room: Option<i64>,
) -> Option<Map<String, Value>> {
    let mut patch = Map::new();
    let mut to = target.clone();
    if let (Item::Clip(c), Some((_, s))) = (target, sources.iter().find(|(part, _)| *part == Speed))
        && let Item::Clip(src) = &s.item
        && (src.speed.is_some() || c.speed.is_some())
    {
        let by = c.speed_cut.unwrap_or(0) - src.speed_cut.unwrap_or(0);
        let speed = match &src.speed {
            None => Keyed::Num(1.0),
            Some(Keyed::Num(v)) => Keyed::Num(*v),
            Some(Keyed::Keys { keys }) => Keyed::Keys {
                keys: keys.iter().map(|k| Key { f: k.f + by, ..*k }).collect(),
            },
        };
        let next = c.try_with_speed(speed, room).ok()?;
        match &next.speed {
            None if c.speed.is_some() => {
                patch.insert("speed".into(), Value::Null);
            }
            None => {}
            Some(speed) => {
                patch.insert("speed".into(), json!(speed));
                patch.insert("speedFrom".into(), json!(next.speed_from));
                patch.insert("duration".into(), json!(next.duration));
                if c.speed_cut.is_some() || next.speed_cut.is_some() {
                    patch.insert("speedCut".into(), json!(next.speed_cut));
                }
            }
        }
        to = Item::Clip(next);
    }
    let had = to_json(target);
    for (part, s) in sources {
        let src = to_json(&s.item);
        let len = s.item.end() - s.item.start();
        let cut = s.at.filter(|a| (0..len).contains(a)).unwrap_or(len / 2);
        let v = Values {
            moved: Moved::new(&s.item, &to),
            k: item_key_frame(&s.item, cut) as f64,
            keys,
        };
        // The fields either has, with the copied one's value or `null`.
        let fields =
            |names: &mut dyn Iterator<Item = &'static str>, block: &str| -> Map<String, Value> {
                names
                    .filter(|n| src[block].get(*n).is_some() || had[block].get(*n).is_some())
                    .map(|n| (n.to_string(), v.num(&src[block][n])))
                    .collect()
            };
        match part {
            Place | Opacity | Crop => {
                let t = patch.entry("transform").or_insert_with(|| json!({}));
                for (n, plain) in part.transform() {
                    let mine = src["transform"].get(n);
                    if mine.is_some() || had["transform"].get(n).is_some() {
                        t[n] = v.num(mine.unwrap_or(&plain));
                    }
                }
            }
            Color if src.get("color").is_none() => {
                if had.get("color").is_some() {
                    patch.insert("color".into(), Value::Null);
                }
            }
            Color => {
                let color = fields(&mut color_fields(), "color");
                patch.insert("color".into(), Value::Object(color));
            }
            Effects => {
                let adjusts = matches!(target, Item::Adjustment(_));
                let list: Vec<Value> = src["effects"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|e| !adjusts || !is_page(e))
                    .map(|e| v.effect(e))
                    .collect();
                if !list.is_empty() || had.get("effects").is_some() {
                    patch.insert("effects".into(), json!(list));
                }
            }
            Masks => {
                let either = |k: &str| src.get(k).is_some() || had.get(k).is_some();
                if matches!(target, Item::Clip(_)) && either("chroma") {
                    patch.insert("chroma".into(), src["chroma"].clone());
                }
                if either("shapes") {
                    let shapes = src["shapes"].as_array();
                    let shapes = shapes.map(|l| l.iter().map(|s| v.all(s)).collect::<Vec<_>>());
                    patch.insert("shapes".into(), json!(shapes));
                }
            }
            Sound => {
                patch.insert("volumeDb".into(), v.num(&src["volumeDb"]));
                let sound = fields(&mut SOUND_FIELDS.into_iter(), "sound");
                if !sound.is_empty() {
                    patch.insert("sound".into(), Value::Object(sound));
                }
            }
            Fades => {
                for n in ["fadeIn", "fadeOut"] {
                    if src.get(n).is_some() || had.get(n).is_some() {
                        patch.insert(n.into(), src[n].clone());
                    }
                }
            }
            Speed => {}
        }
    }
    Some(patch)
}

/// Puts the `what` parts of the copied items on the items `to`; `keys`: with their keys, else the values they have at
/// `at`. A part none of the copied has is taken off the others when one of them could have it, so a caller leaves out
/// what [`settings_of`] does not name unless it was asked for.
pub fn paste_settings(
    seq: &Sequence,
    from: &[SettingsFrom],
    to: &[String],
    what: &[Setting],
    keys: bool,
    asset: AssetOf,
) -> Plan {
    let has = settings_of(from, asset);
    let sources: Vec<(Setting, &SettingsFrom)> = Setting::ALL
        .into_iter()
        .filter(|part| what.contains(part))
        .filter_map(|part| {
            let found = has.iter().find(|(p, _)| *p == part).map(|(_, i)| &from[*i]);
            let s = found.or_else(|| from.iter().find(|f| takes(&f.item, f.track, part, asset)))?;
            Some((part, s))
        })
        .collect();
    let mut want: HashSet<&str> = to.iter().map(String::as_str).collect();
    let copied: HashSet<&str> = from.iter().map(|f| f.item.id()).collect();
    if want.iter().any(|id| !copied.contains(id)) {
        want.retain(|id| !copied.contains(id));
    }
    let mut plan = Plan::default();
    for t in &seq.tracks {
        for it in &t.items {
            let follows = matches!(it, Item::Clip(c) if c.linked_to.as_deref().is_some_and(|l| l != c.id && want.contains(l)));
            if !want.contains(it.id()) || follows {
                continue;
            }
            let mine: Vec<_> = sources
                .iter()
                .filter(|(part, _)| takes(it, t.kind, *part, asset))
                .copied()
                .collect();
            if mine.is_empty() {
                continue;
            }
            if t.locked {
                plan.stopped.get_or_insert_with(|| Stop {
                    why: Why::Locked,
                    track: Some(t.id.clone()),
                    held: None,
                    item: None,
                    until: None,
                    short: 0,
                });
                continue;
            }
            let Some(patch) = patch_for(it, &mine, keys, room_after(seq, it.id())) else {
                continue;
            };
            if !patch.is_empty() {
                plan.ops.push(json!({ "op": "setItem", "sequence": seq.id, "item": it.id(), "patch": patch, "expect": it.version() }));
            }
        }
    }
    plan
}
