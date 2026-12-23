//! What a change of the project's size does to what is placed in the frame (op `setProject`). The TS twin is refit.ts,
//! which says the rules in words; this repeats it operation for operation and conformance/ops/project-settings.json pins
//! both. Distances are rounded to a thousandth of a pixel and scales to six decimals.
use std::collections::{BTreeSet, HashMap};
use std::f64::consts::PI;

use indexmap::IndexMap;

use crate::caption_look::{CaptionLook, CaptionPlace};
use crate::keys::{Handle, Key, Keyed, item_key_frame};
use crate::schema::{
    Asset, BlurRegion, ClipEffect, ClipItem, Item, PresetEffect, Sequence, Shape, TrackKind,
    Transform,
};

/// The size a video is shown at, where its asset has another: files that are stored on their side (phones).
pub type PictureSizes = IndexMap<String, [f64; 2]>;

type Vec2 = [f64; 2];
const X: usize = 0;
const Y: usize = 1;

const SCALE: f64 = 1e6;
const PIXEL: f64 = 1e3;
/// How far short of the frame's edge still counts as at it, beside the frame's short side: a video model's 832x480 in a
/// 16:9 frame is meant to fill it, and a line that thin beside it would grow into a bar in another shape.
const NEAR: f64 = 1.0 / 40.0;

/// Rounded to `unit` parts of one; never -0.
fn round(v: f64, unit: f64) -> f64 {
    (v * unit + 0.5).floor() / unit + 0.0
}

/// `Math.max` / `Math.min` over a list, as JavaScript gives them for an empty one.
fn most(vs: impl Iterator<Item = f64>) -> f64 {
    vs.fold(f64::NEG_INFINITY, f64::max)
}
fn least(vs: impl Iterator<Item = f64>) -> f64 {
    vs.fold(f64::INFINITY, f64::min)
}

struct Values {
    pos: Vec2,
    scale: f64,
    stretch: Vec2,
    rotation: f64,
    anchor: Vec2,
    crop: [f64; 4],
}

fn values_at(t: &Transform, f: f64) -> Values {
    let at = |v: &Option<Keyed>, d: f64| v.as_ref().map_or(d, |v| v.at(f));
    Values {
        pos: [t.x.at(f), t.y.at(f)],
        scale: t.scale.at(f),
        stretch: [at(&t.scale_x, 1.0), at(&t.scale_y, 1.0)],
        rotation: t.rotation.at(f),
        anchor: [at(&t.anchor_x, 0.0), at(&t.anchor_y, 0.0)],
        crop: [
            at(&t.crop_left, 0.0),
            at(&t.crop_right, 0.0),
            at(&t.crop_top, 0.0),
            at(&t.crop_bottom, 0.0),
        ],
    }
}

/// How far a picture of `pic` is scaled to lie whole in `frame`.
fn fit_of(pic: Vec2, frame: Vec2) -> f64 {
    (frame[X] / pic[X]).min(frame[Y] / pic[Y])
}

/// The cosine and sine of an angle in degrees, exact at the quarter turns, and which quarter turn it is.
fn turn_of(deg: f64) -> (f64, f64, Option<u8>) {
    let d = deg - 360.0 * (deg / 360.0).floor();
    if d == 0.0 {
        (1.0, 0.0, Some(0))
    } else if d == 90.0 {
        (0.0, 1.0, Some(1))
    } else if d == 180.0 {
        (-1.0, 0.0, Some(2))
    } else if d == 270.0 {
        (0.0, -1.0, Some(3))
    } else {
        let a = (d * PI) / 180.0;
        (a.cos(), a.sin(), None)
    }
}

/// Where a picture lies: its drawn size along the frame's sides (unturned for a slanted one) and its middle, from the
/// frame's middle; `arm` is the anchor turned and scaled (as the render's `place` does it).
#[derive(Clone, Copy)]
struct Place {
    size: Vec2,
    at: Vec2,
    arm: Vec2,
}

fn place_of(v: &Values, own: Vec2) -> Place {
    let (c, s, quarter) = turn_of(v.rotation);
    let m = [v.scale * v.stretch[X], v.scale * v.stretch[Y]];
    let arm = [
        m[X] * (v.anchor[X] * c - v.anchor[Y] * s),
        m[Y] * (v.anchor[X] * s + v.anchor[Y] * c),
    ];
    let own = match quarter {
        Some(1 | 3) => [own[Y], own[X]],
        _ => own,
    };
    Place {
        size: [own[X] * m[X].abs(), own[Y] * m[Y].abs()],
        at: [
            v.pos[X] + v.anchor[X] - arm[X],
            v.pos[Y] + v.anchor[Y] - arm[Y],
        ],
        arm,
    }
}

