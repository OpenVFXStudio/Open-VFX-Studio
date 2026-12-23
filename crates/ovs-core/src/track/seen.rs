//! Where the one to keep in the frame is, in the file's own pixels: found by words in every shot or pointed at in one, and
//! outlined through it by the person's own models (`detect`, `segment`); or an area followed by the picture itself, with
//! no model. The models get ten pictures a second of all clips at once, so each is loaded once.
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;

use ovs_media::track::{FollowReq, Progress, follow_area};
use ovs_media::{TempDir, frame_pattern, read_shown};
use ovs_project::AssetKind;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::follow::{ABOUT, At, Method, about, refused};
use super::reframe::{Keep, SourceShot, Watched, source_at};
use super::steady::Steadying;
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{JobCtx, JobError};
use crate::models::Models;
use crate::models::recipe::Recipe;
use crate::vfx::{Found, engine, geometry, pick_model, unless_cancelled};

/// Where they are on a frame of the file: across, the middle of their upper half; up and down, the middle of all that is
/// seen of them, and their upper and lower end.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Spot {
    pub x: f64,
    pub y: f64,
    pub top: f64,
    pub bottom: f64,
}

/// A frame of the file that was looked at.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Seen {
    pub f: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Spot>,
}

/// Where they are on frame `f`: between two frames looked at, on the line between them; `None` where they were not seen.
pub(super) fn at(seen: &[Seen], f: i64) -> Option<Spot> {
    let i = seen.partition_point(|s| s.f <= f);
    let before = seen.get(i.checked_sub(1)?)?;
    let a = before.at?;
    if before.f == f {
        return Some(a);
    }
    let after = seen.get(i)?;
    let b = after.at?;
    let t = (f - before.f) as f64 / (after.f - before.f) as f64;
    let on = |a: f64, b: f64| a + (b - a) * t;
    Some(Spot {
        x: on(a.x, b.x),
        y: on(a.y, b.y),
        top: on(a.top, b.top),
        bottom: on(a.bottom, b.bottom),
    })
}

/// Who is looked for, and with what.
pub(super) enum Who {
    Words {
        words: String,
        finder: Box<Recipe>,
        outline: Box<Recipe>,
    },
    Pointed(Pointed),
}

pub(super) struct Pointed {
    /// In the file's pixels as the clip shows them (steadied, unless `raw`): left, top, right, bottom.
    area: [f64; 4],
    /// It was one point.
    point: bool,
    raw: bool,
    /// The file's frame it was pointed at on.
    at: i64,
    /// None: by the picture itself.
    outline: Option<Box<Recipe>>,
}

impl Who {
    /// 409 `NeedsModel` for the first model that is missing; 409 `OutsideClip` for a place that is not on the picture.
    pub fn of(m: &Models, keep: &Keep, f: &Found, frame: Option<i64>) -> ApiResult<Who> {
        // With their folder away they would all seem to be missing.
        let models = || crate::models::folder::use_in(&m.paths.home);
        match keep {
            Keep::Find(words) => {
                models()?;
                Ok(Who::Words {
                    words: words.clone(),
                    finder: Box::new(pick_model(m, "detect")?),
                    outline: Box::new(pick_model(m, "sam-mask")?),
                })
            }
            Keep::At {
                at,
                picture,
                method,
            } => {
                let outline = match method {
                    Method::Object => {
                        models()?;
                        Some(Box::new(pick_model(m, "sam-mask")?))
                    }
                    Method::Area => None,
                };
                let frame = frame.ok_or_else(|| {
                    ApiError::invalid("atSec: the time it was pointed at is required")
                })?;
                Ok(Who::Pointed(Pointed {
                    area: in_file(f, at, *picture, frame).ok_or_else(|| {
                        ApiError::new(
                            axum::http::StatusCode::CONFLICT,
                            "OutsideClip",
                            "That is not on the clip's picture. Point at something on the clip.",
                        )
                    })?,
                    point: matches!(at, At::Point(..)),
                    raw: *picture,
                    at: source_at(f, frame),
                    outline,
                }))
            }
            Keep::Whole { .. } => Err(ApiError::invalid("nobody is looked for")),
        }
    }

