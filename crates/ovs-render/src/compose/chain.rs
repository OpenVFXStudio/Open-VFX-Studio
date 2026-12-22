//! The full layer chain: crop, flip, anchor, width/height scale, blend, the colour block and the flash wash, for a
//! layer that uses any of them (spec stage 1 in Open-VFX-Studio-dev, 2026-12-17-effects-keyframes-speed-design).
//! A layer that uses none goes through the graph's legacy path, so its filter text stays byte-identical.
//!
//! Order after the source, its fps/setpts and mask: flip → crop (transparent boxes) → colour → washes → fit into a
//! frame-shaped box (`FW×FH`, the output size × `ss`) → opacity → rotate (in a `D×D` box) → scale to the drawn size
//! → overlay. Width/height scale act in frame axes after rotation. The filters that take per-frame commands are named
//! after the input index.
//!
//! A layer whose values change within a chunk gets them per frame through `sendcmd` ([`commands`]), worked out here
//! (the render never turns eases into ffmpeg expressions). That order is the only one ffmpeg allows: an animated
//! `scale=eval=frame` changes the frame size, so nothing but the overlay may follow it. A layer that does not change
//! within the chunk keeps the static text: an animated scale and rotation cost about half the speed (10 s of 1080p:
//! 75 fps keyed against 161 static with the same values; the spec measured 86 against 290).
use std::collections::HashSet;
use std::f64::consts::PI;

use super::color::{ColorUse, color_filters, color_options};
use super::grade::{GradeUse, grade_filters, grade_options, is_behind};
use super::graph::{escape_filter_text, sec};
use super::pick::{pick_filters, pick_options};
use super::resolve::Layer;
use super::values::{FrameValues, Wash};
use crate::js::{js_num, js_round};
use ovs_project::{Blend, Keyed};

/// True when the layer's picture uses none of the stage 1 fields: no keyed transform number, and every new
/// transform field, colour value and effect absent or neutral (flip false, blend normal, crop and anchor 0, width
/// and height scale 1, colour 0, effects off, no page effect, no fade, no transition). A keyed volume alone changes only the sound. Such a
/// layer is built by today's code, unchanged, and pays nothing.
pub fn is_legacy(l: &Layer) -> bool {
    l.shapes.is_empty() && is_plain(l)
}

/// [`is_legacy`] whatever its drawn masks: an adjustment clip that is plain changes nothing.
pub(crate) fn is_plain(l: &Layer) -> bool {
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
            && !c.has_grade()
    });
    !keyed
        && neutral_transform
        && neutral_color
        && l.effects.iter().all(|e| !e.on)
        && l.pages.is_empty()
        && l.cut.is_none()
        && l.ramps.is_empty()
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
    /// The wheels, curves and LUT.
    pub grade: GradeUse,
    /// Per wash of the layer: whether it shows on some frame.
    pub washes: Vec<bool>,
    /// Per crop side (left, right, top, bottom): whether it crops on some frame.
    pub crops: [bool; 4],
}

impl ChunkUse {
    /// `lut` is the layer's prepared LUT ([`super::grade::lut_files`]), `pick` the table of the one colour it is kept to.
    pub(crate) fn of<'a, I>(frames: I, lut: Option<&str>, pick: Option<&str>) -> ChunkUse
    where
        I: IntoIterator<Item = &'a FrameValues> + Clone,
    {
        let mut ss: f64 = 1.0;
        let mut u = ChunkUse {
            ss: 1.0,
            opacity: false,
            rotates: false,
            color: ColorUse::of(frames.clone()),
            grade: GradeUse::of(frames.clone().into_iter().map(|v| v.grade.as_ref()), lut),
            washes: frames
                .clone()
                .into_iter()
                .next()
                .map_or(vec![], |v| vec![false; v.washes.len()]),
            crops: [false; 4],
        };
        for v in frames {
            ss = ss.max(v.scale * v.scale_x.max(v.scale_y));
            u.opacity |= v.opacity < 1.0;
            u.rotates |= v.rotation != 0.0;
            for (s, c) in u.crops.iter_mut().zip(crops(v)) {
                *s |= c > 0.0;
            }
            for (n, w) in v.washes.iter().enumerate() {
                if let Some(s) = u.washes.get_mut(n) {
                    *s |= w.amount != 0.0;
                }
            }
        }
        u.ss = ss.clamp(1.0, 3.0);
        if u.color.any() || u.grade.any() {
            u.grade.pick = pick.map(str::to_owned);
        }
        u
    }
}

/// `#rrggbb` as ffmpeg's `0xRRGGBB` (white when it is not a colour).
fn hex(c: &str) -> String {
    let ok = c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|h| h.is_ascii_hexdigit());
    format!("0x{}", if ok { &c[1..] } else { "ffffff" })
}

