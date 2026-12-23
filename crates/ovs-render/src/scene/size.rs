//! The size a scene's page is drawn at: the output's, and larger for a scene that is shown enlarged, so its letters and
//! lines are as sharp as the preview draws them (a browser draws them anew at any size).
use ovs_project::{Keyed, Transform};

/// The largest zoom a scene is drawn for (as a clip's picture, `compose::chain`), and its longest side in pixels.
const MOST: f64 = 3.0;
const LONGEST: f64 = 4096.0;

/// The size to draw a scene placed by `t` at, for an output of `out`. Enlarged by a tenth or less it is drawn as it is:
/// that is not seen, and a larger drawing takes longer. Else in steps of a quarter, so that a small change of the size
/// does not draw it again.
pub fn scene_draw_size(t: &Transform, out: (u32, u32)) -> (u32, u32) {
    let most = |v: &Keyed| match v {
        Keyed::Num(v) => v.abs(),
        Keyed::Keys { keys } => keys.iter().map(|k| k.v.abs()).fold(0.0, f64::max),
    };
    let side = |v: &Option<Keyed>| v.as_ref().map_or(1.0, most);
    let zoom = most(&t.scale) * side(&t.scale_x).max(side(&t.scale_y));
    let room = LONGEST / f64::from(out.0.max(out.1).max(1));
    let k = ((zoom * 4.0).ceil() / 4.0).min(MOST).min(room);
    if !(zoom > 1.1 && k > 1.0) {
        return out;
    }
    let even = |n: u32| ((f64::from(n) * k / 2.0).round() as u32) * 2;
    (even(out.0), even(out.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_enlarged_scene_is_drawn_larger() {
        let size = |scale: serde_json::Value, out| {
            let t =
                serde_json::json!({"x": 0, "y": 0, "scale": scale, "rotation": 0, "opacity": 1});
            scene_draw_size(&serde_json::from_value(t).unwrap(), out)
        };
        let hd = (1920, 1080);
        assert_eq!(size(1.into(), hd), hd);
        assert_eq!(size(0.5.into(), hd), hd);
        assert_eq!(size(1.08.into(), hd), hd);
        assert_eq!(size(1.4.into(), hd), (2880, 1620));
        let keys = serde_json::json!({"keys": [{"f": 0, "v": 1}, {"f": 30, "v": 2}]});
        assert_eq!(size(keys, hd), (3840, 2160));
        assert_eq!(size(10.into(), hd), (4096, 2304));
        assert_eq!(size(10.into(), (640, 360)), (1920, 1080));
        // An output larger than that stays as it is.
        assert_eq!(size(2.into(), (7680, 4320)), (7680, 4320));
    }
}
