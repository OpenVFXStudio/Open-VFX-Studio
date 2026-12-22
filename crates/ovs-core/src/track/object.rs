//! Follow object: the person's own models do the seeing. One that makes masks (`segment`) outlines what was pointed at;
//! one the person's agent brought (`track-points`, [`crate::models::points`]) follows points inside the outline. The path
//! made of them is OVS's own: the move, size and turn most of the points agree on.
use std::path::Path;
use std::sync::Arc;

use ovs_media::track::{Followed, follow_points};
use ovs_media::{TempDir, grid_read};
use serde_json::json;

use crate::errors::ApiResult;
use crate::jobs::{JobCtx, JobError};
use crate::models::Models;
use crate::models::contract;
use crate::models::points::{self, Ask};
use crate::models::recipe::Recipe;
use crate::vfx::{Found, engine, ffmpeg, pick_model, unless_cancelled};

/// The two models.
pub struct Followers {
    points: Recipe,
    outline: Recipe,
}

/// The installed ones, or 409 `NeedsModel` for the first that is missing.
pub fn pick(m: &Models) -> ApiResult<Followers> {
    Ok(Followers {
        points: contract::pick(m, points::TRACK_POINTS)?,
        outline: pick_model(m, "sam-mask")?,
    })
}

/// What was pointed at, in the file's pixels.
#[derive(Debug, Clone, Copy)]
pub enum Hint {
    Box([f64; 4]),
    Point(f64, f64),
}

/// The longest side of the picture the models get: what trackers work at, and little enough for a long clip.
const SIDE: f64 = 768.0;
/// About this many points are followed.
const MANY: usize = 64;

/// Follows it through source frames `over`, from frame `at`: its way, and the box around it on that frame (the file's
/// pixels). `None`: the outline is empty, or the points agree on nothing.
pub async fn follow(
    m: &Arc<Models>,
    ctx: &JobCtx,
    with: &Followers,
    f: &Found,
    hint: Hint,
    at: i64,
    over: (i64, i64),
) -> Result<Option<(Followed, [f64; 4])>, JobError> {
    let work = TempDir::new_in(&f.dir.join("cache"), "follow")
        .await
        .map_err(JobError::failed)?;
    let dir = work.path();
    let (w, h) = f.src_size;
    let k = (SIDE / w.max(h)).min(1.0);
    let even = |v: f64| ((v * k / 2.0).round() as u32).max(1) * 2;
    let size = (even(w), even(h));
    let frames = over.1 - over.0;
    let video = dir.join("video.mkv");
    unless_cancelled(ctx, cut(f, over, size, &video)).await?;

    let picture = dir.join("frame.png");
    let one = format!("select='eq(n,{})'", at - over.0);
    let args = [
        "-i".into(),
        video.clone().into(),
        "-vf".into(),
        one.into(),
        "-frames:v".into(),
        "1".into(),
    ];
    unless_cancelled(ctx, ffmpeg(&args, &picture)).await?;
    let mut inputs = json!({ "source": { "asset": f.clip.asset, "path": picture.to_string_lossy() }, "atSec": 0 });
    match hint {
        Hint::Box([a, b, c, d]) => {
            inputs["box"] = json!(format!(
                "{:.5},{:.5},{:.5},{:.5}",
                a / w,
                b / h,
                (c - a) / w,
                (d - b) / h
            ));
        }
        Hint::Point(x, y) => inputs["points"] = json!(format!("{:.5},{:.5}", x / w, y / h)),
    }
    let made = engine(
        m,
        ctx,
        &with.outline,
        &dir.join("outline"),
        inputs,
        (0.02, 0.2),
    )
    .await?;
    let file = (made["files"][0].as_str())
        .map(|n| dir.join("outline").join(n))
        .filter(|p| p.is_file())
        .ok_or_else(|| JobError::failed(format!("{} gave no outline", with.outline.name)))?;
    let mask = grey(ctx, &file, size, &dir.join("outline.raw")).await?;
    let Some((points, [l, t, r, b])) = inside(&mask, size) else {
        return Ok(None);
    };

    let ask = Ask {
        video: &video,
        size,
        frames: frames as usize,
        at: (at - over.0) as usize,
        points: &points,
    };
    let given = points::track(m, ctx, &with.points, &ask, &dir.join("points"), (0.2, 0.98)).await?;
    let (sx, sy) = (w / f64::from(size.0), h / f64::from(size.1));
    Ok(follow_points(at, over.0, &given, h / w, over)
        .map(|p| (p, [l * sx, t * sy, r * sx, b * sy])))
}

