//! A clip's frames through a model that keeps the contract of [`crate::models::pictures`]: read as they are seen, given in
//! parts the model can hold, and put together again. Of a removal only what lies under the mask is taken; every other pixel
//! stays as it was. The parts of a cut-out and of a larger picture go evenly from one to the next.
use std::path::Path;

use ovs_media::{PicturesIn, PicturesOut, Pixels, TempDir};
use ovs_project::AssetKind;

use super::{Found, ffmpeg, unless_cancelled};
use crate::jobs::{JobCtx, JobError};
use crate::models::Models;
use crate::models::pictures::{self, Ask, CUT_OUT, REMOVE_OBJECT, UPSCALE};
use crate::models::recipe::Recipe;

/// The most frames of a part, whatever the model says.
const MOST: usize = 240;
/// The most bytes a part is as RGB: a model's adapter often has it all in memory.
const MOST_BYTES: usize = 1_500_000_000;
/// What two parts share.
const SHARED: usize = 16;
/// The soft edge of what is pasted, in pixels each way.
const SOFT: usize = 3;

/// The frames of a clip a tool works on.
pub(super) struct Range {
    size: (u32, u32),
    /// The first one, on the file's grid.
    pub first: i64,
    pub frames: usize,
}

pub(super) fn range(f: &Found) -> Range {
    let size = (f.src_size.0 as u32, f.src_size.1 as u32);
    if f.src_kind == AssetKind::Image {
        return Range {
            size,
            first: 0,
            frames: 1,
        };
    }
    let (from, to) = f.mask_range();
    Range {
        size,
        first: (from * f.fps).round() as i64,
        frames: (((to - from) * f.fps).round() as usize).max(1),
    }
}

/// The parts of `n` frames for a model that takes `most`: (first frame, how many of it the part before had, frames).
fn parts(n: usize, most: usize) -> Vec<(usize, usize, usize)> {
    let shared = SHARED.min(most / 4);
    let mut out = vec![];
    let mut done = 0;
    while done < n {
        let back = if done == 0 { 0 } else { shared };
        let frames = (n - done + back).min(most);
        out.push((done - back, back, frames));
        done += frames - back;
    }
    out
}

/// `size`: of the larger of what goes in and what comes out.
fn most(r: &Recipe, size: (u32, u32)) -> usize {
    let fit = (MOST_BYTES / Pixels::Rgb.bytes(size).max(1)).max(1);
    pictures::most_frames(r).unwrap_or(MOST).min(MOST).min(fit)
}

/// The clip's frames in RGB as they are seen; the last one stands where the file ends before.
async fn source(f: &Found, over: &Range) -> Result<PicturesIn, JobError> {
    let colours = ovs_media::probe(&f.src_path)
        .await
        .map_err(JobError::failed)?
        .colours();
    let size = format!("w={}:h={}", over.size.0, over.size.1);
    let read = colours.read(Some(&size)).map_err(JobError::failed)?;
    let n = over.frames as i64;
    let mut args: Vec<std::ffi::OsString> = ovs_media::KEEP_FILTERS.map(Into::into).into();
    let vf = if f.src_kind == AssetKind::Image {
        args.extend(["-i".into(), f.src_path.clone().into()]);
        read
    } else {
        let grid = ovs_media::read_shown(&f.src_path, over.first, n + 2, f.fps)
            .await
            .map_err(JobError::failed)?;
        args.extend(["-ss".into(), grid.ss.into(), "-t".into(), grid.t.into()]);
        args.extend(["-i".into(), f.src_path.clone().into()]);
        let mut vf = grid.filters;
        vf.push(read);
        vf.push("setpts=PTS-STARTPTS".into());
        vf.join(",")
    };
    args.extend([
        "-vf".into(),
        vf.into(),
        "-frames:v".into(),
        n.to_string().into(),
    ]);
    args.extend(["-fps_mode", "passthrough"].map(Into::into));
    PicturesIn::open(args, over.size, Pixels::Rgb).map_err(JobError::failed)
}

/// The next picture of `from`, which has it.
async fn next(from: &mut PicturesIn, what: &str) -> Result<Vec<u8>, JobError> {
    (from.next().await.map_err(JobError::failed)?)
        .ok_or_else(|| JobError::failed(format!("{what} ended before its last frame")))
}

/// How far the mask is grown before the model sees it: no rim of the object is left. More on a large picture.
fn grow_by((w, h): (u32, u32)) -> usize {
    (w.max(h) as usize / 240).max(8)
}

