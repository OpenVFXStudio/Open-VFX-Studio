//! A picture drawn moved, turned and enlarged between pixels (cubic), as steadying needs: ffmpeg's own filters for it
//! move by whole pixels or are not in OVS's build.
use super::Motion;

/// Steps between two pixels the weights are worked out for.
const STEPS: usize = 256;

type Weights = [[f32; 4]; STEPS + 1];

/// Catmull and Rom's cubic: exact on the pixels, a little crisper than straight lines between them.
fn weights() -> &'static Weights {
    static TABLE: std::sync::OnceLock<Box<Weights>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = Box::new([[0f32; 4]; STEPS + 1]);
        for (i, w) in t.iter_mut().enumerate() {
            let x = i as f32 / STEPS as f32;
            let (x2, x3) = (x * x, x * x * x);
            *w = [
                -0.5 * x3 + x2 - 0.5 * x,
                1.5 * x3 - 2.5 * x2 + 1.0,
                -1.5 * x3 + 2.0 * x2 + 0.5 * x,
                0.5 * x3 - 0.5 * x2,
            ];
        }
        t
    })
}

/// The picture being read: a rectangle of an RGBA frame.
struct Picture<'a> {
    px: &'a [u8],
    /// Bytes of a row of the frame.
    row: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    /// No pixel of it is see-through.
    opaque: bool,
}

impl Picture<'_> {
    /// The colour at (`sx`, `sy`), pixels of the picture; outside it, its nearest edge's.
    fn read(&self, table: &Weights, sx: f64, sy: f64) -> [u8; 4] {
        let sx = sx.clamp(0.0, self.w as f64 - 1.0);
        let sy = sy.clamp(0.0, self.h as f64 - 1.0);
        let (ix, iy) = (sx as usize, sy as usize);
        let wx = &table[((sx - ix as f64) * STEPS as f64).round() as usize];
        let wy = &table[((sy - iy as f64) * STEPS as f64).round() as usize];
        // The four pixels around it, the edge's repeated past the edge.
        let xs = [0, 1, 2, 3].map(|k| (self.x + (ix + k).max(1).min(self.w) - 1) * 4);
        let mut sum = [0f32; 4];
        for (k, wy) in wy.iter().enumerate() {
            let y = self.y + (iy + k).max(1).min(self.h) - 1;
            let line = &self.px[y * self.row..(y + 1) * self.row];
            for (&x, wx) in xs.iter().zip(wx) {
                let p = &line[x..x + 4];
                // By how much of it is there, so a see-through pixel's colour does not bleed in.
                let w = if self.opaque {
                    wx * wy
                } else {
                    wx * wy * f32::from(p[3])
                };
                sum[0] += w * f32::from(p[0]);
                sum[1] += w * f32::from(p[1]);
                sum[2] += w * f32::from(p[2]);
                sum[3] += w;
            }
        }
        let byte = |v: f32| (v + 0.5) as u8;
        if self.opaque {
            [byte(sum[0]), byte(sum[1]), byte(sum[2]), 255]
        } else if sum[3] < 0.5 {
            [0; 4]
        } else {
            let c = |i: usize| byte(sum[i] / sum[3]);
            [c(0), c(1), c(2), byte(sum[3])]
        }
    }
}

