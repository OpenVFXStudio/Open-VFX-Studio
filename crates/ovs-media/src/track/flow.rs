//! Following small patches from one grey picture to another (Lucas and Kanade's method on a pyramid of sizes): the
//! patch's own slopes say which way to move it until it matches, from the smallest picture to the full one.

/// Half a patch's side: a patch is 15 pixels square.
const HALF: i32 = 7;
const SIDE: usize = (2 * HALF + 1) as usize;
const AREA: usize = SIDE * SIDE;
/// Pictures get no smaller than this on their short side.
const SMALLEST: usize = 24;
const LEVELS: usize = 5;
/// How alike a followed patch must be to where it came from (1 = the same).
const ALIKE: f32 = 0.8;
/// The least slope, in its weaker direction, that says where a patch is (grey levels a pixel, squared, on average).
const TEXTURE: f32 = 4.0;

struct Level {
    w: usize,
    h: usize,
    px: Vec<f32>,
}

impl Level {
    fn at(&self, x: i32, y: i32) -> f32 {
        let x = x.clamp(0, self.w as i32 - 1) as usize;
        let y = y.clamp(0, self.h as i32 - 1) as usize;
        self.px[y * self.w + x]
    }

    /// A patch around (`x`, `y`), between pixels, edge pixels repeated outside the picture.
    fn patch(&self, x: f32, y: f32, out: &mut [f32; AREA]) {
        let (fx, fy) = (x.floor(), y.floor());
        let (ax, ay) = (x - fx, y - fy);
        let (ix, iy) = (fx as i32 - HALF, fy as i32 - HALF);
        let weights = [
            (1.0 - ax) * (1.0 - ay),
            ax * (1.0 - ay),
            (1.0 - ax) * ay,
            ax * ay,
        ];
        let inside = ix >= 0
            && iy >= 0
            && ix + (SIDE as i32) < self.w as i32
            && iy + (SIDE as i32) < self.h as i32;
        for (r, row) in out.as_chunks_mut::<SIDE>().0.iter_mut().enumerate() {
            let y = iy + r as i32;
            if inside {
                let a = &self.px[y as usize * self.w + ix as usize..][..SIDE + 1];
                let b = &self.px[(y as usize + 1) * self.w + ix as usize..][..SIDE + 1];
                for (c, o) in row.iter_mut().enumerate() {
                    *o = a[c] * weights[0]
                        + a[c + 1] * weights[1]
                        + b[c] * weights[2]
                        + b[c + 1] * weights[3];
                }
            } else {
                for (c, o) in row.iter_mut().enumerate() {
                    let x = ix + c as i32;
                    *o = self.at(x, y) * weights[0]
                        + self.at(x + 1, y) * weights[1]
                        + self.at(x, y + 1) * weights[2]
                        + self.at(x + 1, y + 1) * weights[3];
                }
            }
        }
    }

    /// Half the size, each pixel the middle of two by two with a soft edge (1 3 3 1).
    fn half(&self) -> Level {
        let (w, h) = (self.w / 2, self.h / 2);
        const K: [f32; 4] = [0.125, 0.375, 0.375, 0.125];
        let mut rows = vec![0f32; w * self.h];
        for y in 0..self.h {
            for x in 0..w {
                rows[y * w + x] = (0..4)
                    .map(|i| K[i as usize] * self.at(2 * x as i32 - 1 + i, y as i32))
                    .sum();
            }
        }
        let across = Level {
            w,
            h: self.h,
            px: rows,
        };
        let mut px = vec![0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                px[y * w + x] = (0..4)
                    .map(|i| K[i as usize] * across.at(x as i32, 2 * y as i32 - 1 + i))
                    .sum();
            }
        }
        Level { w, h, px }
    }
}

/// A grey picture and its smaller copies. Positions are in its pixels, a pixel's middle at whole numbers.
pub struct Grey {
    levels: Vec<Level>,
}