    pub fn has_models(&self) -> bool {
        !matches!(self, Who::Pointed(Pointed { outline: None, .. }))
    }
}

/// What was pointed at, in the file's pixels as the clip shows them. A mere point is the middle of an area about it.
fn in_file(f: &Found, at: &At, picture: bool, frame: i64) -> Option<[f64; 4]> {
    let ((w, h), (ow, oh)) = (f.src_size, f.out_size);
    if picture {
        return Some(match at {
            At::Box(r) => [r.x * w, r.y * h, (r.x + r.w) * w, (r.y + r.h) * h],
            At::Point(x, y) => {
                let half = ABOUT * w / 2.0;
                [x * w - half, y * h - half, x * w + half, y * h + half]
            }
        });
    }
    let place = f.place_at(Some(frame as f64 / f.fps));
    match at {
        At::Box(r) => geometry::box_to_source((r.x, r.y, r.w, r.h), &place, f.out_size, f.src_size),
        At::Point(x, y) => {
            let (px, py) = geometry::to_source((*x, *y), &place, f.out_size, f.src_size)?;
            let r = about(*x, *y, ABOUT, ABOUT * ow / oh);
            let b = geometry::box_to_source((r.x, r.y, r.w, r.h), &place, f.out_size, f.src_size)?;
            // As large as that is there, with the point itself in its middle.
            let (rx, ry) = ((b[2] - b[0]) / 2.0, (b[3] - b[1]) / 2.0);
            Some([px - rx, py - ry, px + rx, py + ry])
        }
    }
}

/// Pictures a second the models look at.
const PICTURES: f64 = 10.0;
/// Their longest side.
const SIDE: f64 = 768.0;
/// Masks are measured at this share of it: a middle is found far finer than a pixel all the same.
const COARSE: u32 = 4;
/// Less than this share of what is seen of them as a rule: hidden, or taken for something else.
const LEAST: f64 = 0.2;
/// Another one counts from this share of the size of the one followed.
const OTHER: f64 = 0.4;

/// One clip's pictures: the file's frames `from`, `from + step`…, under the numbers from `first` on.
struct Pictures {
    first: usize,
    from: i64,
    step: i64,
    count: usize,
    size: (u32, u32),
}

impl Pictures {
    /// The numbers of those in a shot.
    fn of(&self, s: &SourceShot) -> (usize, usize) {
        let k = |f: i64| {
            let k = (f - self.from).max(0) as u64;
            (k.div_ceil(self.step as u64) as usize).min(self.count)
        };
        (self.first + k(s.from), self.first + k(s.to))
    }

    fn frame(&self, number: usize) -> i64 {
        self.from + (number - self.first) as i64 * self.step
    }
}

/// One shot in which somebody is followed.
struct Part {
    clip: usize,
    shot: usize,
    /// Its pictures `[from, to)`.
    from: usize,
    to: usize,
}

/// A box in a picture's pixels.
type Rect = [f64; 4];
fn area_of(b: &Rect) -> f64 {
    (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0)
}
/// The share of the smaller one that lies in the other.
fn together(a: &Rect, b: &Rect) -> f64 {
    let both = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    area_of(&both) / area_of(a).min(area_of(b)).max(1e-9)
}

