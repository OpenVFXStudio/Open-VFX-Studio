//! How the frame goes after a person: the calmest way that keeps them near its middle. It rests as long as they stay in a
//! zone about the middle, goes evenly when they walk, turns softly, and never shows past the picture's edge.
//!
//! One axis, in project pixels, one number a frame. The way is the shortest line through the corridor the zone leaves (a
//! string pulled tight in it): that is what makes it rest, and change its speed as seldom as can be.
//!
//! Out and back again in a moment is not followed: then the person only has to stay inside the frame. The frame goes no
//! faster than that takes, and never faster than its limit.

/// What the frame has to go by on one shot.
pub struct Shot<'a> {
    /// Where the person is, from the picture's own middle; `None` where they were not seen.
    pub person: &'a [Option<f64>],
    /// How far the picture may be moved, the least and the most, before its edge shows.
    pub reach: &'a [(f64, f64)],
    /// How far from the frame's middle the person may be before it moves.
    pub zone: f64,
    /// How far from it they may be while they are out of the zone for a moment: a whole face is still in the frame at the
    /// first, its middle at the second, which is for one that goes out too fast.
    pub keep: (f64, f64),
    /// Up to how many frames such a moment lasts.
    pub brief: usize,
    /// In pixels a frame: it need not be slower than `slow`, goes after such a moment no faster than `easy` if the frame
    /// has room for it, and is never faster than `fast`.
    pub speed: Speeds,
    /// Over how many frames a change of speed is spread.
    pub soft: usize,
}

#[derive(Clone, Copy)]
pub struct Speeds {
    pub slow: f64,
    pub easy: f64,
    pub fast: f64,
}

/// Where the picture's middle lies on each frame, from the frame's; `None` when nobody was seen at all.
pub fn way(s: &Shot) -> Option<Vec<f64>> {
    let person = filled(s.person)?;
    let lasting = lasting(&person, s.brief / 2);
    // Who does not leave the zone is in the frame's middle, or as near it as the picture reaches.
    let ends = (lasting.iter()).fold((f64::MAX, f64::MIN), |e, p| (e.0.min(*p), e.1.max(*p)));
    let middle = -(ends.0 + ends.1) / 2.0;
    let on = |v: f64, i: usize| v.clamp(s.reach[i].0, s.reach[i].1);
    let about = |at: &[f64], far: f64| -> Corridor {
        (at.iter().enumerate())
            .map(|(i, p)| (on(-p - far, i), on(-p + far, i)))
            .unzip()
    };
    let zone = about(&lasting, s.zone);
    let frame = {
        let (mut near, mut far) = s.keep;
        let fits = |keep: f64| open(&about(&person, keep), s.speed.easy).1;
        if fits(near) {
            far = near;
        } else if fits(far) {
            for _ in 0..14 {
                let half = (near + far) / 2.0;
                if fits(half) {
                    far = half;
                } else {
                    near = half;
                }
            }
        }
        about(&person, far)
    };
    let mut inside = frame.clone();
    let mut out = vec![];
    for _ in 0..TURNS {
        let speed = |c: &Corridor| needed(c, s.speed.fast);
        let speed = speed(&zone).max(speed(&inside)).max(s.speed.slow);
        let (mut lo, mut hi) = open(&zone, speed).0;
        let bounds = open(&inside, speed).0;
        let narrow = |v: &mut [f64]| {
            for ((v, least), most) in v.iter_mut().zip(&bounds.0).zip(&bounds.1) {
                *v = v.clamp(*least, *most);
            }
        };
        narrow(&mut lo);
        narrow(&mut hi);
        out = softened(&pulled(&lo, &hi, middle), s.soft);
        // A rounded corner misses what the line just touched: there it has to go farther next time.
        let mut missed = false;
        for (i, x) in out.iter_mut().enumerate() {
            *x = on(*x, i);
            let (under, over) = (frame.0[i] - *x, *x - frame.1[i]);
            if under > 0.5 {
                inside.0[i] = (inside.0[i] + under).min(inside.1[i]);
                missed = true;
            }
            if over > 0.5 {
                inside.1[i] = (inside.1[i] - over).max(inside.0[i]);
                missed = true;
            }
        }
        if !missed {
            break;
        }
    }
    Some(out)
}

