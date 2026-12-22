//! The filters of a transition: its two pictures, each drawn alone on a transparent picture the size of the frame
//! (`[p{idx}]`, by `graph.rs`), put together as [`ovs_project::cuts::cut_look`] says and laid over the picture so far.
//!
//! The two are added as premultiplied colour, so a transparent scene or a picture that does not fill the frame crosses
//! as it should. What changes from frame to frame goes through `sendcmd`, worked out here from the timeline frame, so a
//! chunk that starts in the middle of a transition draws what one that does not start there draws.
use ovs_project::Blend;
use ovs_project::cuts::{CutLook, CutSide, LayerCut};

use super::graph::{escape_filter_text, sec};
use super::matrix;
use super::trail::trail_filters;
use crate::js::{js_num, js_round};

/// One side of a transition, drawn on `[p{idx}]` for output frames `start..end`.
pub(crate) struct Side<'a> {
    pub idx: usize,
    pub cut: &'a LayerCut,
    pub start: i64,
    pub end: i64,
    pub blend: Option<Blend>,
}

/// The output a chunk is drawn on.
pub(crate) struct Frame {
    pub w: f64,
    pub h: f64,
    pub fps: f64,
    /// The timeline frame of output frame 0.
    pub first: i64,
    pub seconds: f64,
    /// The ground is transparent and stays so (`graph::build_graph_on`).
    pub clear: bool,
}

/// Whether the layer with `cut` is the other side of the one waiting.
pub(crate) fn completes(waiting: &[Side], cut: Option<&LayerCut>) -> bool {
    matches!((waiting, cut), ([one], Some(c)) if one.cut.id == c.id && one.cut.start == c.start && one.cut.side != c.side)
}

/// A frame-sized transparent picture for output frames `start..end`, on the output's time.
pub(crate) fn canvas(f: &Frame, start: i64, end: i64) -> String {
    let fps = js_num(f.fps);
    format!(
        "color=c=black@0:s={}x{}:r={fps}:d={},format=rgba,setpts=PTS+{start}/({fps}*TB)",
        js_num(f.w),
        js_num(f.h),
        sec((end - start) as f64 / f.fps),
    )
}

/// Lays the sides that wait over `[v{vi}]`, and empties them. Two that blend with the picture below in different ways
/// go on one after the other.
pub(crate) fn flush(sides: &mut Vec<Side>, f: &Frame, parts: &mut Vec<String>, vi: &mut usize) {
    let all = std::mem::take(sides);
    let normal = |b: Option<Blend>| b.unwrap_or(Blend::Normal);
    match &all[..] {
        [a, b] if normal(a.blend) == normal(b.blend) => {
            let (from, to) = if a.cut.side == CutSide::From {
                (a, b)
            } else {
                (b, a)
            };
            join(Some(from), Some(to), f, parts, vi);
        }
        _ => {
            for s in &all {
                match s.cut.side {
                    CutSide::From => join(Some(s), None, f, parts, vi),
                    CutSide::To => join(None, Some(s), f, parts, vi),
                }
            }
        }
    }
}

/// `sendcmd=…` that gives `value(n)` to `target` on each output frame where it differs from the frame before, with the
/// value of the first frame; the filter text is empty when nothing changes.
pub(crate) fn commands(
    f: &Frame,
    (start, end): (i64, i64),
    targets: &[(String, &dyn Fn(i64) -> String)],
) -> String {
    let mut out: Vec<String> = vec![];
    for n in start + 1..end {
        let changed: Vec<String> = targets
            .iter()
            .filter(|(_, value)| value(n) != value(n - 1))
            .map(|(target, value)| format!("[enter] {target} {}", value(n)))
            .collect();
        if !changed.is_empty() {
            // Half a frame early, so a time rounded to six places never misses its frame.
            out.push(format!(
                "{} {}",
                sec((n as f64 - 0.5) / f.fps),
                changed.join(", ")
            ));
        }
    }
    if out.is_empty() {
        String::new()
    } else {
        format!("sendcmd=c={},", escape_filter_text(&out.join(";")))
    }
}

