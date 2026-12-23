//! How the frame goes after a person: the calmest way that keeps them near its middle. It rests as long as they stay in a
//! zone about the middle, goes evenly when they walk, turns softly, and never shows past the picture's edge.
//!
//! One axis, in project pixels, one number a frame. The way is the shortest line through the corridor the zone leaves (a
//! string pulled tight in it): that is what makes it rest, and change its speed as seldom as can be.

/// What the frame has to go by on one shot.
pub struct Shot<'a> {
    /// Where the person is, from the picture's own middle; `None` where they were not seen.
    pub person: &'a [Option<f64>],
    /// How far the picture may be moved, the least and the most, before its edge shows.
    pub reach: &'a [(f64, f64)],
    /// How far from the frame's middle the person may be before it moves.
    pub zone: f64,
    /// Over how many frames a change of speed is spread.
    pub soft: usize,
}

/// Where the picture's middle lies on each frame, from the frame's; `None` when nobody was seen at all.
pub fn way(s: &Shot) -> Option<Vec<f64>> {
    let person = filled(s.person)?;
    // Who does not leave the zone is in the frame's middle, or as near it as the picture reaches.
    let ends = (person.iter()).fold((f64::MAX, f64::MIN), |e, p| (e.0.min(*p), e.1.max(*p)));
    let middle = -(ends.0 + ends.1) / 2.0;
    let (lo, hi): (Vec<f64>, Vec<f64>) = (person.iter().zip(s.reach))
        .map(|(p, &(least, most))| {
            let on = |v: f64| v.clamp(least, most);
            (on(-p - s.zone), on(-p + s.zone))
        })
        .unzip();
    let taut = pulled(&lo, &hi, middle);
    let soft = softened(&taut, s.soft);
    Some(
        (soft.iter().zip(s.reach))
            .map(|(v, &(least, most))| v.clamp(least, most))
            .collect(),
    )
}

/// A straight line over every gap; before the first and after the last they stand still.
fn filled(seen: &[Option<f64>]) -> Option<Vec<f64>> {
    let known: Vec<(usize, f64)> = (seen.iter().enumerate())
        .filter_map(|(i, v)| v.map(|v| (i, v)))
        .collect();
    let (first, last) = (*known.first()?, *known.last()?);
    let mut out = vec![first.1; seen.len()];
    for w in known.windows(2) {
        let ((a, va), (b, vb)) = (w[0], w[1]);
        for (i, o) in out.iter_mut().enumerate().take(b).skip(a) {
            *o = va + (vb - va) * (i - a) as f64 / (b - a) as f64;
        }
    }
    out[last.0..].fill(last.1);
    Some(out)
}

/// The shortest line from the first frame to the last that stays within `lo..=hi`; its ends are free, so it starts and
/// ends at rest. Where one height does for all it is the one nearest `middle`.
fn pulled(lo: &[f64], hi: &[f64], middle: f64) -> Vec<f64> {
    let n = lo.len();
    // Rests from the start for as long as one height does for all.
    let (mut l, mut h) = ((0, f64::NEG_INFINITY), (0, f64::INFINITY));
    let mut corner = None;
    for i in 0..n {
        if lo[i] > h.1 {
            corner = Some(h);
            break;
        }
        if hi[i] < l.1 {
            corner = Some(l);
            break;
        }
        if lo[i] >= l.1 {
            l = (i, lo[i]);
        }
        if hi[i] <= h.1 {
            h = (i, hi[i]);
        }
    }
    let Some(mut at) = corner else {
        return vec![middle.clamp(l.1, h.1); n];
    };
    let mut out = vec![at.1; at.0 + 1];
    let line = |out: &mut Vec<f64>, a: (usize, f64), b: (usize, f64)| {
        for i in a.0 + 1..=b.0 {
            out.push(a.1 + (b.1 - a.1) * (i - a.0) as f64 / (b.0 - a.0) as f64);
        }
    };
    while at.0 + 1 < n {
        // The slopes a straight line from here may have, and what holds each.
        let mut least = (f64::NEG_INFINITY, at);
        let mut most = (f64::INFINITY, at);
        let mut bend = None;
        for i in at.0 + 1..n {
            let d = (i - at.0) as f64;
            let (a, b) = ((lo[i] - at.1) / d, (hi[i] - at.1) / d);
            if a > most.0 {
                bend = Some(most.1);
                break;
            }
            if b < least.0 {
                bend = Some(least.1);
                break;
            }
            if a >= least.0 {
                least = (a, (i, lo[i]));
            }
            if b <= most.0 {
                most = (b, (i, hi[i]));
            }
        }
        // Nothing in the way up to the end: level if that is open, else no farther than needed.
        let next = bend.unwrap_or(if least.0 > 0.0 {
            least.1
        } else if most.0 < 0.0 {
            most.1
        } else {
            (n - 1, at.1)
        });
        line(&mut out, at, next);
        at = next;
    }
    out
}

