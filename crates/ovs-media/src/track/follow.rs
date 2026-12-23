//! Following one thing in a picture: an area by its own texture (no model), or points a tracking model gave back. Both
//! end in one path: where the thing went from the frame it was pointed at to every frame before and after.
use std::ops::ControlFlow;
use std::path::Path;

use super::fit::{Pair, fit_points, off};
use super::frames::{grey_frames, small_size};
use super::{Grey, Motion, Progress};
use crate::grid::last_frame;
use crate::{CancellationToken, MediaError, Result, probe};

/// Where the thing is on a frame: its motion from the frame it was pointed at (as [`Motion`]: about the picture's
/// middle, in shares of its width) and how sure that is, 0 on a frame it was hidden on (then between its neighbours).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Step {
    pub motion: Motion,
    pub sure: f64,
}

/// A thing's way through a file's frames `first..first + steps.len()`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Followed {
    /// The frame it was pointed at.
    pub at: i64,
    pub first: i64,
    pub steps: Vec<Step>,
    /// The frames where it was lost inside the picture, going back and going on: it was asked for there and is not in `steps`.
    pub lost: (Option<i64>, Option<i64>),
}

impl Followed {
    pub fn end(&self) -> i64 {
        self.first + self.steps.len() as i64
    }

    pub fn step(&self, frame: i64) -> Option<Step> {
        let k = usize::try_from(frame - self.first).ok()?;
        self.steps.get(k).copied()
    }

    /// From what was found going back from `at` (nearest first) and going on from it; `None` where it was not seen. What
    /// ends unseen is cut off, or goes on out of the picture when it was leaving it ([`Shown::leaving`]); what is unseen
    /// in between is filled in.
    pub(super) fn of(
        at: i64,
        back: Vec<Option<Step>>,
        on: Vec<Option<Step>>,
        shown: &Shown,
        asked: (i64, i64),
    ) -> Followed {
        let seen = |v: Vec<Option<Step>>| {
            let mut v = v;
            while v.last().is_some_and(Option::is_none) {
                v.pop();
            }
            v
        };
        let (back, on) = (seen(back), seen(on));
        let before = back.len() as i64;
        let start = Step {
            motion: Motion::STILL,
            sure: 1.0,
        };
        let raw: Vec<Option<Step>> = (back.into_iter().rev())
            .chain([Some(start)])
            .chain(on)
            .collect();
        let mut steps = bridged(&raw, shown);
        let mut first = at - before;
        let mut end = first + steps.len() as i64;
        let gone = |run: &[Option<Step>], frames: i64| {
            let frames = usize::try_from(frames).ok().filter(|n| *n > 0)?;
            let on = shown.onward(&shown.leaving(run)?, frames);
            Some(on.into_iter().map(unseen))
        };
        let (forth, mut back) = (raw.clone(), raw);
        if let Some(more) = gone(&forth, asked.1 - end) {
            steps.extend(more);
            end = asked.1;
        }
        back.reverse();
        if let Some(more) = gone(&back, first - asked.0) {
            let more: Vec<Step> = more.collect();
            steps.splice(0..0, more.into_iter().rev());
            first = asked.0;
        }
        Followed {
            at,
            first,
            steps,
            lost: (
                (first > asked.0).then_some(first - 1),
                (end < asked.1).then_some(end),
            ),
        }
    }
}

/// The picture and the thing's box in it on the frame it was pointed at; lengths as [`Motion`]'s.
pub(super) struct Shown {
    /// Left, top, right, bottom.
    area: [f64; 4],
    /// Half the picture's height over its width.
    half: f64,
}

/// The last movement: from where, and how far a frame.
struct Going {
    last: Motion,
    by: (f64, f64),
}

/// The last movement is taken over so many frames.
const LAST: usize = 8;
/// It leaves the picture when its box is over an edge within so many frames,
const SOON: f64 = 3.0;
/// and wholly beyond that edge within so many: what stands cut by an edge and only sways does not leave by it.
const GONE: f64 = 120.0;
/// So far beyond the edge (in widths of the picture) it stops: whatever was put beside it is outside then too.
const FAR: f64 = 1.0;