/// The share `v` (0..1) as a filter option.
fn share(v: f64) -> String {
    sec(v.clamp(0.0, 1.0))
}

const PREMULTIPLIED: &str = "format=gbrap,premultiply=inplace=1";
const STRAIGHT: &str = "unpremultiply=inplace=1,format=rgba";

fn join(
    from: Option<&Side>,
    to: Option<&Side>,
    f: &Frame,
    parts: &mut Vec<String>,
    vi: &mut usize,
) {
    let Some(one) = from.or(to) else {
        return;
    };
    let (i, start, end, cut) = (one.idx, one.start, one.end, one.cut);
    let look = |n: i64| cut.look((f.first + n) as f64);
    // A side that is not there is nothing at all.
    let mut picture = |s: Option<&Side>, name: &str| match s {
        Some(s) => format!("p{}", s.idx),
        None => {
            let label = format!("{name}{i}");
            parts.push(format!("{}[{label}]", canvas(f, start, end)));
            label
        }
    };
    let (a, b) = (picture(from, "na"), picture(to, "nb"));
    let joined = format!("tj{i}");
    let frames = (start, end);
    match look(start) {
        // The transition page has drawn both: the second lies over the first by its own transparency.
        CutLook::Over => {
            parts.push(format!(
                "[{a}][{b}]overlay=x=0:y=0:format=rgb:alpha=straight:eof_action=pass,format=rgba[{joined}]"
            ));
        }
        CutLook::Mix { wash, trail, .. } => {
            // The second picture's weight as a picture of one grey, painted by a filter right behind its commands: a
            // command to the filter that joins the two would reach it before the frames that wait there for a slower
            // side (measured: three frames early).
            let weight = |n: i64| match look(n) {
                CutLook::Mix { mix, .. } => {
                    let v = js_round(mix * 255.0) as u8;
                    format!("0x{v:02x}{v:02x}{v:02x}{v:02x}")
                }
                _ => String::new(),
            };
            let send = commands(f, frames, &[(format!("drawbox@tk{i} c"), &weight)]);
            if trail.is_some() {
                // How much each grows while the shutter is open; nothing while none of it shows.
                let of = |n: i64, side: CutSide| match (look(n), side) {
                    (
                        CutLook::Mix {
                            mix,
                            trail: Some(t),
                            ..
                        },
                        CutSide::From,
                    ) if mix < 1.0 => t.from,
                    (
                        CutLook::Mix {
                            mix,
                            trail: Some(t),
                            ..
                        },
                        CutSide::To,
                    ) if mix > 0.0 => t.to,
                    _ => 1.0,
                };
                for (picture, side, name) in [(&a, CutSide::From, "ta"), (&b, CutSide::To, "tb")] {
                    parts.push(format!("[{picture}]{PREMULTIPLIED}[{name}r{i}]"));
                    parts.extend(trail_filters(
                        f,
                        frames,
                        (&format!("{name}r{i}"), &format!("{name}{i}")),
                        &|n| of(n, side),
                    ));
                }
            } else {
                parts.push(format!("[{a}]{PREMULTIPLIED}[ta{i}]"));
                parts.push(format!("[{b}]{PREMULTIPLIED}[tb{i}]"));
            }
            let two = Frame {
                w: 2.0,
                h: 2.0,
                ..*f
            };
            parts.push(format!(
                "{},{send}drawbox@tk{i}=x=0:y=0:w=iw:h=ih:t=fill:replace=1:color={},format=gbrap,scale=w={}:h={}:flags=neighbor[tk{i}]",
                canvas(&two, start, end),
                weight(start),
                js_num(f.w),
                js_num(f.h)
            ));
            let washed = wash.map_or(String::new(), |w| {
                let color = |n: i64| match look(n) {
                    CutLook::Mix { wash: Some(w), .. } => {
                        format!("0x{}@{}", &w.color[1..], share(w.amount))
                    }
                    _ => String::new(),
                };
                let send = commands(f, frames, &[(format!("drawbox@tw{i} c"), &color)]);
                let first = format!("0x{}@{}", &w.color[1..], share(w.amount));
                format!(",{send}drawbox@tw{i}=x=0:y=0:w=iw:h=ih:t=fill:color={first}")
            });
            parts.push(format!(
                "[ta{i}][tb{i}][tk{i}]maskedmerge[tm{i}];[tm{i}]{STRAIGHT}{washed}[{joined}]"
            ));
        }
        CutLook::Strip {
            direction, blur, ..
        } => {
            let across = matches!(direction.as_str(), "left" | "right");
            let size = if across { f.w } else { f.h };
            // Moving left or up the second picture comes after the first in the strip, and the window goes on.
            let on = matches!(direction.as_str(), "left" | "up");
            let (first, second) = if on { (&a, &b) } else { (&b, &a) };
            let at = |n: i64| match look(n) {
                CutLook::Strip { shift, .. } => {
                    let px = js_round(shift * size);
                    js_num(if on { px } else { size - px })
                }
                _ => String::new(),
            };
            let sigma = |n: i64| match look(n) {
                CutLook::Strip { blur, .. } => sec((blur * size).max(LEAST_SIGMA)),
                _ => String::new(),
            };
            let axis = if across { "x" } else { "y" };
            let stack = if across { "hstack" } else { "vstack" };
            let blurs = blur > 0.0 || (start..end).any(|n| sigma(n) != sec(LEAST_SIGMA));
            let mut targets: Vec<(String, &dyn Fn(i64) -> String)> =
                vec![(format!("crop@tc{i} {axis}"), &at)];
            let along = if across { "sigma" } else { "sigmaV" };
            if blurs {
                targets.push((format!("gblur@tb{i} {along}"), &sigma));
            }
            let send = commands(f, frames, &targets);
            let (x, y) = if across {
                (at(start), "0".into())
            } else {
                ("0".into(), at(start))
            };
            let (w, h) = (js_num(f.w), js_num(f.h));
            let crop = format!("crop@tc{i}=w={w}:h={h}:x={x}:y={y}:exact=1");
            let least = sec(LEAST_SIGMA);
            let picture = if blurs {
                let (sx, sy) = if across {
                    (sigma(start), least)
                } else {
                    (least, sigma(start))
                };
                format!(
                    "{send}{PREMULTIPLIED},gblur@tb{i}=sigma={sx}:sigmaV={sy}:steps=4,{crop},{STRAIGHT}"
                )
            } else {
                format!("{send}{crop}")
            };
            parts.push(format!(
                "[{first}][{second}]{stack}=inputs=2[ts{i}];[ts{i}]{picture}[{joined}]"
            ));
        }
        CutLook::Wipe {
            direction, soft, ..
        } => {
            let edge = |n: i64| match look(n) {
                CutLook::Wipe { edge, .. } => edge,
                _ => 0.0,
            };
            let step = if end - start > 1 {
                (edge(end - 1) - edge(start)) / (end - 1 - start) as f64
            } else {
                0.0
            };
            parts.push(format!("[{a}]{PREMULTIPLIED}[ta{i}]"));
            parts.push(format!("[{b}]{PREMULTIPLIED}[tb{i}]"));
            parts.push(format!(
                "{}[tk{i}]",
                wipe_mask(f, frames, &direction, edge(start), step, soft)
            ));
            parts.push(format!(
                "[ta{i}][tb{i}][tk{i}]maskedmerge[tm{i}];[tm{i}]{STRAIGHT}[{joined}]"
            ));
        }
    }
    lay(&joined, one, f, parts, vi);
}

