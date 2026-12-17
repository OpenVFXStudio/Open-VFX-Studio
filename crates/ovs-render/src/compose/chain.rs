//! The full layer chain: crop, flip, anchor, width/height scale, blend, the colour block and the flash wash, for a
//! layer that uses any of them (spec stage 1 in Open-VFX-Studio-dev, 2026-12-17-effects-keyframes-speed-design).
//! A layer that uses none goes through the graph's legacy path, so its filter text stays byte-identical.
//!
//! Order after the source, its fps/setpts and mask: flip → crop (transparent boxes) → colour → washes → fit into a
//! frame-shaped box (`FW×FH`, the output size × `ss`) → opacity → rotate (in a `D×D` box) → scale to the drawn size
//! → overlay. Width/height scale act in frame axes after rotation. The filters that later take per-frame commands
//! are named after the input index.
use std::f64::consts::PI;

use super::color::{ColorUse, color_filters};
use super::graph::sec;
use super::resolve::Layer;
use super::values::FrameValues;
use crate::js::{js_num, js_round};
use ovs_project::{Blend, Keyed};

/// True when the layer's picture uses none of the stage 1 fields: no keyed transform number, and every new
/// transform field, colour value and effect absent or neutral (flip false, blend normal, crop and anchor 0, width
/// and height scale 1, colour 0, effects off). A keyed volume alone changes only the sound. Such a layer is built by
/// today's code, unchanged, and pays nothing.
pub fn is_legacy(l: &Layer) -> bool {
    let t = &l.transform;
    let keyed = [&t.x, &t.y, &t.scale, &t.rotation, &t.opacity]
        .iter()
        .any(|k| k.is_keyed());
    // Absent, or a plain number equal to the neutral value.
    let plain = |k: &Option<Keyed>, n: f64| match k {
        None => true,
        Some(Keyed::Num(v)) => *v == n,
        Some(Keyed::Keys { .. }) => false,
    };
    let neutral_transform = plain(&t.scale_x, 1.0)
        && plain(&t.scale_y, 1.0)
        && plain(&t.crop_left, 0.0)
        && plain(&t.crop_right, 0.0)
        && plain(&t.crop_top, 0.0)
        && plain(&t.crop_bottom, 0.0)
        && plain(&t.anchor_x, 0.0)
        && plain(&t.anchor_y, 0.0)
        && t.flip_x != Some(true)
        && t.flip_y != Some(true)
        && matches!(t.blend, None | Some(Blend::Normal));
    let neutral_color = l.color.as_ref().is_none_or(|c| {
        [
            &c.exposure,
            &c.contrast,
            &c.saturation,
            &c.temperature,
            &c.vibrance,
        ]
        .iter()
        .all(|k| plain(k, 0.0))
    });
    !keyed && neutral_transform && neutral_color && l.effects.iter().all(|e| !e.on)
}

/// Where a layer is drawn: the rotate angle (radians, clockwise), the size it is scaled to and the overlay's
/// top-left corner, in output pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub angle: f64,
    pub out_w: f64,
    pub out_h: f64,
    pub x: f64,
    pub y: f64,
}

/// The nearest even whole number, at least 2.
pub(crate) fn even(n: f64) -> f64 {
    (js_round(n / 2.0) * 2.0).max(2.0)
}

/// The side of the square box a `w×h` picture turns in without losing a corner: hypot rounded up to even.
pub(crate) fn turn_box(w: f64, h: f64) -> f64 {
    let d = w.hypot(h).ceil();
    d + d % 2.0
}

/// Places one frame of a layer. `canvas` is the output frame, `out` the fit box (`FW×FH`) the chain made, `rotates`
/// whether the chain turns it (then the box is `D×D`), `kx` output pixels per project pixel and `ss` the fit box's
/// supersampling. The drawn size is the box × (scale·scaleX, scale·scaleY) / ss. The box's centre lands at the
/// frame centre + kx·(x, y) + kx·a − M·kx·a, with a the anchor and M = diag(scale·scaleX, scale·scaleY)·R(rotation,
/// clockwise): scaling and turning go about the anchor, and moving the anchor alone moves nothing.
pub fn place(
    v: &FrameValues,
    canvas: (f64, f64),
    rotates: bool,
    out: (f64, f64),
    kx: f64,
    ss: f64,
) -> Placement {
    let (bw, bh) = if rotates {
        let d = turn_box(out.0, out.1);
        (d, d)
    } else {
        out
    };
    let (sx, sy) = (v.scale * v.scale_x, v.scale * v.scale_y);
    let (out_w, out_h) = (even(bw * sx / ss), even(bh * sy / ss));
    let angle = v.rotation * PI / 180.0;
    let (ax, ay) = (kx * v.anchor_x, kx * v.anchor_y);
    // Clockwise on screen (y points down).
    let (c, s) = (angle.cos(), angle.sin());
    let (rx, ry) = (ax * c - ay * s, ax * s + ay * c);
    let cx = canvas.0 / 2.0 + kx * v.x + ax - sx * rx;
    let cy = canvas.1 / 2.0 + kx * v.y + ay - sy * ry;
    Placement {
        angle,
        out_w,
        out_h,
        x: cx - out_w / 2.0,
        y: cy - out_h / 2.0,
    }
}

