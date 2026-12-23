//! Which moments of a video stand for it.

/// A picture as it is judged: RGB pixels, `wide` in a row.
pub(super) struct Shot {
    /// The frame it is, on the timeline.
    pub at: i64,
    pub wide: usize,
    pub px: Vec<[u8; 3]>,
}

/// How a picture looks, each 0..1.
#[derive(Debug, Clone, Copy)]
struct Look {
    light: f64,
    contrast: f64,
    detail: f64,
    /// 0: smeared by movement or out of focus.
    sharp: f64,
}

fn look(s: &Shot) -> Look {
    let grey: Vec<f64> = (s.px.iter())
        .map(|&[r, g, b]| {
            (0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)) / 255.0
        })
        .collect();
    let n = grey.len().max(1) as f64;
    let light = grey.iter().sum::<f64>() / n;
    let contrast = (grey.iter().map(|v| (v - light).powi(2)).sum::<f64>() / n).sqrt();
    let steps = |apart: usize| {
        let of_a_row = grey.chunks(s.wide.max(1)).flat_map(|row| {
            let ahead = row.iter().skip(apart);
            row.iter().zip(ahead).map(|(a, b)| (a - b).abs())
        });
        let (sum, pairs) = of_a_row.fold((0.0, 0.0f64), |(s, k), d| (s + d, k + 1.0));
        sum / pairs.max(1.0)
    };
    let detail = steps(1);
    // An edge is there at once; a smeared one takes several pixels, so four of them differ about four times as much as one.
    // Real pictures at this size: 0.38 to 0.47, an explosion in full movement 0.32.
    let sharp = ((detail / steps(4).max(1e-9) - 0.25) / 0.15).clamp(0.0, 1.0);
    Look {
        light,
        contrast,
        detail,
        sharp,
    }
}

impl Look {
    /// One tone all over, or so dark that nothing is seen: black, a fade, a plain ground.
    fn empty(self) -> bool {
        self.contrast < 0.015 || (self.light < 0.03 && self.contrast < 0.04)
    }

    /// How good a picture it is, 0..1.
    fn worth(self) -> f64 {
        if self.empty() {
            return 0.0;
        }
        let light = (1.0 - (self.light - 0.45).abs() / 0.45).clamp(0.0, 1.0);
        let contrast = (self.contrast / 0.22).min(1.0);
        let detail = (self.detail / 0.04).min(1.0);
        (0.4 * light + 0.35 * contrast + 0.25 * detail) * (0.6 + 0.4 * self.sharp)
    }
}

/// The frames of a video `len` frames long to choose from, in order: the middles of [`PARTS`] equal parts, and the frame
/// the person was at.
pub(super) fn places(len: i64, playhead: Option<i64>) -> Vec<i64> {
    let mut at: Vec<i64> = (0..PARTS)
        .map(|i| len * (2 * i + 1) / (2 * PARTS))
        .collect();
    at.extend(playhead.filter(|p| (0..len).contains(p)));
    at.sort_unstable();
    at.dedup();
    at
}

const PARTS: i64 = 6;

/// How much worse than the best the frame the person was at may be and still be the cover.
const PLAYHEAD: f64 = 0.55;

/// How near to the best a moment is when it is a good one.
const GOOD: f64 = 0.6;

/// The cover and three moments beside it, in the video's order, as places in `shots` (which are in order). None when no
/// shot shows anything.
pub(super) fn choose(shots: &[Shot], playhead: Option<i64>) -> Option<(usize, [usize; 3])> {
    let worth: Vec<f64> = shots.iter().map(|s| look(s).worth()).collect();
    let best_of = |of: &mut dyn Iterator<Item = usize>| {
        // The first of equals.
        of.fold(None, |best: Option<usize>, i| match best {
            Some(b) if worth[b] >= worth[i] => Some(b),
            _ => Some(i),
        })
    };
    let best = best_of(&mut (0..shots.len())).filter(|&b| worth[b] > 0.0)?;
    let there = (0..shots.len()).find(|&i| Some(shots[i].at) == playhead);
    let cover =
        (there.filter(|&i| worth[i] > 0.0 && worth[i] >= PLAYHEAD * worth[best])).unwrap_or(best);
    let mut others: Vec<usize> = (0..shots.len())
        .filter(|&i| i != cover && worth[i] > 0.0)
        .collect();
    // The poor ones only where there are no three good ones; then back in the video's order.
    others.sort_by(|&a, &b| worth[b].total_cmp(&worth[a]));
    let good = (others.iter()).filter(|&&i| worth[i] >= GOOD * worth[best]);
    others.truncate(good.count().max(3));
    others.sort_unstable();
    let n = others.len();
    // The best of each third of what is left; with too few of them one stands twice.
    let moments = [0, 1, 2].map(|k| {
        let third = others.get(k * n / 3..((k + 1) * n / 3).max(k * n / 3 + 1).min(n));
        best_of(&mut third.unwrap_or_default().iter().copied()).unwrap_or(cover)
    });
    Some((cover, moments))
}