fn unseen(motion: Motion) -> Step {
    Step { motion, sure: 0.0 }
}

impl Shown {
    /// `area` in 0..1 of the picture, `tall` its height over its width.
    pub(super) fn new([l, t, r, b]: [f64; 4], tall: f64) -> Shown {
        Shown {
            area: [l - 0.5, (t - 0.5) * tall, r - 0.5, (b - 0.5) * tall],
            half: tall / 2.0,
        }
    }

    fn middle(&self, m: &Motion) -> (f64, f64) {
        let [l, t, r, b] = self.area;
        m.apply(((l + r) / 2.0, (t + b) / 2.0))
    }

    /// For the left, upper, right and lower edge: how far the box's nearer and its farther side are beyond it.
    fn beyond(&self, m: &Motion) -> [(f64, f64); 4] {
        let [l, t, r, b] = self.area;
        let corners = [(l, t), (r, t), (l, b), (r, b)].map(|p| m.apply(p));
        let (mut lo, mut hi) = (corners[0], corners[0]);
        for (x, y) in corners {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
        let h = self.half;
        [
            (-0.5 - lo.0, -0.5 - hi.0),
            (-h - lo.1, -h - hi.1),
            (hi.0 - 0.5, lo.0 - 0.5),
            (hi.1 - h, lo.1 - h),
        ]
    }

    /// How far the whole box is outside the picture; nothing or less: some of it is inside.
    fn outside(&self, m: &Motion) -> f64 {
        self.beyond(m).iter().fold(f64::MIN, |o, e| o.max(e.1))
    }

    /// The last movement of a run that ends seen, when it takes the thing out of the picture.
    fn leaving(&self, run: &[Option<Step>]) -> Option<Going> {
        let seen: Vec<Motion> = (run.iter().rev())
            .map_while(|s| s.map(|s| s.motion))
            .take(LAST + 1)
            .collect();
        let (last, from) = (*seen.first()?, seen.last()?);
        let frames = seen.len() as f64 - 1.0;
        if frames < 1.0 {
            return None;
        }
        let (a, b) = (self.middle(from), self.middle(&last));
        let by = ((b.0 - a.0) / frames, (b.1 - a.1) / frames);
        let out = [-by.0, -by.1, by.0, by.1];
        (self.beyond(&last).iter().zip(out))
            .any(|((near, far), v)| v > 0.0 && near + v * SOON > 0.0 && far + v * GONE > 0.0)
            .then_some(Going { last, by })
    }

    /// Where it is on the next `frames` frames when it goes on like that.
    fn onward(&self, going: &Going, frames: usize) -> Vec<Motion> {
        let step = Motion {
            x: going.by.0,
            y: going.by.1,
            ..Motion::STILL
        };
        let mut m = going.last;
        (0..frames)
            .map(|_| {
                if self.outside(&m) < FAR {
                    m = m.then(&step);
                }
                m
            })
            .collect()
    }

    /// Its way through a gap of `frames` frames that it spent outside the picture: out as it left before the gap, and in as it
    /// came after it. `None` when it was not outside.
    fn away(
        &self,
        before: &[Option<Step>],
        after: &[Option<Step>],
        frames: usize,
    ) -> Option<Vec<Motion>> {
        let out = self.onward(&self.leaving(before)?, frames);
        let back: Vec<Option<Step>> = after.iter().rev().copied().collect();
        let Some(came) = self.leaving(&back) else {
            // Found again inside only: outside until then.
            return (self.outside(out.last()?) > 0.0).then_some(out);
        };
        let mut way = self.onward(&came, frames);
        way.reverse();
        let turn = (0..frames).find(|&k| self.outside(&way[k]) <= self.outside(&out[k]))?;
        if self.outside(&way[turn]) <= 0.0 || self.outside(&out[turn]) <= 0.0 {
            return None;
        }
        way[..turn].copy_from_slice(&out[..turn]);
        Some(way)
    }
}

/// Every gap filled: outside the picture when it left it, else in a straight line from its neighbours; the ends are seen.
fn bridged(raw: &[Option<Step>], shown: &Shown) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::with_capacity(raw.len());
    let mut k = 0;
    while k < raw.len() {
        if let Some(s) = raw[k] {
            out.push(s);
            k += 1;
            continue;
        }
        let next = (k..raw.len()).find(|&j| raw[j].is_some());
        let (Some(a), Some(j)) = (out.last().copied(), next) else {
            break;
        };
        if let Some(way) = shown.away(&raw[..k], &raw[j..], j - k) {
            out.extend(way.into_iter().map(unseen));
            k = j;
            continue;
        }
        let b = raw[j].map_or(a.motion, |s| s.motion);
        let gap = (j - k + 1) as f64;
        for i in k..j {
            let t = (i - k + 1) as f64 / gap;
            let mix = |p: f64, q: f64| p + (q - p) * t;
            out.push(unseen(Motion {
                x: mix(a.motion.x, b.x),
                y: mix(a.motion.y, b.y),
                turn: mix(a.motion.turn, b.turn),
                size: mix(a.motion.size.ln(), b.size.ln()).exp(),
            }));
        }
        k = j;
    }
    out
}

