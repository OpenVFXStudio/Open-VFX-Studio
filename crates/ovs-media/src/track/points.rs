//! The way of a thing from points a tracking model followed on it.
use super::fit::{Pair, fit_points, off, settle};
use super::follow::{FEWEST, Followed, Shown, Step};
use super::motion::Motion;

/// A point a model gave back: where it is (0..1 of the picture) and whether it is seen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seen {
    pub x: f64,
    pub y: f64,
    pub seen: bool,
}

/// Points agree within this part of the thing's own reach: an arm may swing, the thing still goes one way.
const LOOSE: f64 = 1.0 / 7.0;
const LEAST: f64 = 0.002;
/// A point farther off than this part of its reach is not with the thing.
const WITH: f64 = 0.5;
/// How far points may be off shrinks no faster than this from a frame to the next. It grows where a thing turns away: no
/// shift, turn and size fits all of it then, and with little room now one side of it would win, now the other.
const HOLD: f64 = 0.95;
/// What points coming into sight or going out of it would move the thing by at once fades out by this a frame.
const FADE: f64 = 0.8;
/// Another way than the one gone so far must miss the points by so much less to be taken.
const BETTER: f64 = 0.8;

/// Where the thing's middle is, its turn, and its size (as a logarithm): what can be added and faded.
type Pose = [f64; 4];

struct Thing {
    /// Its points on the frame they started on, and whether each was seen there.
    points: Vec<(f64, f64)>,
    known: Vec<bool>,
    middle: (f64, f64),
    near: f64,
    reach: f64,
    /// Fewer points than this are not the thing.
    need: usize,
}

/// The last frame it was seen on.
struct Before<'a> {
    frame: &'a [Seen],
    motion: Motion,
    room: f64,
    fading: Pose,
}

impl Thing {
    fn pose(&self, m: &Motion) -> Pose {
        let (x, y) = m.apply(self.middle);
        [x, y, m.turn, m.size.ln()]
    }

    fn motion(&self, [x, y, turn, size]: Pose) -> Motion {
        let about = Motion {
            x: 0.0,
            y: 0.0,
            turn,
            size: size.exp(),
        };
        let (mx, my) = about.apply(self.middle);
        Motion {
            x: x - mx,
            y: y - my,
            ..about
        }
    }

    /// The points seen on `frame` (and on `too`), from where they started to where they are.
    fn pairs(&self, frame: &[Seen], too: Option<&[Seen]>, tall: f64) -> Vec<Pair> {
        (0..self.points.len().min(frame.len()))
            .filter(|&i| self.known[i] && frame[i].seen)
            .filter(|&i| too.is_none_or(|t| t.get(i).is_some_and(|p| p.seen)))
            .map(|i| (self.points[i], share(&frame[i], tall)))
            .collect()
    }

    /// How `frame` is taken out of what `all` of its points say, by those of them seen on the other frame too.
    fn by_these(&self, all: &Motion, common: &[Pair], room: f64) -> Option<Pose> {
        let (these, _) = settle(common, *all, room, self.reach)?;
        let (a, b) = (self.pose(all), self.pose(&these));
        let turn = (a[2] - b[2] + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU);
        Some([
            a[0] - b[0],
            a[1] - b[1],
            turn - std::f64::consts::PI,
            a[3] - b[3],
        ])
    }