/// Whether the picture (without what is cropped off) covers the whole frame, give or take `NEAR` of its short
/// side.
fn covers(v: &Values, own: Vec2, p: &Place, frame: Vec2) -> bool {
    let m = [v.scale * v.stretch[X], v.scale * v.stretch[Y]];
    if m[X] == 0.0 || m[Y] == 0.0 {
        return false;
    }
    let (c, s, _) = turn_of(v.rotation);
    let slack = frame[X].min(frame[Y]) * NEAR;
    for cx in [-0.5, 0.5] {
        for cy in [-0.5, 0.5] {
            let dx = (cx * frame[X] - p.at[X]) / m[X];
            let dy = (cy * frame[Y] - p.at[Y]) / m[Y];
            let u = dx * c + dy * s;
            let w = dy * c - dx * s;
            let su = slack / m[X].abs().min(m[Y].abs());
            if u < -own[X] / 2.0 + v.crop[0] * own[X] - su
                || u > own[X] / 2.0 - v.crop[1] * own[X] + su
            {
                return false;
            }
            if w < -own[Y] / 2.0 + v.crop[2] * own[Y] - su
                || w > own[Y] / 2.0 - v.crop[3] * own[Y] + su
            {
                return false;
            }
        }
    }
    true
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Fill,
    Whole,
    Placed,
}

/// One clip's picture in the old and the new frame: its fitted size in each, and the new one's share of the old.
struct Refit {
    from: Vec2,
    to: Vec2,
    own: Vec2,
    next: Vec2,
    fit: f64,
}

fn refit_of(pic: Option<Vec2>, from: Vec2, to: Vec2) -> Refit {
    let p = pic.unwrap_or(from);
    let k0 = fit_of(p, from);
    let k1 = fit_of(p, to);
    Refit {
        from,
        to,
        own: [p[X] * k0, p[Y] * k0],
        next: [p[X] * k1, p[Y] * k1],
        fit: k1 / k0,
    }
}

/// What a picture is at a key time, and how much bigger it is drawn in the new frame.
#[derive(Clone, Copy)]
struct Look {
    f: i64,
    kind: Kind,
    ratio: f64,
    plain: bool,
    place: Place,
}

fn sizing(r: &Refit, v: &Values, f: i64) -> Look {
    let place = place_of(v, r.own);
    let (from, to) = (r.from, r.to);
    let plain = turn_of(v.rotation).2.is_some() && v.crop.iter().all(|c| *c == 0.0);
    let look = |kind, ratio| Look {
        f,
        kind,
        ratio,
        plain,
        place,
    };
    let [w, h] = place.size;
    if covers(v, r.own, &place, from) {
        if !plain {
            return look(Kind::Fill, (to[X] / from[X]).max(to[Y] / from[Y]));
        }
        // Sized by how much bigger it was than it had to be.
        let was = (from[X] / w).max(from[Y] / h);
        return look(Kind::Fill, (to[X] / w).max(to[Y] / h) / was.min(1.0));
    }
    let slack = from[X].min(from[Y]) * NEAR;
    if place.at[X].abs() < 0.5
        && place.at[Y].abs() < 0.5
        && (w >= from[X] - slack || h >= from[Y] - slack)
    {
        // As it lies (turned on its side, say), no bigger than fills the frame when it reached over one edge.
        let whole = fit_of([w, h], to) / fit_of([w, h], from);
        let over = w > from[X] + slack || h > from[Y] + slack;
        let most = if over {
            (to[X] / w).max(to[Y] / h)
        } else {
            f64::INFINITY
        };
        return look(Kind::Whole, whole.min(most));
    }
    let mut ratio = to[X].min(to[Y]) / from[X].min(from[Y]);
    if w > 0.0 && w <= from[X] + slack {
        ratio = ratio.min(to[X] / w);
    }
    if h > 0.0 && h <= from[Y] + slack {
        ratio = ratio.min(to[Y] / h);
    }
    look(Kind::Placed, ratio)
}

