//! Makes the file a smooth clip plays ([`ovs_render::smooth`]): the source's own pictures and, from a model that keeps the
//! contract of [`crate::models::between`], the ones in between, part by part. A picture between two needs only those two,
//! so nothing shows where a part begins.
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;

use ovs_media::{PicturesIn, PicturesOut, Pixels, Probe, ProxyOpts, TempDir};
use ovs_render::smooth::{Shows, SmoothReq, file_name};

use super::change::{Look, cuts, same};
use crate::jobs::{JobCtx, JobError};
use crate::models::Models;
use crate::models::between::{self, MOST_ASKED};
use crate::models::pictures;
use crate::models::recipe::Recipe;
use crate::vfx::unless_cancelled;

/// The most of the source's pictures in a part, whatever the model says; and as RGB in bytes.
const MOST: usize = 240;
const MOST_BYTES: usize = 1_500_000_000;
/// The most bytes of a part held in memory, to be written backwards.
const HELD_BYTES: usize = 1_000_000_000;

/// What is made for a clip: every frame of `span` and what it shows of the pictures at `times`.
pub(super) struct Plan {
    pub req: SmoothReq,
    pub span: (i64, i64),
    pub info: Probe,
    pub size: (u32, u32),
    times: Vec<f64>,
    shows: Vec<Shows>,
}

impl Plan {
    /// For all `req` shows and a second more on both sides, where that asks for no model that the clip itself needs none of.
    pub async fn of(req: SmoothReq) -> ovs_media::Result<Plan> {
        let info = ovs_media::probe(&req.src).await?;
        let span = req.wanted();
        let times = ovs_media::picture_times(&req.src, &info, req.seconds(span)).await?;
        let mut p = Plan {
            shows: req.plan(span, &times),
            size: ovs_media::seen_size(&info),
            req,
            span,
            info,
            times,
        };
        if p.model_frames() > 0 {
            let own = p.req.plan(p.req.needed, &p.times);
            if between_of(&own) == 0 {
                (p.span, p.shows) = (p.req.needed, own);
            }
        }
        Ok(p)
    }

    /// How many pictures a model makes, at most: those of a cut and of a picture that stands are not asked for.
    pub fn model_frames(&self) -> usize {
        between_of(&self.shows)
    }

    /// Millions of pixels written: what the time of a job goes by.
    pub fn megapixels(&self) -> f64 {
        Pixels::Grey.bytes(self.size) as f64 * self.shows.len() as f64 / 1e6
    }

    /// About how much room the work needs.
    pub fn bytes(&self) -> f64 {
        let whole = self.megapixels() * 3e6;
        let parts = if self.model_frames() > 0 {
            2.0 * whole.min(MOST_BYTES as f64)
        } else {
            0.0
        };
        whole * 0.6 + parts
    }
}

fn between_of(shows: &[Shows]) -> usize {
    (shows.iter())
        .filter(|s| matches!(s, Shows::Between(..)))
        .count()
}

/// The first and last picture of the source that `s` needs.
fn needs(s: Shows) -> (usize, usize) {
    match s {
        Shows::Own(i) => (i, i),
        Shows::Between(i, _) => (i, i + 1),
    }
}

/// `shows` in runs that need at most `own` pictures of the source, ask for at most `asked` and have at most `frames`.
fn parts(shows: &[Shows], own: usize, asked: usize, frames: usize) -> Vec<Range<usize>> {
    let mut out = vec![];
    let (mut from, mut lo, mut hi, mut n) = (0, usize::MAX, 0, 0);
    for (j, s) in shows.iter().enumerate() {
        let (a, b) = needs(*s);
        let one = usize::from(matches!(s, Shows::Between(..)));
        let fits = hi.max(b) - lo.min(a) < own && n + one <= asked && j - from < frames;
        if j > from && !fits {
            out.push(from..j);
            (from, lo, hi, n) = (j, usize::MAX, 0, 0);
        }
        (lo, hi, n) = (lo.min(a), hi.max(b), n + one);
    }
    if from < shows.len() {
        out.push(from..shows.len());
    }
    out
}