/// Points agree when they are this near, in measured pixels.
const NEAR: f64 = 0.8;
/// Fewer agreeing places than this, or than this share of them, is not the thing any more.
pub(super) const FEWEST: usize = 4;
const SHARE: f64 = 0.3;
/// A place that went another way on so many frames running counts no more until it goes along again: it lies on the
/// thing's edge and shows what is behind it, or something stands before it.
const STRAYED: u8 = 5;
/// Where it may come out again is tried with so many places first, and with all of them where these agree.
const FIRST_LOOK: usize = 16;
/// Seconds it may be hidden and still be waited for.
const HIDDEN_SEC: f64 = 0.4;
/// Grown or turned this much against the picture it is compared with, the comparison starts anew from a later one.
const GROWN: f64 = 0.08;
const TURNED: f64 = 0.09;
/// The least side of an area, in measured pixels.
const LEAST: f64 = 18.0;

/// The measured picture's size and shares of its width.
#[derive(Clone, Copy)]
struct Scale {
    w: f64,
    h: f64,
    tall: f64,
}

impl Scale {
    fn share(&self, (x, y): (f32, f32)) -> (f64, f64) {
        (
            (f64::from(x) + 0.5) / self.w - 0.5,
            ((f64::from(y) + 0.5) / self.h - 0.5) * self.tall,
        )
    }
    fn pixel(&self, (x, y): (f64, f64)) -> (f32, f32) {
        (
            ((x + 0.5) * self.w - 0.5) as f32,
            ((y / self.tall + 0.5) * self.h - 0.5) as f32,
        )
    }
}

fn places(g: &Grey, [x0, y0, x1, y1]: [f64; 4]) -> Vec<(f32, f32)> {
    let cells = |side: f64| ((side / 10.0) as usize).clamp(2, 9);
    let (cols, rows) = (cells(x1 - x0), cells(y1 - y0));
    g.places([x0 as f32, y0 as f32, x1 as f32, y1 as f32], cols, rows)
}

/// The picture the thing is looked for with, and where it was last.
struct Following {
    scale: Scale,
    /// The area pointed at, in measured pixels.
    area: [f64; 4],
    model: Grey,
    places: Vec<(f32, f32)>,
    /// Frames running each place went another way.
    strayed: Vec<u8>,
    /// From the frame pointed at to the one `model` is of.
    base: Motion,
    last: Motion,
    speed: Motion,
    /// How far the area's middle goes from a frame to the next, over the last few.
    going: (f64, f64),
    hidden: usize,
    may_hide: usize,
}