impl Grey {
    /// From `w`×`h` bytes, row by row.
    pub fn new(w: usize, h: usize, bytes: &[u8]) -> Grey {
        assert_eq!(bytes.len(), w * h, "a grey picture has a byte a pixel");
        let mut levels = vec![Level {
            w,
            h,
            px: bytes.iter().map(|&b| f32::from(b)).collect(),
        }];
        while levels.len() < LEVELS {
            let last = &levels[levels.len() - 1];
            if last.w.min(last.h) / 2 < SMALLEST {
                break;
            }
            let next = last.half();
            levels.push(next);
        }
        Grey { levels }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.levels[0].w, self.levels[0].h)
    }

    /// Good places to follow inside `area` (`[x0, y0, x1, y1]`, pixels): it is laid out in `cols`×`rows` cells and each
    /// gives the place with the clearest texture, or none where it is flat or only a straight edge.
    pub fn places(&self, area: [f32; 4], cols: usize, rows: usize) -> Vec<(f32, f32)> {
        let l = &self.levels[0];
        let (cw, ch) = (
            (area[2] - area[0]) / cols as f32,
            (area[3] - area[1]) / rows as f32,
        );
        let mut out = vec![];
        let mut patch = [0f32; AREA];
        for r in 0..rows {
            for c in 0..cols {
                let (x0, y0) = (area[0] + c as f32 * cw, area[1] + r as f32 * ch);
                // Up to four by four tries in a cell.
                let (nx, ny) = (
                    ((cw / 8.0) as usize).clamp(1, 4),
                    ((ch / 8.0) as usize).clamp(1, 4),
                );
                let mut best = (TEXTURE, None);
                for j in 0..ny {
                    for i in 0..nx {
                        let x = (x0 + cw * (i as f32 + 0.5) / nx as f32).round();
                        let y = (y0 + ch * (j as f32 + 0.5) / ny as f32).round();
                        if x < 1.0 || y < 1.0 || x > l.w as f32 - 2.0 || y > l.h as f32 - 2.0 {
                            continue;
                        }
                        l.patch(x, y, &mut patch);
                        let s = Slopes::of(&patch);
                        if s.weaker > best.0 {
                            best = (s.weaker, Some((x, y)));
                        }
                    }
                }
                out.extend(best.1);
            }
        }
        out
    }

    /// Where the patch at `from` is in `to`, looked for from `guess`, and how alike it is there (up to 1). None when it
    /// is lost: out of the picture, or nothing like it.
    pub fn follow(
        &self,
        to: &Grey,
        from: (f32, f32),
        guess: (f32, f32),
    ) -> Option<((f32, f32), f32)> {
        let n = self.levels.len().min(to.levels.len());
        let mut shift = (guess.0 - from.0, guess.1 - from.1);
        let (mut a, mut b) = ([0f32; AREA], [0f32; AREA]);
        let mut alike = 0.0;
        for k in (0..n).rev() {
            let s = (1u32 << k) as f32;
            let (la, lb) = (&self.levels[k], &to.levels[k]);
            let p = ((from.0 + 0.5) / s - 0.5, (from.1 + 0.5) / s - 0.5);
            let mut d = (shift.0 / s, shift.1 / s);
            la.patch(p.0, p.1, &mut a);
            let slopes = Slopes::of(&a);
            if slopes.weaker <= TEXTURE * 0.1 {
                // Nothing to go by at this size: the next one decides.
                if k == 0 {
                    return None;
                }
                continue;
            }
            for _ in 0..if k == 0 { 20 } else { 10 } {
                lb.patch(p.0 + d.0, p.1 + d.1, &mut b);
                let step = slopes.step(&a, &b);
                d = (d.0 + step.0, d.1 + step.1);
                if d.0.abs() > lb.w as f32 || d.1.abs() > lb.h as f32 {
                    return None;
                }
                if step.0.abs() < 0.005 && step.1.abs() < 0.005 {
                    break;
                }
            }
            shift = (d.0 * s, d.1 * s);
            if k == 0 {
                lb.patch(p.0 + d.0, p.1 + d.1, &mut b);
                alike = likeness(&a, &b);
            }
        }
        let at = (from.0 + shift.0, from.1 + shift.1);
        let (w, h) = to.size();
        let inside = at.0 >= 0.0 && at.1 >= 0.0 && at.0 <= w as f32 - 1.0 && at.1 <= h as f32 - 1.0;
        (inside && alike >= ALIKE).then_some((at, alike))
    }
}

/// A patch's slopes and what solving for its move needs.
struct Slopes {
    gx: [f32; AREA],
    gy: [f32; AREA],
    xx: f32,
    xy: f32,
    yy: f32,
    /// The mean square slope in the direction it is weakest.
    weaker: f32,
}

impl Slopes {
    fn of(p: &[f32; AREA]) -> Slopes {
        let (mut gx, mut gy) = ([0f32; AREA], [0f32; AREA]);
        let (mut xx, mut xy, mut yy) = (0f32, 0f32, 0f32);
        for r in 0..SIDE {
            for c in 0..SIDE {
                let i = r * SIDE + c;
                let (l, rt) = (c.max(1) - 1, (c + 1).min(SIDE - 1));
                let (u, d) = (r.max(1) - 1, (r + 1).min(SIDE - 1));
                let x = (p[r * SIDE + rt] - p[r * SIDE + l]) / (rt - l) as f32;
                let y = (p[d * SIDE + c] - p[u * SIDE + c]) / (d - u) as f32;
                gx[i] = x;
                gy[i] = y;
                xx += x * x;
                xy += x * y;
                yy += y * y;
            }
        }
        let half = (xx - yy) / 2.0;
        let weaker = ((xx + yy) / 2.0 - (half * half + xy * xy).sqrt()) / AREA as f32;
        Slopes {
            gx,
            gy,
            xx,
            xy,
            yy,
            weaker,
        }
    }

