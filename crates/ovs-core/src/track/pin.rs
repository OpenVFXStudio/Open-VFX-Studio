//! From where a followed thing went to plain keys on what is pinned to it: an item's place (and, asked for, its size and
//! turn), or a drawn mask's. The keys go through the followed clip's own placement, speed and steadying, so what is pinned
//! lies on the picture as it is shown.
use ovs_media::track::{Followed, Pair, fit_points};
use ovs_project::{AssetKind, Item, Key, Keyed, Shape, Transform};
use ovs_render::NEUTRAL;
use ovs_render::compose::values::clip_values_at;
use serde_json::{Value, json};

use super::steady::Steadying;
use crate::vfx::Found;
use crate::vfx::geometry::{Place, to_output};

/// A place in project pixels from the frame's middle.
type Pt = (f64, f64);

/// What is pinned.
#[derive(Clone, Copy)]
pub struct Pinned<'a> {
    pub item: &'a Item,
    /// One of the item's drawn masks, instead of the item itself.
    pub shape: Option<&'a Shape>,
}

/// The followed clip with the way of what was pointed at in it.
pub struct Way<'a> {
    pub clip: &'a Found,
    pub path: &'a Followed,
    pub steadying: &'a Steadying,
    /// What was pointed at on frame `path.at`, in the file's pixels: left, top, right, bottom.
    pub area: [f64; 4],
}

impl Way<'_> {
    /// The corners of the followed thing on timeline frame `frame`; `None` where its way is not known.
    fn corners(&self, frame: i64) -> Option<[Pt; 4]> {
        let f = self.clip;
        let source = match f.src_kind {
            AssetKind::Image => self.path.at,
            _ => f.clip.shown_frame_at(frame - f.clip.start),
        };
        let m = self.path.step(source)?.motion;
        let place = f.place_at(Some(frame as f64 / f.fps));
        let ((w, h), out) = (f.src_size, f.out_size);
        let [x0, y0, x1, y1] = self.area;
        Some([(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| {
            let (x, y) = m.apply((x / w - 0.5, (y - h / 2.0) / w));
            let p = ((x + 0.5) * w, y * w + h / 2.0);
            let (x, y) = to_output(self.steadying.to_shown(source, p), &place, out, f.src_size);
            ((x - 0.5) * out.0, (y - 0.5) * out.1)
        }))
    }
}

fn turned((x, y): Pt, degrees: f64) -> Pt {
    let (s, c) = degrees.to_radians().sin_cos();
    (c * x - s * y, s * x + c * y)
}

/// An item's placement at a timeline frame, as it is drawn.
fn place(item: &Item, frame: i64) -> Place {
    let v = match item {
        Item::Clip(c) => clip_values_at(c, frame as f64),
        Item::Scene(s) => {
            let o = Own::of(&s.transform, key_frame(item, frame));
            ovs_render::FrameValues {
                x: o.x,
                y: o.y,
                scale: o.scale,
                rotation: o.rotation,
                scale_x: o.stretch.0,
                scale_y: o.stretch.1,
                anchor_x: o.anchor.0,
                anchor_y: o.anchor.1,
                ..NEUTRAL
            }
        }
        _ => NEUTRAL,
    };
    Place {
        v,
        flip_x: false,
        flip_y: false,
    }
}

/// A place of the frame, in what an item's drawn masks are measured in: before the item is moved, turned and scaled.
fn before(p: Pt, at: &Place) -> Option<Pt> {
    let v = &at.v;
    let (sx, sy) = (v.scale * v.scale_x, v.scale * v.scale_y);
    if sx == 0.0 || sy == 0.0 {
        return None;
    }
    let d = ((p.0 - v.x - v.anchor_x) / sx, (p.1 - v.y - v.anchor_y) / sy);
    let q = turned(d, -v.rotation);
    Some((q.0 + v.anchor_x, q.1 + v.anchor_y))
}

/// Where a place of [`before`] is drawn on the frame.
fn drawn(q: Pt, at: &Place) -> Pt {
    let v = &at.v;
    let r = turned((q.0 - v.anchor_x, q.1 - v.anchor_y), v.rotation);
    (
        v.x + v.anchor_x + r.0 * v.scale * v.scale_x,
        v.y + v.anchor_y + r.1 * v.scale * v.scale_y,
    )
}

