//! Where a point of the output frame (0..1, what the preview shows) falls in a clip's source picture, and back.
//! The clip is placed as the render's full chain (`ovs-render` compose/chain.rs `place`) and the preview
//! (`placeStyle`) draw it: the picture is flipped, cropped, fitted into the frame (contain), then turned clockwise and
//! scaled by scale·scaleX, scale·scaleY in frame axes about its anchor (project pixels from its centre), centred and
//! moved by x/y (project pixels). The studio's `clipPoint` (apps/studio/src/vfx.ts) is the same sum.
use ovs_render::{FrameValues, NEUTRAL};

/// A clip's placement at one frame: its values there (keys and preset channels worked out, `clip_values_at`) and its
/// flips.
#[derive(Debug, Clone)]
pub struct Place {
    pub v: FrameValues,
    pub flip_x: bool,
    pub flip_y: bool,
}

impl Place {
    /// Moved, scaled and turned only (no width/height scale, anchor, crop or flip).
    pub fn plain(x: f64, y: f64, scale: f64, rotation: f64) -> Self {
        Place {
            v: FrameValues {
                x,
                y,
                scale,
                rotation,
                ..NEUTRAL
            },
            flip_x: false,
            flip_y: false,
        }
    }

    fn scales(&self) -> (f64, f64) {
        (self.v.scale * self.v.scale_x, self.v.scale * self.v.scale_y)
    }

    /// The part of the shown (flipped) picture the crop keeps, 0..1: `(left, top, right, bottom)`.
    fn kept(&self) -> (f64, f64, f64, f64) {
        let c = |f: f64| f.clamp(0.0, 1.0);
        let v = &self.v;
        (
            c(v.crop_left),
            c(v.crop_top),
            1.0 - c(v.crop_right),
            1.0 - c(v.crop_bottom),
        )
    }

    /// A shown (flipped) position on the picture as a source one (0..1), and back: a flip is its own inverse.
    fn flip(&self, (u, v): (f64, f64)) -> (f64, f64) {
        (
            if self.flip_x { 1.0 - u } else { u },
            if self.flip_y { 1.0 - v } else { v },
        )
    }
}

/// The fitted picture's size on the frame (pixels, before scaling).
fn fitted(out: (f64, f64), src: (f64, f64)) -> (f64, f64) {
    let f = (out.0 / src.0).min(out.1 / src.1);
    (src.0 * f, src.1 * f)
}

/// The shown (flipped, uncropped) position (0..1, may be outside) of an output point (0..1); `None` when the picture
/// is scaled to nothing.
fn to_shown(pt: (f64, f64), p: &Place, out: (f64, f64), src: (f64, f64)) -> Option<(f64, f64)> {
    let (bw, bh) = fitted(out, src);
    let (sx, sy) = p.scales();
    if sx == 0.0 || sy == 0.0 || bw.is_nan() || bh.is_nan() || bw <= 0.0 || bh <= 0.0 {
        return None;
    }
    let (ax, ay) = (p.v.anchor_x, p.v.anchor_y);
    // Drawn at centre + anchor + S·R·(q − anchor), q from the picture's centre: undo the scale, then the turn.
    let dx = (pt.0 * out.0 - (out.0 / 2.0 + p.v.x + ax)) / sx;
    let dy = (pt.1 * out.1 - (out.1 / 2.0 + p.v.y + ay)) / sy;
    let a = p.v.rotation.to_radians();
    // Undo a clockwise turn (y points down).
    let (qx, qy) = (
        dx * a.cos() + dy * a.sin() + ax,
        -dx * a.sin() + dy * a.cos() + ay,
    );
    Some((qx / bw + 0.5, qy / bh + 0.5))
}

/// Source pixels of an output point, or `None` when the point is not on the clip's picture (or is cropped away).
pub fn to_source(
    pt: (f64, f64),
    p: &Place,
    out: (f64, f64),
    src: (f64, f64),
) -> Option<(f64, f64)> {
    let (u, v) = to_shown(pt, p, out, src)?;
    let (l, t, r, b) = p.kept();
    if !((l..=r).contains(&u) && (t..=b).contains(&v)) {
        return None;
    }
    let (u, v) = p.flip((u, v));
    Some((u * src.0, v * src.1))
}