/// Where a loop of `want` frames begins that shows frame `at` of a video `len` long, and its length: at the frame itself
/// where there is room after it.
pub(super) fn stretch(at: i64, len: i64, want: i64) -> (i64, i64) {
    let n = want.min(len);
    (at.min(len - n).max(0), n)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of `light`, with stripes `apart` from it.
    fn shot(at: i64, light: u8, apart: u8) -> Shot {
        let px = (0..64 * 36)
            .map(|i| [if i / 4 % 2 == 0 { light } else { light + apart }; 3])
            .collect();
        Shot { at, wide: 64, px }
    }

    /// Smeared by movement: as light and as strong as the sharp one, or a little stronger, and yet not the cover.
    #[test]
    fn a_blurred_picture_is_not_the_cover_when_a_sharp_one_is_there() {
        let blurred: Vec<[u8; 3]> = (0..64 * 36)
            .map(|i| {
                [(110.0 + 90.0 * (f64::from(i % 64) / 64.0 * std::f64::consts::TAU).sin()) as u8; 3]
            })
            .collect();
        let sharp: Vec<[u8; 3]> = (0..64 * 36)
            .map(|i| [if (i / 2) % 2 == 0 { 90 } else { 150 }; 3])
            .collect();
        let of = |at, px| Shot { at, wide: 64, px };
        let (b, s) = (of(0, blurred), of(10, sharp));
        assert!(look(&b).sharp < 0.2 && look(&s).sharp > 0.9);
        assert_eq!(choose(&[b, s], None).unwrap().0, 1);
    }

    #[test]
    fn the_cover_is_the_frame_the_person_was_at_unless_it_shows_nothing() {
        let shots = [
            shot(0, 0, 0),
            shot(10, 70, 60),
            shot(20, 60, 120),
            shot(30, 255, 0),
        ];
        assert_eq!(choose(&shots, None).unwrap().0, 2);
        assert_eq!(choose(&shots, Some(10)).unwrap().0, 1);
        // Black, and one plain tone.
        assert_eq!(choose(&shots, Some(0)).unwrap().0, 2);
        assert_eq!(choose(&shots, Some(30)).unwrap().0, 2);
    }

    #[test]
    fn nothing_but_black_has_no_picture() {
        assert_eq!(choose(&[shot(0, 0, 0), shot(9, 0, 3)], Some(0)), None);
        assert_eq!(choose(&[], None), None);
    }

    #[test]
    fn the_moments_are_in_the_videos_order_and_never_empty_ones() {
        let mut shots: Vec<Shot> = (0..7).map(|i| shot(i * 10, 60, 100)).collect();
        shots[1] = shot(10, 0, 0);
        let (cover, m) = choose(&shots, Some(30)).unwrap();
        assert_eq!(cover, 3);
        assert!(m[0] < m[1] && m[1] < m[2], "{m:?}");
        assert!(!m.contains(&1) && !m.contains(&3), "{m:?}");
        // One picture only: it stands for all.
        assert_eq!(choose(&shots[..1], None), Some((0, [0, 0, 0])));
        assert_eq!(choose(&shots[2..4], None), Some((0, [1, 1, 1])));
    }

    #[test]
    fn a_dim_moment_stands_only_where_there_are_no_three_better_ones() {
        // Black with a small light box, as before a title: not empty, and nothing to look at.
        let mut dim = shot(0, 0, 0);
        for p in &mut dim.px[..200] {
            *p = [255; 3];
        }
        let mut shots = vec![dim];
        shots.extend((1..6).map(|i| shot(i * 10, 60, 100)));
        let (cover, m) = choose(&shots, None).unwrap();
        assert_eq!(cover, 1);
        assert!(!m.contains(&0), "{m:?}");
        assert!(m[0] < m[1] && m[1] < m[2], "{m:?}");
        // Rather it than the same picture twice.
        assert_eq!(choose(&shots[..4], None), Some((1, [0, 2, 3])));
    }

    #[test]
    fn places_are_inside_the_video_once_each() {
        assert_eq!(places(1, Some(0)), [0]);
        assert_eq!(places(0, None), [0]);
        let p = places(600, Some(123));
        assert!(p.contains(&123) && p.len() == 7 && p.iter().all(|a| (0..600).contains(a)));
        assert_eq!(places(600, Some(600)).len(), 6);
    }

    #[test]
    fn a_loop_begins_at_the_cover_where_there_is_room() {
        assert_eq!(stretch(100, 600, 120), (100, 120));
        assert_eq!(stretch(550, 600, 120), (480, 120));
        assert_eq!(stretch(40, 60, 120), (0, 60));
    }
}