impl Following {
    /// `None` when the area has too little to hold on to.
    fn new(scale: Scale, area: [f64; 4], model: Grey, may_hide: usize) -> Option<Following> {
        let places = places(&model, area);
        (places.len() >= FEWEST).then_some(Following {
            scale,
            area,
            model,
            strayed: vec![0; places.len()],
            places,
            base: Motion::STILL,
            last: Motion::STILL,
            speed: Motion::STILL,
            going: (0.0, 0.0),
            hidden: 0,
            may_hide,
        })
    }

    /// Where the thing is on `now` when it is near `guess`, and which places went along.
    fn look(&self, now: &Grey, guess: &Motion) -> Option<(Step, Vec<bool>)> {
        self.look_with(now, guess, 1)
    }

    /// With every `nth` place.
    fn look_with(&self, now: &Grey, guess: &Motion, nth: usize) -> Option<(Step, Vec<bool>)> {
        let from = self.base.inverse().then(guess);
        let s = &self.scale;
        let went: Vec<Option<Pair>> = (self.places.iter().step_by(nth))
            .map(|&p| {
                let near = s.pixel(from.apply(s.share(p)));
                let (q, _) = self.model.follow(now, p, near)?;
                Some((s.share(p), s.share(q)))
            })
            .collect();
        let counts = || (self.strayed.iter().step_by(nth)).map(|n| *n < STRAYED);
        let pairs: Vec<Pair> = (went.iter().zip(counts()))
            .filter_map(|(w, c)| w.filter(|_| c))
            .collect();
        let near = NEAR / s.w;
        let f = fit_points(&pairs, near)?;
        let sure = f.agree as f64 / counts().filter(|c| *c).count() as f64;
        let motion = self.base.then(&f.motion);
        // A jump in size between two frames is a wrong match.
        let grown = (motion.size / guess.size).ln().abs();
        let along = (went.iter())
            .map(|w| w.is_some_and(|w| off(&f.motion, &w) <= near))
            .collect();
        (f.agree >= FEWEST && sure >= SHARE && grown < 0.25)
            .then_some((Step { motion, sure }, along))
    }

    /// Looks near each of the ways it may have gone on while it was hidden.
    fn look_again(&self, now: &Grey) -> Option<(Step, Vec<bool>)> {
        let nth = (self.places.len() / FIRST_LOOK).max(1);
        self.coming_out().find_map(|m| {
            let first = self.look_with(now, &m, nth)?;
            if nth == 1 {
                return Some(first);
            }
            self.look(now, &first.0.motion)
        })
    }

    /// The area on a frame where the thing went by `m`: the box around it, inside the picture.
    fn area_at(&self, m: &Motion) -> Option<[f64; 4]> {
        let [x0, y0, x1, y1] = self.area;
        let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
            let (x, y) = self
                .scale
                .pixel(m.apply(self.scale.share((x as f32, y as f32))));
            let (x, y) = (f64::from(x), f64::from(y));
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
        let b = [
            b[0].max(0.0),
            b[1].max(0.0),
            b[2].min(self.scale.w),
            b[3].min(self.scale.h),
        ];
        (b[2] - b[0] >= LEAST / 2.0 && b[3] - b[1] >= LEAST / 2.0).then_some(b)
    }

    fn middle(&self, m: &Motion) -> (f64, f64) {
        let [x0, y0, x1, y1] = self.area;
        let mid = (((x0 + x1) / 2.0) as f32, ((y0 + y1) / 2.0) as f32);
        m.apply(self.scale.share(mid))
    }