    /// Its way through `frames`, from the frame it started on (`start`) onwards; `None` where it is not seen.
    fn way<'a>(
        &self,
        start: &'a [Seen],
        frames: impl Iterator<Item = &'a Vec<Seen>>,
        tall: f64,
    ) -> Vec<Option<Step>> {
        let mut last = Motion::STILL;
        let mut before = Some(Before {
            frame: start,
            motion: last,
            room: self.near,
            fading: [0.0; 4],
        });
        let mut out = vec![];
        for frame in frames {
            before = self.next(frame, before.as_ref(), &last, tall);
            out.push(before.as_ref().map(|b| {
                last = b.motion;
                let pose = self.pose(&b.motion);
                let motion = self.motion(std::array::from_fn(|i| pose[i] + b.fading[i]));
                let with = self.with(&self.pairs(frame, None, tall), &b.motion);
                let known = self.known.iter().filter(|k| **k).count();
                Step {
                    motion,
                    sure: with as f64 / known as f64,
                }
            }));
        }
        out
    }

    fn with(&self, pairs: &[Pair], m: &Motion) -> usize {
        let far = (self.reach * WITH).max(self.near);
        pairs.iter().filter(|p| off(m, p) <= far).count()
    }

    fn next<'a>(
        &self,
        frame: &'a [Seen],
        before: Option<&Before<'a>>,
        last: &Motion,
        tall: f64,
    ) -> Option<Before<'a>> {
        let pairs = self.pairs(frame, None, tall);
        if pairs.len() < self.need {
            return None;
        }
        let room = before.map_or(self.near, |b| b.room);
        // On from the way it went, all points having their say; or the way most agree on, where that is clearly better.
        let on = settle(&pairs, *last, room, self.reach);
        let anew =
            fit_points(&pairs, self.near).and_then(|f| settle(&pairs, f.motion, room, self.reach));
        let (motion, room) = match (on, anew) {
            (Some(a), Some(b)) => {
                let room = a.1.max(b.1);
                let missed = |m: &Motion| -> f64 {
                    let far = |p| (off(m, p) / room).powi(2);
                    pairs.iter().map(|p| 1.0 - 1.0 / (1.0 + far(p))).sum()
                };
                if missed(&b.0) < missed(&a.0) * BETTER {
                    b
                } else {
                    a
                }
            }
            (a, b) => a.or(b)?,
        };
        if self.with(&pairs, &motion) < self.need {
            return None;
        }
        let mut fading = [0.0; 4];
        if let Some(b) = before {
            fading = b.fading.map(|v| v * FADE);
            let then = self.pairs(b.frame, Some(frame), tall);
            if then.len() >= self.need {
                let now = self.pairs(frame, Some(b.frame), tall);
                let gone = self.by_these(&b.motion, &then, b.room);
                let come = self.by_these(&motion, &now, b.room);
                if let (Some(gone), Some(come)) = (gone, come) {
                    for i in 0..4 {
                        fading[i] += gone[i] - come[i];
                    }
                }
            }
        }
        Some(Before {
            frame,
            motion,
            room: (room * HOLD).max(self.near),
            fading,
        })
    }
}

fn share(p: &Seen, tall: f64) -> (f64, f64) {
    (p.x - 0.5, (p.y - 0.5) * tall)
}