/// An item's own key time at a timeline frame.
fn key_frame(item: &Item, frame: i64) -> i64 {
    ovs_project::item_key_frame(item, frame - item.start())
}

/// The box around a drawn mask on timeline frame `frame`, on the output frame (0..1: left, top, width, height).
pub fn shape_box(item: &Item, shape: &Shape, frame: i64, out: Pt) -> [f64; 4] {
    let k = key_frame(item, frame) as f64;
    let turn = shape.rotation.as_ref().map_or(0.0, |r| r.at(k));
    let (x, y) = (shape.x.at(k), shape.y.at(k));
    let (hw, hh) = (shape.w.at(k) / 2.0, shape.h.at(k) / 2.0);
    let at = place(item, frame);
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for c in [(-hw, -hh), (hw, -hh), (-hw, hh), (hw, hh)] {
        let c = turned(c, turn);
        let p = drawn((x + c.0, y + c.1), &at);
        lo = (lo.0.min(p.0), lo.1.min(p.1));
        hi = (hi.0.max(p.0), hi.1.max(p.1));
    }
    let share = |v: f64, size: f64| (v / size + 0.5).clamp(0.0, 1.0);
    let (x0, y0) = (share(lo.0, out.0), share(lo.1, out.1));
    [x0, y0, share(hi.0, out.0) - x0, share(hi.1, out.1) - y0]
}

/// An item's own numbers at a key time.
#[derive(Clone, Copy)]
struct Own {
    x: f64,
    y: f64,
    scale: f64,
    rotation: f64,
    stretch: Pt,
    anchor: Pt,
}

impl Own {
    fn of(t: &Transform, k: i64) -> Own {
        let k = k as f64;
        let at = |v: &Option<Keyed>, d: f64| v.as_ref().map_or(d, |v| v.at(k));
        Own {
            x: t.x.at(k),
            y: t.y.at(k),
            scale: t.scale.at(k),
            rotation: t.rotation.at(k),
            stretch: (at(&t.scale_x, 1.0), at(&t.scale_y, 1.0)),
            anchor: (at(&t.anchor_x, 0.0), at(&t.anchor_y, 0.0)),
        }
    }

    /// From x/y to the middle of the picture: turning and scaling about the anchor moves it.
    fn middle(&self, scale: f64, rotation: f64) -> Pt {
        let (ax, ay) = self.anchor;
        let r = turned((ax, ay), rotation);
        (
            ax - r.0 * scale * self.stretch.0,
            ay - r.1 * scale * self.stretch.1,
        )
    }
}

/// How the followed thing went from the frame pointed at to another: moved, times larger, degrees turned.
struct Went {
    from: Pt,
    to: Pt,
    size: f64,
    turn: f64,
}

impl Went {
    /// `near_turn`: the turn on the frame beside, so a full turn goes on instead of jumping back.
    fn between(a: &[Pt; 4], b: &[Pt; 4], near_turn: f64) -> Option<Went> {
        let pairs: Vec<Pair> = a.iter().copied().zip(b.iter().copied()).collect();
        let m = fit_points(&pairs, 1e9)?.motion;
        let from = (
            a.iter().map(|p| p.0).sum::<f64>() / 4.0,
            a.iter().map(|p| p.1).sum::<f64>() / 4.0,
        );
        let turn = m.turn.to_degrees();
        Some(Went {
            from,
            to: m.apply(from),
            size: m.size,
            turn: turn + ((near_turn - turn) / 360.0).round() * 360.0,
        })
    }

    fn apply(&self, p: Pt, size: f64, turn: f64) -> Pt {
        let r = turned((p.0 - self.from.0, p.1 - self.from.1), turn);
        (self.to.0 + r.0 * size, self.to.1 + r.1 * size)
    }
}

/// One value over key times, in order.
pub(super) type Samples = Vec<(i64, f64)>;

/// The fewest of `s` that, joined by straight lines, stay within `near` of all of them; in their own order.
pub(super) fn fewest(s: &Samples, near: f64) -> Samples {
    let mut out = vec![];
    let Some(&first) = s.first() else { return out };
    if s.iter().all(|p| (p.1 - first.1).abs() <= near) {
        return vec![first];
    }
    out.push(first);
    let mut at = 0;
    while at + 1 < s.len() {
        let (f0, v0) = s[at];
        // The slopes a line from here may have to pass near everything so far.
        let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
        let mut best = at + 1;
        for (j, &(f, v)) in s.iter().enumerate().skip(at + 1) {
            let d = (f - f0) as f64;
            let slope = (v - v0) / d;
            if slope >= lo && slope <= hi {
                best = j;
            }
            lo = lo.max((v - near - v0) / d);
            hi = hi.min((v + near - v0) / d);
            if lo > hi {
                break;
            }
        }
        out.push(s[best]);
        at = best;
    }
    out
}