/// Sums in a window of `by` each way along lines of `len` values `step` apart, through `each(line, place, sum, count)`.
fn windows(
    from: &[u8],
    (w, h): (usize, usize),
    down: bool,
    by: usize,
    mut each: impl FnMut(usize, u32, u32),
) {
    let (lines, len, step, line) = if down { (w, h, w, 1) } else { (h, w, 1, w) };
    for l in 0..lines {
        let at = |i: usize| l * line + i * step;
        let mut sum: u32 = (0..by.min(len)).map(|i| u32::from(from[at(i)])).sum();
        for i in 0..len {
            if i + by < len {
                sum += u32::from(from[at(i + by)]);
            }
            if i > by {
                sum -= u32::from(from[at(i - by - 1)]);
            }
            let count = (i + by).min(len - 1) + 1 - i.saturating_sub(by);
            each(at(i), sum, count as u32);
        }
    }
}

/// `mask` as black and white, grown by `by` pixels each way.
fn grown(mask: &[u8], size: (usize, usize), by: usize) -> Vec<u8> {
    let mut on: Vec<u8> = mask.iter().map(|v| u8::from(*v >= 128)).collect();
    for down in [false, true] {
        let mut next = vec![0; on.len()];
        windows(&on, size, down, by, |i, sum, _| next[i] = u8::from(sum > 0));
        on = next;
    }
    on.iter().map(|v| v * 255).collect()
}

/// `mask` with a soft edge.
fn softened(mask: &[u8], size: (usize, usize)) -> Vec<u8> {
    let mut soft = mask.to_vec();
    for down in [false, true] {
        let mut next = vec![0; soft.len()];
        windows(&soft, size, down, SOFT, |i, sum, n| {
            next[i] = ((sum + n / 2) / n) as u8
        });
        soft = next;
    }
    soft
}

/// `clean` over `source` where `mask` is, with a soft edge.
fn paste(source: &mut [u8], clean: &[u8], mask: &[u8], size: (usize, usize)) {
    let soft = softened(mask, size);
    let under = source
        .as_chunks_mut::<3>()
        .0
        .iter_mut()
        .zip(clean.as_chunks::<3>().0);
    for ((s, c), a) in under.zip(soft).filter(|(_, a)| *a > 0) {
        for (s, c) in s.iter_mut().zip(c) {
            let (v, a) = (u32::from(*s), u32::from(a));
            *s = ((v * (255 - a) + u32::from(*c) * a + 127) / 255) as u8;
        }
    }
}

fn wide(size: (u32, u32)) -> (usize, usize) {
    (size.0 as usize, size.1 as usize)
}

/// The share of `span` that frames `from..to` of `n` are.
fn share((a, b): (f64, f64), from: usize, to: usize, n: usize) -> (f64, f64) {
    let at = |k: usize| a + (b - a) * k as f64 / n as f64;
    (at(from), at(to))
}

