//! Keyframed numbers: the value of a number that changes over time, at a frame.
//!
//! A keyframable number is a plain number or `{ "keys": [...] }`. The arithmetic here repeats
//! `packages/project/src/keys.ts` operation for operation (one `u = 1 - t`, then the ease formula, left to right), so
//! both languages produce the same doubles; `conformance/keys/scalar.json` pins them. Eases are cubic polynomials
//! using only + - * / (no `pow`).
use serde::{Deserialize, Serialize};

use crate::schema::{ClipItem, Issues, Item, num};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ease {
    Linear,
    Hold,
    In,
    Out,
    InOut,
    Bezier,
}

/// A handle of a `bezier` segment: `x` is the share (0..1) of the segment it reaches over from its key, `v` how far
/// above its key's value its end lies, in the value's own unit.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Handle {
    #[serde(serialize_with = "num::ser")]
    pub x: f64,
    #[serde(serialize_with = "num::ser")]
    pub v: f64,
}

/// `out` shapes the segment that starts at this key (read when its `ease` is `bezier`), `in` the one that ends here
/// (read when the key before has `bezier`). An absent handle is [`FLAT_HANDLE`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Key {
    #[serde(deserialize_with = "num::de_int")]
    pub f: i64,
    #[serde(serialize_with = "num::ser")]
    pub v: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Ease>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#in: Option<Handle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<Handle>,
}

