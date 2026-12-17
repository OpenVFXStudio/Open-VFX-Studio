//! A clip's colour block as LGPL ffmpeg filters (spec stage 1 in Open-VFX-Studio-dev,
//! 2026-12-17-effects-keyframes-speed-design; the maths is settled in the plan's "Calls made in this plan").
//!
//! Exposure and contrast go through one `colorlevels` (out = a·in + b, clamped, with a = (1+contrast)·2^exposure and
//! b = 0.5·(1−(1+contrast))), temperature through `colortemperature`, saturation through `huesaturation` and vibrance
//! through `vibrance`, in that order. No `eq` (GPL). The preview's shader follows the same order and maths.
use super::graph::sec;
use super::values::FrameValues;

/// `colorlevels` black and white points, 0..1 of the range, the same for red, green and blue:
/// out = (in − imin)·(omax − omin)/(imax − imin) + omin, clipped to 0..1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Levels {
    pub imin: f64,
    pub imax: f64,
    pub omin: f64,
    pub omax: f64,
}

/// The `colorlevels` points that give clamp(a·in + b). The filter takes output points in 0..1 only and reads a
/// negative input point as "measure it", so the line is cut where it leaves 0..1: the input points then lie in
/// 0..1 too. They are snapped to whole 8-bit steps (as the filter rounds them; a steep line would otherwise
/// magnify the rounding) and the output points are read off the line there.
pub fn levels_for(exposure: f64, contrast: f64) -> Levels {
    let a = (1.0 + contrast) * exposure.exp2();
    let b = 0.5 * (1.0 - (1.0 + contrast));
    let line = |x: f64| a * x + b;
    let flat = |v: f64| Levels {
        imin: 0.0,
        imax: 1.0,
        omin: v,
        omax: v,
    };
    if a <= 0.0 {
        return flat(b.clamp(0.0, 1.0));
    }
    if line(1.0) <= 0.0 {
        return flat(0.0);
    }
    if line(0.0) >= 1.0 {
        return flat(1.0);
    }
    const Q: f64 = 255.0;
    let imin = if line(0.0) < 0.0 {
        ((-b / a) * Q).ceil() / Q
    } else {
        0.0
    };
    let mut imax = if line(1.0) > 1.0 {
        (((1.0 - b) / a) * Q).floor() / Q
    } else {
        1.0
    };
    if imax <= imin {
        imax = (imin + 1.0 / Q).min(1.0);
    }
    Levels {
        imin,
        imax,
        omin: line(imin).clamp(0.0, 1.0),
        omax: line(imax).clamp(0.0, 1.0),
    }
}

/// `colortemperature` kelvin and mix for a temperature of −1..1: warm (t > 0) mixes t of 3500 K, cool (t < 0) −t of
/// 12000 K; 0 mixes nothing.
pub fn temperature_params(t: f64) -> (f64, f64) {
    if t > 0.0 {
        (3500.0, t.min(1.0))
    } else if t < 0.0 {
        (12000.0, (-t).min(1.0))
    } else {
        (6500.0, 0.0)
    }
}

/// Which colour filters a layer needs in a chunk: those not neutral on some frame of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ColorUse {
    pub levels: bool,
    pub temperature: bool,
    pub saturation: bool,
    pub vibrance: bool,
}

impl ColorUse {
    /// The filters needed over these frames' values.
    pub fn of<'a>(frames: impl IntoIterator<Item = &'a FrameValues>) -> ColorUse {
        let mut u = ColorUse::default();
        for v in frames {
            u.levels |= v.exposure != 0.0 || v.contrast != 0.0;
            u.temperature |= v.temperature != 0.0;
            u.saturation |= v.saturation != 0.0;
            u.vibrance |= v.vibrance != 0.0;
        }
        u
    }

    pub fn any(&self) -> bool {
        self.levels || self.temperature || self.saturation || self.vibrance
    }
}

/// The options of the used colour filters with `v`'s values, as (filter instance, option, value) in filter order:
/// the filters' text at the start of a chunk and, for those that change, the per-frame commands. Instances are
/// named per input (`colorlevels@c{idx}`, `colortemperature@t{idx}`, `huesaturation@h{idx}`, `vibrance@b{idx}`).
pub fn color_options(
    v: &FrameValues,
    idx: usize,
    used: ColorUse,
) -> Vec<(String, &'static str, String)> {
    let mut out = vec![];
    if used.levels {
        let l = levels_for(v.exposure, v.contrast);
        let t = format!("colorlevels@c{idx}");
        for (names, n) in [
            (["rimin", "gimin", "bimin"], l.imin),
            (["rimax", "gimax", "bimax"], l.imax),
            (["romin", "gomin", "bomin"], l.omin),
            (["romax", "gomax", "bomax"], l.omax),
        ] {
            for o in names {
                out.push((t.clone(), o, sec(n)));
            }
        }
    }
    if used.temperature {
        let (k, mix) = temperature_params(v.temperature);
        let t = format!("colortemperature@t{idx}");
        out.push((t.clone(), "temperature", sec(k)));
        out.push((t, "mix", sec(mix)));
    }
    if used.saturation {
        let s = sec(v.saturation.clamp(-1.0, 1.0));
        out.push((format!("huesaturation@h{idx}"), "saturation", s));
    }
    if used.vibrance {
        let s = sec(v.vibrance.clamp(-2.0, 2.0));
        out.push((format!("vibrance@b{idx}"), "intensity", s));
    }
    out
}

/// The used colour filters with `v`'s values ([`color_options`]); `colortemperature` leaves the luminance alone
/// (`pl=0`).
pub fn color_filters(v: &FrameValues, idx: usize, used: ColorUse) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut last = String::new();
    for (t, o, n) in color_options(v, idx, used) {
        match out.last_mut() {
            Some(f) if t == last => f.push_str(&format!(":{o}={n}")),
            _ => {
                out.push(format!("{t}={o}={n}"));
                last = t;
            }
        }
    }
    for f in &mut out {
        if f.starts_with("colortemperature@") {
            f.push_str(":pl=0");
        }
        // At full strength the saturation acts evenly: −1 is grey for every colour, linear in between. At the
        // default strength it is weighted by how colourful a pixel already is (−1 only halfway, like vibrance).
        if f.starts_with("huesaturation@") {
            f.push_str(":strength=100");
        }
    }
    out
}