/// Source pixels `[x0, y0, x1, y1]` of an output box (0..1), cut to the picture's kept part; `None` when nothing of
/// it is on it.
pub fn box_to_source(
    b: (f64, f64, f64, f64),
    p: &Place,
    out: (f64, f64),
    src: (f64, f64),
) -> Option<[f64; 4]> {
    let corners = [
        (b.0, b.1),
        (b.0 + b.2, b.1),
        (b.0, b.1 + b.3),
        (b.0 + b.2, b.1 + b.3),
    ];
    let uv: Vec<(f64, f64)> = corners
        .iter()
        .map(|&c| to_shown(c, p, out, src))
        .collect::<Option<_>>()?;
    let (l, t, r, bt) = p.kept();
    if !(r > l && bt > t) {
        return None;
    }
    let lo = |f: fn(&(f64, f64)) -> f64, min: f64, max: f64| {
        uv.iter()
            .map(f)
            .fold(f64::INFINITY, f64::min)
            .clamp(min, max)
    };
    let hi = |f: fn(&(f64, f64)) -> f64, min: f64, max: f64| {
        uv.iter()
            .map(f)
            .fold(f64::NEG_INFINITY, f64::max)
            .clamp(min, max)
    };
    let (x0, y0) = (lo(|q| q.0, l, r), lo(|q| q.1, t, bt));
    let (x1, y1) = (hi(|q| q.0, l, r), hi(|q| q.1, t, bt));
    if !(x1 > x0 && y1 > y0) {
        return None;
    }
    // Back to the source's own sides: a flip swaps them.
    let (x0, x1) = if p.flip_x {
        (1.0 - x1, 1.0 - x0)
    } else {
        (x0, x1)
    };
    let (y0, y1) = if p.flip_y {
        (1.0 - y1, 1.0 - y0)
    } else {
        (y0, y1)
    };
    Some([x0 * src.0, y0 * src.1, x1 * src.0, y1 * src.1])
}

/// The output point (0..1) of a source pixel.
pub fn to_output(pt: (f64, f64), p: &Place, out: (f64, f64), src: (f64, f64)) -> (f64, f64) {
    let (bw, bh) = fitted(out, src);
    let (sx, sy) = p.scales();
    let (u, v) = p.flip((pt.0 / src.0, pt.1 / src.1));
    let (ax, ay) = (p.v.anchor_x, p.v.anchor_y);
    let (x, y) = ((u - 0.5) * bw - ax, (v - 0.5) * bh - ay);
    let a = p.v.rotation.to_radians();
    let (rx, ry) = (x * a.cos() - y * a.sin(), x * a.sin() + y * a.cos());
    (
        (out.0 / 2.0 + p.v.x + ax + sx * rx) / out.0,
        (out.1 / 2.0 + p.v.y + ay + sy * ry) / out.1,
    )
}

/// The edges on the output frame (0..1, may be outside: left, top, right, bottom) of the kept part of a picture that is
/// not turned.
pub fn edges(p: &Place, out: (f64, f64), src: (f64, f64)) -> [f64; 4] {
    let (l, t, r, b) = p.kept();
    let corner = |u: f64, v: f64| {
        let (u, v) = p.flip((u, v));
        to_output((u * src.0, v * src.1), p, out, src)
    };
    let (a, c) = (corner(l, t), corner(r, b));
    [a.0.min(c.0), a.1.min(c.1), a.0.max(c.0), a.1.max(c.1)]
}

