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
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Key {
    #[serde(deserialize_with = "num::de_int")]
    pub f: i64,
    #[serde(serialize_with = "num::ser")]
    pub v: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Ease>,
}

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

/// The eased fraction for `t` in 0..1.
pub fn ease_at(e: Ease, t: f64) -> f64 {
    let u = 1.0 - t;
    match e {
        Ease::Linear => t,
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
    k0.v + (k1.v - k0.v) * ease_at(k0.ease.unwrap_or(Ease::Linear), t)
}

/// The item's own key time `cut` frames after its start on the timeline: a clip's source frames (through its time map
/// when it has speed, see [`clip_key_frame`]), a scene's scene frames. The one place this mapping lives in Rust
/// (`itemKeyFrame` in `packages/project/src/resolve.ts`).
pub fn item_key_frame(item: &Item, cut: i64) -> i64 {
    match item {
        Item::Clip(c) => clip_key_frame(c, cut),
        Item::Scene(s) => s.r#in + cut,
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
                || c.effects
                    .as_ref()
                    .is_some_and(|e| e.iter().any(crate::schema::ClipEffect::on))
        }
        Item::Scene(s) => transform_keyed(&s.transform),
        _ => false,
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
