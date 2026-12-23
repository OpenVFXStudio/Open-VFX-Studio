//! Setting how steady a clip is: measured first when the project does not know yet how its picture moves, then the
//! amount and the least enlarging that hides the moved edges go on the clip as one edit.
use std::path::Path;
use std::sync::Arc;

use ovs_media::CancellationToken;
use ovs_media::track::{Motion, Moves, Progress, steady};
use ovs_project::{Actor, AssetKind, State, Steady};
use ovs_render::RenderError;
use ovs_render::effects::{steady_kept, steady_moves, steady_read};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::jobs::{JobError, JobSpec};
use crate::landing::{Edit, Landing, What, or_wait, still_there};
use crate::service::ProjectService;
use crate::vfx::{Found, MadeFor, find_clip};

/// The amount a clip is steadied by when nobody says one.
pub const USUAL: f64 = 1.0;

/// The source frames a clip shows, a transition's included.
fn reach(state: &State, f: &Found) -> (i64, i64) {
    let (a, b) = ovs_project::cuts::picture_reach(state, &f.clip);
    (a, b.max(a + 1))
}

/// What goes on the clip for `amount`: its zoom covers every frame of `range`.
async fn worked_out(
    f: &Found,
    range: (i64, i64),
    amount: f64,
    cancel: &CancellationToken,
    progress: Option<Progress>,
) -> Result<Steady, RenderError> {
    let moves = steady_moves(&f.dir, &f.src_path, range, f.fps, cancel, progress).await?;
    let tall = f.src_size.1 / f.src_size.0;
    let (first, last) = range;
    let fps = f.fps;
    let zoom = tokio::task::spawn_blocking(move || {
        steady::zoom_over(&moves, first..last, amount, tall, fps)
    })
    .await
    .map_err(|e| RenderError::Io(std::io::Error::other(e)))?;
    Ok(Steady { amount, zoom })
}

