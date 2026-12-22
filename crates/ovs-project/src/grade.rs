//! The grade after a clip's five basic values: lift, gamma and gain per channel, curves and a LUT (pro editor, stage 4).
//!
//! A function of a picture, not of a clip: [`grade_at`] reads a colour block at a frame, [`GradeValues::table`] turns
//! the wheels and curves into one table per channel (0..255 in, 0..255 out), and the LUT ([`Cube`]) follows it. The
//! render writes the table's arithmetic out for ffmpeg's `lutrgb` (`ovs-render` compose/color.rs). The TypeScript twin
//! is `packages/project/src/grade.ts`, operation for operation; both are pinned by conformance/grade/tables.json.
//! Plan: Open-VFX-Studio-dev docs/superpowers/plans/2026-12-22-pro-colour.md.
use crate::keys::Keyed;
use crate::schema::Color;
use serde::Serialize;

/// A point of a curve: input and output, 0..=1.
pub type CurvePoint = [f64; 2];

/// Most points a curve holds.
pub const CURVE_POINTS_MAX: usize = 16;

/// The nine wheel numbers of a colour block, by name, in the file's order: lift, gamma, gain, each red, green, blue.
pub const WHEEL_KEYS: [&str; 9] = [
    "liftR", "liftG", "liftB", "gammaR", "gammaG", "gammaB", "gainR", "gainG", "gainB",
];

/// The grade at one frame, plain numbers: each wheel as red, green, blue (0 neutral).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GradeValues {
    pub lift: [f64; 3],
    pub gamma: [f64; 3],
    pub gain: [f64; 3],
    /// For every channel, after its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub curve: Option<Vec<CurvePoint>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub curve_r: Option<Vec<CurvePoint>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub curve_g: Option<Vec<CurvePoint>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub curve_b: Option<Vec<CurvePoint>>,
    /// The project path of a `.cube`, and how much of it shows (0..=1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lut: Option<String>,
    pub lut_strength: f64,
}

impl GradeValues {
    /// A grade that changes nothing.
    pub const NEUTRAL: GradeValues = GradeValues {
        lift: [0.0; 3],
        gamma: [0.0; 3],
        gain: [0.0; 3],
        curve: None,
        curve_r: None,
        curve_g: None,
        curve_b: None,
        lut: None,
        lut_strength: 0.0,
    };

    /// The curves channel `c` (0 red, 1 green, 2 blue) goes through, in order: its own, then the one for all.
    pub fn curves(&self, c: usize) -> impl Iterator<Item = &[CurvePoint]> {
        let own = match c {
            0 => &self.curve_r,
            1 => &self.curve_g,
            _ => &self.curve_b,
        };
        [own, &self.curve].into_iter().flatten().map(Vec::as_slice)
    }

    /// Whether the wheels and curves change nothing.
    pub fn is_table_neutral(&self) -> bool {
        let wheels = self.lift.iter().chain(&self.gamma).chain(&self.gain);
        wheels.into_iter().all(|v| *v == 0.0)
            && [&self.curve, &self.curve_r, &self.curve_g, &self.curve_b]
                .iter()
                .all(|c| c.is_none())
    }

    /// The table of the wheels and curves: 256 levels of red, then green, then blue.
    pub fn table(&self) -> [[u8; 256]; 3] {
        let mut out = [[0; 256]; 3];
        for (c, t) in out.iter_mut().enumerate() {
            let curves: Vec<&[CurvePoint]> = self.curves(c).collect();
            for (i, to) in t.iter_mut().enumerate() {
                let mut v = wheels_at(i as f64 / 255.0, self.lift[c], self.gamma[c], self.gain[c]);
                for p in &curves {
                    v = curve_at(p, v);
                }
                *to = (clip01(v) * 255.0 + 0.5).floor() as u8;
            }
        }
        out
    }
}

/// The grade of a colour block at key time `k`; `None` when it uses none of these fields.
pub fn grade_at(c: Option<&Color>, k: f64) -> Option<GradeValues> {
    let c = c?;
    if !c.has_grade() {
        return None;
    }
    let at = |v: &Option<Keyed>, d: f64| v.as_ref().map_or(d, |v| v.at(k));
    Some(GradeValues {
        lift: [at(&c.lift_r, 0.0), at(&c.lift_g, 0.0), at(&c.lift_b, 0.0)],
        gamma: [
            at(&c.gamma_r, 0.0),
            at(&c.gamma_g, 0.0),
            at(&c.gamma_b, 0.0),
        ],
        gain: [at(&c.gain_r, 0.0), at(&c.gain_g, 0.0), at(&c.gain_b, 0.0)],
        curve: c.curve.clone(),
        curve_r: c.curve_r.clone(),
        curve_g: c.curve_g.clone(),
        curve_b: c.curve_b.clone(),
        lut_strength: if c.lut.is_none() {
            0.0
        } else {
            at(&c.lut_strength, 1.0)
        },
        lut: c.lut.clone(),
    })
}