/// The new distance from the middle, along one side, of a placed picture: the same share of the room it has there; one
/// that lay outside the frame lies outside again.
fn placed(at: f64, from: f64, to: f64, w0: f64, w1: f64) -> f64 {
    let a = at.abs();
    let room0 = ((from - w0) / 2.0).max(0.0);
    let room1 = ((to - w1) / 2.0).max(0.0);
    let share = if room0 > 0.0 {
        (room1 / room0).min((2.0 * to) / from)
    } else {
        0.0
    };
    let mut out;
    if a <= room0 {
        out = a * share;
    } else {
        out = room0 * share + (a - room0) * (if w0 > 0.0 { w1 / w0 } else { to / from });
        if a >= (from + w0) / 2.0 - 0.5 {
            out = out.max((to + w1) / 2.0);
        }
    }
    if at < 0.0 { -out } else { out }
}

/// The key times the picture is looked at: `start` and every key.
fn times_of(t: &Transform, start: i64) -> Vec<i64> {
    let mut out = BTreeSet::from([start]);
    for v in [&t.x, &t.y, &t.scale, &t.rotation] {
        out.extend(v.key_frames());
    }
    for v in [
        &t.scale_x,
        &t.scale_y,
        &t.anchor_x,
        &t.anchor_y,
        &t.crop_left,
        &t.crop_right,
        &t.crop_top,
        &t.crop_bottom,
    ]
    .into_iter()
    .flatten()
    {
        out.extend(v.key_frames());
    }
    out.into_iter().collect()
}

fn map_keys(keys: &[Key], unit: f64, make: &dyn Fn(f64, i64) -> (f64, f64)) -> Vec<Key> {
    let fine = |n: f64, old: f64| {
        if (n - old).abs() * unit < 0.01 {
            old
        } else {
            round(n, unit)
        }
    };
    keys.iter()
        .map(|k| {
            let (v, by) = make(k.v, k.f);
            let handle = |h: Handle| Handle {
                x: h.x,
                v: fine(h.v * by, h.v),
            };
            Key {
                f: k.f,
                v: fine(v, k.v),
                ease: k.ease,
                r#in: k.r#in.map(handle),
                out: k.out.map(handle),
            }
        })
        .collect()
}

/// `v` with each value (and its handles) worked out by `make(value, key time)`; a plain number is made at `still`. A
/// value that stays (to a hundredth of the unit) keeps every digit it had.
fn map_keyed(v: &Keyed, still: i64, unit: f64, make: &dyn Fn(f64, i64) -> (f64, f64)) -> Keyed {
    match v {
        Keyed::Num(n) => {
            let made = make(*n, still).0;
            Keyed::Num(if (made - n).abs() * unit < 0.01 {
                *n
            } else {
                round(made, unit)
            })
        }
        Keyed::Keys { keys } => Keyed::Keys {
            keys: map_keys(keys, unit, make),
        },
    }
}

/// A clip's transform in the new frame.
fn clip_transform(t: &Transform, r: &Refit, start: i64) -> Transform {
    let looks: Vec<Look> = times_of(t, start)
        .into_iter()
        .map(|f| sizing(r, &values_at(t, f as f64), f))
        .collect();
    // What a number without keys goes by: the first time the picture fills the frame, else its first frame.
    let still = looks
        .iter()
        .find(|l| l.kind == Kind::Fill)
        .map_or(start, |l| l.f);
    let at = |f: i64| {
        *looks
            .iter()
            .find(|l| l.f == f)
            .expect("every key time is looked at")
    };
    let mut next = t.clone();
    next.scale = map_keyed(&t.scale, still, SCALE, &|v, f| {
        let by = at(f).ratio / r.fit;
        (v * by, by)
    });
    let anchor = |v: &Option<Keyed>| {
        v.as_ref()
            .map(|v| map_keyed(v, still, PIXEL, &|a, _| (a * r.fit, r.fit)))
    };
    next.anchor_x = anchor(&t.anchor_x);
    next.anchor_y = anchor(&t.anchor_y);
    // The room a picture that fills the frame has to each side, in its new size: the least of them for a place without
    // keys.
    let moved = next.clone();
    let room_at = |f: i64, side: usize| {
        let p = place_of(&values_at(&moved, f as f64), r.next);
        ((p.size[side] - r.to[side]) / 2.0).max(0.0)
    };
    let tightest = [X, Y].map(|side| {
        least(
            looks
                .iter()
                .filter(|l| l.kind == Kind::Fill && l.plain)
                .map(|l| room_at(l.f, side)),
        )
    });
    let along = |side: usize, keyed: bool, v: f64, f: i64| -> (f64, f64) {
        let was = at(f);
        let new = values_at(&moved, f as f64);
        let now = place_of(&new, r.next);
        let (w0, w1) = (was.place.size[side], now.size[side]);
        let ratio = if w0 > 0.0 { w1 / w0 } else { was.ratio };
        let c = match was.kind {
            Kind::Fill => {
                let c = was.place.at[side] * ratio;
                if was.plain {
                    let room = if keyed {
                        room_at(f, side)
                    } else {
                        tightest[side]
                    };
                    room.min((-room).max(c))
                } else {
                    c
                }
            }
            Kind::Whole => was.place.at[side] * ratio,
            Kind::Placed => placed(was.place.at[side], r.from[side], r.to[side], w0, w1),
        };
        let n = c - new.anchor[side] + now.arm[side];
        (n, if v != 0.0 { n / v } else { ratio })
    };
    next.x = map_keyed(&t.x, still, PIXEL, &|v, f| along(X, t.x.is_keyed(), v, f));
    next.y = map_keyed(&t.y, still, PIXEL, &|v, f| along(Y, t.y.is_keyed(), v, f));
    next
}

