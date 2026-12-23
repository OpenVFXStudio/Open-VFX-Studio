//! Where a file cuts from one shot to the next: a change of the whole picture far larger than those around it, that
//! stays. Told from small grey pictures, with no model.
use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::path::Path;

use super::Progress;
use super::frames::grey_frames;
use crate::{CancellationToken, MediaError, Result, probe};

/// The longest side pictures are compared at: a thing that moves changes little of it.
const SIDE: f64 = 64.0;
/// Pictures looked at on either side of a change, and how many frames away at the most: a still one stands for long.
const AROUND: usize = 6;
const WITHIN: i64 = 8;
/// The least change of a cut: the mean over the picture, of 255.
const LEAST: f64 = 9.0;
/// A cut changes the picture this many times as much as the pictures beside it change among themselves.
const TIMES: f64 = 3.5;
/// The same picture again (a slower file on the project's grid): no change at all.
const SAME: f64 = 0.25;
/// Pictures this near to each other, as a share of the change, are the same shot: what lay between was a flash, or
/// something that went by.
const LIKE: f64 = 0.3;

type Small = Vec<u8>;

fn apart(a: &Small, b: &Small) -> f64 {
    let sum: u64 = (a.iter().zip(b))
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    sum as f64 / a.len().max(1) as f64
}

/// Hears the pictures in order; those that differ, with their frame.
#[derive(Default)]
struct Finder {
    last: Option<Small>,
    /// Pictures about the change looked at, each with its frame and how far it is from the one before.
    near: VecDeque<(i64, Small, f64)>,
    /// Where in `near` the next change to look at is.
    next: usize,
    cuts: Vec<i64>,
}

impl Finder {
    fn hear(&mut self, frame: i64, picture: Small) {
        let by = self.last.as_ref().map_or(0.0, |l| apart(l, &picture));
        if self.last.is_some() && by < SAME {
            return;
        }
        self.last = Some(picture.clone());
        self.near.push_back((frame, picture, by));
        if self.near.len() > self.next + AROUND {
            self.look();
        }
    }

    /// Whether a new shot starts at `near[next]`; then on to the one after it.
    fn look(&mut self) {
        let k = self.next;
        if k > 0 && self.is_cut(k) {
            self.cuts.push(self.near[k].0);
        }
        self.next += 1;
        if self.next > AROUND + 1 {
            self.near.pop_front();
            self.next -= 1;
        }
    }

    fn is_cut(&self, k: usize) -> bool {
        let by = self.near[k].2;
        if by < LEAST {
            return false;
        }
        // The change beside it: on either side alone, for a still shot may be cut to a wild one. The first picture heard
        // has no change of its own.
        let at = self.near[k].0;
        let pictures = |r: std::ops::Range<usize>| -> Vec<&(i64, Small, f64)> {
            r.filter_map(|i| self.near.get(i))
                .filter(|n| (n.0 - at).abs() <= WITHIN)
                .collect()
        };
        let (before, after) = (
            pictures(k.saturating_sub(AROUND)..k),
            pictures(k + 1..k + 1 + AROUND),
        );
        let mean = |of: &[&(i64, Small, f64)]| {
            let known: Vec<f64> = of.iter().map(|n| n.2).filter(|by| *by > 0.0).collect();
            known.iter().sum::<f64>() / known.len().max(1) as f64
        };
        let most = mean(&before).max(mean(&after));
        if by < TIMES * most {
            return false;
        }
        // It stays: no picture after it is like one before it.
        let like = LEAST.max(LIKE * by);
        (before.iter()).all(|a| after.iter().all(|b| apart(&a.1, &b.1) > like))
    }

    fn done(mut self) -> Vec<i64> {
        while self.next < self.near.len() {
            self.look();
        }
        self.cuts
    }
}