/// One piece of a curve: from `x` on, `y + t*(m + t*(c2 + t*c3))` with `t` the way past `x`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurvePiece {
    pub x: f64,
    pub y: f64,
    pub m: f64,
    pub c2: f64,
    pub c3: f64,
}

/// A curve's pieces: monotone cubics (Fritsch-Carlson), so it never rises above or falls below its points. Two points
/// are a straight line; `points` holds two or more, `x` strictly increasing (the schema's check).
pub fn curve_pieces(points: &[CurvePoint]) -> Vec<CurvePiece> {
    let n = points.len();
    let h: Vec<f64> = points.windows(2).map(|p| p[1][0] - p[0][0]).collect();
    let d: Vec<f64> = points
        .windows(2)
        .map(|p| (p[1][1] - p[0][1]) / (p[1][0] - p[0][0]))
        .collect();
    let m: Vec<f64> = (0..n)
        .map(|i| {
            if i == 0 {
                d[0]
            } else if i == n - 1 {
                d[n - 2]
            } else if d[i - 1] * d[i] <= 0.0 {
                0.0
            } else {
                let w1 = 2.0 * h[i] + h[i - 1];
                let w2 = h[i] + 2.0 * h[i - 1];
                (w1 + w2) / (w1 / d[i - 1] + w2 / d[i])
            }
        })
        .collect();
    h.iter()
        .enumerate()
        .map(|(i, hi)| CurvePiece {
            x: points[i][0],
            y: points[i][1],
            m: m[i],
            c2: (3.0 * d[i] - 2.0 * m[i] - m[i + 1]) / hi,
            c3: (m[i] + m[i + 1] - 2.0 * d[i]) / (hi * hi),
        })
        .collect()
}

/// A curve at `x`: held at its first and last point outside them.
pub fn curve_at(points: &[CurvePoint], x: f64) -> f64 {
    let (first, last) = (points[0], points[points.len() - 1]);
    if x < first[0] {
        return first[1];
    }
    if x >= last[0] {
        return last[1];
    }
    let pieces = curve_pieces(points);
    let mut i = 0;
    while i + 1 < pieces.len() && pieces[i + 1].x <= x {
        i += 1;
    }
    let p = pieces[i];
    let t = x - p.x;
    p.y + t * (p.m + t * (p.c2 + t * p.c3))
}

fn clip01(v: f64) -> f64 {
    v.clamp(0.0, 1.0)
}

/// The wheels of one channel on a level `x` (0..=1): lift raises the dark end and leaves white, gain multiplies, gamma
/// bends the middle (each -1..=1, 0 neutral).
pub fn wheels_at(x: f64, lift: f64, gamma: f64, gain: f64) -> f64 {
    let l = 0.5 * lift;
    clip01((x + l * (1.0 - x)) * (1.0 + gain)).powf(2f64.powf(-gamma))
}

/// The project path of a LUT: a `.cube` file directly under `luts/`, no `\`, `:` or control character. TS
/// `isLutPath`.
pub fn is_lut_path(p: &str) -> bool {
    let Some(name) = p.strip_prefix("luts/") else {
        return false;
    };
    !p.contains(['\\', ':'])
        && !p.chars().any(char::is_control)
        && !name.contains('/')
        && name.len() > ".cube".len()
        && name.to_lowercase().ends_with(".cube")
}

/// A 3D LUT, 0..=1 in and out, `size` points a side, its values as 16-bit levels: red changes fastest, as in the file.
/// The render and the preview both read these levels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cube {
    pub title: Option<String>,
    pub size: usize,
    /// `size³` colours.
    pub values: Vec<[u16; 3]>,
}

/// The largest LUT OVS reads (Resolve writes 17, 33 and 65).
pub const CUBE_SIZE_MAX: usize = 65;