/// Fills in what is seen in the shots of `watched` (one for each of `clips`) that are asked about.
pub(super) async fn watch(
    m: &Arc<Models>,
    ctx: &JobCtx,
    who: &Who,
    clips: &[Found],
    watched: &mut [Watched],
    span: (f64, f64),
) -> Result<(), JobError> {
    let part = |a: f64, b: f64| {
        let wide = span.1 - span.0;
        (span.0 + a * wide, span.0 + b * wide)
    };
    if let Who::Pointed(p) = who
        && p.outline.is_none()
    {
        return by_the_picture(ctx, p, &clips[0], &mut watched[0], span).await;
    }
    let work = TempDir::new_in(&clips[0].dir.join("cache"), "reframe")
        .await
        .map_err(JobError::failed)?;
    let dir = work.path().join("pictures");
    std::fs::create_dir_all(&dir).map_err(JobError::failed)?;
    let mut all: Vec<Pictures> = vec![];
    let mut parts: Vec<Part> = vec![];
    for (n, (f, w)) in clips.iter().zip(watched.iter()).enumerate() {
        let first = all.last().map_or(0, |p| p.first + p.count);
        let pictures = pictures(ctx, f, &w.shots, who, first, &dir).await?;
        for (i, s) in w.shots.iter().enumerate().filter(|(_, s)| !s.other) {
            let (from, to) = pictures.of(s);
            if to > from {
                parts.push(Part {
                    clip: n,
                    shot: i,
                    from,
                    to,
                });
            }
        }
        all.push(pictures);
        ctx.progress(part(0.0, 0.1 * (n + 1) as f64 / clips.len() as f64).1);
    }

    // Where each part starts: the picture, and what is told of the one to follow there.
    let mut begins: Vec<Option<Value>> = vec![];
    let mut looked: Vec<(usize, Vec<Rect>)> = vec![];
    let outline = match who {
        Who::Words {
            words,
            finder,
            outline,
        } => {
            looked = find(m, ctx, finder, words, &parts, &dir, part(0.1, 0.35)).await?;
            for p in &parts {
                let size = all[p.clip].size;
                let best = (looked.iter())
                    .filter(|(n, _)| (p.from..p.to).contains(n))
                    .flat_map(|(n, boxes)| boxes.iter().map(move |b| (*n, b)))
                    .max_by(|a, b| liked(a.1, size).total_cmp(&liked(b.1, size)));
                begins.push(
                    best.map(|(n, b)| json!({ "from": p.from, "to": p.to, "at": n, "box": b })),
                );
            }
            outline
        }
        Who::Pointed(p) => {
            let Some(outline) = &p.outline else {
                return Ok(());
            };
            let (f, pictures) = (&clips[0], &all[0]);
            let steadying = Steadying::of(f, (p.at, p.at + 1));
            let area = if p.raw {
                p.area
            } else {
                steadying.box_to_file(p.at, p.area)
            };
            let k = (
                f64::from(pictures.size.0) / f.src_size.0,
                f64::from(pictures.size.1) / f.src_size.1,
            );
            let b = [area[0] * k.0, area[1] * k.1, area[2] * k.0, area[3] * k.1];
            for part in &parts {
                let n = ((p.at - pictures.from) / pictures.step).max(0) as usize + pictures.first;
                let mut v = json!({ "from": part.from, "to": part.to, "at": n.clamp(part.from, part.to - 1) });
                if p.point {
                    v["points"] = json!([{ "x": (b[0] + b[2]) / 2.0, "y": (b[1] + b[3]) / 2.0, "keep": true }]);
                } else {
                    v["box"] = json!(b);
                }
                begins.push(Some(v));
            }
            outline
        }
    };
    let asked: Vec<&Value> = begins.iter().flatten().collect();
    if asked.is_empty() {
        return Ok(());
    }
    let out = work.path().join("outline");
    let inputs = json!({ "pictures": dir.to_string_lossy(), "parts": asked });
    engine(m, ctx, outline, &out, inputs, part(0.35, 0.97)).await?;

    for (p, _) in parts.iter().zip(&begins).filter(|(_, b)| b.is_some()) {
        let (f, pictures) = (&clips[p.clip], &all[p.clip]);
        let masks = outlines(ctx, &out, p, pictures.size, work.path()).await?;
        let (w, h) = (f64::from(pictures.size.0), f64::from(pictures.size.1));
        let (kx, ky) = (f.src_size.0 / w, f.src_size.1 / h);
        let seen: Vec<Seen> = (masks.iter().enumerate())
            .map(|(i, o)| Seen {
                f: pictures.frame(p.from + i),
                at: o.map(|o| Spot {
                    x: o.middle.0 * kx,
                    y: o.middle.1 * ky,
                    top: o.around[1] * ky,
                    bottom: o.around[3] * ky,
                }),
            })
            .collect();
        let shot = &mut watched[p.clip].shots[p.shot];
        if seen.iter().all(|s| s.at.is_none()) {
            continue;
        }
        shot.seen = seen;
        for (n, boxes) in looked.iter().filter(|(n, _)| (p.from..p.to).contains(n)) {
            let Some(Some(o)) = masks.get(n - p.from) else {
                continue;
            };
            let far = boxes.iter().filter(|b| {
                together(b, &o.around) < 0.5 && area_of(b) > OTHER * area_of(&o.around)
            });
            shot.others.extend(far.map(|b| {
                let mid = ((b[0] + b[2]) / 2.0 * kx, (b[1] + b[3]) / 2.0 * ky);
                (pictures.frame(*n), mid.0, mid.1)
            }));
        }
    }
    Ok(())
}