/// The frames of `[from, to)` a new shot starts on (never `from` itself), at `fps` on the file's grid.
pub async fn cuts_in(
    src: &Path,
    (from, to): (i64, i64),
    fps: f64,
    cancel: &CancellationToken,
    progress: Option<Progress>,
) -> Result<Vec<i64>> {
    let info = probe(src).await?;
    let (Some(w), Some(h)) = (info.width, info.height) else {
        return Err(MediaError::Invalid(format!(
            "{} has no picture",
            src.display()
        )));
    };
    let (w, h) = if info.turned { (h, w) } else { (w, h) };
    let k = SIDE / f64::from(w.max(h).max(1));
    let side = |n: u32| ((f64::from(n) * k).round() as u32).max(1);
    let n = to - from;
    let each = move |f: &mut Finder, frame: i64, picture: Vec<u8>| {
        f.hear(frame, picture);
        if let Some(p) = &progress {
            p((frame - from + 1) as f64 / n as f64);
        }
        ControlFlow::Continue(())
    };
    let size = (side(w), side(h));
    let (f, _) = grey_frames(src, (from, n), fps, size, cancel, Finder::default(), each).await?;
    Ok(f.done())
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: i64 = 64;
    const H: i64 = 36;

    /// A made place: soft patches, other ones for each `seed`, seen from (`x`, `y`) and `near` times as large.
    fn place(seed: i64, x: f64, y: f64, near: f64) -> Small {
        let s = seed as f64;
        (0..W * H)
            .map(|i| {
                let (u, v) = (
                    ((i % W) as f64 - 32.0) / near + x,
                    ((i / W) as f64 - 18.0) / near + y,
                );
                let a =
                    (u * (0.11 + 0.013 * s) + s).sin() * (v * (0.17 - 0.007 * s) + 2.0 * s).cos();
                let b = ((u + v) * 0.05 * (1.0 + s % 3.0) + 3.0 * s).sin();
                (128.0 + 70.0 * a + 45.0 * b).clamp(0.0, 255.0) as u8
            })
            .collect()
    }
    fn cuts(of: impl IntoIterator<Item = Small>) -> Vec<i64> {
        let mut f = Finder::default();
        for (i, p) in of.into_iter().enumerate() {
            f.hear(i as i64, p);
        }
        f.done()
    }
    fn mix(a: &Small, b: &Small, t: f64) -> Small {
        (a.iter().zip(b))
            .map(|(a, b)| (f64::from(*a) * (1.0 - t) + f64::from(*b) * t) as u8)
            .collect()
    }

    #[test]
    fn a_cut_is_found_to_the_frame() {
        let shot = |s: i64, n: i64| (0..n).map(move |i| place(s, i as f64 * 0.3, 0.0, 1.0));
        assert_eq!(
            cuts(shot(1, 20).chain(shot(2, 31)).chain(shot(5, 20))),
            [20, 51]
        );
        // Short shots, and a cut right at the start and the end.
        assert_eq!(
            cuts(
                shot(1, 1)
                    .chain(shot(2, 8))
                    .chain(shot(3, 8))
                    .chain(shot(4, 1))
            ),
            [1, 9, 17]
        );
        // Still pictures one after another.
        let still = |s: i64, n: usize| std::iter::repeat_n(place(s, 0.0, 0.0, 1.0), n);
        assert_eq!(
            cuts(still(1, 10).chain(still(2, 10)).chain(still(3, 10))),
            [10, 20]
        );
    }

    #[test]
    fn a_slower_file_repeats_its_pictures() {
        let slow = |s: i64, n: i64| (0..n).map(move |i| place(s, (i / 5) as f64 * 1.5, 0.0, 1.0));
        assert_eq!(cuts(slow(1, 60)), [0i64; 0]);
        assert_eq!(cuts(slow(1, 60).chain(slow(4, 60))), [60]);
    }

    #[test]
    fn a_flash_and_something_that_goes_by_are_none() {
        let white = vec![250u8; (W * H) as usize];
        let shot = |i: i64| place(1, i as f64 * 0.3, 0.0, 1.0);
        for long in 1..=4 {
            let p = (0..60).map(|i| {
                if (20..20 + long).contains(&i) {
                    white.clone()
                } else {
                    shot(i)
                }
            });
            assert_eq!(cuts(p), [0i64; 0], "{long}");
        }
        let fading = (0..60).map(|i| {
            mix(
                &shot(i),
                &white,
                if i < 20 {
                    0.0
                } else {
                    0.75f64.powi(i as i32 - 20)
                },
            )
        });
        assert_eq!(cuts(fading), [0i64; 0]);
    }

    #[test]
    fn a_fast_pan_a_zoom_and_a_dissolve_are_none() {
        let pan = |i: i64| {
            let t = ((i - 20) as f64 / 12.0).clamp(0.0, 1.0);
            place(1, 160.0 * t * t * (3.0 - 2.0 * t), 0.0, 1.0)
        };
        assert_eq!(cuts((0..60).map(pan)), [0i64; 0]);
        assert_eq!(
            cuts((0..60).map(|i| place(1, 0.0, 0.0, 1.0 + i as f64 / 20.0))),
            [0i64; 0]
        );
        for over in [8, 15, 30] {
            let (a, b) = (place(1, 0.0, 0.0, 1.0), place(2, 0.0, 0.0, 1.0));
            let p = (0..80).map(|i| mix(&a, &b, ((i - 20) as f64 / over as f64).clamp(0.0, 1.0)));
            assert_eq!(cuts(p), [0i64; 0], "{over}");
        }
    }

    #[test]
    fn a_still_shot_cut_to_a_wild_one_is_one() {
        let still = (0..30).map(|_| place(1, 0.0, 0.0, 1.0));
        let wild = (0..30).map(|i| place(2, (i as f64 * 0.9).sin() * 3.0, 0.0, 1.0));
        assert_eq!(cuts(still.chain(wild)), [30]);
    }
}