/// Keys through `s` in place of what `was` had over the same time; its keys before and after stay.
fn keyed(was: Option<&Keyed>, s: &Samples, near: f64, digits: i32) -> Keyed {
    let k = 10f64.powi(digits);
    let round = |v: f64| (v * k).round() / k + 0.0;
    let new = fewest(s, near);
    let (Some(first), Some(last)) = (s.first(), s.last()) else {
        return was.cloned().unwrap_or(Keyed::Num(0.0));
    };
    let mut keys: Vec<Key> = match was {
        Some(Keyed::Keys { keys }) => (keys.iter())
            .filter(|k| k.f < first.0 || k.f > last.0)
            .cloned()
            .collect(),
        _ => vec![],
    };
    if keys.is_empty() && new.len() == 1 {
        return Keyed::Num(round(new[0].1));
    }
    keys.extend(new.iter().map(|&(f, v)| Key {
        f,
        v: round(v),
        ease: None,
        r#in: None,
        out: None,
    }));
    // One value beside keys that stay holds to the end of its time.
    if new.len() == 1 && last.0 != first.0 {
        keys.push(Key {
            f: last.0,
            v: round(new[0].1),
            ease: None,
            r#in: None,
            out: None,
        });
    }
    keys.sort_by_key(|k| k.f);
    Keyed::Keys { keys }
}

/// The change that pins it, and what it covers.
pub struct Pins {
    /// A `setItem` patch.
    pub patch: Value,
    /// Timeline frames `[from, to)` it follows over.
    pub range: (i64, i64),
    pub keys: usize,
}

/// Half a project pixel, a two-hundred-and-fiftieth of a size, a fifth of a degree.
const NEAR: f64 = 0.5;
const NEAR_SIZE: f64 = 0.004;
const NEAR_TURN: f64 = 0.2;