/// A blur of no width: ffmpeg's `gblur` divides by a sigma of 0.
const LEAST_SIGMA: f64 = 0.01;

/// The second picture's weight in every pixel, as a picture whose four planes hold it: the edge moves by the same
/// amount each frame, so `geq` works it out from its frame number. Straight across or down it is a line two pixels
/// wide, drawn out to the frame.
fn wipe_mask(
    f: &Frame,
    (start, end): (i64, i64),
    direction: &str,
    edge: f64,
    step: f64,
    soft: f64,
) -> String {
    let (w, h, fps) = (js_num(f.w), js_num(f.h), js_num(f.fps));
    let across = |back: bool| ramp("X", &w, back);
    let down = |back: bool| ramp("Y", &h, back);
    let (d, line) = match direction {
        "left" => (across(true), Some((w.clone(), "2".into()))),
        "up" => (down(true), Some(("2".into(), h.clone()))),
        "down" => (down(false), Some(("2".into(), h.clone()))),
        "up-left" => (format!("({}+{})/2", across(true), down(true)), None),
        "up-right" => (format!("({}+{})/2", across(false), down(true)), None),
        "down-left" => (format!("({}+{})/2", across(true), down(false)), None),
        "down-right" => (format!("({}+{})/2", across(false), down(false)), None),
        _ => (across(false), Some((w.clone(), "2".into()))),
    };
    let edge = format!("({edge:.9}+N*{step:.9})");
    let weight = if soft > 0.0 {
        format!("255*clip(({edge}-{d})/{},0,1)", sec(soft))
    } else {
        format!("255*lt({d},{edge})")
    };
    let (mw, mh) = line.clone().unwrap_or_else(|| (w.clone(), h.clone()));
    let drawn_out = if line.is_some() {
        format!(",scale=w={w}:h={h}:flags=neighbor")
    } else {
        String::new()
    };
    // `geq` rounds down.
    format!(
        "color=c=black:s={mw}x{mh}:r={fps}:d={},format=gbrap,geq=g='{weight}+0.5':b='0':r='0':a='0',shuffleplanes=0:0:0:0{drawn_out},setpts=PTS+{start}/({fps}*TB)",
        sec((end - start) as f64 / f.fps),
    )
}

