//! Follow object: the person's own models do the seeing. One that makes masks (`segment`) outlines what was pointed at;
//! one the person's agent brought (`track-points`, [`crate::models::points`]) follows points inside the outline. The path
//! made of them is OVS's own: the move, size and turn most of the points agree on.
use std::path::Path;
use std::sync::Arc;

use ovs_media::track::{Followed, follow_points};
use ovs_media::{TempDir, grid_read_led, lead_of, picture_facts};
use serde_json::{Map, json};

use crate::errors::ApiResult;
use crate::jobs::{JobCtx, JobError};
use crate::models::Models;
use crate::models::contract;
use crate::models::points::{self, Ask};
use crate::models::recipe::{Recipe, check_inputs};
use crate::vfx::{Found, engine, ffmpeg, pick_model, unless_cancelled};

/// What the outline is asked of: any model that finds a thing pointed at in a picture.
const SEGMENT: &str = "segment";

/// The two models.
pub struct Followers {
    points: Recipe,
    outline: Recipe,
}

/// The installed ones, or 409 `NeedsModel` for the first that is missing.
pub fn pick(m: &Models) -> ApiResult<Followers> {
    Ok(Followers {
        points: contract::pick(m, points::TRACK_POINTS)?,
        outline: outliner(m)?,
    })
}

/// The installed model that outlines: any with `segment` that can be told where the thing is as OVS says it (`source`, and
/// `box` or `points`: the inputs of SAM 2.1's recipe), of several the one installed last. Without one, 409 `NeedsModel`
/// that names SAM 2.1.
fn outliner(m: &Models) -> ApiResult<Recipe> {
    let has =
        |r: &Recipe, id: &str, kind: &str| r.inputs.iter().any(|i| i.id == id && i.kind == kind);
    contract::newest(m, SEGMENT, |r| {
        has(r, "source", "asset") && has(r, "box", "text") && has(r, "points", "text")
    })
    .map_or_else(|| pick_model(m, "sam-mask"), Ok)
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
    unless_cancelled(ctx, cut(&f.src_path, f.fps, over, size, &video)).await?;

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
    let told = match hint {
        Hint::Box([a, b, c, d]) => {
            let whole = format!(
                "{:.5},{:.5},{:.5},{:.5}",
                a / w,
                b / h,
                (c - a) / w,
                (d - b) / h
            );
            ("box", whole)
        }
        Hint::Point(x, y) => ("points", format!("{:.5},{:.5}", x / w, y / h)),
    };
    let given = Map::from_iter([
        ("source".into(), json!(f.clip.asset)),
        (told.0.into(), json!(told.1)),
    ]);
    let mut inputs = check_inputs(&with.outline, &given).map_err(JobError::failed)?;
    // As every asset input reaches an adapter.
    inputs["source"] = json!({ "asset": f.clip.asset, "path": picture.to_string_lossy() });
    let made = engine(
        m,
        ctx,
        &with.outline,
        &dir.join("outline"),
        inputs.into(),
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
    let (fw, fh) = (f64::from(size.0), f64::from(size.1));
    let (sx, sy) = (w / fw, h / fh);
    let area = [l / fw, t / fh, r / fw, b / fh];
    Ok(follow_points(at, over.0, &given, area, h / w, over)
        .map(|p| (p, [l * sx, t * sy, r * sx, b * sy])))
}

/// Exactly the source frames `[a, b)` as a lossless video of `size`; the last frame stands where the file ends before.
async fn cut(
    src: &Path,
    fps: f64,
    (a, b): (i64, i64),
    size: (u32, u32),
    dest: &Path,
) -> Result<(), JobError> {
    let n = b - a;
    let sparse = picture_facts(src).is_some_and(|f| f.sparse);
    let grid = grid_read_led(a, n + 2, fps, lead_of(sparse, fps));
    let mut vf = grid.filters;
    vf.push(format!("scale={}:{}:flags=area", size.0, size.1));
    vf.push("format=yuv420p".into());
    vf.push(format!("tpad=stop_mode=clone:stop={n}"));
    vf.push("setpts=PTS-STARTPTS".into());
    let mut args: Vec<std::ffi::OsString> = ovs_media::KEEP_FILTERS.map(Into::into).into();
    args.extend([
        "-ss".into(),
        grid.ss.into(),
        "-t".into(),
        grid.t.into(),
        "-i".into(),
        src.into(),
        "-map".into(),
        "0:v:0".into(),
        "-an".into(),
        "-vf".into(),
        vf.join(",").into(),
        "-frames:v".into(),
        n.to_string().into(),
        "-c:v".into(),
        "ffv1".into(),
    ]);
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

    fn run(args: &[&str]) -> Vec<u8> {
        let ff = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
        let o = std::process::Command::new(ff)
            .args(["-nostdin", "-y", "-loglevel", "error"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        o.stdout
    }

    /// A file joined from two parts of other sizes, every frame 8 lighter than the one before: a tracker gets each frame
    /// once and in its place. ffmpeg built its filters again at the change, and copies of one frame stood for the rest.
    #[tokio::test]
    async fn a_size_that_changes_part_way_keeps_every_frame() {
        let dir = std::env::temp_dir().join(format!("ovs-cut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let at = |n: &str| dir.join(n).to_str().unwrap().to_string();
        let mut joined = vec![];
        for (size, from) in [("320x180", 0), ("160x90", 12)] {
            let grey = format!(
                "color=gray:s={size}:r=30,format=gray,geq=lum='16+(N+{from})*8',format=yuvj420p"
            );
            joined.extend(run(&[
                "-f",
                "lavfi",
                "-i",
                &grey,
                "-frames:v",
                "12",
                "-c:v",
                "mjpeg",
                "-q:v",
                "2",
                "-f",
                "rawvideo",
                "-",
            ]));
        }
        std::fs::write(at("joined.mjpeg"), joined).unwrap();
        let times = "setts=ts=N/(30*TB):duration=1/(30*TB)";
        let src = at("두 크기.mkv");
        run(&[
            "-f",
            "mjpeg",
            "-framerate",
            "30",
            "-i",
            &at("joined.mjpeg"),
            "-c",
            "copy",
            "-bsf:v",
            times,
            &src,
        ]);
        let dest = dir.join("cut.mkv");
        (cut(Path::new(&src), 30.0, (3, 22), (160, 90), &dest).await).unwrap();
        let shown = run(&[
            "-i",
            &at("cut.mkv"),
            "-vf",
            "crop=2:2:20:20,scale=1:1,format=gray",
            "-f",
            "rawvideo",
            "-",
        ]);
        let _ = std::fs::remove_dir_all(&dir);
        let frames: Vec<i64> = (shown.iter())
            .map(|v| (i64::from(*v) - 16 + 4).div_euclid(8))
            .collect();
        assert_eq!(frames, (3..22).collect::<Vec<i64>>(), "{shown:?}");
    }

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
