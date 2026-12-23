//! The one shift, turn and size that most of a set of moved points agree on: the background of a shaking picture while
//! somebody walks through it, or the followed thing while something passes before it.
use super::Motion;

/// A point before and after: from the picture's middle, in shares of its width.
pub type Pair = ((f64, f64), (f64, f64));

/// The motion found and how many of the points went with it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub motion: Motion,
    pub agree: usize,
}

/// Tries of two points each. Of points three in ten of which are good, 99 in 100 runs try a good two.
const TRIES: usize = 60;

/// Least squares over the points, each with its weight; about their own middle, so near and far points weigh alike.
fn solve(pairs: &[Pair], weights: &[f64], turns: bool) -> Option<Motion> {
    let kept = || pairs.iter().zip(weights).filter(|(_, w)| **w > 0.0);
    let n: f64 = kept().map(|(_, w)| w).sum();
    if n < 1e-9 {
        return None;
    }
    let (mut mp, mut mq) = ((0.0, 0.0), (0.0, 0.0));
    for ((p, q), w) in kept() {
        let part = w / n;
        mp = (mp.0 + p.0 * part, mp.1 + p.1 * part);
        mq = (mq.0 + q.0 * part, mq.1 + q.1 * part);
    }
    // As complex numbers: q = a·p + b, a = size·e^(i·turn).
    let (mut re, mut im, mut pp) = (0.0, 0.0, 0.0);
    for ((p, q), w) in kept() {
        let (px, py) = (p.0 - mp.0, p.1 - mp.1);
        let (qx, qy) = (q.0 - mq.0, q.1 - mq.1);
        re += w * (px * qx + py * qy);
        im += w * (px * qy - py * qx);
        pp += w * (px * px + py * py);
    }
    let (turn, size) = if !turns || pp < 1e-12 {
        (0.0, 1.0)
    } else {
        (im.atan2(re), re.hypot(im) / pp)
    };
    if !(size.is_finite() && size > 1e-3) {
        return None;
    }
    let about = Motion {
        x: 0.0,
        y: 0.0,
        turn,
        size,
    };
    let (x, y) = about.apply(mp);
    Some(Motion {
        x: mq.0 - x,
        y: mq.1 - y,
        turn,
        size,
    })
}

/// How far `m` misses the pair.
pub(super) fn off(m: &Motion, (p, q): &Pair) -> f64 {
    let r = m.apply(*p);
    (r.0 - q.0).hypot(r.1 - q.1)
}

/// The motion near `from` that `pairs` agree on best, every one having its say, the less the farther it is off: next to
/// none well beyond twice what half of them are off by. That room is between `least` and `most` (shares of the width),
/// and is given back. `None` when no point is anywhere near.
pub(super) fn settle(pairs: &[Pair], from: Motion, least: f64, most: f64) -> Option<(Motion, f64)> {
    let (mut m, mut room) = (from, least);
    if pairs.is_empty() {
        return None;
    }
    for _ in 0..60 {
        let far: Vec<f64> = pairs.iter().map(|p| off(&m, p)).collect();
        let mut sorted = far.clone();
        sorted.sort_by(f64::total_cmp);
        room = (2.0 * sorted[sorted.len() / 2]).min(most).max(least);
        let weights: Vec<f64> = (far.iter())
            .map(|r| (1.0 + (r / room).powi(2)).powi(-2))
            .collect();
        let next = solve(pairs, &weights, pairs.len() > 3)?;
        let moved = (next.x - m.x).abs()
            + (next.y - m.y).abs()
            + (next.turn - m.turn).abs()
            + (next.size - m.size).abs();
        m = next;
        if moved < 1e-7 {
            break;
        }
    }
    Some((m, room))
}

/// The motion most of `pairs` agree on to within `near` (a share of the width). With three points or fewer, a shift
/// alone. None without points. The same points give the same answer every time.
pub fn fit_points(pairs: &[Pair], near: f64) -> Option<Fit> {
    let n = pairs.len();
    if n == 0 {
        return None;
    }
    let turns = n > 3;
    let agree = |m: &Motion| -> Vec<bool> { pairs.iter().map(|p| off(m, p) <= near).collect() };
    let count = |k: &[bool]| k.iter().filter(|b| **b).count();
    let mut best: Option<(f64, Vec<bool>)> = None;
    let mut consider = |m: Motion| {
        let error: f64 = pairs.iter().map(|p| off(&m, p).min(near)).sum();
        if best.as_ref().is_none_or(|b| error < b.0) {
            best = Some((error, agree(&m)));
        }
    };
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut pick = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    for t in 0..TRIES {
        let mut keep = vec![0.0; n];
        keep[if n <= TRIES { t % n } else { pick(n) }] = 1.0;
        if turns {
            keep[pick(n)] = 1.0;
        }
        if let Some(m) = solve(pairs, &keep, turns) {
            consider(m);
        }
    }
    let these = |keep: &[bool]| {
        let weights: Vec<f64> = keep.iter().map(|k| f64::from(u8::from(*k))).collect();
        solve(pairs, &weights, turns && count(keep) > 3)
    };
    let (_, mut keep) = best?;
    let mut motion = these(&keep)?;
    for _ in 0..3 {
        let next = agree(&motion);
        if next == keep || count(&next) == 0 {
            break;
        }
        keep = next;
        motion = these(&keep)?;
    }
    Some(Fit {
        motion,
        agree: count(&keep),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> Vec<(f64, f64)> {
        (0..40)
            .map(|i| {
                (
                    (i % 8) as f64 / 8.0 - 0.44,
                    (i / 8) as f64 / 10.0 - 0.2 + (i % 3) as f64 * 0.01,
                )
            })
            .collect()
    }

    const TRUE: Motion = Motion {
        x: 0.021,
        y: -0.013,
        turn: 0.02,
        size: 1.015,
    };

    #[test]
    fn the_motion_of_most_points_wins_over_the_rest() {
        let pairs: Vec<Pair> = grid()
            .into_iter()
            .enumerate()
            .map(|(i, p)| {
                let q = TRUE.apply(p);
                // Four in ten go their own way: a passer-by, and strays.
                if i % 5 < 2 {
                    (p, (q.0 + 0.05 + 0.003 * i as f64, q.1 - 0.02))
                } else {
                    (p, q)
                }
            })
            .collect();
        let f = fit_points(&pairs, 0.002).unwrap();
        assert_eq!(f.agree, 24);
        for (a, b) in [
            (f.motion.x, TRUE.x),
            (f.motion.y, TRUE.y),
            (f.motion.turn, TRUE.turn),
            (f.motion.size, TRUE.size),
        ] {
            assert!((a - b).abs() < 1e-9, "{:?}", f.motion);
        }
        assert_eq!(fit_points(&pairs, 0.002), Some(f), "the same again");
    }

    #[test]
    fn a_few_points_give_a_shift_and_none_give_nothing() {
        assert_eq!(fit_points(&[], 0.01), None);
        let f = fit_points(
            &[((0.1, 0.1), (0.15, 0.08)), ((0.2, 0.0), (0.25, -0.02))],
            0.01,
        )
        .unwrap();
        assert!((f.motion.x - 0.05).abs() < 1e-9 && (f.motion.y + 0.02).abs() < 1e-9);
        assert_eq!((f.motion.turn, f.motion.size, f.agree), (0.0, 1.0, 2));
    }
}