/// A scene's transform: its page is the whole frame, so only its distances are measured by the new sides.
fn scene_transform(t: &Transform, from: Vec2, to: Vec2) -> Transform {
    let by = [to[X] / from[X], to[Y] / from[Y]];
    let go = |v: &Keyed, side: usize| map_keyed(v, 0, PIXEL, &|n, _| (n * by[side], by[side]));
    let mut next = t.clone();
    next.x = go(&t.x, X);
    next.y = go(&t.y, Y);
    next.anchor_x = t.anchor_x.as_ref().map(|v| go(v, X));
    next.anchor_y = t.anchor_y.as_ref().map(|v| go(v, Y));
    next
}

/// A preset that moves the picture by pixels (shake): as strong beside the frame as it was.
fn preset_by(e: &mut PresetEffect, by: f64) {
    if by == 1.0 || (e.channels.x.is_none() && e.channels.y.is_none()) {
        return;
    }
    e.settings.strength = round((e.settings.strength * by).clamp(1.0, 200.0), PIXEL);
    for keys in [&mut e.channels.x, &mut e.channels.y].into_iter().flatten() {
        *keys = map_keys(keys, PIXEL, &|v, _| (v * by, by));
    }
}

/// Drawn masks, their places and sizes `by` along each side and their soft edges `soft`.
fn shapes_by(shapes: &mut Option<Vec<Shape>>, by: Vec2, soft: f64) {
    let go = |v: &mut Keyed, by: f64, max: f64| {
        *v = map_keyed(v, 0, PIXEL, &|n, _| ((n * by).min(max), by));
    };
    for s in shapes.iter_mut().flatten() {
        go(&mut s.x, by[X], f64::INFINITY);
        go(&mut s.y, by[Y], f64::INFINITY);
        go(&mut s.w, by[X], f64::INFINITY);
        go(&mut s.h, by[Y], f64::INFINITY);
        if let Some(f) = &mut s.feather {
            go(f, soft, 1000.0);
        }
    }
}

/// The pixels in a caption's look, whole and within its limits.
fn look_by(look: &mut CaptionLook, by: f64) {
    for (v, min, max) in [
        (&mut look.size, 8, 400),
        (&mut look.outline, 0, 40),
        (&mut look.dx, -8000, 8000),
        (&mut look.dy, -8000, 8000),
    ] {
        if let Some(v) = v {
            *v = (round(*v as f64 * by, 1.0) as i64).clamp(min, max);
        }
    }
}

/// The caption tracks whose look changes with the frame, as (sequence id, track's place, its new look). Words that stand
/// where new ones do go on doing so when the frame gets tall, or is no longer: above the buttons of the apps. TS
/// `refitLooks`.
pub fn refit_looks(
    sequences: &IndexMap<String, Sequence>,
    from: (i64, i64),
    to: (i64, i64),
) -> Vec<(String, usize, CaptionLook)> {
    let by = to.0.min(to.1) as f64 / from.0.min(from.1) as f64;
    let fresh = |(w, h)| CaptionLook::fresh_dy(CaptionPlace::Bottom, w, h);
    let (was, now) = (fresh(from), fresh(to));
    let mut out = vec![];
    for s in sequences.values() {
        for (at, t) in s.tracks.iter().enumerate() {
            let Some(old) = &t.look else { continue };
            let mut look = old.clone();
            look_by(&mut look, by);
            if (was == 0) != (now == 0)
                && old.place.unwrap_or(CaptionPlace::Bottom) == CaptionPlace::Bottom
                && old.dy.unwrap_or(0) == was
            {
                look.dy = (now != 0).then_some(now);
            }
            if look != *old {
                out.push((s.id.clone(), at, look));
            }
        }
    }
    out
}