/// The larger the better, and the nearer the picture's middle.
fn liked(b: &Rect, (w, _): (u32, u32)) -> f64 {
    let off = ((b[0] + b[2]) / f64::from(w) - 1.0).abs().min(1.0);
    area_of(b) * (1.0 - 0.5 * off)
}

/// Follows an area by its own pattern.
async fn by_the_picture(
    ctx: &JobCtx,
    p: &Pointed,
    f: &Found,
    w: &mut Watched,
    span: (f64, f64),
) -> Result<(), JobError> {
    let Some(shot) = w.shots.iter_mut().find(|s| !s.other) else {
        return Ok(());
    };
    let (sw, sh) = f.src_size;
    let area = if p.raw {
        p.area
    } else {
        Steadying::of(f, (p.at, p.at + 1)).box_to_file(p.at, p.area)
    };
    // What is about a point near the edge ends there.
    let area = [
        area[0].clamp(0.0, sw),
        area[1].clamp(0.0, sh),
        area[2].clamp(0.0, sw),
        area[3].clamp(0.0, sh),
    ];
    let nothing = || {
        refused(
            "NothingToHold",
            "There is too little detail there to follow. Choose a spot with an edge or a pattern, or point at the person instead.",
        )
    };
    let around = |x: f64, y: f64, size: f64| {
        let half = (area[3] - area[1]) / 2.0 * size;
        Spot {
            x,
            y,
            top: y - half,
            bottom: y + half,
        }
    };
    let mid = ((area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0);
    if f.src_kind == AssetKind::Image {
        shot.seen = vec![Seen {
            f: 0,
            at: Some(around(mid.0, mid.1, 1.0)),
        }];
        return Ok(());
    }
    let c = ctx.clone();
    let progress: Progress =
        Arc::new(move |v| c.progress(span.0 + (span.1 - span.0) * v.clamp(0.0, 1.0)));
    let cancel = ctx.cancel_token();
    let path = follow_area(FollowReq {
        src: &f.src_path,
        area: [area[0] / sw, area[1] / sh, area[2] / sw, area[3] / sh],
        at: p.at,
        range: (shot.from, shot.to),
        fps: f.fps,
        cancel: &cancel,
        progress: Some(progress),
    })
    .await?
    .ok_or_else(nothing)?;
    if path.steps.len() < 2 && shot.to - shot.from > 1 {
        return Err(refused(
            "LostAtOnce",
            "It was lost on the next frame. Choose a larger part of it, or a frame where it moves less.",
        ));
    }
    shot.seen = (path.steps.iter().enumerate())
        .map(|(i, s)| {
            let (x, y) = (s.motion).apply((mid.0 / sw - 0.5, (mid.1 - sh / 2.0) / sw));
            Seen {
                f: path.first + i as i64,
                at: Some(around((x + 0.5) * sw, y * sw + sh / 2.0, s.motion.size)),
            }
        })
        .collect();
    Ok(())
}

/// Writes one clip's pictures into `dir`, over the shots that are asked about.
async fn pictures(
    ctx: &JobCtx,
    f: &Found,
    shots: &[SourceShot],
    who: &Who,
    first: usize,
    dir: &Path,
) -> Result<Pictures, JobError> {
    let (w, h) = f.src_size;
    let k = (SIDE / w.max(h)).min(1.0);
    let even = |v: f64| ((v * k / 2.0).round() as u32).max(1) * 2;
    let size = (even(w), even(h));
    let asked = || shots.iter().filter(|s| !s.other);
    let (mut from, to) = (
        asked().map(|s| s.from).min().unwrap_or(0),
        asked().map(|s| s.to).max().unwrap_or(0),
    );
    let still = f.src_kind == AssetKind::Image;
    let step = if still {
        1
    } else {
        ((f.fps / PICTURES).round() as i64).max(1)
    };
    // The frame that was pointed at is one of them.
    if let Who::Pointed(p) = who {
        from += (p.at - from).max(0) % step;
    }
    let mut made = Pictures {
        first,
        from,
        step,
        count: ((to - from).max(0) as u64).div_ceil(step as u64) as usize,
        size,
    };
    if made.count == 0 {
        return Ok(made);
    }
    let mut args: Vec<OsString> = ["-nostdin", "-y", "-hide_banner", "-loglevel", "error"]
        .map(Into::into)
        .into();
    args.extend(ovs_media::KEEP_FILTERS.map(OsString::from));
    let mut vf = vec![];
    if !still {
        let grid = (read_shown(&f.src_path, from, to - from + 2, f.fps).await)
            .map_err(JobError::failed)?;
        args.extend(["-ss".into(), grid.ss.into(), "-t".into(), grid.t.into()]);
        vf = grid.filters;
        vf.push(format!("select='not(mod(n,{step}))'"));
    }
    vf.push(format!("scale={}:{}:flags=area", size.0, size.1));
    vf.push("format=yuvj420p".into());
    args.extend([
        "-i".into(),
        f.src_path.clone().into(),
        "-map".into(),
        "0:v:0".into(),
        "-an".into(),
        "-vf".into(),
        vf.join(",").into(),
        "-frames:v".into(),
        made.count.to_string().into(),
        "-fps_mode".into(),
        "passthrough".into(),
        "-q:v".into(),
        "2".into(),
        "-start_number".into(),
        (first + 1).to_string().into(),
        frame_pattern(dir, "%05d.jpg"),
    ]);
    let ff = ovs_media::ffmpeg_path().map_err(|e| JobError::failed(format!("ffmpeg: {e}")))?;
    let run = async {
        ovs_media::run(&ff, &args, ovs_media::RunOpts::default())
            .await
            .map_err(JobError::failed)
    };
    unless_cancelled(ctx, run).await?;
    // The file may end before its clip does.
    let there = |i: &usize| dir.join(format!("{:05}.jpg", first + i + 1)).is_file();
    made.count = (0..made.count).take_while(there).count();
    Ok(made)
}

/// The boxes round what `words` name, on three pictures of every part: whoever is meant may not be there all the time.
async fn find(
    m: &Arc<Models>,
    ctx: &JobCtx,
    finder: &Recipe,
    words: &str,
    parts: &[Part],
    dir: &Path,
    span: (f64, f64),
) -> Result<Vec<(usize, Vec<Rect>)>, JobError> {
    let mut look: Vec<usize> = (parts.iter())
        .flat_map(|p| [1, 2, 3].map(|q| p.from + (p.to - p.from) * q / 4))
        .collect();
    look.dedup();
    if look.is_empty() {
        return Ok(vec![]);
    }
    ctx.log(format!("Looking for \"{words}\"…"));
    let inputs = json!({ "pictures": dir.to_string_lossy(), "look": look, "query": words });
    let out = dir.with_file_name("find");
    let r = engine(m, ctx, finder, &out, inputs, span).await?;
    let boxes = |v: &Value| -> Vec<Rect> {
        (v["objects"].as_array().into_iter().flatten())
            .filter_map(|o| serde_json::from_value(o["box"].clone()).ok())
            .collect()
    };
    Ok((r["found"].as_array().into_iter().flatten())
        .filter_map(|v| Some((v["picture"].as_u64()? as usize, boxes(v))))
        .collect())
}

/// What is seen of them on one picture, in its pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Outline {
    middle: (f64, f64),
    around: Rect,
    area: f64,
}

