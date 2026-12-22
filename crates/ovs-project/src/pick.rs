//! "One colour only": the part of a picture a clip's colour block changes (its `pick`, a colour, with a range and a
//! soft edge). How far a pixel's colour is from the picked one goes by the ratios of its levels (their logarithm), so a
//! red coat is one colour from its lit side to its shadow; another hue is far, a paler one of the same hue half as far (a
//! grey is always another), and brightness counts little, unless the picked colour is a grey, where it is all there is.
//!
//! The distance is a table ([`pick_table`]) which the preview's shader and the render (ffmpeg's `lut3d`,
//! `ovs-render` compose/pick.rs) read alike; [`pick_level`] makes it a share by range and edge. The TypeScript twin is
//! `packages/project/src/pick.ts`, operation for operation; both are pinned by conformance/grade/pick.json.
use crate::schema::Color;
use serde::Serialize;

/// The pick at one frame, plain numbers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PickValues {
    pub color: String,
    #[serde(serialize_with = "crate::schema::num::ser")]
    pub range: f64,
    #[serde(serialize_with = "crate::schema::num::ser")]
    pub edge: f64,
    pub invert: bool,
}

/// The fields of a colour block that belong to it, in the file's order.
pub const PICK_KEYS: [&str; 4] = ["pick", "pickRange", "pickEdge", "pickInvert"];
/// Range and edge when a colour block does not say them.
pub const PICK_RANGE: f64 = 0.2;
pub const PICK_EDGE: f64 = 0.1;

/// The pick of a colour block at key time `k`; `None` when it has none.
pub fn pick_at(c: Option<&Color>, k: f64) -> Option<PickValues> {
    let c = c?;
    Some(PickValues {
        color: c.pick.clone()?,
        range: c.pick_range.as_ref().map_or(PICK_RANGE, |v| v.at(k)),
        edge: c.pick_edge.as_ref().map_or(PICK_EDGE, |v| v.at(k)),
        invert: c.pick_invert == Some(true),
    })
}

/// Points a side of the table.
pub const PICK_SIZE: usize = 33;
/// The logarithm's foot: what keeps the noise of near black from being a strong colour.
const FOOT: f64 = 1.0 / 16.0;
/// The distance shown as 1: further is as far.
const FAR: f64 = 0.6;
/// How far any grey is from a colour that is none, however dull it is: a new pick stops before that.
const GREY: f64 = 0.35;

/// A level 0..=1 on the scale the distance is measured on, 0..=1.
pub fn pick_scale(c: f64) -> f64 {
    ((c + FOOT) / FOOT).log2() / ((1.0 + FOOT) / FOOT).log2()
}

/// The distance as three sums: with `s` the [`pick_scale`] of a colour's red, green and blue, it is the length of
/// `rows[i]·s - at[i]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PickAxes {
    pub rows: [[f64; 3]; 3],
    pub at: [f64; 3],
}

/// `color` is `#rrggbb` (the schema's check).
pub fn pick_axes(color: &str) -> PickAxes {
    let s = [1, 3, 5].map(|i| {
        let level = color
            .get(i..i + 2)
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        pick_scale(f64::from(level.unwrap_or(0)) / 255.0)
    });
    let (r6, r2) = (6f64.sqrt(), 2f64.sqrt());
    // How far from grey, two ways, and how bright.
    let a = [2.0 / r6, -1.0 / r6, -1.0 / r6];
    let b = [0.0, 1.0 / r2, -1.0 / r2];
    let dot = |w: &[f64; 3]| w[0] * s[0] + w[1] * s[1] + w[2] * s[2];
    let (a0, b0) = (dot(&a), dot(&b));
    let far = (a0 * a0 + b0 * b0).sqrt();
    // 0 for a grey, 1 for a plain colour.
    let plain = (far / 0.15).min(1.0);
    let (x, y) = if far > 0.0 {
        (a0 / far, b0 / far)
    } else {
        (1.0, 0.0)
    };
    let paler = (1.0 - 0.5 * plain) / FAR;
    // A dull colour lies near the greys, so its hue is looked at closer; not that of a grey, which is noise.
    let hued = ((far - 0.02) / 0.04).clamp(0.0, 1.0);
    let closer = if far > 0.0 {
        1.0 + hued * ((GREY / (paler * far)).max(1.0) - 1.0)
    } else {
        1.0
    };
    let along = closer * paler;
    let across = closer / FAR;
    let bright = (0.6 - 0.45 * plain) / FAR / 3.0;
    let rows = [
        [0, 1, 2].map(|i| along * (x * a[i] + y * b[i])),
        [0, 1, 2].map(|i| across * (x * b[i] - y * a[i])),
        [bright; 3],
    ];
    PickAxes {
        rows,
        at: [dot(&rows[0]), dot(&rows[1]), dot(&rows[2])],
    }
}

/// The distance of [`PICK_SIZE`]³ colours from the picked one, 0..=255 (255: as far or further), red fastest.
pub fn pick_table(color: &str) -> Vec<u8> {
    let PickAxes { rows, at } = pick_axes(color);
    let s: Vec<f64> = (0..PICK_SIZE)
        .map(|i| pick_scale(i as f64 / (PICK_SIZE - 1) as f64))
        .collect();
    let mut out = Vec::with_capacity(PICK_SIZE.pow(3));
    for b in &s {
        for g in &s {
            for r in &s {
                let mut sum = 0.0;
                for (row, at) in rows.iter().zip(at) {
                    let d = row[0] * r + row[1] * g + row[2] * b - at;
                    sum += d * d;
                }
                out.push((sum.sqrt().min(1.0) * 255.0 + 0.5).floor() as u8);
            }
        }
    }
    out
}

/// How much of a pixel at distance `d` (0..=255) is picked, 0..=255: all of it up to `range`, none from `range + edge`
/// on.
pub fn pick_level(d: f64, v: &PickValues) -> u8 {
    let far = (v.range + v.edge) * 255.0;
    let on = if v.edge > 0.0 {
        (((far - d) / (v.edge * 255.0)).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8
    } else if d <= far {
        255
    } else {
        0
    };
    if v.invert { 255 - on } else { on }
}
