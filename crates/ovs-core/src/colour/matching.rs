//! Match a clip to another: the nine wheel numbers that bring the spread of a picture's red, green and blue closest to
//! another picture's (their levels at the same share of the pixels), through the curves and LUT that follow the wheels.
//! A least squares fit (Levenberg-Marquardt) that also keeps the wheels small, so a picture that already matches keeps
//! wheels at 0 and one of a single colour is not pushed to an end.
use ovs_project::grade::{Cube, GradeValues, curve_at, wheels_at};

/// The shares of the pixels compared; the darkest and lightest hundredth is left out (specks, titles, burnt spots).
const SHARES: [f64; 15] = [
    0.01, 0.03, 0.07, 0.12, 0.2, 0.28, 0.36, 0.5, 0.64, 0.72, 0.8, 0.88, 0.93, 0.97, 0.99,
];
/// What a wheel at an end costs, beside 1 for a channel off by its whole range at one share.
const PULL: f64 = 0.05;
const SAMPLES: usize = 4096;
const N: usize = 9;

/// The wheels as `WHEEL_KEYS` orders them (lift, gamma, gain; each red, green, blue), to three places. `after` holds the
/// curves and the LUT strength that follow the wheels (its own wheels do not count), `lut` the LUT itself.
pub fn fit(
    mine: &[[u8; 3]],
    theirs: &[[u8; 3]],
    after: &GradeValues,
    lut: Option<&Cube>,
) -> [f64; N] {
    if mine.is_empty() || theirs.is_empty() {
        return [0.0; N];
    }
    let sample = |px: &[[u8; 3]]| -> Vec<[f64; 3]> {
        let step = (px.len() as f64 / SAMPLES as f64).max(1.0);
        (0..px.len().min(SAMPLES))
            .map(|i| px[(i as f64 * step) as usize].map(|v| f64::from(v) / 255.0))
            .collect()
    };
    let mine = sample(mine);
    let want = shares(&sample(theirs));
    let off = |p: &[f64; N]| -> Vec<f64> {
        let mut out: Vec<f64> = shares(&graded(&mine, p, after, lut))
            .iter()
            .zip(&want)
            .map(|(a, b)| a - b)
            .collect();
        out.extend(p.iter().map(|v| v * PULL));
        out
    };
    let cost = |r: &[f64]| r.iter().map(|v| v * v).sum::<f64>();
    let mut p = [0.0; N];
    let mut r = off(&p);
    let mut damp = 1e-3;
    for _ in 0..40 {
        // The slope of every difference by each wheel, measured.
        const H: f64 = 1e-3;
        let j: Vec<Vec<f64>> = (0..N)
            .map(|i| {
                let mut q = p;
                let h = if p[i] > 0.5 { -H } else { H };
                q[i] += h;
                off(&q).iter().zip(&r).map(|(a, b)| (a - b) / h).collect()
            })
            .collect();
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let mut better = false;
        while damp < 1e6 {
            let mut a = [[0.0; N + 1]; N];
            for i in 0..N {
                for k in 0..N {
                    a[i][k] = dot(&j[i], &j[k]);
                }
                a[i][i] *= 1.0 + damp;
                a[i][N] = -dot(&j[i], &r);
            }
            let step = solve(a);
            let mut q = p;
            for i in 0..N {
                q[i] = (p[i] + step[i]).clamp(-1.0, 1.0);
            }
            let s = off(&q);
            if cost(&s) < cost(&r) {
                better = cost(&r) - cost(&s) > 1e-9;
                (p, r) = (q, s);
                damp *= 0.3;
                break;
            }
            damp *= 4.0;
        }
        if !better {
            break;
        }
    }
    p.map(|v| {
        let v = (v * 1000.0).round() / 1000.0;
        // Below what a level shows.
        if v.abs() < 0.004 { 0.0 } else { v }
    })
}

/// The pictures' levels at [`SHARES`]: red's, then green's, then blue's.
fn shares(px: &[[f64; 3]]) -> Vec<f64> {
    let mut out = Vec::with_capacity(3 * SHARES.len());
    for c in 0..3 {
        let mut v: Vec<f64> = px.iter().map(|p| p[c]).collect();
        v.sort_by(f64::total_cmp);
        out.extend(SHARES.iter().map(|s| {
            let at = s * (v.len() - 1) as f64;
            let i = at as usize;
            let next = v[(i + 1).min(v.len() - 1)];
            v[i] + (next - v[i]) * (at - i as f64)
        }));
    }
    out
}

/// `px` through wheels `p`, then `after`'s curves and LUT, without rounding to levels.
fn graded(px: &[[f64; 3]], p: &[f64; N], after: &GradeValues, lut: Option<&Cube>) -> Vec<[f64; 3]> {
    let tables: Vec<Vec<f64>> = (0..3)
        .map(|c| {
            (0..256)
                .map(|i| {
                    let v = wheels_at(f64::from(i) / 255.0, p[c], p[c + 3], p[c + 6]);
                    after
                        .curves(c)
                        .fold(v, |v, k| curve_at(k, v))
                        .clamp(0.0, 1.0)
                })
                .collect()
        })
        .collect();
    let s = after.lut_strength;
    px.iter()
        .map(|v| {
            let t = [0, 1, 2].map(|c| tables[c][(v[c] * 255.0 + 0.5) as usize]);
            match lut {
                Some(l) => {
                    let to = l.at(t);
                    [0, 1, 2].map(|c| t[c] * (1.0 - s) + to[c] * s)
                }
                None => t,
            }
        })
        .collect()
}