/// How the file is written: as the render's other pieces are. One H.264 does not hold (its sides odd, too large, too small) or
/// that no NVIDIA card is there to write is kept without loss.
async fn code((w, h): (u32, u32)) -> ovs_media::Result<Vec<String>> {
    let nv = "h264_nvenc";
    let fits = w % 2 == 0 && h % 2 == 0 && w.max(h) <= 4096;
    if fits
        && ovs_media::detect_encoders()
            .await?
            .available
            .iter()
            .any(|e| e == nv)
        && ovs_media::makes_size(nv, w, h).await
    {
        let quality = "-c:v h264_nvenc -preset p5 -rc vbr -cq 16 -b:v 0";
        let mut a: Vec<String> = quality.split(' ').map(String::from).collect();
        a.extend(ovs_media::rgb_to_709(nv, "yuv420p"));
        return Ok(a);
    }
    let mut a = vec!["-c:v".to_string(), "utvideo".into()];
    a.extend(ovs_media::rgb_to_709("utvideo", "yuv444p"));
    Ok(a)
}

/// The part's pictures of the source, the last one standing where the file ends before.
struct Own {
    from: PicturesIn,
    at: usize,
    now: Vec<u8>,
}

impl Own {
    async fn new(mut from: PicturesIn) -> Result<Own, JobError> {
        let now = (from.next().await.map_err(JobError::failed)?).ok_or_else(|| {
            JobError::failed("The clip's file ended where it should have more pictures.")
        })?;
        Ok(Own { from, at: 0, now })
    }

    /// Picture `k` of the part. Never one before the last asked for.
    async fn go(&mut self, k: usize) -> Result<&[u8], JobError> {
        while self.at < k {
            if let Some(p) = self.from.next().await.map_err(JobError::failed)? {
                self.now = p;
            }
            self.at += 1;
        }
        Ok(&self.now)
    }
}

/// What the part's pictures of the source are to each other, as they are written to `video`: for each its place there, and
/// whether another shot begins after it.
async fn looked(
    p: &Plan,
    (lo, hi): (usize, usize),
    video: &Path,
) -> Result<Vec<(usize, bool)>, JobError> {
    let size = p.size;
    let from = ovs_media::own_pictures(&p.req.src, &p.info, &p.times, lo);
    let mut own = Own::new(from.map_err(JobError::failed)?).await?;
    let mut to =
        PicturesOut::create(video, size, Pixels::Rgb, p.req.fps).map_err(JobError::failed)?;
    let mut last: Option<Vec<u8>> = None;
    let mut looks = vec![];
    let mut kept: Vec<usize> = vec![];
    for k in 0..=hi - lo {
        let now = own.go(k).await?.to_vec();
        let was = last.take();
        let (now, look, stands) = tokio::task::spawn_blocking(move || {
            let stands = was.is_some_and(|w| same(&w, &now, size));
            let look = Look::of(&now, size);
            (now, look, stands)
        })
        .await
        .map_err(JobError::failed)?;
        looks.push(look);
        let at = kept.last().map_or(0, |n| n + usize::from(!stands));
        kept.push(at);
        if !stands {
            to.write(&now).await.map_err(JobError::failed)?;
        }
        last = Some(now);
    }
    to.finish().await.map_err(JobError::failed)?;
    let cut = cuts(&looks).into_iter().chain([false]);
    Ok(kept.into_iter().zip(cut).collect())
}

