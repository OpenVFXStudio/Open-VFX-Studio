//! The motion blur of a zoom: a picture averaged over its sizes while the shutter is open
//! ([`ovs_project::cuts::CutLook::Mix`]'s `trail`). The preview does the same with an SVG filter
//! (`apps/studio/src/preview/trail.tsx`).
//!
//! The picture is laid half over itself a little larger, what that makes half over itself larger by twice as much, and
//! so on ([`trail_steps`]): sixteen sizes for four scalings and four blends.
use ovs_project::cuts::trail_steps;

use super::transition::{Frame, commands};
use crate::js::{js_num, js_round};

/// `size` grown `by` times, by whole pixels on both of its sides, and how many those are.
fn grown(size: f64, by: f64) -> (f64, f64) {
    let side = js_round(size * (by - 1.0) / 2.0);
    (size + 2.0 * side, side)
}

/// The filters that take the premultiplied `[from]`, drawn for output frames `frames`, to `[to]`: on output frame `n`
/// the mean of its sizes from 1 to `trail(n)`, about the middle.
///
/// `crop` may follow a `scale` whose size changes: it gets its corner from the same commands, in the same chain, so
/// both are right for the frame that comes next.
pub(crate) fn trail_filters(
    f: &Frame,
    frames: (i64, i64),
    (from, to): (&str, &str),
    trail: &dyn Fn(i64) -> f64,
) -> Vec<String> {
    let steps = trail_steps(1.0).len();
    let mut parts = vec![];
    let mut was = from.to_string();
    for step in 0..steps {
        let by = |n: i64| trail_steps(trail(n))[step];
        let w = |n: i64| js_num(grown(f.w, by(n)).0);
        let h = |n: i64| js_num(grown(f.h, by(n)).0);
        let x = |n: i64| js_num(grown(f.w, by(n)).1);
        let y = |n: i64| js_num(grown(f.h, by(n)).1);
        let at = format!("{to}{step}");
        let (scale, crop) = (format!("scale@{at}"), format!("crop@{at}"));
        let send = commands(
            f,
            frames,
            &[
                (format!("{scale} w"), &w),
                (format!("{scale} h"), &h),
                (format!("{crop} x"), &x),
                (format!("{crop} y"), &y),
            ],
        );
        let first = frames.0;
        let sum = if step + 1 == steps {
            to.to_string()
        } else {
            format!("{at}s")
        };
        parts.push(format!("[{was}]split[{at}a][{at}b]"));
        parts.push(format!(
            "[{at}b]{send}{scale}=w={}:h={}:flags=bilinear,{crop}=w={}:h={}:x={}:y={}:exact=1[{at}c]",
            w(first),
            h(first),
            js_num(f.w),
            js_num(f.h),
            x(first),
            y(first),
        ));
        parts.push(format!("[{at}a][{at}c]blend=all_mode=average[{sum}]"));
        was = sum;
    }
    parts
}