/// Draws the picture inside `rect` (`[x, y, w, h]`) of the `width`-wide RGBA frame `from` into the same place of `to`,
/// moved by `m`; outside `rect` the frame is copied. What would come from outside the picture is its nearest edge.
pub fn warp_rgba(from: &[u8], to: &mut Vec<u8>, width: u32, rect: [u32; 4], m: &Motion) {
    to.clear();
    to.extend_from_slice(from);
    let [x, y, w, h] = rect.map(|v| v as usize);
    if w == 0 || h == 0 || *m == Motion::STILL {
        return;
    }
    let row = width as usize * 4;
    let picture = Picture {
        px: from,
        row,
        x,
        y,
        w,
        h,
        opaque: (y..y + h).all(|r| {
            from[r * row + x * 4..][..w * 4]
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[3] == 255)
        }),
    };
    let back = m.inverse();
    let (sin, cos) = back.turn.sin_cos();
    let (a, b) = (back.size * cos, back.size * sin);
    let (wf, hf) = (w as f64, h as f64);
    let table = weights();
    let draw = |first: usize, rows: &mut [u8]| {
        for (j, out) in rows.chunks_exact_mut(row).enumerate() {
            let py = (first + j) as f64 + 0.5 - hf / 2.0;
            for (i, o) in out[x * 4..(x + w) * 4]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                let px = i as f64 + 0.5 - wf / 2.0;
                let sx = a * px - b * py + back.x * wf + wf / 2.0 - 0.5;
                let sy = b * px + a * py + back.y * wf + hf / 2.0 - 0.5;
                o.copy_from_slice(&picture.read(table, sx, sy));
            }
        }
    };
    let part = &mut to[y * row..(y + h) * row];
    // Small pictures are done before threads would have started.
    let threads = if w * h < 100_000 {
        1
    } else {
        std::thread::available_parallelism().map_or(1, |n| n.get().min(8))
    };
    if threads == 1 {
        draw(0, part);
        return;
    }
    let each = h.div_ceil(threads);
    std::thread::scope(|s| {
        for (k, rows) in part.chunks_mut(each * row).enumerate() {
            let draw = &draw;
            s.spawn(move || draw(k * each, rows));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 64;
    const H: u32 = 36;

    fn frame(f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        (0..W * H).flat_map(|i| f(i % W, i / W)).collect()
    }

    fn wave(x: f64, y: f64) -> u8 {
        (128.0 + 60.0 * (x * 0.25).sin() + 50.0 * (y * 0.3).cos()).round() as u8
    }

    #[test]
    fn a_picture_moved_by_part_of_a_pixel_is_drawn_between_pixels() {
        let from = frame(|x, y| {
            let v = wave(f64::from(x), f64::from(y));
            [v, v / 2, 255 - v, 255]
        });
        let m = Motion {
            x: 2.5 / f64::from(W),
            y: -1.25 / f64::from(W),
            ..Motion::STILL
        };
        let mut to = vec![];
        warp_rgba(&from, &mut to, W, [0, 0, W, H], &m);
        for y in 6..30 {
            for x in 8..56 {
                let got = to[((y * W + x) * 4) as usize];
                let want = wave(f64::from(x) - 2.5, f64::from(y) + 1.25);
                assert!(got.abs_diff(want) <= 2, "{x},{y}: {got} for {want}");
            }
        }
        assert!(to.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    }

    #[test]
    fn only_the_picture_moves_and_see_through_pixels_bleed_no_colour() {
        // A white picture with a clear green hole, between clear bars.
        let rect = [8, 4, 48, 28];
        let bars = |x: u32, y: u32| !(8..56).contains(&x) || !(4..32).contains(&y);
        let hole = |x: u32, y: u32| (24..40).contains(&x) && (12..24).contains(&y);
        let from = frame(|x, y| {
            if bars(x, y) {
                [0, 0, 0, 0]
            } else if hole(x, y) {
                [0, 255, 0, 0]
            } else {
                [255, 255, 255, 255]
            }
        });
        let m = Motion {
            turn: 0.1,
            size: 1.1,
            ..Motion::STILL
        };
        let mut to = vec![];
        warp_rgba(&from, &mut to, W, rect, &m);
        for (i, p) in to.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (i as u32 % W, i as u32 / W);
            if bars(x, y) {
                assert_eq!(*p, [0, 0, 0, 0], "{x},{y}");
            } else if p[3] > 0 {
                assert_eq!(&p[..3], [255, 255, 255], "{x},{y}");
            }
        }
        assert_eq!(to[((18 * W + 32) * 4 + 3) as usize], 0, "the hole");
    }

    #[test]
    fn a_still_motion_changes_no_byte() {
        let from = frame(|x, y| [x as u8, y as u8, 7, 200]);
        let mut to = vec![];
        warp_rgba(&from, &mut to, W, [0, 0, W, H], &Motion::STILL);
        assert_eq!(from, to);
    }
}