/// Keys that keep `what` on the followed thing from timeline frame `at` both ways, as far as its way is known within
/// `[range.0, range.1)`. `None` when nothing is known at `at` itself.
pub fn pins(
    what: Pinned,
    way: &Way,
    at: i64,
    range: (i64, i64),
    size: bool,
    turn: bool,
) -> Option<Pins> {
    let on = |frame: i64| -> Option<[Pt; 4]> {
        let c = way.corners(frame)?;
        if what.shape.is_none() {
            return Some(c);
        }
        let p = place(what.item, frame);
        let mut out = [(0.0, 0.0); 4];
        for (o, q) in out.iter_mut().zip(c) {
            *o = before(q, &p)?;
        }
        Some(out)
    };
    let start = on(at)?;
    let mut went = vec![(at, Went::between(&start, &start, 0.0)?)];
    let mut near = 0.0;
    for frame in at + 1..range.1 {
        let Some(w) = on(frame).and_then(|c| Went::between(&start, &c, near)) else {
            break;
        };
        near = w.turn;
        went.push((frame, w));
    }
    let end = at + went.len() as i64;
    near = 0.0;
    let mut first = at;
    for frame in (range.0..at).rev() {
        let Some(w) = on(frame).and_then(|c| Went::between(&start, &c, near)) else {
            break;
        };
        near = w.turn;
        first = frame;
        went.push((frame, w));
    }
    went.sort_by_key(|w| w.0);

    // By the item's own key time; frames that share one (slowed footage) give one value.
    let mut at_key: Vec<(i64, i64, &Went)> = (went.iter())
        .map(|(frame, w)| (key_frame(what.item, *frame), *frame, w))
        .collect();
    at_key.sort_by_key(|k| k.0);
    at_key.dedup_by_key(|k| k.0);
    let here = key_frame(what.item, at);
    let through = |v: &dyn Fn(i64, &Went) -> f64| -> Samples {
        at_key.iter().map(|(k, _, w)| (*k, v(*k, w))).collect()
    };
    let by = |w: &Went| {
        (
            if size { w.size } else { 1.0 },
            if turn { w.turn } else { 0.0 },
        )
    };

    let (patch, made): (Value, Vec<Keyed>) = if let Some(s) = what.shape {
        let k = here as f64;
        let mid = (s.x.at(k), s.y.at(k));
        let spin = s.rotation.as_ref().map_or(0.0, |r| r.at(k));
        let (w0, h0) = (s.w.at(k), s.h.at(k));
        let to = |w: &Went| {
            let (g, r) = by(w);
            w.apply(mid, g, r)
        };
        let mut next = s.clone();
        next.x = keyed(Some(&s.x), &through(&|_, w| to(w).0), NEAR, 2);
        next.y = keyed(Some(&s.y), &through(&|_, w| to(w).1), NEAR, 2);
        let mut made = vec![next.x.clone(), next.y.clone()];
        if size {
            next.w = keyed(Some(&s.w), &through(&|_, w| w0 * w.size), 2.0 * NEAR, 2);
            next.h = keyed(Some(&s.h), &through(&|_, w| h0 * w.size), 2.0 * NEAR, 2);
            made.extend([next.w.clone(), next.h.clone()]);
        }
        if turn {
            let v = keyed(
                s.rotation.as_ref(),
                &through(&|_, w| spin + w.turn),
                NEAR_TURN,
                2,
            );
            made.push(v.clone());
            next.rotation = (v != Keyed::Num(0.0)).then_some(v);
        }
        let all = shapes_of(what.item);
        let shapes: Vec<&Shape> = (all.iter())
            .map(|x| if x.id == s.id { &next } else { x })
            .collect();
        (json!({ "shapes": shapes }), made)
    } else {
        let t = transform_of(what.item)?;
        let own = Own::of(t, here);
        let m = own.middle(own.scale, own.rotation);
        let mid = (own.x + m.0, own.y + m.1);
        // The scale and turn the item has at a key time: followed, or its own.
        let look = |k: i64, w: &Went| {
            let now = Own::of(t, k);
            let scale = if size { own.scale * w.size } else { now.scale };
            (
                now,
                scale,
                if turn {
                    own.rotation + w.turn
                } else {
                    now.rotation
                },
            )
        };
        let xy = |k: i64, w: &Went| {
            let (g, r) = by(w);
            let to = w.apply(mid, g, r);
            let (now, scale, rotation) = look(k, w);
            let m = now.middle(scale, rotation);
            (to.0 - m.0, to.1 - m.1)
        };
        let x = keyed(Some(&t.x), &through(&|k, w| xy(k, w).0), NEAR, 2);
        let y = keyed(Some(&t.y), &through(&|k, w| xy(k, w).1), NEAR, 2);
        let mut made = vec![x.clone(), y.clone()];
        let mut patch = json!({ "x": x, "y": y });
        if size {
            let near = NEAR_SIZE * own.scale.abs().max(0.01);
            let v = keyed(Some(&t.scale), &through(&|k, w| look(k, w).1), near, 4);
            patch["scale"] = json!(v);
            made.push(v);
        }
        if turn {
            let v = keyed(
                Some(&t.rotation),
                &through(&|k, w| look(k, w).2),
                NEAR_TURN,
                2,
            );
            patch["rotation"] = json!(v);
            made.push(v);
        }
        (json!({ "transform": patch }), made)
    };
    let count = |k: &Keyed| match k {
        Keyed::Keys { keys } => keys.len(),
        Keyed::Num(_) => 0,
    };
    Some(Pins {
        patch,
        range: (first, end),
        keys: made.iter().map(count).sum(),
    })
}

/// An item's drawn masks.
pub fn shapes_of(item: &Item) -> &[Shape] {
    match item {
        Item::Clip(c) => c.shapes.as_deref(),
        Item::Scene(s) => s.shapes.as_deref(),
        Item::Adjustment(a) => a.shapes.as_deref(),
        _ => None,
    }
    .unwrap_or_default()
}