/// Makes `p`'s file and the one the preview plays, and puts both in `folder`. Without a model only for a plan that asks for
/// none.
#[allow(clippy::too_many_arguments)]
pub(super) async fn make(
    m: &Models,
    ctx: &JobCtx,
    model: Option<&Recipe>,
    p: &Plan,
    folder: &Path,
    work: &Path,
    height: u32,
    (a, b): (f64, f64),
) -> Result<(), JobError> {
    let code = code(p.size).await.map_err(JobError::failed)?;
    let whole = work.join("whole.mkv");
    let mut to = PicturesOut::coded(&whole, p.size, Pixels::Rgb, p.req.fps, &code)
        .map_err(JobError::failed)?;
    let bytes = Pixels::Rgb.bytes(p.size).max(1);
    let own = model
        .and_then(pictures::most_frames)
        .unwrap_or(MOST)
        .min(MOST)
        .min(MOST_BYTES / bytes)
        .max(2);
    let held = if p.req.reverse() {
        (HELD_BYTES / bytes).max(1)
    } else {
        usize::MAX
    };
    let pictures = b - (b - a) * 0.05;
    let all = p.shows.len().max(1) as f64;
    for (n, part) in parts(&p.shows, own, MOST_ASKED, held)
        .into_iter()
        .enumerate()
    {
        let at = |j: usize| a + (pictures - a) * j as f64 / all;
        let span = (at(part.start), at(part.end));
        let dir = TempDir::at(work.join(format!("part-{n}"))).map_err(JobError::failed)?;
        one_part(m, ctx, model, p, part, dir.path(), &mut to, span).await?;
        ctx.progress(span.1);
    }
    unless_cancelled(ctx, async {
        to.finish().await.map_err(JobError::failed)?;
        let ext = ovs_media::proxy_ext(false, false).await;
        let proxy = work.join(format!("proxy.{ext}"));
        let mut o = ProxyOpts::new(p.req.fps);
        (o.height, o.cancel) = (Some(height), Some(ctx.cancel_token()));
        ovs_media::make_proxy(&whole, &proxy, o)
            .await
            .map_err(JobError::failed)?;
        let to = folder.join(file_name(p.span));
        std::fs::create_dir_all(folder).map_err(JobError::failed)?;
        tokio::task::spawn_blocking(move || {
            // The file that says it is there comes last.
            ovs_disk::publish(&proxy, &to.with_extension(ext))?;
            ovs_disk::publish(&whole, &to)
        })
        .await
        .map_err(JobError::failed)?
        .map_err(JobError::failed)
    })
    .await
}

#[allow(clippy::too_many_arguments)]
async fn one_part(
    m: &Models,
    ctx: &JobCtx,
    model: Option<&Recipe>,
    p: &Plan,
    part: Range<usize>,
    dir: &Path,
    to: &mut PicturesOut,
    span: (f64, f64),
) -> Result<(), JobError> {
    let mut shows: Vec<Shows> = p.shows[part].to_vec();
    let backwards = p.req.reverse();
    if backwards {
        shows.reverse();
    }
    let lo = shows.iter().map(|s| needs(*s).0).min().unwrap_or(0);
    let hi = shows.iter().map(|s| needs(*s).1).max().unwrap_or(lo);
    let mut asked: Vec<(usize, f64)> = vec![];
    let own = if between_of(&shows) == 0 {
        for s in &mut shows {
            *s = Shows::Own(needs(*s).0 - lo);
        }
        let from = ovs_media::own_pictures(&p.req.src, &p.info, &p.times, lo);
        unless_cancelled(ctx, Own::new(from.map_err(JobError::failed)?)).await?
    } else {
        let video = dir.join("video.mkv");
        let is = unless_cancelled(ctx, looked(p, (lo, hi), &video)).await?;
        for s in &mut shows {
            *s = match *s {
                Shows::Own(i) => Shows::Own(is[i - lo].0),
                Shows::Between(i, t) => {
                    let ((from, cut), next) = (is[i - lo], is[i - lo + 1].0);
                    if from == next {
                        Shows::Own(from)
                    } else if cut {
                        Shows::Own(if t < 0.5 { from } else { next })
                    } else {
                        Shows::Between(from, t)
                    }
                }
            };
            if let Shows::Between(i, t) = *s
                && asked.last() != Some(&(i, t))
            {
                asked.push((i, t));
            }
        }
        let from = PicturesIn::of(&video, p.size, Pixels::Rgb).map_err(JobError::failed)?;
        let own = unless_cancelled(ctx, Own::new(from)).await?;
        if !asked.is_empty() {
            let r = model.ok_or_else(|| JobError::failed("no model for the frames in between"))?;
            let frames = is.last().map_or(1, |l| l.0 + 1);
            let of = (p.size, frames);
            let out = dir.join("out");
            let made = between::run(m, ctx, r, &video, of, &asked, &out, span).await?;
            let from = pictures::pictures_of(&made, p.size).await?;
            return unless_cancelled(ctx, written(&shows, own, Some(from), backwards, to)).await;
        }
        own
    };
    unless_cancelled(ctx, written(&shows, own, None, backwards, to)).await
}