/// The way the points go together. `frames[k]` has every point on frame `first + k`, in one order; `at` is the
/// frame they started on, `area` the thing's box there (0..1 of the picture), `tall` the picture's height over its width.
/// `None` when none is seen there.
///
/// Every point has a say, the less the farther it is off (one left behind on the wall has none), and a frame goes on from
/// the one before. Taking only those that agree closely, each frame by itself, made what was pinned jump between the two
/// sides of a thing that turned away.
pub fn follow_points(
    at: i64,
    first: i64,
    frames: &[Vec<Seen>],
    area: [f64; 4],
    tall: f64,
    asked: (i64, i64),
) -> Option<Followed> {
    let k = usize::try_from(at - first).ok()?;
    let start = frames.get(k)?;
    let points: Vec<(f64, f64)> = start.iter().map(|p| share(p, tall)).collect();
    let known: Vec<bool> = start.iter().map(|p| p.seen).collect();
    let seen = || points.iter().zip(&known).filter(|k| *k.1).map(|p| p.0);
    let many = seen().count();
    if many == 0 {
        return None;
    }
    let n = many as f64;
    let middle = seen().fold((0.0, 0.0), |m, p| (m.0 + p.0 / n, m.1 + p.1 / n));
    let reach = seen()
        .map(|p| (p.0 - middle.0).hypot(p.1 - middle.1))
        .sum::<f64>()
        / n;
    let near = (reach * LOOSE).max(LEAST);
    let thing = Thing {
        middle,
        near,
        reach: reach.max(near),
        need: (many / 5).max(FEWEST.min(many)),
        points,
        known,
    };
    let back = thing.way(start, frames[..k].iter().rev(), tall);
    let on = thing.way(start, frames[k + 1..].iter(), tall);
    Some(Followed::of(at, back, on, &Shown::new(area, tall), asked))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn went(x: f64, y: f64, turn: f64, size: f64) -> Motion {
        Motion { x, y, turn, size }
    }

    fn cloud(m: &Motion, hidden: usize) -> Vec<Seen> {
        (0..20)
            .map(|i| {
                let p = ((i % 5) as f64 * 0.02 - 0.2, (i / 5) as f64 * 0.02);
                // The last two stay behind: they were on the wall, not on the thing.
                let (x, y) = if i >= 18 { p } else { m.apply(p) };
                Seen {
                    x: x + 0.5,
                    y: y / 0.5625 + 0.5,
                    seen: i >= hidden,
                }
            })
            .collect()
    }

    #[test]
    fn points_give_the_way_most_of_them_went_through_a_gap() {
        let true_way: Vec<Motion> = (0..6)
            .map(|k| {
                went(
                    0.02 * k as f64,
                    -0.01 * k as f64,
                    0.01 * k as f64,
                    1.0 + 0.02 * k as f64,
                )
            })
            .collect();
        let start = true_way[2];
        let frames: Vec<Vec<Seen>> = (true_way.iter().enumerate())
            // Wholly hidden on frame 13, and on the last.
            .map(|(k, m)| cloud(m, if k == 3 || k == 5 { 20 } else { 0 }))
            .collect();
        let f = follow_points(12, 10, &frames, [0.28, 0.48, 0.4, 0.6], 0.5625, (10, 16)).unwrap();
        assert_eq!((f.first, f.end(), f.lost), (10, 15, (None, Some(15))));
        assert_eq!(f.step(12).unwrap().motion, Motion::STILL);
        assert_eq!(f.step(13).unwrap().sure, 0.0);
        let p = (0.03, 0.02);
        for k in [0usize, 1, 3, 4] {
            let is = f.step(10 + k as i64).unwrap().motion.apply(start.apply(p));
            let should = true_way[k].apply(p);
            assert!(
                (is.0 - should.0).hypot(is.1 - should.1) < 1.5e-3,
                "frame {k}: {is:?} for {should:?}"
            );
        }
        assert_eq!(f.step(15), None);
    }

    #[test]
    fn no_seen_points_are_no_way() {
        assert_eq!(
            follow_points(0, 0, &[cloud(&Motion::STILL, 20)], BOX, 0.5, (0, 1)),
            None
        );
        assert_eq!(follow_points(5, 0, &[], BOX, 0.5, (0, 9)), None);
    }

    const TALL: f64 = 0.5625;
    /// The thing on the frame it is pointed at: a tenth of the picture's width, in its middle.
    const BOX: [f64; 4] = [0.45, 0.4, 0.55, 0.6];

    /// Points all over [`BOX`] on a thing that has gone `(x, y)` (shares of the width); those outside the picture are not seen.
    fn thing((x, y): (f64, f64), hidden: bool) -> Vec<Seen> {
        (0..36)
            .map(|i| {
                let (a, b) = (f64::from(i % 6) / 5.0, f64::from(i / 6) / 5.0);
                let x = 0.455 + 0.09 * a + x;
                let y = 0.41 + 0.18 * b + y / TALL;
                let on = (0.0..1.0).contains(&x) && (0.0..1.0).contains(&y);
                Seen {
                    x,
                    y,
                    seen: on && !hidden,
                }
            })
            .collect()
    }

    /// Where the middle of [`BOX`] is by `f`, from the picture's middle.
    fn middle(f: &Followed, frame: i64) -> (f64, f64) {
        f.step(frame).unwrap().motion.apply((0.0, 0.0))
    }

    #[test]
    fn what_leaves_the_picture_goes_on_out_of_it() {
        // Three hundredths of the width a frame to the right and a little down: wholly outside from frame 19 on.
        let way = |k: i64| (0.03 * k as f64, 0.004 * k as f64);
        let frames: Vec<_> = (0..60).map(|k| thing(way(k), false)).collect();
        let f = follow_points(0, 0, &frames, BOX, TALL, (0, 60)).unwrap();
        assert_eq!((f.first, f.end(), f.lost), (0, 60, (None, None)));
        for k in 0..30 {
            let (is, should) = (middle(&f, k), way(k));
            assert!(
                (is.0 - should.0).hypot(is.1 - should.1) < 2e-3,
                "frame {k}: {is:?} for {should:?}"
            );
        }
        // Nothing of it, nor of what is pinned beside it, comes back or stays at the edge.
        for k in 30..60 {
            assert!(middle(&f, k).0 > 0.85, "frame {k}: {:?}", middle(&f, k));
        }
        assert_eq!(f.step(40).unwrap().sure, 0.0);
        // No further than anyone needs.
        assert!(middle(&f, 59).0 < 2.0);

        // The same going back: it came in from there.
        let back: Vec<_> = frames.iter().rev().cloned().collect();
        let f = follow_points(59, 0, &back, BOX, TALL, (0, 60)).unwrap();
        assert_eq!((f.first, f.end(), f.lost), (0, 60, (None, None)));
        assert!((middle(&f, 35).0 - way(24).0).abs() < 2e-3);
    }

    #[test]
    fn what_comes_back_into_the_picture_is_outside_until_then() {
        // Out to the right by frame 19, and in again from frame 41 on.
        let way = |k: i64| (0.03 * (30 - (30 - k).abs()) as f64, 0.0);
        let frames: Vec<_> = (0..60).map(|k| thing(way(k), false)).collect();
        let f = follow_points(0, 0, &frames, BOX, TALL, (0, 60)).unwrap();
        for k in 0..60 {
            let (is, should) = (middle(&f, k).0, way(k).0);
            assert!((is - should).abs() < 2e-3, "frame {k}: {is} for {should}");
        }
        // Found again in the middle of the picture only: out by its last movement, and there again at once.
        let late: Vec<_> = (0..60)
            .map(|k| match k {
                0..30 => thing(way(k), false),
                30..50 => thing((0.0, 0.0), true),
                _ => thing((-0.1, 0.0), false),
            })
            .collect();
        let f = follow_points(0, 0, &late, BOX, TALL, (0, 60)).unwrap();
        assert!(middle(&f, 49).0 > 0.55, "{:?}", middle(&f, 49));
        assert!((middle(&f, 50).0 + 0.1).abs() < 2e-3);
    }

    #[test]
    fn what_is_lost_inside_the_picture_is_not_sent_out_of_it() {
        // It moves right and is covered for good half way to the edge.
        let frames: Vec<_> = (0..30)
            .map(|k| thing((0.01 * f64::from(k), 0.0), k >= 15))
            .collect();
        let f = follow_points(0, 0, &frames, BOX, TALL, (0, 30)).unwrap();
        assert_eq!((f.end(), f.lost), (15, (None, Some(15))));
        // Cut by the lower edge of the picture all along, it walks sideways and is covered: no way out either.
        let frames: Vec<_> = (0..30)
            .map(|k| thing((0.01 * f64::from(k), 0.23), k >= 15))
            .collect();
        let f = follow_points(0, 0, &frames, [0.45, 0.8, 0.55, 1.0], TALL, (0, 30)).unwrap();
        assert_eq!((f.end(), f.lost), (15, (None, Some(15))));
    }

    /// A board that turns about its own upright middle, nearer on one side and farther on the other, an arm across it and,
    /// later, its right side behind a post: its middle never moves, and no one shift, turn and size fits all of it.
    #[test]
    fn what_turns_away_while_half_covered_does_not_jump() {
        let board = |k: usize| -> Vec<Seen> {
            let (s, c) = (k as f64 * 0.03).sin_cos();
            (0..48)
                .map(|i| {
                    let (x, y) = (
                        f64::from(i % 6) * 0.02 - 0.05,
                        f64::from(i / 6) * 0.02 - 0.07,
                    );
                    let near = 1.0 / (1.0 - 4.0 * x * s);
                    let arm = k >= 5 && (y - 0.02 + x * 0.5).abs() < 0.015;
                    let post = k >= 22 && x > 0.05 - (k as f64 - 22.0) * 0.004;
                    Seen {
                        x: x * c * near + 0.5,
                        y: y * near / TALL + 0.5,
                        seen: !arm && !post,
                    }
                })
                .collect()
        };
        let frames: Vec<_> = (0..36).map(board).collect();
        let f = follow_points(0, 0, &frames, BOX, TALL, (0, 36)).unwrap();
        assert_eq!((f.end(), f.lost), (36, (None, None)));
        for k in 1..36 {
            let (a, b) = (middle(&f, k - 1), middle(&f, k));
            let step = (a.0 - b.0).hypot(a.1 - b.1);
            assert!(step < 0.002, "frame {k}: {step:.4} of the width");
            assert!(b.0.hypot(b.1) < 0.012, "frame {k}: {b:?}");
        }
    }
}