/// The outlines of a part, one a picture; `None` where nothing, or far too little, is seen.
async fn outlines(
    ctx: &JobCtx,
    out: &Path,
    p: &Part,
    (w, h): (u32, u32),
    work: &Path,
) -> Result<Vec<Option<Outline>>, JobError> {
    let size = (w.div_ceil(COARSE), h.div_ceil(COARSE));
    let raw = work.join("masks.raw");
    let args: Vec<OsString> = vec![
        "-start_number".into(),
        (p.from + 1).to_string().into(),
        "-i".into(),
        frame_pattern(&out.join("mask"), "%05d.png"),
        "-frames:v".into(),
        (p.to - p.from).to_string().into(),
        "-vf".into(),
        format!("scale={}:{}:flags=area,format=gray", size.0, size.1).into(),
        "-f".into(),
        "rawvideo".into(),
    ];
    unless_cancelled(ctx, crate::vfx::ffmpeg(&args, &raw)).await?;
    let bytes = std::fs::read(&raw).map_err(JobError::failed)?;
    let one = size.0 as usize * size.1 as usize;
    let scale = (
        f64::from(w) / f64::from(size.0),
        f64::from(h) / f64::from(size.1),
    );
    let mut all: Vec<Option<Outline>> = (bytes.chunks_exact(one))
        .map(|mask| outline(mask, size.0 as usize, scale))
        .collect();
    // A thing goes out of sight after its last mask.
    all.resize(p.to - p.from, None);
    drop_scraps(&mut all);
    Ok(all)
}