/// The output box `{x, y, w, h}` (0..1) around a source box `[x0, y0, x1, y1]`.
pub fn box_to_output(
    b: [f64; 4],
    p: &Place,
    out: (f64, f64),
    src: (f64, f64),
) -> (f64, f64, f64, f64) {
    let pts =
        [(b[0], b[1]), (b[2], b[1]), (b[0], b[3]), (b[2], b[3])].map(|q| to_output(q, p, out, src));
    let (x0, x1) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, q| {
        (a.0.min(q.0), a.1.max(q.0))
    });
    let (y0, y1) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, q| {
        (a.0.min(q.1), a.1.max(q.1))
    });
    (x0, y0, x1 - x0, y1 - y0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: (f64, f64) = (1920.0, 1080.0);
    const SRC: (f64, f64) = (640.0, 360.0);
    fn t(x: f64, y: f64, scale: f64, rotation: f64) -> Place {
        Place::plain(x, y, scale, rotation)
    }
    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
    }

    #[test]
    fn maps_points_through_transform() {
        assert!(close(
            to_source((0.5, 0.5), &t(0.0, 0.0, 1.0, 0.0), OUT, SRC).unwrap(),
            (320.0, 180.0)
        ));
        // Half size, centred: the frame's (0.25, 0.25) is the picture's top-left corner.
        assert!(close(
            to_source((0.25, 0.25), &t(0.0, 0.0, 0.5, 0.0), OUT, SRC).unwrap(),
            (0.0, 0.0)
        ));
        // Moved right by 480 px: the frame's centre is the picture's left edge.
        assert!(close(
            to_source((0.5, 0.5), &t(480.0, 0.0, 0.5, 0.0), OUT, SRC).unwrap(),
            (0.0, 180.0)
        ));
        // Turned 90° clockwise: right of the centre is the picture's top.
        let p = to_source(
            (0.5 + 540.0 / 1920.0, 0.5),
            &t(0.0, 0.0, 1.0, 90.0),
            OUT,
            SRC,
        )
        .unwrap();
        assert!(close(p, (320.0, 0.0)), "{p:?}");
        // And back.
        let o = to_output((320.0, 0.0), &t(0.0, 0.0, 1.0, 90.0), OUT, SRC);
        assert!(close(o, (0.5 + 540.0 / 1920.0, 0.5)), "{o:?}");
    }

    #[test]
    fn points_off_the_picture_are_none() {
        assert!(to_source((0.05, 0.05), &t(0.0, 0.0, 0.5, 0.0), OUT, SRC).is_none());
        assert!(box_to_source((0.0, 0.0, 0.1, 0.1), &t(0.0, 0.0, 0.5, 0.0), OUT, SRC).is_none());
        // A box half on the picture is cut to it.
        let b = box_to_source((0.2, 0.2, 0.1, 0.1), &t(0.0, 0.0, 0.5, 0.0), OUT, SRC).unwrap();
        assert!(
            b[0] == 0.0 && b[1] == 0.0 && (b[2] - 0.1 * 640.0).abs() < 1e-6,
            "{b:?}"
        );
        // Scaled to nothing: never on it.
        assert!(to_source((0.5, 0.5), &t(0.0, 0.0, 0.0, 0.0), OUT, SRC).is_none());
    }

    /// Flipped left to right, anchored at the picture's top-left corner (the frame's), stretched 2× wide at half
    /// size: the numbers `chain::place` and the preview's `placeStyle` draw with.
    fn flipped_anchored() -> Place {
        Place {
            v: FrameValues {
                scale: 0.5,
                scale_x: 2.0,
                anchor_x: -960.0,
                anchor_y: -540.0,
                ..NEUTRAL
            },
            flip_x: true,
            flip_y: false,
        }
    }

    #[test]
    fn a_flipped_anchored_stretched_clip_maps_where_it_is_drawn() {
        let p = flipped_anchored();
        // The anchor (the frame's top-left corner) stays put; the picture is 1920 × 540 from there. The frame's
        // (0.25, 0.25) is a quarter of the way across the shown picture and half way down: flipped, the source's
        // three-quarter point.
        let s = to_source((0.25, 0.25), &p, OUT, SRC).unwrap();
        assert!(close(s, (480.0, 180.0)), "{s:?}");
        // Below the half-height picture is off it.
        assert!(to_source((0.25, 0.75), &p, OUT, SRC).is_none());
        // And back, for any source point.
        for q in [(0.0, 0.0), (100.0, 50.0), (640.0, 360.0)] {
            let o = to_output(q, &p, OUT, SRC);
            let back = to_source(o, &p, OUT, SRC).unwrap();
            assert!(close(back, q), "{q:?} -> {o:?} -> {back:?}");
        }
        // A box on the shown left half is the source's right half.
        let b = box_to_source((0.0, 0.0, 0.5, 0.5), &p, OUT, SRC).unwrap();
        assert!(close((b[0], b[2]), (320.0, 640.0)), "{b:?}");
    }

    #[test]
    fn a_turned_stretched_clip_round_trips() {
        let p = Place {
            v: FrameValues {
                x: 100.0,
                y: -40.0,
                scale: 0.8,
                scale_x: 1.5,
                scale_y: 0.7,
                rotation: 30.0,
                anchor_x: 120.0,
                anchor_y: 60.0,
                ..NEUTRAL
            },
            flip_x: false,
            flip_y: true,
        };
        for q in [(10.0, 20.0), (320.0, 180.0), (600.0, 300.0)] {
            let back = to_source(to_output(q, &p, OUT, SRC), &p, OUT, SRC).unwrap();
            assert!(close(back, q), "{q:?} -> {back:?}");
        }
    }

    #[test]
    fn a_cropped_part_is_off_the_picture() {
        let mut p = t(0.0, 0.0, 1.0, 0.0);
        p.v.crop_left = 0.25;
        // The shown picture fills the frame: its cropped-away left quarter is the frame's.
        assert!(to_source((0.1, 0.5), &p, OUT, SRC).is_none());
        assert!(to_source((0.3, 0.5), &p, OUT, SRC).is_some());
        // Flipped, the crop still cuts the shown left side: the source's right quarter.
        p.flip_x = true;
        assert!(to_source((0.1, 0.5), &p, OUT, SRC).is_none());
        let b = box_to_source((0.0, 0.0, 1.0, 1.0), &p, OUT, SRC).unwrap();
        assert!(close((b[0], b[2]), (0.0, 480.0)), "{b:?}");
    }
}