/// The least and the most the frame may be at, one each a frame.
type Corridor = (Vec<f64>, Vec<f64>);
/// How often the way is gone over to make up for its rounded corners.
const TURNS: usize = 4;

/// `v` at `i`, also before its first and after its last: it goes on there as it came, turned about its end.
fn beyond(v: &[f64], i: isize) -> f64 {
    let last = v.len() as isize - 1;
    if i < 0 {
        2.0 * v[0] - v[(-i).min(last) as usize]
    } else if i > last {
        2.0 * v[last as usize] - v[(2 * last - i).max(0) as usize]
    } else {
        v[i as usize]
    }
}

/// The way of the person without what comes back within `2 * half` frames. What lasts longer stays as it is.
fn lasting(person: &[f64], half: usize) -> Vec<f64> {
    if half == 0 {
        return person.to_vec();
    }
    let pad = 2 * half as isize;
    let long: Vec<f64> = (-pad..person.len() as isize + pad)
        .map(|i| beyond(person, i))
        .collect();
    let each = |v: &[f64], f: fn(f64, f64) -> f64| -> Vec<f64> {
        (0..v.len())
            .map(|i| {
                let near = &v[i.saturating_sub(half)..(i + half + 1).min(v.len())];
                near.iter().copied().reduce(f).unwrap_or(v[i])
            })
            .collect()
    };
    let without_peaks = each(&each(&long, f64::min), f64::max);
    let without_dips = each(&each(&without_peaks, f64::max), f64::min);
    without_dips[2 * half..2 * half + person.len()].to_vec()
}

/// The part of a corridor that can be gone through at `speed`, and whether all of it can: where it cannot, the middle of
/// what would be needed.
fn open((lo, hi): &Corridor, speed: f64) -> (Corridor, bool) {
    let slopes = |v: &[f64], by: f64, f: fn(f64, f64) -> f64| {
        let mut v = v.to_vec();
        for i in 1..v.len() {
            v[i] = f(v[i], v[i - 1] + by);
        }
        for i in (1..v.len()).rev() {
            v[i - 1] = f(v[i - 1], v[i] + by);
        }
        v
    };
    let (mut lo, mut hi) = (slopes(lo, -speed, f64::max), slopes(hi, speed, f64::min));
    let mut all = true;
    for (l, h) in lo.iter_mut().zip(&mut hi).filter(|(l, h)| l > h) {
        all &= *l - *h < 1e-6;
        let middle = (*l + *h) / 2.0;
        (*l, *h) = (middle, middle);
    }
    ((lo, hi), all)
}