fn outline(mask: &[u8], w: usize, (kx, ky): (f64, f64)) -> Option<Outline> {
    let (mut sum, mut sy) = (0.0, 0.0);
    let (mut l, mut t, mut r, mut b) = (usize::MAX, usize::MAX, 0, 0);
    for (i, v) in mask.iter().enumerate().filter(|(_, v)| **v > 0) {
        let (x, y, v) = (i % w, i / w, f64::from(*v) / 255.0);
        sum += v;
        sy += v * (y as f64 + 0.5);
        if v >= 0.5 {
            (l, t, r, b) = (l.min(x), t.min(y), r.max(x + 1), b.max(y + 1));
        }
    }
    (r > l && b > t).then(|| Outline {
        middle: (upper_middle(mask, w, sum) * kx, sy / sum * ky),
        around: [l as f64 * kx, t as f64 * ky, r as f64 * kx, b as f64 * ky],
        area: sum * kx * ky,
    })
}

/// The line that has as much of their upper half on its left as on its right: near the face, whichever way the body
/// leans, and a stretched arm hardly moves it. In the mask's pixels; `sum` is all of it.
fn upper_middle(mask: &[u8], w: usize, sum: f64) -> f64 {
    let mut columns = vec![0.0; w];
    let mut left = sum / 2.0;
    for row in mask.chunks_exact(w) {
        let all = row.iter().map(|v| f64::from(*v) / 255.0).sum::<f64>();
        if all <= 0.0 {
            continue;
        }
        let share = (left / all).min(1.0);
        for (c, v) in columns.iter_mut().zip(row) {
            *c += share * f64::from(*v) / 255.0;
        }
        left -= share * all;
        if left <= 0.0 {
            break;
        }
    }
    let mut half = columns.iter().sum::<f64>() / 2.0;
    for (x, c) in columns.iter().enumerate() {
        if *c > 0.0 && half <= *c {
            return x as f64 + half / c;
        }
        half -= c;
    }
    w as f64 / 2.0
}

