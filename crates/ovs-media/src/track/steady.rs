//! Steadying a shaky clip: where each picture would lie if the camera had moved smoothly. Every frame is worked out
//! from the moves around it alone, so a clip that is split, trimmed or played at another speed shows the same picture
//! for the same source frame.
use super::{Motion, Moves};

/// Seconds of footage each way that a frame's smooth place is worked out from.
pub const REACH_SEC: f64 = 1.5;
/// How far the picture may be enlarged to hide its moved edges.
pub const LARGEST_ZOOM: f64 = 1.4;
/// Moves less sure than this end the smoothing, as a cut does.
const SURE: f64 = 0.15;

/// How steady (0 to 1: all of the shake taken out) and how much larger the picture is shown to cover its edges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Steady {
    pub amount: f64,
    pub zoom: f64,
}

fn reach(fps: f64) -> i64 {
    (REACH_SEC * fps).round().max(1.0) as i64
}

/// The frames whose moves steadying frames `[a, b)` needs.
pub fn needs((a, b): (i64, i64), fps: f64) -> (i64, i64) {
    ((a - reach(fps) + 1).max(0), b + reach(fps))
}

/// The line that fits values at frames around one best, nearer frames counting more; read at the frame itself.
struct Line {
    spread: f64,
    /// Sums of the weights, of the weights times the distance and times its square.
    s: [f64; 3],
    /// Sums of the values times the weights, and times the distance too.
    v: [[f64; 4]; 2],
}

impl Line {
    /// From the frame itself, where every value is 0.
    fn new(spread: f64) -> Line {
        Line {
            spread,
            s: [1.0, 0.0, 0.0],
            v: [[0.0; 4]; 2],
        }
    }

    fn add(&mut self, frames_away: i64, m: &Motion) {
        let x = frames_away as f64;
        let w = (-(x / self.spread).powi(2) / 2.0).exp();
        self.s[0] += w;
        self.s[1] += w * x;
        self.s[2] += w * x * x;
        for (i, v) in [m.x, m.y, m.turn, m.size.ln()].into_iter().enumerate() {
            self.v[0][i] += w * v;
            self.v[1][i] += w * x * v;
        }
    }

    fn here(&self) -> Motion {
        let [s0, s1, s2] = self.s;
        let det = s0 * s2 - s1 * s1;
        if det <= 1e-9 {
            return Motion::STILL;
        }
        let at = |i: usize| (s2 * self.v[0][i] - s1 * self.v[1][i]) / det;
        Motion {
            x: at(0),
            y: at(1),
            turn: at(2),
            size: at(3).exp(),
        }
    }
}

/// How frame `frame`'s picture has to be moved to lie where a smooth camera would have it: its content's way through
/// the frames around it, as a straight line. A steady pan or push-in stays as it is.
pub fn correction(moves: &Moves, frame: i64, fps: f64) -> Motion {
    let reach = reach(fps);
    let mut line = Line::new(reach as f64 / 2.5);
    // Where this frame's content is at each frame after it, then before it.
    let mut there = Motion::STILL;
    for d in 1..=reach {
        let m = moves.at(frame + d);
        if m.sure < SURE {
            break;
        }
        there = there.then(&m.motion);
        line.add(d, &there);
    }
    let mut there = Motion::STILL;
    for d in 1..=reach {
        let m = moves.at(frame - d + 1);
        if m.sure < SURE {
            break;
        }
        there = there.then(&m.motion.inverse());
        line.add(-d, &there);
    }
    line.here()
}

/// `m`'s picture enlarged `zoom` times about the frame's middle.
fn enlarged(m: &Motion, zoom: f64) -> Motion {
    m.then(&Motion {
        size: zoom,
        ..Motion::STILL
    })
}

/// Whether a picture (`tall`: its height over its width) moved by `m` still covers the whole frame.
fn covers(m: &Motion, tall: f64) -> bool {
    let back = m.inverse();
    let (x, y) = (0.5, tall / 2.0);
    [(-x, -y), (x, -y), (x, y), (-x, y)].iter().all(|&c| {
        let p = back.apply(c);
        p.0.abs() <= x + 1e-9 && p.1.abs() <= y + 1e-9
    })
}

/// Between `yes`, where `good` holds, and `no`, where it may not: the last value it holds at.
fn edge(mut yes: f64, mut no: f64, good: impl Fn(f64) -> bool) -> f64 {
    if good(no) {
        return no;
    }
    for _ in 0..24 {
        let mid = (yes + no) / 2.0;
        if good(mid) {
            yes = mid;
        } else {
            no = mid;
        }
    }
    yes
}

