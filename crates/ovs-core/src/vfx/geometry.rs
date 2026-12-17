//! Where a point of the output frame (0..1, what the preview shows) falls in a clip's source picture, and back.
//! The clip's picture is fitted into the frame (contain) times its scale, centred, offset by x/y (project pixels)
//! and turned clockwise by its rotation, as the render graph and the preview place it.
use ovs_project::Transform;

// The transform given here holds plain numbers (`Found::transform_at` read the keys at the moment asked about).

/// The picture's size on the frame (pixels) and its centre.
fn placed(t: &Transform, out: (f64, f64), src: (f64, f64)) -> (f64, f64, f64, f64) {
    let (scale, x, y) = (t.scale.value(), t.x.value(), t.y.value());
    let f = (out.0 * scale / src.0).min(out.1 * scale / src.1);
    (src.0 * f, src.1 * f, out.0 / 2.0 + x, out.1 / 2.0 + y)
}

/// The source position (0..1, may be outside) of an output point (0..1).
fn to_unit(pt: (f64, f64), t: &Transform, out: (f64, f64), src: (f64, f64)) -> (f64, f64) {
    let (dw, dh, cx, cy) = placed(t, out, src);
    let (px, py) = (pt.0 * out.0 - cx, pt.1 * out.1 - cy);
    let a = t.rotation.value().to_radians();
    // Undo a clockwise turn (y points down).
    let (x, y) = (px * a.cos() + py * a.sin(), -px * a.sin() + py * a.cos());
    (x / dw + 0.5, y / dh + 0.5)
}

/// Source pixels of an output point, or `None` when the point is not on the clip's picture.
pub fn to_source(
    pt: (f64, f64),
    t: &Transform,
    out: (f64, f64),
    src: (f64, f64),
) -> Option<(f64, f64)> {
    let (u, v) = to_unit(pt, t, out, src);
    ((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)).then_some((u * src.0, v * src.1))
}

/// Source pixels `[x0, y0, x1, y1]` of an output box (0..1), cut to the picture; `None` when nothing of it is on it.
pub fn box_to_source(
    b: (f64, f64, f64, f64),
    t: &Transform,
    out: (f64, f64),
    src: (f64, f64),
) -> Option<[f64; 4]> {
    let corners = [
        (b.0, b.1),
        (b.0 + b.2, b.1),
        (b.0, b.1 + b.3),
        (b.0 + b.2, b.1 + b.3),
    ];
    let uv: Vec<(f64, f64)> = corners.iter().map(|&c| to_unit(c, t, out, src)).collect();
    let lo = |f: fn(&(f64, f64)) -> f64| {
        uv.iter()
            .map(f)
            .fold(f64::INFINITY, f64::min)
            .clamp(0.0, 1.0)
    };
    let hi = |f: fn(&(f64, f64)) -> f64| {
        uv.iter()
            .map(f)
            .fold(f64::NEG_INFINITY, f64::max)
            .clamp(0.0, 1.0)
    };
    let (x0, y0, x1, y1) = (lo(|p| p.0), lo(|p| p.1), hi(|p| p.0), hi(|p| p.1));
    (x1 > x0 && y1 > y0).then_some([x0 * src.0, y0 * src.1, x1 * src.0, y1 * src.1])
}

/// The output point (0..1) of a source pixel.
pub fn to_output(p: (f64, f64), t: &Transform, out: (f64, f64), src: (f64, f64)) -> (f64, f64) {
    let (dw, dh, cx, cy) = placed(t, out, src);
    let (x, y) = ((p.0 / src.0 - 0.5) * dw, (p.1 / src.1 - 0.5) * dh);
    let a = t.rotation.value().to_radians();
    let (px, py) = (x * a.cos() - y * a.sin(), x * a.sin() + y * a.cos());
    ((px + cx) / out.0, (py + cy) / out.1)
}

/// The output box `{x, y, w, h}` (0..1) around a source box `[x0, y0, x1, y1]`.
pub fn box_to_output(
    b: [f64; 4],
    t: &Transform,
    out: (f64, f64),
    src: (f64, f64),
) -> (f64, f64, f64, f64) {
    let pts =
        [(b[0], b[1]), (b[2], b[1]), (b[0], b[3]), (b[2], b[3])].map(|p| to_output(p, t, out, src));
    let (x0, x1) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| {
        (a.0.min(p.0), a.1.max(p.0))
    });
    let (y0, y1) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| {
        (a.0.min(p.1), a.1.max(p.1))
    });
    (x0, y0, x1 - x0, y1 - y0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: (f64, f64) = (1920.0, 1080.0);
    const SRC: (f64, f64) = (640.0, 360.0);
    fn t(x: f64, y: f64, scale: f64, rotation: f64) -> Transform {
        Transform::plain(x, y, scale, rotation, 1.0)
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
    }
}