/// Exactly the source frames `[a, b)` as a lossless video of `size`; the last frame stands where the file ends before.
async fn cut(f: &Found, (a, b): (i64, i64), size: (u32, u32), dest: &Path) -> Result<(), JobError> {
    let n = b - a;
    let grid = grid_read(a, n + 2, f.fps);
    let mut vf = grid.filters;
    vf.push(format!("scale={}:{}:flags=area", size.0, size.1));
    vf.push("format=yuv420p".into());
    vf.push(format!("tpad=stop_mode=clone:stop={n}"));
    vf.push("setpts=PTS-STARTPTS".into());
    let args = [
        "-ss".into(),
        grid.ss.into(),
        "-t".into(),
        grid.t.into(),
        "-i".into(),
        f.src_path.clone().into_os_string(),
        "-map".into(),
        "0:v:0".into(),
        "-an".into(),
        "-vf".into(),
        vf.join(",").into(),
        "-frames:v".into(),
        n.to_string().into(),
        "-c:v".into(),
        "ffv1".into(),
    ];
    ffmpeg(&args, dest).await
}

async fn grey(
    ctx: &JobCtx,
    file: &Path,
    (w, h): (u32, u32),
    raw: &Path,
) -> Result<Vec<u8>, JobError> {
    let vf = format!("scale={w}:{h},format=gray");
    let args = [
        "-i".into(),
        file.into(),
        "-vf".into(),
        vf.into(),
        "-f".into(),
        "rawvideo".into(),
    ];
    unless_cancelled(ctx, ffmpeg(&args, raw)).await?;
    std::fs::read(raw).map_err(JobError::failed)
}

/// The points, and the box: left, top, right, bottom.
type Inside = (Vec<(f64, f64)>, [f64; 4]);

/// Points spread over the outline, away from its edge (there a tracker holds half on what is behind), and the box around
/// it. `None` for an empty outline.
fn inside(mask: &[u8], (w, h): (u32, u32)) -> Option<Inside> {
    let (w, h) = (w as usize, h as usize);
    let on = |x: usize, y: usize| mask.get(y * w + x).is_some_and(|v| *v >= 128);
    let (mut l, mut t, mut r, mut b, mut area) = (w, h, 0, 0, 0usize);
    for y in 0..h {
        for x in 0..w {
            if on(x, y) {
                (l, t, r, b) = (l.min(x), t.min(y), r.max(x + 1), b.max(y + 1));
                area += 1;
            }
        }
    }
    if area == 0 {
        return None;
    }
    let mut points = vec![];
    // Away from the edge as far as the outline leaves room for enough of them.
    let side = (area as f64).sqrt();
    for edge in [side / 16.0, side / 40.0, 0.0] {
        let e = edge.round() as isize;
        let step = (side / (MANY as f64).sqrt()).max(1.0);
        points.clear();
        let mut y = t as f64 + step / 2.0;
        while y < b as f64 {
            let mut x = l as f64 + step / 2.0;
            while x < r as f64 {
                let near = [(0, 0), (e, 0), (-e, 0), (0, e), (0, -e)];
                let clear = near.iter().all(|(dx, dy)| {
                    let (x, y) = (x as isize + dx, y as isize + dy);
                    x >= 0
                        && y >= 0
                        && (x as usize) < w
                        && (y as usize) < h
                        && on(x as usize, y as usize)
                });
                if clear {
                    points.push((x, y));
                }
                x += step;
            }
            y += step;
        }
        if points.len() >= 12 {
            break;
        }
    }
    if points.is_empty() {
        return None;
    }
    Some((points, [l as f64, t as f64, r as f64, b as f64]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_lie_in_the_outline_and_off_its_edge() {
        let size = (200, 100);
        let disc = |x: i32, y: i32| (x - 120).pow(2) + (y - 50).pow(2) <= 30 * 30;
        let mask: Vec<u8> = (0..100)
            .flat_map(|y| (0..200).map(move |x| if disc(x, y) { 255 } else { 0 }))
            .collect();
        let (points, area) = inside(&mask, size).unwrap();
        assert!((30..=80).contains(&points.len()), "{}", points.len());
        assert!(
            points
                .iter()
                .all(|p| (p.0 - 120.0).hypot(p.1 - 50.0) < 29.0)
        );
        assert_eq!(area, [90.0, 20.0, 151.0, 81.0]);
        assert!(inside(&vec![0; 20_000], size).is_none());
        // A line two pixels wide still has some.
        let line: Vec<u8> = (0..20_000)
            .map(|i| {
                if (40..42).contains(&(i / 200)) {
                    255
                } else {
                    0
                }
            })
            .collect();
        assert!(!inside(&line, size).unwrap().0.is_empty());
    }
}