/// The enlarging that hides the edges at every one of `frames`, steadied by `amount`: up to [`LARGEST_ZOOM`], rounded
/// up to a thousandth.
pub fn zoom_over(
    moves: &Moves,
    frames: impl Iterator<Item = i64>,
    amount: f64,
    tall: f64,
    fps: f64,
) -> f64 {
    let zoom_for = |m: Motion| edge(LARGEST_ZOOM, 1.0, |zoom| covers(&enlarged(&m, zoom), tall));
    let most = frames
        .map(|f| zoom_for(correction(moves, f, fps).part(amount)))
        .fold(1.0, f64::max);
    ((most * 1000.0 - 1e-6).ceil() / 1000.0).min(LARGEST_ZOOM)
}

/// How source frame `frame`'s picture is drawn: steadied by `s`, enlarged by its zoom, and moved no further than that
/// zoom covers, so no edge ever shows.
pub fn steadied(moves: &Moves, frame: i64, s: Steady, tall: f64, fps: f64) -> Motion {
    let zoom = s.zoom.max(1.0);
    let full = correction(moves, frame, fps).part(s.amount.clamp(0.0, 1.0));
    let shown = |k: f64| enlarged(&full.part(k), zoom);
    shown(edge(0.0, 1.0, |k| covers(&shown(k), tall)))
}

#[cfg(test)]
mod tests {
    use super::super::Move;
    use super::*;

    const TALL: f64 = 9.0 / 16.0;

    /// Moves of a picture whose content is at `at(k)` (x, y, turn) on frame k.
    fn camera(n: i64, at: impl Fn(i64) -> (f64, f64, f64)) -> Moves {
        let place = |k| {
            let (x, y, turn) = at(k);
            Motion {
                x,
                y,
                turn,
                size: 1.0,
            }
        };
        let step = |k| Move {
            motion: place(k - 1).inverse().then(&place(k)),
            sure: 1.0,
        };
        Moves {
            first: 0,
            moves: std::iter::once(Move::UNKNOWN)
                .chain((1..n).map(step))
                .collect(),
        }
    }

    fn shake(k: i64) -> f64 {
        0.01 * ((k * 7).rem_euclid(11) as f64 / 5.0 - 1.0)
    }

    #[test]
    fn a_steady_pan_is_left_as_it_is_and_shake_is_taken_off_it() {
        let pan = camera(200, |k| (k as f64 * 0.004, 0.0, 0.0));
        for f in [0, 5, 100, 199] {
            let c = correction(&pan, f, 30.0);
            assert!(c.x.abs() < 1e-9 && c.y.abs() < 1e-9, "{f}: {c:?}");
        }
        let shaky = camera(200, |k| (k as f64 * 0.004 + shake(k), shake(k + 3), 0.0));
        // Where a point of the picture is seen, against the pan: it hardly moves any more.
        let seen: Vec<f64> = (60..140)
            .map(|k| shake(k) + correction(&shaky, k, 30.0).x)
            .collect();
        let most = seen.iter().fold(f64::MIN, |a, &b| a.max(b));
        let least = seen.iter().fold(f64::MAX, |a, &b| a.min(b));
        assert!(most - least < 0.001, "{} of a shake of 0.02", most - least);
    }

    #[test]
    fn a_cut_ends_what_a_frame_is_smoothed_with() {
        let mut m = camera(120, |k| (if k < 60 { 0.0 } else { 0.3 }, 0.0, 0.0));
        m.moves[60] = Move::UNKNOWN;
        for f in [55, 59, 60, 65] {
            assert!(correction(&m, f, 30.0).x.abs() < 1e-9, "{f}");
        }
    }

    #[test]
    fn a_frame_comes_out_the_same_from_the_moves_it_needs_alone() {
        let all = camera(400, |k| (shake(k), shake(k * 3), shake(k * 5) * 0.2));
        let (a, b) = needs((200, 201), 30.0);
        let part = Moves {
            first: a,
            moves: all.moves[a as usize..b as usize].to_vec(),
        };
        assert_eq!(correction(&part, 200, 30.0), correction(&all, 200, 30.0));
    }

    #[test]
    fn no_edge_shows_and_no_more_is_cut_off_than_needed() {
        let m = camera(200, |k| (shake(k), shake(k + 5), shake(k * 3) * 0.5));
        let zoom = zoom_over(&m, 0..200, 1.0, TALL, 30.0);
        assert!(zoom > 1.01 && zoom < 1.1, "{zoom}");
        let s = |amount, zoom| Steady { amount, zoom };
        for f in 0..200 {
            assert!(covers(&steadied(&m, f, s(1.0, zoom), TALL, 30.0), TALL));
            // A zoom too small for it moves the picture less instead of showing its edge.
            assert!(covers(&steadied(&m, f, s(1.0, 1.01), TALL, 30.0), TALL));
        }
        assert!(zoom_over(&m, 0..200, 0.5, TALL, 30.0) < zoom);
        assert_eq!(zoom_over(&m, 0..200, 0.0, TALL, 30.0), 1.0);
        assert_eq!(steadied(&m, 50, s(0.0, 1.0), TALL, 30.0), Motion::STILL);
    }
}