pub const FLAT_HANDLE: Handle = Handle {
    x: 1.0 / 3.0,
    v: 0.0,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Keyed {
    Num(#[serde(serialize_with = "num::ser")] f64),
    Keys { keys: Vec<Key> },
}

impl From<f64> for Keyed {
    fn from(v: f64) -> Self {
        Keyed::Num(v)
    }
}

/// How often the curve's place is halved: 2^-40 of a segment. Part of the contract with TypeScript.
const HALVINGS: usize = 40;

/// A `bezier` segment's value at the share `t` (0..1) of its time (`curveValue` in keys.ts, operation for operation).
fn curve_value(k0: &Key, k1: &Key, t: f64) -> f64 {
    if t == 0.0 {
        return k0.v;
    }
    let o = k0.out.unwrap_or(FLAT_HANDLE);
    let i = k1.r#in.unwrap_or(FLAT_HANDLE);
    let x1 = o.x;
    let x2 = 1.0 - i.x;
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..HALVINGS {
        let s = (lo + hi) / 2.0;
        let u = 1.0 - s;
        if 3.0 * u * u * s * x1 + 3.0 * u * s * s * x2 + s * s * s < t {
            lo = s;
        } else {
            hi = s;
        }
    }
    let s = (lo + hi) / 2.0;
    let u = 1.0 - s;
    k0.v + (k1.v - k0.v) * (3.0 * u * s * s + s * s * s)
        + 3.0 * u * u * s * o.v
        + 3.0 * u * s * s * i.v
}

/// The curves an agent picks by name that write handles: how far the `out` and the `in` handle reach, and the `in`
/// handle's height as a share of the segment's change. `NAMED_CURVES` in keys.ts.
pub const NAMED_CURVES: [(&str, f64, f64, f64); 3] = [
    ("smooth", 0.42, 0.42, 0.0),
    ("snappy", 0.1, 0.9, 0.0),
    ("overshoot", 0.3, 0.6, 0.5),
];

/// The eased fraction for `t` in 0..1. A `bezier` segment is not a fraction of its change ([`keys_at`] works it out
/// from its handles); it counts as linear here.
pub fn ease_at(e: Ease, t: f64) -> f64 {
    let u = 1.0 - t;
    match e {
        Ease::Linear | Ease::Bezier => t,
        Ease::Hold => 0.0,
        Ease::In => t * t * t,
        Ease::Out => 1.0 - u * u * u,
        Ease::InOut => {
            if t < 0.5 {
                4.0 * t * t * t
            } else {
                1.0 - 4.0 * u * u * u
            }
        }
    }
}

/// The value of a key list at frame `f` (may be fractional): the end value holds outside the keys; no keys gives 0.
pub fn keys_at(keys: &[Key], f: f64) -> f64 {
    let (Some(first), Some(last)) = (keys.first(), keys.last()) else {
        return 0.0;
    };
    if f < first.f as f64 {
        return first.v;
    }
    if f >= last.f as f64 {
        return last.v;
    }
    let mut i = 0;
    while i + 1 < keys.len() && keys[i + 1].f as f64 <= f {
        i += 1;
    }
    let (k0, k1) = (&keys[i], &keys[i + 1]);
    let t = (f - k0.f as f64) / (k1.f as f64 - k0.f as f64);
    if k0.ease == Some(Ease::Bezier) {
        return curve_value(k0, k1, t);
    }
    k0.v + (k1.v - k0.v) * ease_at(k0.ease.unwrap_or(Ease::Linear), t)
}

/// The two handles that draw the segment from `a` to `b` as it is now, whatever its ease (`handlesOf` in keys.ts):
/// `None` for a held one, which no curve is.
fn handles_of(a: &Key, b: &Key) -> Option<(Handle, Handle)> {
    let d = b.v - a.v;
    let h = |x: f64, v: f64| Handle { x, v };
    Some(match a.ease.unwrap_or(Ease::Linear) {
        Ease::Bezier => (a.out.unwrap_or(FLAT_HANDLE), b.r#in.unwrap_or(FLAT_HANDLE)),
        Ease::Linear => (h(1.0 / 3.0, d / 3.0), h(1.0 / 3.0, -d / 3.0)),
        Ease::In => (h(1.0 / 3.0, 0.0), h(1.0 / 3.0, -d)),
        Ease::Out => (h(1.0 / 3.0, d), h(1.0 / 3.0, 0.0)),
        Ease::InOut => (h(0.65, 0.0), h(0.65, 0.0)),
        Ease::Hold => return None,
    })
}

/// `keys` with one more at frame `f` that has the value they have there, the motion left as it is (`addKeyAt` in
/// keys.ts, operation for operation): a curved segment is cut in two, a held or straight one goes on as it was.
pub fn add_key_at(keys: &[Key], f: i64) -> Vec<Key> {
    let mut out = keys.to_vec();
    if keys.iter().any(|k| k.f == f) {
        return out;
    }
    let v = keys_at(keys, f as f64);
    let plain = Key {
        f,
        v,
        ..Key::default()
    };
    let next = keys.iter().position(|k| k.f > f);
    let Some(i) = next.filter(|i| *i > 0).map(|i| i - 1) else {
        out.insert(next.unwrap_or(keys.len()), plain);
        return out;
    };
    let (a, b) = (keys[i], keys[i + 1]);
    let Some((from, into)) =
        handles_of(&a, &b).filter(|_| a.ease.is_some_and(|e| e != Ease::Linear))
    else {
        out.insert(
            i + 1,
            Key {
                ease: a.ease,
                ..plain
            },
        );
        return out;
    };
    let a = Key {
        ease: Some(Ease::Bezier),
        out: Some(from),
        ..a
    };
    let b = Key {
        r#in: Some(into),
        ..b
    };
    out.splice(i..i + 2, split_curve(&a, &b, f));
    out
}

/// A `bezier` segment cut at frame `f`: the three keys that draw the same curve (`splitCurve` in keys.ts).
fn split_curve(a: &Key, b: &Key, f: i64) -> [Key; 3] {
    let o = a.out.unwrap_or(FLAT_HANDLE);
    let n = b.r#in.unwrap_or(FLAT_HANDLE);
    let span = (b.f - a.f) as f64;
    let t = (f - a.f) as f64 / span;
    let p = [
        [0.0, a.v],
        [o.x, a.v + o.v],
        [1.0 - n.x, b.v + n.v],
        [1.0, b.v],
    ];
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..HALVINGS {
        let s = (lo + hi) / 2.0;
        let u = 1.0 - s;
        if 3.0 * u * u * s * p[1][0] + 3.0 * u * s * s * p[2][0] + s * s * s < t {
            lo = s;
        } else {
            hi = s;
        }
    }
    let s = (lo + hi) / 2.0;
    let mix = |g: [f64; 2], h: [f64; 2]| [g[0] + (h[0] - g[0]) * s, g[1] + (h[1] - g[1]) * s];
    let (ab, bc, cd) = (mix(p[0], p[1]), mix(p[1], p[2]), mix(p[2], p[3]));
    let (abc, bcd) = (mix(ab, bc), mix(bc, cd));
    let mid = mix(abc, bcd);
    let handle = |x: f64, v: f64| {
        Some(Handle {
            x: x.clamp(0.0, 1.0),
            v,
        })
    };
    [
        Key {
            out: handle(ab[0] / t, ab[1] - a.v),
            ..*a
        },
        Key {
            f,
            v: mid[1],
            ease: Some(Ease::Bezier),
            r#in: handle((t - abc[0]) / t, abc[1] - mid[1]),
            out: handle((bcd[0] - t) / (1.0 - t), bcd[1] - mid[1]),
        },
        Key {
            r#in: handle((1.0 - cd[0]) / (1.0 - t), cd[1] - b.v),
            ..*b
        },
    ]
}

/// The item's own key time `cut` frames after its start on the timeline: a clip's source frames (through its time map
/// when it has speed, see [`clip_key_frame`]), a scene's scene frames. The one place this mapping lives in Rust
/// (`itemKeyFrame` in `packages/project/src/resolve.ts`).
pub fn item_key_frame(item: &Item, cut: i64) -> i64 {
    match item {
        Item::Clip(c) => clip_key_frame(c, cut),
        Item::Scene(s) => s.r#in + cut,
        Item::Adjustment(a) => a.r#in.unwrap_or(0) + cut,
        _ => cut,
    }
}

/// [`item_key_frame`] of a clip, for places that hold the clip itself. A clip with speed: the key time its map gives
/// `cut` frames after its start, rounded half up (`TimeMap::key_frame_at`). A map the schema refuses (input never
/// checked) gives `in + cut` instead of a panic.
pub fn clip_key_frame(c: &ClipItem, cut: i64) -> i64 {
    match c.speed_map().and_then(|m| m.try_prepare().ok()) {
        Some(tm) => tm.key_frame_at(cut as f64),
        None => c.r#in + cut,
    }
}

/// True when a layer made from the item carries `keyFrom`: a keyed number, a colour block or an effect (preset or
/// page) that is on.
pub fn item_uses_keys(item: &Item) -> bool {
    use crate::schema::Transform;
    fn transform_keyed(t: &Transform) -> bool {
        let opt = |k: &Option<Keyed>| k.as_ref().is_some_and(Keyed::is_keyed);
        t.x.is_keyed()
            || t.y.is_keyed()
            || t.scale.is_keyed()
            || t.rotation.is_keyed()
            || t.opacity.is_keyed()
            || opt(&t.scale_x)
            || opt(&t.scale_y)
            || opt(&t.crop_left)
            || opt(&t.crop_right)
            || opt(&t.crop_top)
            || opt(&t.crop_bottom)
            || opt(&t.anchor_x)
            || opt(&t.anchor_y)
    }
    match item {
        Item::Clip(c) => {
            transform_keyed(&c.transform)
                || c.volume_db.is_keyed()
                || c.color.is_some()
                || c.steady.is_some()
                || c.effects
                    .as_ref()
                    .is_some_and(|e| e.iter().any(crate::schema::ClipEffect::on))
                || c.shapes.iter().flatten().any(crate::Shape::is_keyed)
        }
        Item::Scene(s) => {
            transform_keyed(&s.transform) || s.shapes.iter().flatten().any(crate::Shape::is_keyed)
        }
        Item::Adjustment(a) => a.color.is_some() || a.effects.iter().flatten().any(|e| e.on),
        _ => false,
    }
}

impl Handle {
    pub(crate) fn check(&self, is: &mut Issues, path: &str) {
        is.check(
            self.x >= 0.0,
            &format!("{path}.x"),
            "Number must be greater than or equal to 0",
        );
        is.check(
            self.x <= 1.0,
            &format!("{path}.x"),
            "Number must be less than or equal to 1",
        );
    }
}

impl Keyed {
    /// The value at frame `f` (may be fractional). Keys are sorted with distinct frames; outside them the end value
    /// holds; no keys gives 0, as the TypeScript evaluator does.
    pub fn at(&self, f: f64) -> f64 {
        match self {
            Keyed::Num(v) => *v,
            Keyed::Keys { keys } => keys_at(keys, f),
        }
    }

    /// The number, or the first key's value: for places that have no frame.
    pub fn value(&self) -> f64 {
        match self {
            Keyed::Num(v) => *v,
            Keyed::Keys { keys } => keys.first().map_or(0.0, |k| k.v),
        }
    }

    pub fn is_keyed(&self) -> bool {
        matches!(self, Keyed::Keys { .. })
    }

    pub fn key_frames(&self) -> Vec<i64> {
        match self {
            Keyed::Num(_) => Vec::new(),
            Keyed::Keys { keys } => keys.iter().map(|k| k.f).collect(),
        }
    }

    /// Keys must be non-empty with strictly increasing frames; every value (a plain number too) within the bounds.
    pub fn check(&self, is: &mut Issues, path: &str, min: Option<f64>, max: Option<f64>) {
        let bounds = |is: &mut Issues, v: f64, p: &str| {
            if let Some(min) = min {
                is.check(
                    v >= min,
                    p,
                    &format!("Number must be greater than or equal to {min}"),
                );
            }
            if let Some(max) = max {
                is.check(
                    v <= max,
                    p,
                    &format!("Number must be less than or equal to {max}"),
                );
            }
        };
        match self {
            Keyed::Num(v) => bounds(is, *v, path),
            Keyed::Keys { keys } => {
                let kp = format!("{path}.keys");
                is.check(
                    !keys.is_empty(),
                    &kp,
                    "Array must contain at least 1 element(s)",
                );
                for (i, k) in keys.iter().enumerate() {
                    bounds(is, k.v, &format!("{kp}.{i}.v"));
                    for (side, h) in [("in", k.r#in), ("out", k.out)] {
                        if let Some(h) = h {
                            h.check(is, &format!("{kp}.{i}.{side}"));
                        }
                    }
                    if i > 0 {
                        is.check(
                            k.f > keys[i - 1].f,
                            &format!("{kp}.{i}.f"),
                            "Key frames must be strictly increasing",
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issues(k: &Keyed, min: Option<f64>, max: Option<f64>) -> Vec<String> {
        let mut is = Issues::default();
        k.check(&mut is, "transform.x", min, max);
        is.messages().to_vec()
    }

    #[test]
    fn check_reports_zod_style_issues() {
        let k = |keys: &str| serde_json::from_str::<Keyed>(keys).unwrap();
        assert!(issues(&Keyed::from(1.0), Some(0.0), Some(2.0)).is_empty());
        assert_eq!(
            issues(&Keyed::from(3.0), Some(0.0), Some(2.0)),
            ["transform.x: Number must be less than or equal to 2"]
        );
        assert_eq!(
            issues(
                &k(
                    r#"{"keys":[{"f":0,"v":1,"ease":"bezier","out":{"x":1.5,"v":9}},{"f":2,"v":1,"in":{"x":-0.5,"v":0}}]}"#
                ),
                None,
                None
            ),
            [
                "transform.x.keys.0.out.x: Number must be less than or equal to 1",
                "transform.x.keys.1.in.x: Number must be greater than or equal to 0"
            ]
        );
        assert_eq!(
            issues(&k(r#"{"keys":[]}"#), None, None),
            ["transform.x.keys: Array must contain at least 1 element(s)"]
        );
        assert_eq!(
            issues(
                &k(r#"{"keys":[{"f":2,"v":1},{"f":2,"v":-1}]}"#),
                Some(0.0),
                None
            ),
            [
                "transform.x.keys.1.v: Number must be greater than or equal to 0",
                "transform.x.keys.1.f: Key frames must be strictly increasing"
            ]
        );
    }
}