    /// The move that brings `b` nearer to `a`, a change of brightness and contrast between them left out.
    fn step(&self, a: &[f32; AREA], b: &[f32; AREA]) -> (f32, f32) {
        let mean = |p: &[f32; AREA]| p.iter().sum::<f32>() / AREA as f32;
        let (ma, mb) = (mean(a), mean(b));
        let spread = |p: &[f32; AREA], m: f32| p.iter().map(|v| (v - m) * (v - m)).sum::<f32>();
        let gain = (spread(a, ma) / spread(b, mb).max(1.0))
            .sqrt()
            .clamp(0.5, 2.0);
        let (mut ex, mut ey) = (0f32, 0f32);
        for i in 0..AREA {
            let e = (a[i] - ma) - (b[i] - mb) * gain;
            ex += e * self.gx[i];
            ey += e * self.gy[i];
        }
        let det = self.xx * self.yy - self.xy * self.xy;
        if det <= f32::EPSILON {
            return (0.0, 0.0);
        }
        (
            (self.yy * ex - self.xy * ey) / det,
            (self.xx * ey - self.xy * ex) / det,
        )
    }
}

/// How alike two patches are whatever their brightness and contrast: 1 the same, 0 nothing in common.
fn likeness(a: &[f32; AREA], b: &[f32; AREA]) -> f32 {
    let mean = |p: &[f32; AREA]| p.iter().sum::<f32>() / AREA as f32;
    let (ma, mb) = (mean(a), mean(b));
    let (mut ab, mut aa, mut bb) = (0f32, 0f32, 0f32);
    for (a, b) in a.iter().zip(b) {
        ab += (a - ma) * (b - mb);
        aa += (a - ma) * (a - ma);
        bb += (b - mb) * (b - mb);
    }
    if aa <= 0.0 || bb <= 0.0 {
        return 0.0;
    }
    ab / (aa * bb).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A smooth pattern with texture everywhere, moved by (`dx`, `dy`) pixels.
    fn picture(dx: f32, dy: f32) -> Grey {
        let (w, h) = (160, 90);
        let px: Vec<u8> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 - dx, (i / w) as f32 - dy);
                let v = 128.0
                    + 45.0 * (x * 0.31 + (y * 0.11).sin() * 2.0).sin()
                    + 45.0 * (y * 0.37 + (x * 0.07).cos() * 3.0).cos()
                    + 25.0 * ((x + y) * 0.05).sin();
                v.round() as u8
            })
            .collect();
        Grey::new(w, h, &px)
    }

    #[test]
    fn a_patch_is_found_again_where_the_picture_moved_to() {
        let a = picture(0.0, 0.0);
        for (dx, dy) in [(0.0, 0.0), (0.4, -0.3), (3.25, 1.5), (-6.6, 5.2)] {
            let b = picture(dx, dy);
            for p in [(40.0, 30.0), (80.0, 45.0), (120.0, 60.0)] {
                let (q, alike) = a.follow(&b, p, p).expect("found");
                assert!(
                    (q.0 - p.0 - dx).abs() < 0.1 && (q.1 - p.1 - dy).abs() < 0.1,
                    "{dx} {dy}: {p:?} went to {q:?}"
                );
                assert!(alike > 0.98, "{alike}");
            }
        }
    }

    #[test]
    fn a_brighter_picture_moves_nothing() {
        let a = picture(0.0, 0.0);
        let (w, h) = a.size();
        let px: Vec<u8> = a.levels[0]
            .px
            .iter()
            .map(|v| (v * 0.8 + 30.0) as u8)
            .collect();
        let (q, _) = a
            .follow(&Grey::new(w, h, &px), (80.0, 45.0), (80.0, 45.0))
            .unwrap();
        assert!(
            (q.0 - 80.0).abs() < 0.1 && (q.1 - 45.0).abs() < 0.1,
            "{q:?}"
        );
    }

    #[test]
    fn flat_pictures_and_straight_edges_give_no_places() {
        let all = [0.0, 0.0, 160.0, 90.0];
        assert!(
            Grey::new(160, 90, &[90; 160 * 90])
                .places(all, 8, 5)
                .is_empty()
        );
        let edge: Vec<u8> = (0..160 * 90)
            .map(|i| if i % 160 < 80 { 20 } else { 220 })
            .collect();
        assert!(Grey::new(160, 90, &edge).places(all, 8, 5).is_empty());
        assert_eq!(picture(0.0, 0.0).places(all, 8, 5).len(), 40);
    }

    #[test]
    fn a_patch_that_is_gone_is_lost() {
        let a = picture(0.0, 0.0);
        let flat = Grey::new(160, 90, &[90; 160 * 90]);
        assert_eq!(a.follow(&flat, (80.0, 45.0), (80.0, 45.0)), None);
        // Moved out of the picture.
        let b = picture(12.0, 0.0);
        assert_eq!(a.follow(&b, (155.0, 45.0), (167.0, 45.0)), None);
    }
}