/// The crop sides (left, right, top, bottom), each clamped to 0..1.
fn crops(v: &FrameValues) -> [f64; 4] {
    [v.crop_left, v.crop_right, v.crop_top, v.crop_bottom].map(|s| s.clamp(0.0, 1.0))
}

/// A crop on a layer with page effects (stage 3): the layer's picture is the effect's `frame`-sized output, with the
/// clip's `picture` fitted (contain) in its middle, while the crop stays in % of that picture. Each side (left, right,
/// top, bottom) `c > 0` becomes the share of the frame `((F − p)/2 + c·p)/F`, `p` the fitted picture's side along that
/// axis: the margin beyond the picture is cut with it. 0 stays 0 (the margin of an uncropped side stays, transparent
/// unless an effect drew there). Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages ("Crop on an effect layer").
pub fn effect_crop(c: [f64; 4], picture: (f64, f64), frame: (f64, f64)) -> [f64; 4] {
    let (pw, ph) = picture;
    let (fw, fh) = frame;
    if !(pw > 0.0 && ph > 0.0 && fw > 0.0 && fh > 0.0) {
        return c;
    }
    let k = (fw / pw).min(fh / ph);
    let fitted = [pw * k, pw * k, ph * k, ph * k];
    let sides = [fw, fw, fh, fh];
    let mut out = [0.0; 4];
    for i in 0..4 {
        let s = c[i].clamp(0.0, 1.0);
        if s > 0.0 {
            out[i] = (((sides[i] - fitted[i]) / 2.0 + s * fitted[i]) / sides[i]).clamp(0.0, 1.0);
        }
    }
    out
}

/// The suffix of a crop side's box (`drawbox@k{idx}_{side}`), in the order of [`crops`].
const SIDES: [&str; 4] = ["l", "r", "t", "b"];

/// Each crop side is a full-size transparent box slid in from its edge: only its x (left, right) or y (top, bottom)
/// depends on the amount `f`. drawbox truncates its numbers and reads a size of 0 as the whole picture, so a size of
/// `iw*f` blanked everything under one pixel and left the last column of a right crop; truncating a position
/// (towards zero) covers a part pixel instead. At 0 the box lies just outside the picture.
fn crop_position(side: usize, f: f64) -> (&'static str, String) {
    let f = sec(f);
    match side {
        0 => ("x", format!("iw*{f}-iw")),
        1 => ("x", format!("iw-iw*{f}")),
        2 => ("y", format!("ih*{f}-ih")),
        _ => ("y", format!("ih-ih*{f}")),
    }
}

/// A wash's `drawbox` colour: its colour at its amount.
fn wash_color(w: &Wash) -> String {
    format!("{}@{}", hex(&w.color), sec(w.amount.clamp(0.0, 1.0)))
}

/// Wash `n` of input `idx` as the chain draws it: a whole-picture `drawbox` that blends its colour at its amount
/// over the picture and keeps the alpha (no `replace`). The preview's shader draws the same (`grade.frag`).
pub fn wash_filter(idx: usize, n: usize, w: &Wash) -> String {
    format!(
        "drawbox@w{idx}_{n}=x=0:y=0:w=iw:h=ih:t=fill:color={}",
        wash_color(w)
    )
}

/// An overlay position as the overlay draws it: ffmpeg reads the six-place number, truncates it towards zero to a
/// whole pixel and, on a yuv420p picture, clears the last bit (`(int)x & ~1`, so −3 draws at −4). Sending positions
/// as drawn means frames that land on the same pixel send nothing. `even` for an overlay straight onto the yuv420p
/// picture; a moving layer on its own canvas (or a blend's) is drawn in RGB, whole pixels.
pub fn drawn(n: f64, even: bool) -> String {
    let px = (js_round(n * 1e6) / 1e6).trunc() as i64;
    js_num((if even { px & !1 } else { px }) as f64)
}

/// The fit box (`FW×FH`) of a chunk: the output frame × the chunk's supersampling, even.
pub(crate) fn fit_box(frame: (f64, f64), ss: f64) -> (f64, f64) {
    (even(frame.0 * ss), even(frame.1 * ss))
}