fn put(
    svc: &ProjectService,
    into: &Path,
    f: &Found,
    steady: Option<Steady>,
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Value> {
    let patch = json!({ "steady": steady });
    let ops =
        [json!({ "op": "setItem", "sequence": f.sequence, "item": f.clip.id, "patch": patch })];
    let what = if steady.is_some() {
        "Steady"
    } else {
        "Remove steadying"
    };
    let a = svc.apply_in(into, &ops, actor, run_id, Some(what))?;
    Ok(json!({ "touched": a.touched, "rev": a.rev, "entryId": a.entry_id, "steady": steady }))
}

/// What the job ends with: the clip may have been moved or cut meanwhile, so it is looked up again; where it shows more
/// now, the zoom covers what was asked for.
pub(crate) fn land(
    svc: &ProjectService,
    project: &Path,
    clip: &MadeFor,
    steady: Steady,
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Value> {
    let Some(now) = clip.find(svc, project)? else {
        return Err(ApiError::not_found(
            "the clip was deleted or shows another source",
        ));
    };
    put(svc, project, &now, Some(steady), actor, run_id)
}

/// Steadies clip `item` by `amount` (0 or none: takes it off). The edit's answer when the clip was measured before;
/// else `{job}`, whose result it is.
pub async fn set_steady(
    svc: &Arc<ProjectService>,
    item: &str,
    sequence: Option<&str>,
    amount: Option<f64>,
    actor: Actor,
    run_id: Option<String>,
) -> ApiResult<Value> {
    let f = find_clip(svc, item, sequence)?;
    let (dir, state) = svc.require()?;
    let Some(amount) = amount.filter(|a| *a > 0.0) else {
        return put(svc, &dir, &f, None, &actor, run_id.as_deref());
    };
    if amount > 1.0 {
        return Err(ApiError::invalid("amount is from 0 to 1"));
    }
    if f.src_kind != AssetKind::Video {
        return Err(ApiError::invalid(format!(
            "{item} is a picture: only a video can be steadied"
        )));
    }
    let range = reach(&state, &f);
    if steady_kept(&f.dir, &f.src_path, range, f.fps) {
        let s = worked_out(&f, range, amount, &CancellationToken::new(), None)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
        return put(svc, &dir, &f, Some(s), &actor, run_id.as_deref());
    }
    let subject = (f.src_path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let svc2 = svc.clone();
    let spec = JobSpec::new(
        super::STEADY_KIND,
        format!("Steady: {subject}"),
        false,
        move |ctx| async move {
            still_there(&dir)?;
            let c = ctx.clone();
            let progress: Progress = Arc::new(move |p| c.progress(p.min(0.99)));
            let cancel = ctx.cancel_token();
            let s = match worked_out(&f, range, amount, &cancel, Some(progress)).await {
                Err(RenderError::Cancelled) => return Err(JobError::Cancelled),
                r => r.map_err(JobError::failed)?,
            };
            let made_for = f.made_for();
            // The run it was asked in may be over by now.
            let run = svc2.open_run(run_id.as_deref());
            let done = land(&svc2, &dir, &made_for, s, &actor, run.as_deref());
            let out = dir.join("generated").join(ctx.id());
            or_wait(done, &dir, &out, &[], || {
                Landing::Edit(Box::new(Edit {
                    actor,
                    run_id,
                    edit: What::Steady {
                        made_for,
                        steady: s,
                    },
                }))
            })
            .await
        },
    )
    .with_size((range.1 - range.0) as f64)
    .about(subject);
    Ok(json!({ "job": svc.jobs().add(spec) }))
}

/// A clip's steadying as its preview and render draw it, for places on its picture: a picture's middle is (0, 0) and
/// lengths are shares of its width.
pub struct Steadying {
    how: Option<(Moves, steady::Steady)>,
    size: (f64, f64),
    fps: f64,
    /// The last frame with a picture of its own: after it that one stands still.
    last: i64,
}

impl Steadying {
    /// For source frames `range` of `f`. Blocking. A clip that is not steadied, or whose moves are not known (its
    /// cache was cleared: it shows as filmed until they are measured anew), moves nothing.
    pub fn of(f: &Found, range: (i64, i64)) -> Steadying {
        let how = f.clip.steady.filter(|_| f.src_kind == AssetKind::Video);
        let how = how.and_then(|s| {
            let moves = steady_read(&f.dir, &f.src_path, range, f.fps)?;
            let (amount, zoom) = (s.amount, s.zoom);
            Some((moves, steady::Steady { amount, zoom }))
        });
        let end = how
            .as_ref()
            .and_then(|_| ovs_media::picture_facts(&f.src_path)?.pictures_end);
        Steadying {
            how,
            size: f.src_size,
            fps: f.fps,
            last: end.map_or(i64::MAX, |end| ovs_media::last_frame(end, f.fps)),
        }
    }

    /// For the frame shown at a time of `f`.
    pub fn at(f: &Found, source_sec: f64) -> (Steadying, i64) {
        let frame = (source_sec * f.fps).round() as i64;
        (Steadying::of(f, (frame, frame + 1)), frame)
    }

    pub fn tall(&self) -> f64 {
        self.size.1 / self.size.0
    }

    /// Where source frame `frame`'s content goes.
    pub fn motion(&self, frame: i64) -> Motion {
        match &self.how {
            Some((moves, s)) => {
                steady::steadied(moves, frame.min(self.last), *s, self.tall(), self.fps)
            }
            None => Motion::STILL,
        }
    }

    fn by(&self, m: &Motion, (x, y): (f64, f64)) -> (f64, f64) {
        let (w, h) = self.size;
        let (x, y) = m.apply((x / w - 0.5, (y - h / 2.0) / w));
        ((x + 0.5) * w, y * w + h / 2.0)
    }

    /// The pixel of the file that is shown where pixel `p` of the steadied picture is.
    pub fn to_file(&self, frame: i64, p: (f64, f64)) -> (f64, f64) {
        match self.how {
            Some(_) => self.by(&self.motion(frame).inverse(), p),
            None => p,
        }
    }

    /// Where a pixel of the file is on the steadied picture.
    pub fn to_shown(&self, frame: i64, p: (f64, f64)) -> (f64, f64) {
        match self.how {
            Some(_) => self.by(&self.motion(frame), p),
            None => p,
        }
    }

    /// The box around a box's corners, each put through `to`.
    fn boxed([x0, y0, x1, y1]: [f64; 4], to: impl Fn((f64, f64)) -> (f64, f64)) -> [f64; 4] {
        let c = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(to);
        let (mut lo, mut hi) = (c[0], c[0]);
        for p in c {
            lo = (lo.0.min(p.0), lo.1.min(p.1));
            hi = (hi.0.max(p.0), hi.1.max(p.1));
        }
        [lo.0, lo.1, hi.0, hi.1]
    }

    /// [`Self::to_file`] of a box, kept inside the picture.
    pub fn box_to_file(&self, frame: i64, b: [f64; 4]) -> [f64; 4] {
        if self.how.is_none() {
            return b;
        }
        let [x0, y0, x1, y1] = Self::boxed(b, |p| self.to_file(frame, p));
        let (w, h) = self.size;
        [
            x0.clamp(0.0, w),
            y0.clamp(0.0, h),
            x1.clamp(0.0, w),
            y1.clamp(0.0, h),
        ]
    }

    pub fn box_to_shown(&self, frame: i64, b: [f64; 4]) -> [f64; 4] {
        if self.how.is_none() {
            return b;
        }
        Self::boxed(b, |p| self.to_shown(frame, p))
    }
}