    /// Where it may be when it comes out again: as far on as it was going, half as far, where it was last seen, and
    /// a little around each.
    fn coming_out(&self) -> impl Iterator<Item = Motion> + use<> {
        let (last, going) = (self.last, self.going);
        let (frames, w) = ((self.hidden + 1) as f64, self.scale.w);
        let around = [0.0, 7.0, 14.0].into_iter().flat_map(|far: f64| {
            let ways = if far == 0.0 { 1 } else { 8 };
            (0..ways).map(move |k| {
                let (y, x) = (f64::from(k) * std::f64::consts::FRAC_PI_4).sin_cos();
                (x * far, y * far)
            })
        });
        around.flat_map(move |(x, y)| {
            [1.0, 0.5, 0.0].map(|on| {
                last.then(&Motion {
                    x: going.0 * frames * on + x / w,
                    y: going.1 * frames * on + y / w,
                    ..Motion::STILL
                })
            })
        })
    }

    /// The next frame. `Break` when the thing is lost; `None` on a frame it is hidden on.
    fn next(&mut self, now: Grey) -> ControlFlow<(), Option<Step>> {
        let found = if self.hidden == 0 {
            self.look(&now, &self.last.then(&self.speed))
                .or_else(|| self.look(&now, &self.last))
        } else {
            self.look_again(&now)
        };
        let found = found.filter(|(s, _)| self.area_at(&s.motion).is_some());
        let Some((step, along)) = found else {
            self.hidden += 1;
            return if self.hidden > self.may_hide {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(None)
            };
        };
        for (n, along) in self.strayed.iter_mut().zip(along) {
            *n = if along { 0 } else { n.saturating_add(1) };
        }
        let frames = (self.hidden + 1) as f64;
        let (a, b) = (self.middle(&self.last), self.middle(&step.motion));
        let now_going = ((b.0 - a.0) / frames, (b.1 - a.1) / frames);
        let mix = |old: f64, new: f64| old + (new - old) * 0.5;
        self.going = if self.speed == Motion::STILL {
            now_going
        } else {
            (
                mix(self.going.0, now_going.0),
                mix(self.going.1, now_going.1),
            )
        };
        self.speed = if self.hidden == 0 {
            self.last.inverse().then(&step.motion)
        } else {
            Motion {
                x: now_going.0,
                y: now_going.1,
                ..Motion::STILL
            }
        };
        self.hidden = 0;
        self.last = step.motion;
        let since = self.base.inverse().then(&step.motion);
        if step.sure >= 0.5 && (since.size.ln().abs() > GROWN || since.turn.abs() > TURNED) {
            let area = self.area_at(&step.motion);
            let anew = area.map(|a| places(&now, a)).unwrap_or_default();
            if anew.len() >= FEWEST {
                self.model = now;
                self.strayed = vec![0; anew.len()];
                self.places = anew;
                self.base = step.motion;
            }
        }
        ControlFlow::Continue(Some(step))
    }
}

/// What [`follow_area`] is asked for.
pub struct FollowReq<'a> {
    pub src: &'a Path,
    /// The area on frame `at`, 0..1 of the picture: left, top, right, bottom.
    pub area: [f64; 4],
    pub at: i64,
    /// Frames `[from, to)` of the file at `fps`, `at` among them.
    pub range: (i64, i64),
    pub fps: f64,
    pub cancel: &'a CancellationToken,
    pub progress: Option<Progress>,
}

/// Frames read at once going back (a file is read forwards).
const BACK: i64 = 120;