/// Left, top, right and bottom, from the frame's middle.
type Edges = [f64; 4];

struct Ctx<'a> {
    sequences: &'a IndexMap<String, Sequence>,
    assets: &'a IndexMap<String, Asset>,
    pictures: &'a PictureSizes,
    from: Vec2,
    to: Vec2,
    /// The new short side beside the old.
    short: f64,
    moved: HashMap<(String, String), Transform>,
}

impl Ctx<'_> {
    fn refit(&self, c: &ClipItem) -> Refit {
        let pic = self.pictures.get(&c.asset).copied().or_else(|| {
            let a = self.assets.get(&c.asset)?;
            let (w, h) = (a.width?, a.height?);
            (w > 0.0 && h > 0.0).then_some([w, h])
        });
        refit_of(pic, self.from, self.to)
    }

    fn transform_of(&mut self, seq: &str, c: &ClipItem, item: &Item) -> Transform {
        let key = (seq.to_string(), c.id.clone());
        if let Some(t) = self.moved.get(&key) {
            return t.clone();
        }
        let t = clip_transform(&c.transform, &self.refit(c), item_key_frame(item, 0));
        self.moved.insert(key, t.clone());
        t
    }

    fn by_sides(&self, q: Edges) -> Edges {
        let (a, b) = (self.from, self.to);
        [
            (q[0] * b[X]) / a[X],
            (q[1] * b[Y]) / a[Y],
            (q[2] * b[X]) / a[X],
            (q[3] * b[Y]) / a[Y],
        ]
    }

    /// Where what was in `q` is now, for each picture under `track` in the frames [start, end), and how much bigger.
    fn under(
        &mut self,
        seq: &Sequence,
        track: usize,
        (start, end): (i64, i64),
        q: Edges,
        depth: usize,
    ) -> Vec<(Edges, f64)> {
        let mut out = vec![];
        for t in seq.tracks.iter().take(track) {
            if t.kind != TrackKind::Video {
                continue;
            }
            for it in &t.items {
                let s = start.max(it.start());
                let e = end.min(it.end());
                if e <= s {
                    continue;
                }
                match it {
                    Item::Scene(_) => out.push((self.by_sides(q), self.short)),
                    Item::Sequence(n) => {
                        let sequences = self.sequences;
                        if let Some(child) = sequences.get(&n.sequence)
                            && depth < 8
                        {
                            let span = (n.r#in + (s - n.start), n.r#in + (e - n.start));
                            out.extend(self.under(child, child.tracks.len(), span, q, depth + 1));
                        }
                    }
                    Item::Clip(c) => {
                        let r = self.refit(c);
                        let moved = self.transform_of(&seq.id, c, it);
                        let frames = if s == e - 1 { vec![s] } else { vec![s, e - 1] };
                        for f in frames {
                            let k = item_key_frame(it, f - c.start) as f64;
                            let v = values_at(&c.transform, k);
                            let was = place_of(&v, r.own);
                            let now = place_of(&values_at(&moved, k), r.next);
                            let reach = if turn_of(v.rotation).2.is_none() {
                                [was.size[X].max(was.size[Y]); 2]
                            } else {
                                was.size
                            };
                            if was.size[X] <= 0.0 || was.size[Y] <= 0.0 {
                                continue;
                            }
                            if q[2] < was.at[X] - reach[X] / 2.0
                                || q[0] > was.at[X] + reach[X] / 2.0
                                || q[3] < was.at[Y] - reach[Y] / 2.0
                                || q[1] > was.at[Y] + reach[Y] / 2.0
                            {
                                continue;
                            }
                            let by = now.size[X] / was.size[X];
                            let go = |p: f64, side: usize| now.at[side] + (p - was.at[side]) * by;
                            out.push(([go(q[0], X), go(q[1], Y), go(q[2], X), go(q[3], Y)], by));
                        }
                    }
                    _ => {}
                }
            }
        }
        out
    }

    fn blur_region(
        &mut self,
        seq: &Sequence,
        track: usize,
        span: (i64, i64),
        q: BlurRegion,
    ) -> (BlurRegion, f64) {
        let (a, b) = (self.from, self.to);
        let edges = [
            q.x - a[X] / 2.0,
            q.y - a[Y] / 2.0,
            q.x + q.w - a[X] / 2.0,
            q.y + q.h - a[Y] / 2.0,
        ];
        let mut all = self.under(seq, track, span, edges, 0);
        if all.is_empty() {
            all.push((self.by_sides(edges), self.short));
        }
        // Over pictures that moved apart it covers all their places: it may hide more than it did, never less.
        let low = |i: usize, side: usize| {
            round(least(all.iter().map(|m| m.0[i])) + b[side] / 2.0, PIXEL).floor() + 0.0
        };
        let high = |i: usize, side: usize| {
            round(most(all.iter().map(|m| m.0[i])) + b[side] / 2.0, PIXEL).ceil()
        };
        let (x0, y0, x1, y1) = (low(0, X), low(1, Y), high(2, X), high(3, Y));
        let region = BlurRegion {
            x: x0,
            y: y0,
            w: (x1 - x0).max(1.0),
            h: (y1 - y0).max(1.0),
        };
        (region, most(all.iter().map(|m| m.1)))
    }
}