/// Every corner spread over about `over` frames: the mean of the mean, so that the speed itself has no step. Near an end
/// it looks no farther than the end, so nothing is drawn towards it.
fn softened(v: &[f64], over: usize) -> Vec<f64> {
    let half = over.div_ceil(4);
    let mean = |v: &[f64]| -> Vec<f64> {
        let mut sums = vec![0.0; v.len() + 1];
        for (i, x) in v.iter().enumerate() {
            sums[i + 1] = sums[i] + x;
        }
        (0..v.len())
            .map(|i| {
                let r = half.min(i).min(v.len() - 1 - i);
                (sums[i + r + 1] - sums[i - r]) / (2 * r + 1) as f64
            })
            .collect()
    };
    mean(&mean(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 16:9 filling 1080x1920: the picture is 3413 px wide.
    const REACH: f64 = (1920.0 * 16.0 / 9.0 - 1080.0) / 2.0;
    const ZONE: f64 = 1080.0 / 8.0;

    fn goes(person: &[Option<f64>]) -> Vec<f64> {
        let reach = vec![(-REACH, REACH); person.len()];
        way(&Shot {
            person,
            reach: &reach,
            zone: ZONE,
            soft: 15,
        })
        .unwrap()
    }
    fn seen(n: usize, at: impl Fn(f64) -> f64) -> Vec<Option<f64>> {
        (0..n).map(|i| Some(at(i as f64))).collect()
    }
    /// Unsteady as a measured middle is, the same each time.
    fn unsteady(i: f64, by: f64) -> f64 {
        by * ((i * 12.9898).sin() * 43758.5453).fract()
    }
    /// How far the person is from the frame's middle at worst.
    fn off(person: &[Option<f64>], x: &[f64]) -> f64 {
        (person.iter().zip(x))
            .filter_map(|(p, x)| p.map(|p| (p + x).abs()))
            .fold(0.0, f64::max)
    }
    /// The hardest change of speed from a frame to the next.
    fn jolt(x: &[f64]) -> f64 {
        x.windows(3)
            .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
            .fold(0.0, f64::max)
    }
    fn moving(x: &[f64]) -> usize {
        x.windows(2).filter(|w| (w[1] - w[0]).abs() > 0.01).count()
    }

    #[test]
    fn someone_who_sways_on_the_spot_moves_nothing() {
        let p = seen(300, |i| 400.0 + 90.0 * (i / 20.0).sin() + unsteady(i, 25.0));
        let x = goes(&p);
        assert_eq!(moving(&x), 0);
        // And they are in the middle of the frame, not at the zone's edge.
        assert!((x[0] + 400.0).abs() < 15.0, "{}", x[0]);
    }

    #[test]
    fn someone_near_the_picture_s_edge_is_as_near_the_middle_as_it_reaches() {
        let x = goes(&seen(100, |i| 1173.0 + 5.0 * (i / 9.0).sin()));
        assert!(x.iter().all(|x| (x + REACH).abs() < 1e-6), "{}", x[0]);
    }

    #[test]
    fn someone_who_walks_across_is_followed_evenly() {
        let p = seen(300, |i| -900.0 + 6.0 * i + unsteady(i, 12.0));
        let x = goes(&p);
        assert!(off(&p, &x) < ZONE + 1.0, "{}", off(&p, &x));
        // Rounded corners at the most: a walk's own unsteadiness (12 px) is not in it.
        assert!(jolt(&x) < 1.0, "{}", jolt(&x));
        let speeds: Vec<f64> = x[80..220].windows(2).map(|w| w[1] - w[0]).collect();
        let (a, b) = (
            speeds.iter().cloned().fold(f64::MAX, f64::min),
            speeds.iter().cloned().fold(f64::MIN, f64::max),
        );
        assert!(b - a < 0.5 && a < -5.0, "{a} {b}");
    }

    #[test]
    fn it_rests_before_and_after_a_walk() {
        let p = seen(300, |i| 500.0 * ((i - 120.0) / 60.0).clamp(0.0, 1.0));
        let x = goes(&p);
        assert_eq!(moving(&x[..110]), 0);
        assert_eq!(moving(&x[200..]), 0);
        // A rounded corner goes a little past the zone.
        assert!(off(&p, &x) < ZONE + 8.0, "{}", off(&p, &x));
        assert!(jolt(&x) < 2.0, "{}", jolt(&x));
    }

    #[test]
    fn small_steps_back_and_forth_inside_the_zone_are_let_go() {
        let p = seen(400, |i| {
            if (i as i64 / 50) % 2 == 0 {
                -100.0
            } else {
                100.0
            }
        });
        assert_eq!(moving(&goes(&p)), 0);
    }

    #[test]
    fn it_never_shows_past_the_picture() {
        let p = seen(200, |i| -1700.0 + 17.0 * i);
        let x = goes(&p);
        assert!(x.iter().all(|x| x.abs() <= REACH));
        assert_eq!(x[0], REACH);
        assert_eq!(x[199], -REACH);
        // Where the picture gets smaller it is held to what is there then.
        let reach: Vec<(f64, f64)> = (0..200)
            .map(|i| (-1000.0 + 4.0 * i as f64, 900.0 - 4.0 * i as f64))
            .collect();
        let x = way(&Shot {
            person: &p,
            reach: &reach,
            zone: ZONE,
            soft: 15,
        })
        .unwrap();
        assert!(x.iter().zip(&reach).all(|(x, r)| *x >= r.0 && *x <= r.1));
    }

    #[test]
    fn while_unseen_it_goes_on_to_where_they_are_seen_again() {
        let mut p = seen(200, |i| -600.0 + 6.0 * i);
        p[80..120].fill(None);
        let x = goes(&p);
        let whole = goes(&seen(200, |i| -600.0 + 6.0 * i));
        assert!(x.iter().zip(&whole).all(|(a, b)| (a - b).abs() < 1e-6));
        // Unseen at the ends: they are where they were seen last.
        let mut p = seen(100, |_| 300.0);
        p[..30].fill(None);
        p[70..].fill(None);
        assert!(goes(&p).iter().all(|x| (x + 300.0).abs() < 1e-6));
        assert!(
            way(&Shot {
                person: &[None; 5],
                reach: &[(-9.0, 9.0); 5],
                zone: 1.0,
                soft: 15
            })
            .is_none()
        );
    }

    #[test]
    fn a_single_frame_and_a_picture_with_no_room_do() {
        assert_eq!(goes(&[Some(200.0)]), [-200.0]);
        let p = seen(20, |i| 40.0 * i);
        let x = way(&Shot {
            person: &p,
            reach: &[(0.0, 0.0); 20],
            zone: ZONE,
            soft: 15,
        })
        .unwrap();
        assert!(x.iter().all(|x| *x == 0.0));
    }

    #[test]
    fn whatever_they_do_the_line_stays_in_its_corridor() {
        for seed in 1..60 {
            let mut at = 0.0;
            let mut by = 0.0;
            let p: Vec<Option<f64>> = (0..240)
                .map(|i| {
                    by = (by + unsteady((i * seed) as f64, 3.0)).clamp(-14.0, 14.0);
                    at += by;
                    Some(at)
                })
                .collect();
            let (lo, hi): (Vec<f64>, Vec<f64>) = p
                .iter()
                .map(|p| (-p.unwrap() - ZONE, -p.unwrap() + ZONE))
                .unzip();
            let x = pulled(&lo, &hi, 0.0);
            assert_eq!(x.len(), p.len());
            for i in 0..x.len() {
                assert!(
                    x[i] >= lo[i] - 1e-6 && x[i] <= hi[i] + 1e-6,
                    "seed {seed} frame {i}"
                );
            }
        }
    }
}