/// One command a filter takes: (filter instance, option, value as printed).
type Target = (String, &'static str, String);

/// Every value one frame gives the layer's named filters, in chain order, printed as the filters print them. The
/// list has the same entries for every frame of a chunk; a filter absent from the chain never changes in it (its
/// value is neutral on every frame), so it never gets a command.
#[allow(clippy::too_many_arguments)]
fn targets(
    v: &FrameValues,
    idx: usize,
    canvas: (f64, f64),
    rotates: bool,
    out: (f64, f64),
    kx: f64,
    ss: f64,
    used: ColorUse,
    graded: &GradeUse,
    even: bool,
) -> Vec<Target> {
    let mut t: Vec<Target> = vec![];
    for (side, f) in crops(v).into_iter().enumerate() {
        let (o, n) = crop_position(side, f);
        t.push((format!("drawbox@k{idx}_{}", SIDES[side]), o, n));
    }
    t.extend(color_options(v, idx, used));
    t.extend(grade_options(v.grade.as_ref(), idx, graded));
    if graded.pick.is_some() {
        t.extend(pick_options(v.pick.as_ref(), idx));
    }
    for (n, w) in v.washes.iter().enumerate() {
        t.push((format!("drawbox@w{idx}_{n}"), "c", wash_color(w)));
    }
    let p = place(v, canvas, rotates, out, kx, ss);
    let opacity = sec(v.opacity.clamp(0.0, 1.0));
    t.push((format!("colorchannelmixer@o{idx}"), "aa", opacity));
    t.push((format!("rotate@r{idx}"), "a", sec(p.angle)));
    let s = format!("scale@s{idx}");
    t.push((s.clone(), "w", js_num(p.out_w)));
    t.push((s, "h", js_num(p.out_h)));
    let o = format!("overlay@v{idx}");
    t.push((o.clone(), "x", drawn(p.x, even)));
    t.push((o, "y", drawn(p.y, even)));
    t
}

/// A layer's per-frame commands over a chunk and the filters they reach.
pub(crate) struct Animation {
    /// The `sendcmd` text; empty when nothing changes (the layer keeps the static chain).
    pub text: String,
    /// The filter instances that take a command.
    pub moving: HashSet<String>,
    /// `text` by interval: its time and its `(target, command)` pairs ([`Animation::text_for`]).
    intervals: Vec<(String, Vec<(String, String)>)>,
}

impl Animation {
    /// The `sendcmd` text of the commands whose target `keep` accepts (empty when none).
    pub fn text_for(&self, keep: impl Fn(&str) -> bool) -> String {
        self.intervals
            .iter()
            .filter_map(|(at, cmds)| {
                let kept: Vec<&str> = cmds
                    .iter()
                    .filter(|(t, _)| keep(t))
                    .map(|(_, c)| c.as_str())
                    .collect();
                (!kept.is_empty()).then(|| format!("{at} {}", kept.join(", ")))
            })
            .collect::<Vec<_>>()
            .join(";")
    }
}

/// See [`commands`]; `even` sends overlay positions for an overlay straight onto the yuv420p picture ([`drawn`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn animate(
    per_frame: &[(i64, FrameValues)],
    idx: usize,
    fps: f64,
    canvas: (f64, f64),
    rotates: bool,
    out: (f64, f64),
    kx: f64,
    ss: f64,
    used: ColorUse,
    graded: &GradeUse,
    even: bool,
) -> Animation {
    let mut intervals: Vec<(String, Vec<(String, String)>)> = vec![];
    let mut moving = HashSet::new();
    let mut prev: Option<Vec<Target>> = None;
    for (n, v) in per_frame {
        let cur = targets(v, idx, canvas, rotates, out, kx, ss, used, graded, even);
        if let Some(prev) = &prev {
            let changed: Vec<(String, String)> = cur
                .iter()
                .zip(prev)
                .filter(|(a, b)| a != b)
                .map(|((t, o, val), _)| {
                    moving.insert(t.clone());
                    // `sendcmd` reads a comma as the next command.
                    let q = if val.contains(',') { "'" } else { "" };
                    (t.clone(), format!("[enter] {t} {o} {q}{val}{q}"))
                })
                .collect();
            if !changed.is_empty() {
                // Half a frame before the frame's own time, so a time rounded to six places never misses it.
                let at = (*n as f64 - 0.5).max(0.0) / fps;
                intervals.push((sec(at), changed));
            }
        }
        prev = Some(cur);
    }
    let mut a = Animation {
        text: String::new(),
        moving,
        intervals,
    };
    a.text = a.text_for(|_| true);
    a
}

/// The `sendcmd` text for one layer over a chunk. `per_frame` holds the output frame (counted from the chunk's start,
/// as the layer's timestamps are after its `setpts`) and the values of each frame the layer shows. For each frame
/// after the first whose printed values differ from the frame before, one interval at `max(0, n − 0.5) / fps`
/// seconds with `[enter]` and only the changed options: crop box positions, colour filter options, wash colours,
/// `colorchannelmixer@o aa`, `rotate@r a`, `scale@s w`/`h` and `overlay@v x`/`y`. Held stretches give nothing; a
/// layer that never changes gives an empty text. The other arguments are [`place`]'s and the colour filters used.
#[allow(clippy::too_many_arguments)]
pub fn commands(
    per_frame: &[(i64, FrameValues)],
    idx: usize,
    fps: f64,
    canvas: (f64, f64),
    rotates: bool,
    out: (f64, f64),
    kx: f64,
    ss: f64,
    used: ColorUse,
) -> String {
    animate(
        per_frame,
        idx,
        fps,
        canvas,
        rotates,
        out,
        kx,
        ss,
        used,
        &GradeUse::default(),
        false,
    )
    .text
}