impl Cube {
    /// Reads a `.cube` file. The message of a refusal is one plain sentence.
    pub fn parse(text: &str) -> Result<Cube, String> {
        let mut title = None;
        let mut size = 0usize;
        let (mut lo, mut hi) = ([0.0f64; 3], [1.0f64; 3]);
        let mut rows: Vec<[f64; 3]> = vec![];
        for (n, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let bad = || format!("line {} of the LUT is not readable: {line}", n + 1);
            let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let numbers = |s: &str| -> Option<Vec<f64>> {
                s.split_whitespace()
                    .map(|t| t.parse::<f64>().ok().filter(|v| v.is_finite()))
                    .collect()
            };
            match word {
                "TITLE" => {
                    title =
                        Some(rest.trim().trim_matches('"').to_string()).filter(|t| !t.is_empty());
                }
                "LUT_3D_SIZE" => size = rest.trim().parse().map_err(|_| bad())?,
                "LUT_1D_SIZE" | "LUT_1D_INPUT_RANGE" => {
                    return Err("this is a 1D LUT (it changes each channel on its own): use a 3D LUT, or the curves".into());
                }
                "DOMAIN_MIN" | "DOMAIN_MAX" => {
                    let v = numbers(rest).filter(|v| v.len() == 3).ok_or_else(bad)?;
                    let to = if word == "DOMAIN_MIN" {
                        &mut lo
                    } else {
                        &mut hi
                    };
                    to.copy_from_slice(&v);
                }
                "LUT_3D_INPUT_RANGE" => {
                    let v = numbers(rest).filter(|v| v.len() == 2).ok_or_else(bad)?;
                    (lo, hi) = ([v[0]; 3], [v[1]; 3]);
                }
                _ if word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') => {}
                _ => {
                    let v = numbers(line).filter(|v| v.len() == 3).ok_or_else(bad)?;
                    rows.push([v[0], v[1], v[2]]);
                }
            }
        }
        if !(2..=CUBE_SIZE_MAX).contains(&size) {
            return Err(if size == 0 {
                "this file has no LUT_3D_SIZE line, so it is not a 3D LUT".into()
            } else {
                format!("a LUT is 2 to {CUBE_SIZE_MAX} points a side, this one is {size}")
            });
        }
        if rows.len() != size * size * size {
            return Err(format!(
                "a LUT of {size} points a side has {} colours, this file has {}",
                size * size * size,
                rows.len()
            ));
        }
        if (0..3).any(|c| hi[c] <= lo[c]) {
            return Err("the LUT's DOMAIN_MAX is not above its DOMAIN_MIN".into());
        }
        let level = |v: f64| (clip01(v) * 65535.0 + 0.5).floor() as u16;
        let values = if lo == [0.0; 3] && hi == [1.0; 3] {
            rows.iter().map(|r| r.map(level)).collect()
        } else {
            // Another input range: the same table asked at 0..1.
            let at = |i: usize, c: usize| {
                let x = i as f64 / (size - 1) as f64;
                clip01((x - lo[c]) / (hi[c] - lo[c])) * (size - 1) as f64
            };
            let mut out = Vec::with_capacity(rows.len());
            for b in 0..size {
                for g in 0..size {
                    for r in 0..size {
                        out.push(
                            tetrahedral(&rows, size, [at(r, 0), at(g, 1), at(b, 2)]).map(level),
                        );
                    }
                }
            }
            out
        };
        Ok(Cube {
            title,
            size,
            values,
        })
    }

    /// The LUT as ffmpeg's `lut3d` reads it for 8-bit pictures: `lut3d` cuts a level off where it should round, so every
    /// value is half a level higher.
    pub fn for_ffmpeg(&self) -> String {
        use std::fmt::Write;
        let mut s = format!("LUT_3D_SIZE {}\n", self.size);
        for v in &self.values {
            let [r, g, b] = v.map(|v| f64::from(v) / 65535.0 + 0.5 / 255.0);
            let _ = writeln!(s, "{r:.7} {g:.7} {b:.7}");
        }
        s
    }

    /// The LUT's colour for one of 0..=1 a channel.
    pub fn at(&self, rgb: [f64; 3]) -> [f64; 3] {
        let at = rgb.map(|v| clip01(v) * (self.size - 1) as f64);
        tetrahedral(&self.values, self.size, at).map(|v| v / 65535.0)
    }

    /// The LUT's colour for an 8-bit one, as the render and the preview store it.
    pub fn apply(&self, rgb: [u8; 3]) -> [u8; 3] {
        self.at(rgb.map(|v| f64::from(v) / 255.0))
            .map(|v| (v * 255.0 + 0.5).floor() as u8)
    }
}