/// Every item that changes when the frame goes from `from` to `to` (width, height), as (sequence id, item), by sequence
/// and in the order of its tracks. Versions are left as they are. TS `refitItems`.
pub fn refit_items(
    sequences: &IndexMap<String, Sequence>,
    assets: &IndexMap<String, Asset>,
    from: (i64, i64),
    to: (i64, i64),
    pictures: &PictureSizes,
) -> Vec<(String, Item)> {
    let from = [from.0 as f64, from.1 as f64];
    let to = [to.0 as f64, to.1 as f64];
    let mut cx = Ctx {
        sequences,
        assets,
        pictures,
        from,
        to,
        short: to[X].min(to[Y]) / from[X].min(from[Y]),
        moved: HashMap::new(),
    };
    let sides = [to[X] / from[X], to[Y] / from[Y]];
    let mut out = vec![];
    for seq in sequences.values() {
        for (ti, track) in seq.tracks.iter().enumerate() {
            if track.kind == TrackKind::Audio {
                continue;
            }
            for it in &track.items {
                let mut next = it.clone();
                match &mut next {
                    Item::Clip(c) => {
                        c.transform = cx.transform_of(&seq.id, c, it);
                        let fit = cx.refit(c).fit;
                        shapes_by(&mut c.shapes, [fit, fit], fit);
                        for e in c.effects.iter_mut().flatten() {
                            if let ClipEffect::Preset(p) = e {
                                preset_by(p, cx.short);
                            }
                        }
                    }
                    Item::Scene(s) => {
                        s.transform = scene_transform(&s.transform, from, to);
                        shapes_by(&mut s.shapes, sides, cx.short);
                    }
                    Item::Adjustment(a) => {
                        shapes_by(&mut a.shapes, sides, cx.short);
                        for e in a.effects.iter_mut().flatten() {
                            preset_by(e, cx.short);
                        }
                    }
                    Item::Blur(b) => {
                        let (region, by) =
                            cx.blur_region(seq, ti, (it.start(), it.end()), b.region);
                        b.region = region;
                        b.strength = round((b.strength * by).clamp(1.0, 100.0), PIXEL);
                    }
                    Item::Caption(c) => {
                        if let Some(look) = &mut c.look {
                            look_by(look, cx.short);
                        }
                    }
                    Item::Sequence(_) => {}
                }
                if next != *it {
                    out.push((seq.id.clone(), next));
                }
            }
        }
    }
    out
}

/// A length in frames counted again at another rate, never past the end of what it measures: `frames` was rounded, so
/// it may stand for up to half a frame less. TS `recount`.
pub fn recount(frames: i64, from: f64, to: f64) -> i64 {
    if frames <= 0 {
        return frames;
    }
    let exact = (frames as f64 * to) / from;
    let n = if to > from {
        ((frames as f64 - 0.5) * to / from).floor()
    } else {
        (exact + 0.5).floor()
    };
    (n as i64).max(1)
}

/// The sizes and rates a project can be given (TS `SIDE`, `FPS_MAX`). One that has another already keeps working.
pub const SIDE_MIN: i64 = 16;
pub const SIDE_MAX: i64 = 8192;
pub const FPS_MAX: f64 = 240.0;

/// Whether nothing stands at a frame yet: only then can the frame rate change, since every position is a frame number.
pub fn nothing_placed<'a>(sequences: impl IntoIterator<Item = &'a Sequence>) -> bool {
    sequences.into_iter().all(|s| {
        s.markers.is_empty() && s.comments.is_empty() && s.tracks.iter().all(|t| t.items.is_empty())
    })
}