/// Has `r` take what `mask` (a video or a picture over the same frames, white on it) shows out of the clip, and writes the
/// whole picture to `dest` without loss.
#[allow(clippy::too_many_arguments)]
pub(super) async fn remove(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    f: &Found,
    mask: &Path,
    work: &Path,
    dest: &Path,
    span: (f64, f64),
) -> Result<(), JobError> {
    let over = range(f);
    let (size, n) = (over.size, over.frames);
    let by = grow_by(size);
    let put =
        |file: &Path, as_| PicturesOut::create(file, size, as_, f.fps).map_err(JobError::failed);
    let mut frames = source(f, &over).await?;
    let fitted = format!("scale={}:{}:flags=neighbor", size.0, size.1);
    let args = vec![
        "-i".into(),
        mask.into(),
        "-vf".into(),
        fitted.into(),
        "-fps_mode".into(),
        "passthrough".into(),
    ];
    let mut masks = PicturesIn::open(args, size, Pixels::Grey).map_err(JobError::failed)?;
    let mut whole = put(dest, Pixels::Rgb)?;
    // The last frames as they were cleaned: the next part begins with them.
    let mut kept: Vec<Vec<u8>> = vec![];
    // Where the object was last, for a mask that ends before the picture does.
    let mut last = vec![0; Pixels::Grey.bytes(size)];
    let all = parts(n, most(r, size));
    let shared = all.get(1).map_or(0, |p| p.1);
    for (i, (first, back, count)) in all.into_iter().enumerate() {
        let part = TempDir::at(work.join(format!("part-{i}"))).map_err(JobError::failed)?;
        let (video, hides) = (part.path().join("video.mkv"), part.path().join("mask.mkv"));
        let hidden = unless_cancelled(ctx, async {
            let (mut v, mut h) = (put(&video, Pixels::Rgb)?, put(&hides, Pixels::Grey)?);
            let mut hidden = false;
            let nothing = vec![0; last.len()];
            for picture in &kept {
                v.write(picture).await.map_err(JobError::failed)?;
                h.write(&nothing).await.map_err(JobError::failed)?;
            }
            for _ in back..count {
                let picture = next(&mut frames, "the clip").await?;
                if let Some(now) = masks.next().await.map_err(JobError::failed)? {
                    last = grown(&now, wide(size), by);
                }
                hidden |= last.contains(&255);
                v.write(&picture).await.map_err(JobError::failed)?;
                h.write(&last).await.map_err(JobError::failed)?;
            }
            v.finish().await.map_err(JobError::failed)?;
            h.finish().await.map_err(JobError::failed)?;
            Ok(hidden)
        })
        .await?;
        let made = if hidden {
            let ask = Ask {
                job: REMOVE_OBJECT,
                video: &video,
                mask: Some(&hides),
                size,
                wanted: size,
                frames: count,
            };
            let span = share(span, first + back, first + count, n);
            Some(pictures::run(m, ctx, r, &ask, &part.path().join("out"), span).await?)
        } else {
            None
        };
        unless_cancelled(ctx, async {
            let mut clean = match &made {
                Some(file) => Some(pictures::pictures_of(file, size).await?),
                None => None,
            };
            let mut sources =
                PicturesIn::of(&video, size, Pixels::Rgb).map_err(JobError::failed)?;
            let mut hides = PicturesIn::of(&hides, size, Pixels::Grey).map_err(JobError::failed)?;
            kept.clear();
            for k in 0..count {
                let mut picture = next(&mut sources, "a part of the clip").await?;
                let mask = next(&mut hides, "a part of the mask").await?;
                let clean = match &mut clean {
                    Some(c) => Some(next(c, "the model's video").await?),
                    None => None,
                };
                if k < back {
                    continue;
                }
                if let Some(clean) = clean {
                    picture = tokio::task::spawn_blocking(move || {
                        paste(&mut picture, &clean, &mask, wide(size));
                        picture
                    })
                    .await
                    .map_err(JobError::failed)?;
                }
                whole.write(&picture).await.map_err(JobError::failed)?;
                if k + shared >= count {
                    kept.push(picture);
                }
            }
            Ok(())
        })
        .await?;
    }
    unless_cancelled(ctx, async {
        whole.finish().await.map_err(JobError::failed)
    })
    .await
}

/// Has `r` cut the clip's main subject out, and writes how much of it each pixel is to `dest` (grey, without loss).
pub(super) async fn cut_out(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    f: &Found,
    work: &Path,
    dest: &Path,
    span: (f64, f64),
) -> Result<(), JobError> {
    let as_ = (CUT_OUT, range(f).size, Pixels::Grey);
    evenly(m, ctx, r, f, as_, work, dest, span).await
}

/// Has `r` make the clip's picture `wanted` large, and writes it to `dest` without loss.
#[allow(clippy::too_many_arguments)]
pub(super) async fn larger(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    f: &Found,
    wanted: (u32, u32),
    work: &Path,
    dest: &Path,
    span: (f64, f64),
) -> Result<(), JobError> {
    evenly(
        m,
        ctx,
        r,
        f,
        (UPSCALE, wanted, Pixels::Rgb),
        work,
        dest,
        span,
    )
    .await
}