/// Where an item that can be moved is.
pub fn transform_of(item: &Item) -> Option<&Transform> {
    match item {
        Item::Clip(c) => Some(&c.transform),
        Item::Scene(s) => Some(&s.transform),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovs_media::track::{Motion, Step};

    fn found(clip: Value) -> Found {
        Found {
            sequence: "s".into(),
            track: "t".into(),
            clip: serde_json::from_value(clip).unwrap(),
            fps: 30.0,
            out_size: (1920.0, 1080.0),
            src_size: (1280.0, 720.0),
            src_path: "a.mp4".into(),
            src_kind: AssetKind::Video,
            src_duration_sec: 10.0,
            dir: ".".into(),
        }
    }

    fn item(v: Value) -> Item {
        serde_json::from_value(v).unwrap()
    }

    /// From source frame 50 on it goes right by an eightieth of the width a frame, then grows and turns; known to 90.
    fn path() -> Followed {
        let steps = (40..90)
            .map(|f| {
                let d = f64::from(f - 50);
                let late = (d - 10.0).max(0.0);
                Step {
                    motion: Motion {
                        x: d / 160.0,
                        y: 0.0,
                        turn: late * 0.01,
                        size: 1.0 + late * 0.02,
                    },
                    sure: 1.0,
                }
            })
            .collect();
        Followed {
            at: 50,
            first: 40,
            steps,
            lost: (None, Some(90)),
        }
    }

    fn close(a: Pt, b: Pt, near: f64) {
        assert!(
            (a.0 - b.0).abs() <= near && (a.1 - b.1).abs() <= near,
            "{a:?} for {b:?}"
        );
    }

    /// The text's own point that lies on the thing's middle at the start stays on it, on every frame.
    #[test]
    fn an_item_stays_on_what_the_clip_shows_moving() {
        // Half speed, moved, half as large, turned: the item must go through all of it.
        let c = found(
            json!({ "id": "c", "type": "clip", "start": 100, "version": 1, "asset": "a", "in": 30, "out": 100,
            "speed": 0.5, "speedFrom": 30, "duration": 140, "volumeDb": 0,
            "transform": { "x": 100, "y": -50, "scale": 0.5, "rotation": 30, "opacity": 1 } }),
        );
        let still = Steadying::of(&c, (30, 100));
        let p = path();
        let way = Way {
            clip: &c,
            path: &p,
            steadying: &still,
            area: [600.0, 320.0, 680.0, 400.0],
        };
        let text = |t: Value| {
            item(
                json!({ "id": "x", "type": "scene", "start": 110, "version": 1, "src": "scenes/a.html", "duration": 200,
                "props": {}, "transform": t }),
            )
        };
        let plain = json!({ "x": 40, "y": -10, "scale": 0.4, "rotation": 5, "opacity": 1, "anchorX": 60, "anchorY": 20 });
        let it = text(plain.clone());
        let on = Pinned {
            item: &it,
            shape: None,
        };
        // Timeline 140 shows source 50.
        let made = pins(on, &way, 140, (110, 240), true, true).unwrap();
        // Known from source 40 (timeline 120) up to 90 (timeline 220).
        assert_eq!(made.range, (120, 220));
        let mut t = plain;
        for (k, v) in made.patch["transform"].as_object().unwrap() {
            t[k] = v.clone();
        }
        let after = text(t);
        let middle = |c: [Pt; 4]| {
            (
                c.iter().map(|p| p.0).sum::<f64>() / 4.0,
                c.iter().map(|p| p.1).sum::<f64>() / 4.0,
            )
        };
        let start = middle(way.corners(140).unwrap());
        // The place on the text that covers the thing at the start.
        let held = before(start, &place(&it, 140)).unwrap();
        for frame in 120..220 {
            let thing = middle(way.corners(frame).unwrap());
            close(drawn(held, &place(&after, frame)), thing, 2.0);
        }
        // Slowed footage shows each picture twice, and the keys go in the same steps.
        assert!(made.keys <= 4 * 100, "{}", made.keys);
        // Only its place: the size and turn stay out of it.
        let moved = pins(on, &way, 140, (110, 240), false, false).unwrap();
        let fields = moved.patch["transform"].as_object().unwrap();
        assert_eq!(fields.keys().collect::<Vec<_>>(), ["x", "y"]);
    }

    #[test]
    fn a_drawn_mask_follows_in_the_items_own_measure() {
        let shape = json!({ "id": "m", "kind": "ellipse", "x": 0, "y": 10, "w": 200, "h": 100,
            "feather": 12 });
        let other = json!({ "id": "n", "kind": "rect", "x": 0, "y": 0, "w": 10, "h": 10 });
        let raw = json!({ "id": "c", "type": "clip", "start": 0, "version": 1, "asset": "a", "in": 45, "out": 100,
            "volumeDb": 0, "transform": { "x": 100, "y": -50, "scale": 0.5, "rotation": 30, "opacity": 1 },
            "shapes": [other, shape] });
        let c = found(raw.clone());
        let it = item(raw);
        let still = Steadying::of(&c, (45, 100));
        let p = path();
        let way = Way {
            clip: &c,
            path: &p,
            steadying: &still,
            area: [600.0, 320.0, 680.0, 400.0],
        };
        let on = Pinned {
            item: &it,
            shape: Some(&shapes_of(&it)[1]),
        };
        let made = pins(on, &way, 5, (0, 55), true, true).unwrap();
        assert_eq!(made.range, (0, 45));
        let shapes: Vec<Shape> = serde_json::from_value(made.patch["shapes"].clone()).unwrap();
        assert_eq!(
            shapes[0],
            shapes_of(&it)[0],
            "the other mask stays as it is"
        );
        let s = &shapes[1];
        assert_eq!(s.feather, Some(Keyed::Num(12.0)));
        // The clip's own placement is no part of it: ten frames on, the picture went a sixteenth of the frame's width.
        close((s.x.at(60.0), s.y.at(60.0)), (120.0, 10.0), 1.0);
        // Grown by 1.2 and turned by 0.1 after ten more.
        assert!((s.w.at(70.0) - 240.0).abs() < 1.5 && (s.h.at(70.0) - 120.0).abs() < 1.5);
        let turn = s.rotation.as_ref().unwrap().at(70.0);
        assert!((turn - 0.1f64.to_degrees()).abs() < 0.3, "{turn}");
        // Where the mask lies, for following what is under it.
        let b = shape_box(&it, &shapes_of(&it)[1], 5, c.out_size);
        let mid = (
            (b[0] + b[2] / 2.0 - 0.5) * 1920.0,
            (b[1] + b[3] / 2.0 - 0.5) * 1080.0,
        );
        close(mid, drawn((0.0, 10.0), &place(&it, 5)), 1e-6);
    }

    #[test]
    fn the_fewest_keys_stay_near_and_older_keys_outside_stay() {
        let s: Samples = (0..100)
            .map(|f| {
                (
                    f,
                    if f < 50 { f as f64 } else { 50.0 } + if f % 2 == 0 { 0.2 } else { -0.2 },
                )
            })
            .collect();
        let k = fewest(&s, 0.5);
        assert!(k.len() <= 5, "{k:?}");
        let line = Keyed::Keys {
            keys: k
                .iter()
                .map(|&(f, v)| Key {
                    f,
                    v,
                    ease: None,
                    r#in: None,
                    out: None,
                })
                .collect(),
        };
        assert!(
            s.iter()
                .all(|&(f, v)| (line.at(f as f64) - v).abs() <= 0.5 + 1e-9)
        );
        let key = |f, v| Key {
            f,
            v,
            ease: None,
            r#in: None,
            out: None,
        };
        let was = Keyed::Keys {
            keys: vec![key(-10, 3.0), key(20, 4.0), key(200, 5.0)],
        };
        let Keyed::Keys { keys } = keyed(Some(&was), &s, 0.5, 2) else {
            panic!()
        };
        assert_eq!(
            (keys[0], *keys.last().unwrap()),
            (key(-10, 3.0), key(200, 5.0))
        );
        assert!(keys.iter().all(|k| k.v != 4.0));
        // Standing still, it is one number.
        assert_eq!(
            keyed(None, &vec![(0, 7.0), (9, 7.3)], 0.5, 2),
            Keyed::Num(7.0)
        );
    }

    #[test]
    fn nothing_known_where_it_starts_is_no_pin() {
        let raw = json!({ "id": "c", "type": "clip", "start": 0, "version": 1, "asset": "a", "in": 0, "out": 100,
            "volumeDb": 0, "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 } });
        let (c, it) = (found(raw.clone()), item(raw));
        let still = Steadying::of(&c, (0, 100));
        let p = path();
        let way = Way {
            clip: &c,
            path: &p,
            steadying: &still,
            area: [0.0, 0.0, 9.0, 9.0],
        };
        assert!(
            pins(
                Pinned {
                    item: &it,
                    shape: None
                },
                &way,
                10,
                (0, 100),
                false,
                false
            )
            .is_none()
        );
    }
}