/// Follows an area of frame `at` both ways. `None` when it has nothing to hold on to (a flat wall, one straight edge).
pub async fn follow_area(req: FollowReq<'_>) -> Result<Option<Followed>> {
    let info = probe(req.src).await?;
    let Some((w, h)) = info.shown() else {
        return Err(MediaError::Invalid(format!(
            "{} has no picture",
            req.src.display()
        )));
    };
    let small = small_size(w, h);
    let scale = Scale {
        w: f64::from(small.0),
        h: f64::from(small.1),
        tall: f64::from(h) / f64::from(w),
    };
    let side = |lo: f64, hi: f64, size: f64| {
        let (mid, half) = (
            (lo + hi) / 2.0 * size,
            ((hi - lo) / 2.0 * size).max(LEAST / 2.0),
        );
        ((mid - half).max(0.0), (mid + half).min(size))
    };
    let (x0, x1) = side(req.area[0], req.area[2], scale.w);
    let (y0, y1) = side(req.area[1], req.area[3], scale.h);
    let area = [x0, y0, x1, y1];
    // After the last picture (the file's sound goes on) that one stands still, and what is followed with it.
    let pictures = (info.pictures_end).map_or(i64::MAX, |end| last_frame(end, req.fps) + 1);
    let at = req.at.min(pictures - 1);
    let (from, asked) = (req.range.0.max(0).min(at), req.range.1.max(req.at + 1));
    let to = asked.min(pictures);
    let total = (to - from).max(1) as f64;
    let may_hide = (HIDDEN_SEC * req.fps).round() as usize;
    let grey = move |b: &[u8]| Grey::new(small.0 as usize, small.1 as usize, b);
    let told = |done: i64| {
        if let Some(p) = &req.progress {
            p(done as f64 / total);
        }
    };

    // The frame itself and those after it.
    struct Ahead {
        start: Option<Vec<u8>>,
        following: Option<Following>,
        found: Vec<Option<Step>>,
    }
    let state = Ahead {
        start: None,
        following: None,
        found: vec![],
    };
    let progress = req.progress.clone();
    let each = move |s: &mut Ahead, k: i64, bytes: Vec<u8>| {
        if k == at {
            s.following = Following::new(scale, area, grey(&bytes), may_hide);
            s.start = Some(bytes);
            return if s.following.is_some() {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            };
        }
        let Some(f) = &mut s.following else {
            return ControlFlow::Break(());
        };
        let step = match f.next(grey(&bytes)) {
            ControlFlow::Continue(step) => step,
            ControlFlow::Break(()) => return ControlFlow::Break(()),
        };
        s.found.push(step);
        if let Some(p) = &progress {
            p((k - at) as f64 / total);
        }
        ControlFlow::Continue(())
    };
    let n = to - at;
    let (s, _) = grey_frames(req.src, (at, n), req.fps, small, req.cancel, state, each).await?;
    let Some(start) = s.start else {
        return Err(MediaError::Invalid(format!(
            "{} has no frame {at}",
            req.src.display()
        )));
    };
    if s.following.is_none() {
        return Ok(None);
    }
    let on = s.found;

    // Those before it, a stretch at a time, each from its end.
    let mut following = Following::new(scale, area, grey(&start), may_hide);
    let mut back: Vec<Option<Step>> = vec![];
    let mut end = at;
    while end > from {
        let Some(mut f) = following.take() else { break };
        let a = (end - BACK).max(from);
        let keep = |all: &mut Vec<Vec<u8>>, _, b| {
            all.push(b);
            ControlFlow::Continue(())
        };
        let (frames, got) = grey_frames(
            req.src,
            (a, end - a),
            req.fps,
            small,
            req.cancel,
            vec![],
            keep,
        )
        .await?;
        if got < end - a {
            break;
        }
        let work = move || {
            let mut found = vec![];
            for b in frames.iter().rev() {
                match f.next(grey(b)) {
                    ControlFlow::Continue(step) => found.push(step),
                    ControlFlow::Break(()) => return (found, None),
                }
            }
            (found, Some(f))
        };
        let (found, go) = tokio::task::spawn_blocking(work)
            .await
            .map_err(|e| MediaError::Io(std::io::Error::other(e)))?;
        back.extend(found);
        following = go;
        end = a;
        told(to - end);
    }
    let shown = Shown::new(
        [x0 / scale.w, y0 / scale.h, x1 / scale.w, y1 / scale.h],
        scale.tall,
    );
    let mut path = Followed::of(at, back, on, &shown, (from, to));
    if path.end() == to
        && let Some(last) = path.steps.last().copied()
    {
        let more = (asked - to) as usize;
        path.steps.extend(std::iter::repeat_n(last, more));
    }
    Ok(Some(path))
}