/// Writes what `shows` says in its order, or the last first.
async fn written(
    shows: &[Shows],
    mut own: Own,
    mut made: Option<PicturesIn>,
    backwards: bool,
    to: &mut PicturesOut,
) -> Result<(), JobError> {
    let mut last: Option<((usize, f64), Vec<u8>)> = None;
    // Backwards: every picture once, and which one each frame is.
    let mut held: Vec<Vec<u8>> = vec![];
    let mut order: Vec<usize> = vec![];
    let mut place: HashMap<usize, usize> = HashMap::new();
    for s in shows {
        let picture: &[u8] = match *s {
            Shows::Own(i) => {
                if let Some(k) = place.get(&i) {
                    order.push(*k);
                    continue;
                }
                if backwards {
                    place.insert(i, held.len());
                }
                own.go(i).await?
            }
            Shows::Between(i, t) => {
                if last.as_ref().is_none_or(|(k, _)| *k != (i, t)) {
                    let next = match &mut made {
                        Some(m) => m.next().await.map_err(JobError::failed)?,
                        None => None,
                    };
                    let next = next.ok_or_else(|| {
                        JobError::failed("the model's video ended before its last frame")
                    })?;
                    last = Some(((i, t), next));
                }
                last.as_ref().map_or(&[], |(_, p)| p)
            }
        };
        if backwards {
            order.push(held.len());
            held.push(picture.to_vec());
        } else {
            to.write(picture).await.map_err(JobError::failed)?;
        }
    }
    for k in order.into_iter().rev() {
        to.write(&held[k]).await.map_err(JobError::failed)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Shows::{Between, Own};

    #[test]
    fn parts_hold_what_a_model_can_and_leave_nothing_out() {
        let shows: Vec<Shows> = (0..100)
            .map(|j| match j % 4 {
                0 => Own(j / 4),
                q => Between(j / 4, q as f64 / 4.0),
            })
            .collect();
        let whole = 0..100;
        assert_eq!(parts(&shows, 240, 960, usize::MAX), [whole]);
        for (own, asked, frames) in [(2, 960, 99), (9, 960, 99), (240, 7, 99), (240, 960, 11)] {
            let all = parts(&shows, own, asked, frames);
            let mut at = 0;
            for p in all {
                assert!(p.start == at && !p.is_empty() && p.len() <= frames);
                at = p.end;
                let of = &shows[p];
                let lo = of.iter().map(|s| needs(*s).0).min().unwrap();
                let hi = of.iter().map(|s| needs(*s).1).max().unwrap();
                assert!(hi - lo < own && between_of(of) <= asked, "{of:?}");
            }
            assert_eq!(at, 100);
        }
        // Backwards too.
        let back: Vec<Shows> = shows.iter().rev().copied().collect();
        let all = parts(&back, 9, 960, usize::MAX);
        assert_eq!(all.iter().map(Range::len).sum::<usize>(), 100);
        assert!(parts(&[], 9, 9, 9).is_empty());
    }
}