/// 0 to 1 across the frame along `axis` at the middles of its pixels, or 1 to 0.
fn ramp(axis: &str, size: &str, back: bool) -> String {
    if back {
        format!("(1-({axis}+0.5)/{size})")
    } else {
        format!("(({axis}+0.5)/{size})")
    }
}

/// The RGB a layer blends in and `blend`'s options: on a transparent ground the colours only, never how transparent it is.
pub(crate) fn blend_mode(mode: &str, clear: bool) -> (&'static str, String) {
    if clear {
        let colours = format!("c0_mode={mode}:c1_mode={mode}:c2_mode={mode}");
        ("gbrap", colours)
    } else {
        ("gbrp", format!("all_mode={mode}"))
    }
}

/// Lays the joined picture over the picture so far, blended as its clips are.
fn lay(joined: &str, one: &Side, f: &Frame, parts: &mut Vec<String>, vi: &mut usize) {
    let (i, s) = (one.idx, *vi);
    let enable = format!("enable='between(n,{},{})'", one.start, one.end - 1);
    let blend = match one.blend {
        Some(Blend::Add) => Some(("black", "addition")),
        Some(Blend::Screen) => Some(("black", "screen")),
        Some(Blend::Multiply) => Some(("white", "multiply")),
        Some(Blend::Normal) | None => None,
    };
    match blend {
        None => parts.push(format!(
            "[v{s}][{joined}]overlay=x=0:y=0:eof_action=pass{}:{enable}[v{}]",
            matrix::overlay_threads(f.clear),
            s + 1
        )),
        // As a clip that blends (graph.rs): on a canvas that changes nothing, in full-range RGB.
        Some((canvas, mode)) => {
            let (rgb, mode) = blend_mode(mode, f.clear);
            parts.push(format!(
                "color=c={canvas}:s={}x{}:r={}:d={}[k{i}]",
                js_num(f.w),
                js_num(f.h),
                js_num(f.fps),
                sec(f.seconds)
            ));
            parts.push(format!(
                "[k{i}][{joined}]overlay=x=0:y=0:eof_action=pass:format=gbrp:{enable},format={rgb}[kb{i}]"
            ));
            parts.push(format!("[v{s}]{},format={rgb}[vb{i}]", matrix::READ));
            parts.push(format!(
                "[vb{i}][kb{i}]blend={mode}:{enable},{}[v{}]",
                matrix::to_yuv(f.clear),
                s + 1
            ));
        }
    }
    *vi += 1;
}