/// The lowest speed that goes through the corridor, up to `most`.
fn needed(c: &Corridor, most: f64) -> f64 {
    let (mut least, mut enough) = (0.0, most);
    if !open(c, most).1 {
        return most;
    }
    for _ in 0..14 {
        let half = (least + enough) / 2.0;
        if open(c, half).1 {
            enough = half;
        } else {
            least = half;
        }
    }
    enough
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

/// Every corner spread over about `over` frames: the mean of the mean, so that the speed itself has no step. Its ends stay
/// where they are.
fn softened(v: &[f64], over: usize) -> Vec<f64> {
    let half = over.div_ceil(4) as isize;
    let mean = |v: &[f64]| -> Vec<f64> {
        (0..v.len() as isize)
            .map(|i| {
                (i - half..=i + half).map(|k| beyond(v, k)).sum::<f64>() / (2 * half + 1) as f64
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

    /// At 24 frames a second.
    fn shot<'a>(person: &'a [Option<f64>], reach: &'a [(f64, f64)]) -> Shot<'a> {
        Shot {
            person,
            reach,
            zone: ZONE,
            keep: KEEP,
            brief: 24,
            speed: Speeds {
                slow: 16.0,
                easy: 34.0,
                fast: FAST,
            },
            soft: 16,
        }
    }
    const KEEP: (f64, f64) = (324.0, 460.0);
    const FAST: f64 = 56.0;
    fn goes(person: &[Option<f64>]) -> Vec<f64> {
        way(&shot(person, &vec![(-REACH, REACH); person.len()])).unwrap()
    }
    fn fastest(x: &[f64]) -> f64 {
        x.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f64::max)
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

    /// A face measured in a real clip, every second frame: she leans into the camera and back within half a second. The
    /// frame went 91 px a frame after her, and changed its speed by 27.
    const LUNGE: [f64; 66] = [
        -214.0, -305.0, -356.0, -386.0, -375.0, -337.0, -324.0, -323.0, -324.0, -339.0, -361.0,
        -398.0, -439.0, -479.0, -524.0, -578.0, -629.0, -669.0, -691.0, -697.0, -689.0, -669.0,
        -633.0, -585.0, -528.0, -465.0, -405.0, -357.0, -314.0, -278.0, -245.0, -222.0, -208.0,
        -200.0, -185.0, -148.0, -65.0, 49.0, 250.0, 494.0, 838.0, 1117.0, 1225.0, 1038.0, 668.0,
        358.0, 147.0, -17.0, -108.0, -170.0, -198.0, -206.0, -214.0, -233.0, -259.0, -296.0,
        -334.0, -380.0, -435.0, -498.0, -558.0, -611.0, -651.0, -680.0, -695.0, -696.0,
    ];

    #[test]
    fn a_lunge_out_and_back_does_not_whip_the_frame() {
        let mut p = vec![None; LUNGE.len() * 2 - 1];
        for (i, v) in LUNGE.iter().enumerate() {
            p[2 * i] = Some(*v);
        }
        let x = goes(&p);
        assert!(fastest(&x) < 46.0, "{}", fastest(&x));
        assert!(jolt(&x) < 11.0, "{}", jolt(&x));
        // The face stays inside the frame, half of which is 540.
        assert!(off(&p, &x) < KEEP.1 + 10.0, "{}", off(&p, &x));
    }

    #[test]
    fn out_and_back_inside_the_frame_moves_nothing_and_a_move_that_lasts_is_followed() {
        let out = |frames: f64| {
            seen(200, move |i| {
                320.0 * f64::from(i >= 80.0 && i < 80.0 + frames)
            })
        };
        let x = goes(&out(16.0));
        assert_eq!((moving(&x), x[0].abs() < 1e-6), (0, true));
        let p = out(1000.0);
        let x = goes(&p);
        assert!(off(&p[100..], &x[100..]) < ZONE + 1.0);
        // At the very end nobody knows whether they come back: it goes along, and evenly.
        assert!(fastest(&x) < FAST);
    }

    #[test]
    fn a_sway_out_and_back_does_not_cut_the_face() {
        let p = seen(120, |i| {
            430.0 * (((i - 40.0) / 20.0).clamp(0.0, 1.0) * std::f64::consts::PI).sin()
        });
        let x = goes(&p);
        // It gives way by what is too much, at the edge of the frame, and no more.
        assert!(off(&p, &x) < KEEP.0 + 10.0, "{}", off(&p, &x));
        let most = x.iter().fold(0.0, |m: f64, x| m.max(x.abs()));
        assert!(most < 130.0, "{most}");
    }

    #[test]
    fn a_fast_walk_is_not_left_behind() {
        for by in [6.0, 14.0, 24.0, 48.0] {
            let n = (2200.0 / by) as usize;
            let p = seen(n, |i| -1100.0 + by * i);
            let x = goes(&p);
            assert!(off(&p, &x) < ZONE + 1.0, "{by}: {}", off(&p, &x));
        }
    }

    #[test]
    fn it_is_never_faster_than_its_limit() {
        // Across the whole picture from one frame to the next, and there to stay.
        let p = seen(200, |i| if i < 100.0 { -1100.0 } else { 1100.0 });
        let x = goes(&p);
        assert!(fastest(&x) < FAST + 1e-6, "{}", fastest(&x));
        assert!(jolt(&x) < 2.0 * FAST / 9.0 + 1e-6, "{}", jolt(&x));
        assert!((x[40], x[160]) == (x[0], x[199]));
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
        let x = way(&shot(&p, &reach)).unwrap();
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
        assert!(way(&shot(&[None; 5], &[(-9.0, 9.0); 5])).is_none());
    }

    #[test]
    fn a_single_frame_and_a_picture_with_no_room_do() {
        assert_eq!(goes(&[Some(200.0)]), [-200.0]);
        let p = seen(20, |i| 40.0 * i);
        let x = way(&shot(&p, &[(0.0, 0.0); 20])).unwrap();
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