/// The colour at `at` (0..=size-1 per channel) between the table's points, as ffmpeg's `lut3d` works it out by default
/// (tetrahedral interpolation: four corners of the cell, weighted by the channels in order of size).
fn tetrahedral<T: Copy + Into<f64>>(values: &[[T; 3]], size: usize, at: [f64; 3]) -> [f64; 3] {
    let prev = at.map(|v| (v as usize).min(size - 1));
    let next = prev.map(|v| (v + 1).min(size - 1));
    let d = [0, 1, 2].map(|c| at[c] - prev[c] as f64);
    let get = |r: usize, g: usize, b: usize| values[r + size * (g + size * b)].map(Into::into);
    // From the lower corner to the upper one, the largest step first.
    let mut order = [0, 1, 2];
    order.sort_by(|a, b| d[*b].total_cmp(&d[*a]));
    let mut corner = prev;
    let mut out = [0.0; 3];
    let mut left = 1.0;
    for c in order {
        let v = get(corner[0], corner[1], corner[2]);
        for i in 0..3 {
            out[i] += (left - d[c]) * v[i];
        }
        left = d[c];
        corner[c] = next[c];
    }
    let v = get(corner[0], corner[1], corner[2]);
    for i in 0..3 {
        out[i] += left * v[i];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(size: usize, f: impl Fn([f64; 3]) -> [f64; 3]) -> String {
        let mut s = format!("TITLE \"Test\"\n# a comment\nLUT_3D_SIZE {size}\n");
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    let [r, g, b] = f([r, g, b].map(|v| v as f64 / (size - 1) as f64));
                    s.push_str(&format!("{r} {g} {b}\n"));
                }
            }
        }
        s
    }

    #[test]
    fn a_neutral_grade_keeps_every_level() {
        for t in GradeValues::NEUTRAL.table() {
            assert!(t.iter().enumerate().all(|(i, v)| i == *v as usize));
        }
    }

    #[test]
    fn lift_keeps_white_gain_keeps_black_and_gamma_keeps_both() {
        let t = |lift, gamma, gain| {
            GradeValues {
                lift: [lift; 3],
                gamma: [gamma; 3],
                gain: [gain; 3],
                ..GradeValues::NEUTRAL
            }
            .table()[0]
        };
        assert_eq!((t(1.0, 0.0, 0.0)[0], t(1.0, 0.0, 0.0)[255]), (128, 255));
        assert_eq!((t(0.0, 0.0, -0.5)[0], t(0.0, 0.0, -0.5)[255]), (0, 128));
        let g = t(0.0, 1.0, 0.0);
        assert_eq!((g[0], g[255]), (0, 255));
        assert!(g[128] > 170);
    }

    #[test]
    fn a_curve_goes_through_its_points_and_never_past_them() {
        let p = [[0.0, 0.1], [0.3, 0.1], [0.5, 0.8], [1.0, 0.9]];
        for [x, y] in p {
            assert!((curve_at(&p, x) - y).abs() < 1e-12);
        }
        for i in 0..=1000 {
            let v = curve_at(&p, i as f64 / 1000.0);
            assert!((0.1..=0.9).contains(&v), "{i}: {v}");
        }
        assert_eq!(curve_at(&[[0.2, 0.3], [0.8, 0.6]], 0.0), 0.3);
    }

    #[test]
    fn a_cube_is_read_with_its_points_kept_and_colours_between_them_mixed() {
        let c = Cube::parse(&cube(5, |[r, g, b]| [1.0 - r, g, b * 0.5])).unwrap();
        assert_eq!((c.title.as_deref(), c.size), (Some("Test"), 5));
        assert_eq!(c.apply([0, 64, 255]), [255, 64, 128]);
        assert_eq!(c.apply([100, 17, 40]), [155, 17, 20]);
        let same = Cube::parse(&cube(2, |c| c)).unwrap();
        for v in [[0, 0, 0], [13, 200, 77], [255, 254, 1]] {
            assert_eq!(same.apply(v), v);
        }
    }

    #[test]
    fn a_cube_with_another_input_range_is_asked_in_it() {
        let text = cube(33, |c| c).replace(
            "LUT_3D_SIZE 33\n",
            "LUT_3D_SIZE 33\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 2 2\n",
        );
        // The table's middle is its input 1: half the way up it.
        assert_eq!(
            Cube::parse(&text).unwrap().apply([255, 128, 0]),
            [128, 64, 0]
        );
    }

    #[test]
    fn files_that_are_not_a_3d_cube_are_refused_in_plain_words() {
        let says = |t: &str| Cube::parse(t).unwrap_err();
        assert!(says("LUT_1D_SIZE 2\n0 0 0\n1 1 1\n").contains("1D LUT"));
        assert!(says("hello").contains("LUT_3D_SIZE"));
        assert!(says("LUT_3D_SIZE 2\n0 0 0\n").contains("8 colours, this file has 1"));
        assert!(says("LUT_3D_SIZE 129\n").contains("2 to 65"));
        assert!(says("LUT_3D_SIZE 2\n0 0 x\n").contains("line 2"));
    }

    #[test]
    fn a_lut_path_is_a_cube_file_in_the_projects_luts_folder() {
        for p in ["luts/필름 룩.cube", "luts/A.CUBE", "luts/Look v1..2.cube"] {
            assert!(is_lut_path(p), "{p}");
        }
        for p in [
            "luts/.cube",
            "luts/../a.cube",
            "luts/..",
            "luts/..\\a.cube",
            "a.cube",
            "luts/x/a.cube",
            "luts/a.txt",
            "luts/a:b.cube",
        ] {
            assert!(!is_lut_path(p), "{p}");
        }
    }
}