/// What a layer needs over the frames of a chunk: the fit box's supersampling and which named filters are present.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChunkUse {
    /// clamp(max of scale·max(scaleX, scaleY), 1, 3).
    pub ss: f64,
    pub opacity: bool,
    pub rotates: bool,
    pub color: ColorUse,
    /// Per wash of the layer: whether it shows on some frame.
    pub washes: Vec<bool>,
}

impl ChunkUse {
    pub(crate) fn of(frames: &[FrameValues]) -> ChunkUse {
        let mut ss: f64 = 1.0;
        let mut u = ChunkUse {
            ss: 1.0,
            opacity: false,
            rotates: false,
            color: ColorUse::of(frames),
            washes: frames
                .first()
                .map_or(vec![], |v| vec![false; v.washes.len()]),
        };
        for v in frames {
            ss = ss.max(v.scale * v.scale_x.max(v.scale_y));
            u.opacity |= v.opacity < 1.0;
            u.rotates |= v.rotation != 0.0;
            for (n, w) in v.washes.iter().enumerate() {
                if let Some(s) = u.washes.get_mut(n) {
                    *s |= w.amount != 0.0;
                }
            }
        }
        u.ss = ss.clamp(1.0, 3.0);
        u
    }
}

/// `#rrggbb` as ffmpeg's `0xRRGGBB` (white when it is not a colour).
fn hex(c: &str) -> String {
    let ok = c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|h| h.is_ascii_hexdigit());
    format!("0x{}", if ok { &c[1..] } else { "ffffff" })
}

/// The filters after the source's fps/setpts/format and mask, up to the scale to the drawn size, with one frame's
/// values `v` (the chunk's first: constant over the chunk), and where to overlay the result. `frame` is the output
/// size, `scene` leaves out colour and washes.
pub(crate) fn layer_filters(
    l: &Layer,
    v: &FrameValues,
    u: &ChunkUse,
    idx: usize,
    frame: (f64, f64),
    kx: f64,
    scene: bool,
) -> (Vec<String>, Placement) {
    let t = &l.transform;
    let mut f: Vec<String> = vec![];
    if t.flip_x == Some(true) {
        f.push("hflip".into());
    }
    if t.flip_y == Some(true) {
        f.push("vflip".into());
    }
    let crop = |s: f64| s.clamp(0.0, 1.0);
    let boxed = |x: &str, y: &str, w: &str, h: &str| {
        format!("drawbox=x={x}:y={y}:w={w}:h={h}:t=fill:color=black@0:replace=1")
    };
    let (cl, cr, ct, cb) = (
        crop(v.crop_left),
        crop(v.crop_right),
        crop(v.crop_top),
        crop(v.crop_bottom),
    );
    // Each side is a full-size box slid in from its edge: drawbox truncates its numbers and reads a size of 0 as the
    // whole picture, so a size of `iw*f` blanked everything under one pixel and left the last column of a right
    // crop. Truncating a position (towards zero) covers a part pixel instead, and only x or y moves.
    if cl > 0.0 {
        f.push(boxed(&format!("iw*{}-iw", sec(cl)), "0", "iw", "ih"));
    }
    if cr > 0.0 {
        f.push(boxed(&format!("iw-iw*{}", sec(cr)), "0", "iw", "ih"));
    }
    if ct > 0.0 {
        f.push(boxed("0", &format!("ih*{}-ih", sec(ct)), "iw", "ih"));
    }
    if cb > 0.0 {
        f.push(boxed("0", &format!("ih-ih*{}", sec(cb)), "iw", "ih"));
    }
    if !scene {
        f.extend(color_filters(v, idx, u.color));
        for (n, w) in v.washes.iter().enumerate() {
            if u.washes.get(n) == Some(&true) {
                f.push(format!(
                    "drawbox@w{idx}_{n}=x=0:y=0:w=iw:h=ih:t=fill:color={}@{}",
                    hex(&w.color),
                    sec(w.amount.clamp(0.0, 1.0))
                ));
            }
        }
    }
    let (fw, fh) = (even(frame.0 * u.ss), even(frame.1 * u.ss));
    let (fws, fhs) = (js_num(fw), js_num(fh));
    f.push(format!(
        "scale=w={fws}:h={fhs}:force_original_aspect_ratio=decrease,pad=w={fws}:h={fhs}:x=(ow-iw)/2:y=(oh-ih)/2:color=black@0,setsar=1"
    ));
    let p = place(v, frame, u.rotates, (fw, fh), kx, u.ss);
    if u.opacity {
        f.push(format!(
            "colorchannelmixer@o{idx}=aa={}",
            sec(v.opacity.clamp(0.0, 1.0))
        ));
    }
    if u.rotates {
        let d = js_num(turn_box(fw, fh));
        f.push(format!(
            "rotate@r{idx}=a={}:c=none:ow={d}:oh={d}",
            sec(p.angle)
        ));
    }
    f.push(format!(
        "scale@s{idx}=w={}:h={}",
        js_num(p.out_w),
        js_num(p.out_h)
    ));
    (f, p)
}