fn drop_scraps(all: &mut [Option<Outline>]) {
    let mut areas: Vec<f64> = all.iter().flatten().map(|o| o.area).collect();
    areas.sort_by(f64::total_cmp);
    let Some(usual) = areas.get(areas.len() / 2).copied() else {
        return;
    };
    for o in all {
        if o.is_some_and(|o| o.area < LEAST * usual) {
            *o = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(x: f64) -> Spot {
        Spot {
            x,
            y: 5.0,
            top: 0.0,
            bottom: 10.0,
        }
    }

    #[test]
    fn between_two_pictures_they_are_on_the_line_between() {
        let on = |f: i64, x: Option<f64>| Seen { f, at: x.map(spot) };
        let seen = [
            on(10, Some(0.0)),
            on(13, Some(30.0)),
            on(16, None),
            on(19, Some(60.0)),
        ];
        let x = |f: i64| at(&seen, f).map(|s| s.x);
        assert_eq!([x(10), x(11), x(13)], [Some(0.0), Some(10.0), Some(30.0)]);
        // Not seen on one side: not known. Nor before the first or after the last.
        assert_eq!([x(14), x(16), x(17), x(9), x(20)], [None; 5]);
        assert_eq!(x(19), Some(60.0));
    }

    #[test]
    fn a_stretched_arm_hardly_moves_the_middle() {
        // A body of 4 by 10 at the left, and an arm of 12 by 1.
        let mut mask = vec![0u8; 40 * 20];
        for y in 5..15 {
            for x in 4..8 {
                mask[y * 40 + x] = 255;
            }
        }
        let body = outline(&mask, 40, (4.0, 4.0)).unwrap();
        assert_eq!(
            (body.middle, body.around),
            ((24.0, 40.0), [16.0, 20.0, 32.0, 60.0])
        );
        for x in 8..20 {
            mask[7 * 40 + x] = 255;
        }
        let with = outline(&mask, 40, (4.0, 4.0)).unwrap();
        assert_eq!(with.around[2], 80.0);
        // The box's middle went 24 px, this one 8.
        assert!(with.middle.0 - body.middle.0 < 8.0, "{:?}", with.middle);
        assert!(outline(&vec![0; 800], 40, (4.0, 4.0)).is_none());
    }

    #[test]
    fn who_leans_is_where_their_head_is() {
        // A head of 4 by 4 to the right, over a body of 12 by 10.
        let mut mask = vec![0u8; 40 * 20];
        for (rows, columns) in [(2..6, 14..18), (6..16, 4..16)] {
            for y in rows {
                mask[y * 40 + columns.start..y * 40 + columns.end].fill(255);
            }
        }
        let o = outline(&mask, 40, (1.0, 1.0)).unwrap();
        // All of them has its middle at 10.7, the head at 16.
        assert!(o.middle.0 > 11.4, "{:?}", o.middle);
        assert_eq!(o.around, [4.0, 2.0, 18.0, 16.0]);
    }

    #[test]
    fn a_scrap_of_them_counts_as_not_seen() {
        let o = |area: f64| {
            Some(Outline {
                middle: (0.0, 0.0),
                around: [0.0; 4],
                area,
            })
        };
        let mut all = vec![o(100.0), o(90.0), o(10.0), None, o(110.0), o(60.0)];
        drop_scraps(&mut all);
        let seen: Vec<bool> = all.iter().map(Option::is_some).collect();
        assert_eq!(seen, [true, true, false, false, true, true]);
    }

    #[test]
    fn the_largest_near_the_middle_is_taken() {
        let size = (768, 432);
        let (mid, edge) = ([350.0, 100.0, 450.0, 400.0], [0.0, 90.0, 110.0, 400.0]);
        assert!(liked(&mid, size) > liked(&edge, size));
        // Far larger wins from anywhere.
        assert!(liked(&[0.0, 0.0, 300.0, 432.0], size) > liked(&mid, size));
        assert_eq!(together(&mid, &[350.0, 100.0, 400.0, 400.0]), 1.0);
        assert_eq!(together(&mid, &edge), 0.0);
    }
}
