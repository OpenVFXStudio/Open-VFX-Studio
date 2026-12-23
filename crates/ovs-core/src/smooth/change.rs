//! What happens between two neighbouring pictures of a file: nothing, something that moves, or another shot. Only of what
//! moves is a picture in between made.

/// A picture is compared in this many fields across and down.
const GRID: (usize, usize) = (32, 18);
/// The side of the squares in which two pictures must be alike to be the same one.
const SQUARE: usize = 16;
/// How far (of 255) such a square may be off.
const SAME: f32 = 0.6;
/// A cut changes the picture this much, and this many times as much as what goes on around it.
const CUT: f32 = 10.0;
const SPIKE: f32 = 3.0;
/// With nothing around it to compare with: a change this great, of this much of the colours.
const CUT_ALONE: f32 = 25.0;
const COLOURS_ALONE: f32 = 0.5;

/// What is kept of a picture to tell a cut by.
pub(super) struct Look {
    fields: Vec<[f32; 3]>,
    /// The share of the pixels in each of 64 colours.
    colours: [f32; 64],
}

impl Look {
    pub fn of(rgb: &[u8], (w, h): (u32, u32)) -> Look {
        let (w, h) = (w as usize, h as usize);
        let mut sums = vec![[0f32; 3]; GRID.0 * GRID.1];
        let mut counts = vec![0f32; sums.len()];
        let mut colours = [0f32; 64];
        // Every other pixel each way says as much.
        for y in (0..h).step_by(2) {
            for x in (0..w).step_by(2) {
                let i = (y * w + x) * 3;
                let p = [rgb[i], rgb[i + 1], rgb[i + 2]];
                let f = y * GRID.1 / h * GRID.0 + x * GRID.0 / w;
                for (s, v) in sums[f].iter_mut().zip(p) {
                    *s += f32::from(v);
                }
                counts[f] += 1.0;
                let [r, g, b] = p.map(|v| usize::from(v >> 6));
                colours[r * 16 + g * 4 + b] += 1.0;
            }
        }
        let all: f32 = counts.iter().sum();
        let fields = (sums.iter().zip(&counts))
            .map(|(s, n)| s.map(|v| v / n.max(1.0)))
            .collect();
        Look {
            fields,
            colours: colours.map(|n| n / all.max(1.0)),
        }
    }

    /// How far another picture is from this one: over the fields (of 255), and the share of other colours.
    fn from(&self, other: &Look) -> (f32, f32) {
        let far: f32 = (self.fields.iter().zip(&other.fields))
            .flat_map(|(a, b)| a.iter().zip(b).map(|(a, b)| (a - b).abs()))
            .sum();
        let colours: f32 = (self.colours.iter().zip(&other.colours))
            .map(|(a, b)| (a - b).abs())
            .sum();
        (far / (3 * self.fields.len()) as f32, colours / 2.0)
    }
}

/// Whether two pictures are the same one, coded twice.
pub(super) fn same(a: &[u8], b: &[u8], (w, _): (u32, u32)) -> bool {
    if a == b {
        return true;
    }
    let line = w as usize * 3;
    let across = (w as usize).div_ceil(SQUARE);
    a.chunks(line * SQUARE)
        .zip(b.chunks(line * SQUARE))
        .all(|(a, b)| {
            let mut off = vec![(0u32, 0u32); across];
            for (a, b) in a.chunks(line).zip(b.chunks(line)) {
                for (k, (a, b)) in (a.chunks(SQUARE * 3).zip(b.chunks(SQUARE * 3))).enumerate() {
                    let sum: u32 = (a.iter().zip(b))
                        .map(|(a, b)| u32::from(a.abs_diff(*b)))
                        .sum();
                    off[k] = (off[k].0 + sum, off[k].1 + a.len() as u32);
                }
            }
            off.iter().all(|(sum, n)| *sum as f32 <= SAME * *n as f32)
        })
}

/// Whether another shot begins after each of `looks` but the last.
pub(super) fn cuts(looks: &[Look]) -> Vec<bool> {
    let steps: Vec<(f32, f32)> = looks.windows(2).map(|w| w[0].from(&w[1])).collect();
    (0..steps.len())
        .map(|k| {
            let (far, colours) = steps[k];
            let around: Vec<f32> = (k.saturating_sub(2)..(k + 3).min(steps.len()))
                .filter(|n| *n != k)
                .map(|n| steps[n].0)
                .collect();
            let alone = far >= CUT_ALONE && colours >= COLOURS_ALONE;
            let spike = !around.is_empty()
                && far >= CUT
                && far >= SPIKE * around.iter().sum::<f32>() / around.len() as f32;
            alone || spike
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (320, 180);

    fn picture(of: impl Fn(i32, i32) -> [u8; 3]) -> Vec<u8> {
        (0..SIZE.1 as i32)
            .flat_map(|y| (0..SIZE.0 as i32).map(move |x| (x, y)))
            .flat_map(|(x, y)| of(x, y))
            .collect()
    }

    /// A room of broad stripes, `by` pixels further on, in one of two colours.
    fn room(by: i32, blue: bool) -> Vec<u8> {
        picture(move |x, y| {
            let v = (120.0 + 90.0 * (f64::from(x + by) / 23.0).sin()) as u8;
            let w = (y / 3) as u8;
            if blue { [w, v / 2, v] } else { [v, v / 2, w] }
        })
    }

    fn cuts_of(pictures: &[Vec<u8>]) -> Vec<bool> {
        cuts(
            &pictures
                .iter()
                .map(|p| Look::of(p, SIZE))
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn a_cut_is_told_from_what_moves_fast() {
        // A pan that gets faster, however fast it is.
        for step in [2, 9, 25] {
            let pan: Vec<_> = (0..8).map(|k| room(k * step, false)).collect();
            assert_eq!(cuts_of(&pan), [false; 7], "{step}");
        }
        // Another shot, also one in the same colours; between two pictures alone only a plain one.
        let shots: Vec<_> = (0..4).map(|k| room(k * 4, false)).collect();
        let other: Vec<_> = (0..4).map(|k| room(700 - 35 + k * 4, false)).collect();
        assert_eq!(
            cuts_of(&[shots.clone(), other].concat()),
            [false, false, false, true, false, false, false]
        );
        assert_eq!(cuts_of(&[room(0, false), room(0, true)]), [true]);
        assert_eq!(cuts_of(&shots[..2]), [false]);
        assert!(cuts(&[]).is_empty());
    }

    #[test]
    fn the_same_picture_is_known_though_it_was_coded_twice() {
        let a = room(0, false);
        assert!(same(&a, &a, SIZE));
        let again: Vec<u8> = (a.iter().enumerate())
            .map(|(i, v)| v.saturating_add(u8::from(i % 3 == 0)))
            .collect();
        assert!(same(&a, &again, SIZE));
        // A small thing that moved is not the same picture.
        let mut moved = a.clone();
        for y in 100..106 {
            for x in 310..316 {
                moved[(y * 320 + x) * 3] ^= 0x80;
            }
        }
        assert!(!same(&a, &moved, SIZE));
        assert!(!same(&a, &room(2, false), SIZE));
    }
}