/// The clip's frames through `r` for `job`, which gives pictures of the size `wanted`; where two parts meet the one goes evenly
/// into the other.
#[allow(clippy::too_many_arguments)]
async fn evenly(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    f: &Found,
    (job, wanted, kept_as): (&'static str, (u32, u32), Pixels),
    work: &Path,
    dest: &Path,
    span: (f64, f64),
) -> Result<(), JobError> {
    let over = range(f);
    let (size, n) = (over.size, over.frames);
    let put = |file: &Path, size, as_| {
        PicturesOut::create(file, size, as_, f.fps).map_err(JobError::failed)
    };
    let mut frames = source(f, &over).await?;
    let mut whole = put(dest, wanted, kept_as)?;
    let all = parts(n, most(r, wanted));
    let shared = all.get(1).map_or(0, |p| p.1);
    // The last frames of a part: as they came, and what was made of them.
    let (mut kept, mut ends): (Vec<Vec<u8>>, Vec<Vec<u8>>) = (vec![], vec![]);
    for (i, (first, back, count)) in all.into_iter().enumerate() {
        let part = TempDir::at(work.join(format!("part-{i}"))).map_err(JobError::failed)?;
        let video = part.path().join("video.mkv");
        unless_cancelled(ctx, async {
            let mut v = put(&video, size, Pixels::Rgb)?;
            for picture in &kept {
                v.write(picture).await.map_err(JobError::failed)?;
            }
            kept.clear();
            for k in back..count {
                let picture = next(&mut frames, "the clip").await?;
                v.write(&picture).await.map_err(JobError::failed)?;
                if k + shared >= count {
                    kept.push(picture);
                }
            }
            v.finish().await.map_err(JobError::failed)
        })
        .await?;
        let ask = Ask {
            job,
            video: &video,
            mask: None,
            size,
            wanted,
            frames: count,
        };
        let at = share(span, first + back, first + count, n);
        let made = pictures::run(m, ctx, r, &ask, &part.path().join("out"), at).await?;
        let more = first + count < n;
        unless_cancelled(ctx, async {
            let mut from = pictures::pictures_of(&made, wanted).await?;
            let before = std::mem::take(&mut ends);
            for k in 0..count {
                let mut picture = next(&mut from, "the model's video").await?;
                if kept_as == Pixels::Grey {
                    picture = picture.as_chunks::<3>().0.iter().map(|p| p[1]).collect();
                }
                if let Some(was) = before.get(k) {
                    // Evenly from the part before to this one.
                    let (a, of) = (k as u32 + 1, back as u32 + 1);
                    for (now, was) in picture.iter_mut().zip(was) {
                        *now = ((u32::from(*now) * a + u32::from(*was) * (of - a) + of / 2) / of)
                            as u8;
                    }
                }
                if more && k + shared >= count {
                    ends.push(picture);
                } else {
                    whole.write(&picture).await.map_err(JobError::failed)?;
                }
            }
            Ok(())
        })
        .await?;
    }
    unless_cancelled(ctx, async {
        whole.finish().await.map_err(JobError::failed)
    })
    .await
}

/// The one picture of `file` as a PNG.
pub(super) async fn still(ctx: &JobCtx, file: &Path, png: &Path) -> Result<(), JobError> {
    let args = ["-i".into(), file.into(), "-frames:v".into(), "1".into()];
    unless_cancelled(ctx, ffmpeg(&args, png)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_share_frames_and_cover_every_one() {
        assert_eq!(parts(1, 240), [(0, 0, 1)]);
        assert_eq!(parts(240, 240), [(0, 0, 240)]);
        assert_eq!(parts(241, 240), [(0, 0, 240), (224, 16, 17)]);
        assert_eq!(parts(20, 8), [(0, 0, 8), (6, 2, 8), (12, 2, 8)]);
        for (n, most) in [(77, 5), (500, 81), (17, 16), (9, 1), (9, 3)] {
            let mut seen = 0;
            for (first, back, frames) in parts(n, most) {
                assert!(frames <= most && first + back == seen && frames > back);
                seen = first + frames;
            }
            assert_eq!(seen, n);
        }
    }

    #[test]
    fn a_mask_grows_every_way_and_stops_at_the_sides() {
        let (w, h) = (20, 12);
        let mut mask = vec![0; w * h];
        mask[5 * w + 1] = 200;
        mask[5 * w + 10] = 100; // not on
        let g = grown(&mask, (w, h), 3);
        for y in 0..h {
            for x in 0..w {
                let on = x <= 4 && (2..=8).contains(&y);
                assert_eq!(g[y * w + x], if on { 255 } else { 0 }, "{x},{y}");
            }
        }
    }

    #[test]
    fn only_what_is_masked_changes_and_its_edge_is_soft() {
        let (w, h) = (40, 1);
        let mask: Vec<u8> = (0..w).map(|x| if x >= 20 { 255 } else { 0 }).collect();
        let mut s = vec![10; w * 3];
        paste(&mut s, &vec![210; w * 3], &mask, (w, h));
        let at = |x: usize| s[x * 3];
        assert!(
            (0..17).all(|x| at(x) == 10) && (23..40).all(|x| at(x) == 210),
            "{s:?}"
        );
        assert!((17..23).all(|x| at(x) < at(x + 1)), "{s:?}");
    }
}