/// Whether filter instance `target` of input `idx` stands behind the drawn masks of `l`. They are merged in between the
/// layer's own filters, a sync point, so what is behind them gets its commands behind them.
pub(crate) fn after_masks(l: &Layer, target: &str, idx: usize) -> bool {
    !l.shapes.is_empty()
        && ["colorchannelmixer@o", "rotate@r", "scale@s"]
            .iter()
            .any(|n| target == format!("{n}{idx}"))
}

/// The filters after the source's fps/setpts/format and mask, up to the scale to the drawn size, with the values `v`
/// of the layer's first frame in the chunk, and where to overlay the result. `frame` is the output size, `scene`
/// leaves out colour and washes, and `anim.moving` names the filters that take per-frame commands: crop boxes among them
/// are named, and an animated scale evaluates per frame. A LUT that shows in part sends some of the commands itself
/// ([`GradeUse::sends`]). The number between them says how many of the filters come before a layer's drawn masks: those
/// up to the fit box, which the masks are drawn on. The filters after them get their commands there ([`after_masks`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn layer_filters(
    l: &Layer,
    v: &FrameValues,
    u: &ChunkUse,
    idx: usize,
    frame: (f64, f64),
    kx: f64,
    scene: bool,
    anim: &Animation,
) -> (Vec<String>, usize, Placement) {
    let t = &l.transform;
    let moving = &anim.moving;
    let mut f: Vec<String> = vec![];
    if t.flip_x == Some(true) {
        f.push("hflip".into());
    }
    if t.flip_y == Some(true) {
        f.push("vflip".into());
    }
    for (side, c) in crops(v).into_iter().enumerate() {
        if !u.crops[side] {
            continue;
        }
        let named = format!("drawbox@k{idx}_{}", SIDES[side]);
        let name = if moving.contains(&named) {
            named.as_str()
        } else {
            "drawbox"
        };
        let (o, n) = crop_position(side, c);
        let (x, y) = if o == "x" {
            (n, "0".into())
        } else {
            ("0".into(), n)
        };
        f.push(format!(
            "{name}=x={x}:y={y}:w=iw:h=ih:t=fill:color=black@0:replace=1"
        ));
    }
    if !scene {
        let send = |keep: &dyn Fn(&str) -> bool| {
            let t = anim.text_for(|t| keep(t) && !after_masks(l, t, idx));
            (!t.is_empty()).then(|| format!("sendcmd=c={}", escape_filter_text(&t)))
        };
        let mut colour = color_filters(v, idx, u.color);
        match &u.grade.pick {
            None => {
                colour.extend(grade_filters(v.grade.as_ref(), idx, &u.grade, &send));
                f.extend(colour);
            }
            // What stands behind the grade stands behind the merge here.
            Some(table) => {
                colour.extend(grade_filters(v.grade.as_ref(), idx, &u.grade, &|keep| {
                    send(&|t| keep(t) && !is_behind(t, idx))
                }));
                let mixed = u.grade.mixed;
                f.push(pick_filters(
                    v.pick.as_ref(),
                    idx,
                    table,
                    &colour,
                    mixed,
                    &send,
                ));
            }
        }
        for (n, w) in v.washes.iter().enumerate() {
            if u.washes.get(n) == Some(&true) {
                f.push(wash_filter(idx, n, w));
            }
        }
    }
    let (fw, fh) = fit_box(frame, u.ss);
    let (fws, fhs) = (js_num(fw), js_num(fh));
    f.push(format!(
        "scale=w={fws}:h={fhs}:force_original_aspect_ratio=decrease,pad=w={fws}:h={fhs}:x=(ow-iw)/2:y=(oh-ih)/2:color=black@0,setsar=1"
    ));
    let fitted = f.len();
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
    // An animated scale changes the frame size each frame: only the overlay may follow it.
    let eval = if moving.contains(&format!("scale@s{idx}")) {
        ":eval=frame"
    } else {
        ""
    };
    f.push(format!(
        "scale@s{idx}=w={}:h={}{eval}",
        js_num(p.out_w),
        js_num(p.out_h)
    ));
    (f, fitted, p)
}