/// Gauss elimination with the largest pivot; an unknown nothing depends on is 0.
fn solve(mut a: [[f64; N + 1]; N]) -> [f64; N] {
    for i in 0..N {
        let top = (i..N)
            .max_by(|x, y| a[*x][i].abs().total_cmp(&a[*y][i].abs()))
            .unwrap_or(i);
        a.swap(i, top);
        if a[i][i].abs() < 1e-15 {
            continue;
        }
        for k in i + 1..N {
            let f = a[k][i] / a[i][i];
            let row = a[i];
            for (x, y) in a[k].iter_mut().zip(row).skip(i) {
                *x -= f * y;
            }
        }
    }
    let mut out = [0.0; N];
    for i in (0..N).rev() {
        if a[i][i].abs() < 1e-15 {
            continue;
        }
        let known: f64 = (i + 1..N).map(|k| a[i][k] * out[k]).sum();
        out[i] = (a[i][N] - known) / a[i][i];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with many colours: no two channels alike.
    fn picture() -> Vec<[u8; 3]> {
        (0..64 * 64)
            .map(|i| {
                let (x, y) = (f64::from(i % 64) / 63.0, f64::from(i / 64) / 63.0);
                [
                    0.1 + 0.7 * x,
                    0.15 + 0.6 * y,
                    0.05 + 0.5 * x * y + 0.2 * (1.0 - y),
                ]
                .map(|v| (v * 255.0) as u8)
            })
            .collect()
    }

    fn through(px: &[[u8; 3]], g: &GradeValues, lut: Option<&Cube>) -> Vec<[u8; 3]> {
        let t = g.table();
        px.iter()
            .map(|p| {
                let v = [0, 1, 2].map(|c| t[c][p[c] as usize]);
                lut.map_or(v, |l| l.apply(v))
            })
            .collect()
    }

    fn with(p: [f64; N], g: &GradeValues) -> GradeValues {
        GradeValues {
            lift: [p[0], p[1], p[2]],
            gamma: [p[3], p[4], p[5]],
            gain: [p[6], p[7], p[8]],
            ..g.clone()
        }
    }

    /// How far the pictures' spreads are, in levels.
    fn apart(a: &[[u8; 3]], b: &[[u8; 3]]) -> f64 {
        let s = |p: &[[u8; 3]]| shares(&p.iter().map(|v| v.map(f64::from)).collect::<Vec<_>>());
        s(a).iter()
            .zip(s(b))
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max)
    }

    #[test]
    fn a_picture_that_already_matches_keeps_its_wheels() {
        let p = picture();
        assert_eq!(fit(&p, &p, &GradeValues::NEUTRAL, None), [0.0; N]);
        let one = vec![[90, 100, 110]; 50];
        assert_eq!(fit(&one, &one, &GradeValues::NEUTRAL, None), [0.0; N]);
    }

    #[test]
    fn a_graded_picture_is_found_again() {
        let mine = picture();
        let g = with(
            [0.1, 0.0, 0.2, -0.2, 0.1, 0.0, 0.2, -0.1, 0.0],
            &GradeValues::NEUTRAL,
        );
        let theirs = through(&mine, &g, None);
        assert!(apart(&mine, &theirs) > 20.0);
        let p = fit(&mine, &theirs, &GradeValues::NEUTRAL, None);
        let got = through(&mine, &with(p, &GradeValues::NEUTRAL), None);
        assert!(
            apart(&got, &theirs) < 5.0,
            "{p:?}: {}",
            apart(&got, &theirs)
        );
    }

    #[test]
    fn the_curves_and_lut_behind_the_wheels_count() {
        let mine = picture();
        let after = GradeValues {
            curve: Some(vec![[0.0, 0.0], [0.5, 0.35], [1.0, 1.0]]),
            lut: Some("luts/a.cube".into()),
            lut_strength: 1.0,
            ..GradeValues::NEUTRAL
        };
        // Swaps red and blue.
        let mut text = String::from("LUT_3D_SIZE 2\n");
        for i in 0..8 {
            text += &format!("{} {} {}\n", i >> 2 & 1, i >> 1 & 1, i & 1);
        }
        let lut = Cube::parse(&text).unwrap();
        let theirs = picture();
        let p = fit(&mine, &theirs, &after, Some(&lut));
        let got = through(&mine, &with(p, &after), Some(&lut));
        let before = apart(&through(&mine, &after, Some(&lut)), &theirs);
        assert!(
            apart(&got, &theirs) < before / 3.0,
            "{p:?}: {before} to {}",
            apart(&got, &theirs)
        );
    }

    #[test]
    fn a_picture_of_one_colour_stays_within_reach() {
        let p = fit(
            &vec![[60, 80, 200]; 9],
            &vec![[120, 80, 90]; 9],
            &GradeValues::NEUTRAL,
            None,
        );
        assert!(p.iter().all(|v| v.abs() < 1.0), "{p:?}");
        assert_eq!([p[1], p[4], p[7]], [0.0; 3]);
        let g = through(&[[60, 80, 200]], &with(p, &GradeValues::NEUTRAL), None)[0];
        assert!(g[0].abs_diff(120) < 8 && g[2].abs_diff(90) < 8, "{g:?}");
    }
}
