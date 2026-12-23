//! Following something in a clip, and pinning an item or a drawn mask to it (spec §1). Two tools, one result, plain keys:
//! **Follow area** measures the picture itself; **Follow object** has the person's own models outline it and follow points
//! on it ([`super::object`]).
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ovs_media::CancellationToken;
use ovs_media::track::{FollowReq, Followed, Motion, Progress, Step, follow_area};
use ovs_project::{Actor, AssetKind, Item, Sequence, Shape, State};
use ovs_render::RenderError;
use ovs_render::effects::steady_moves;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::object::Hint;
use super::pin::{Pinned, Way, pins, shape_box, shapes_of, transform_of};
use super::steady::Steadying;
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobCtx, JobError, JobSpec};
use crate::landing::{Edit, Landing, What, or_wait, still_there};
use crate::models::Models;
use crate::service::ProjectService;
use crate::vfx::{Found, MadeFor, Region, find_clip, geometry};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    /// By the picture's own texture: no model.
    Area,
    /// By the person's models.
    Object,
}

pub struct Ask {
    /// What is pinned: a clip, a scene (a text), or with `shape` one of an item's drawn masks.
    pub item: String,
    pub sequence: Option<String>,
    pub shape: Option<String>,
    /// The clip followed; none: the uppermost one under the target.
    pub clip: Option<String>,
    /// What to follow; none, for a drawn mask: what lies under it.
    pub target: Option<At>,
    pub method: Method,
    /// Timeline seconds the target was pointed at.
    pub at_sec: Option<f64>,
    pub size: bool,
    pub turn: bool,
    pub actor: Actor,
    pub run_id: Option<String>,
}

/// What was pointed at, on the output frame (0..1).
#[derive(Debug, Clone, Copy)]
pub enum At {
    Box(Region),
    Point(f64, f64),
}

/// How large the area about a mere point is, in shares of the frame's width.
pub(super) const ABOUT: f64 = 0.12;
/// The most frames the models are given: two minutes at 30 a second.
const MOST: i64 = 3600;

/// An area this large about a point, moved in from the edges.
pub(super) fn about(x: f64, y: f64, w: f64, h: f64) -> Region {
    let from = |v: f64, size: f64| (v - size / 2.0).clamp(0.0, (1.0 - size).max(0.0));
    Region {
        x: from(x, w),
        y: from(y, h),
        w,
        h,
    }
}

/// The studio says these in the user's language (`errors.code`).
pub(super) fn refused(code: &str, message: impl Into<String>) -> JobError {
    JobError::Refused {
        code: code.into(),
        message: message.into(),
        url: None,
        settings: None,
    }
}

fn item_of<'a>(
    state: &'a State,
    sequence: Option<&str>,
    id: &str,
) -> ApiResult<(&'a str, &'a Sequence, &'a Item, usize)> {
    for (sid, seq) in &state.sequences {
        if sequence.is_some_and(|s| s != sid) {
            continue;
        }
        for (z, t) in seq.tracks.iter().enumerate() {
            if let Some(i) = t.items.iter().find(|i| i.id() == id) {
                return Ok((sid, seq, i, z));
            }
        }
    }
    Err(ApiError::not_found(format!("item {id} not found")))
}

fn shape_of<'a>(item: &'a Item, id: &str) -> ApiResult<&'a Shape> {
    (shapes_of(item).iter())
        .find(|s| s.id == id)
        .ok_or_else(|| ApiError::not_found(format!("mask {id} not found on {}", item.id())))
}

fn covers(item: &Item, frame: i64) -> bool {
    (item.start()..item.end()).contains(&frame)
}

/// The box in the file's pixels on the frame a clip shows at a timeline frame; `None` when it is not on its picture.
fn in_file(f: &Found, target: &Region, frame: i64) -> Option<[f64; 4]> {
    let at = Some(frame as f64 / f.fps);
    let b = (target.x, target.y, target.w, target.h);
    geometry::box_to_source(b, &f.place_at(at), f.out_size, f.src_size)
}

/// The uppermost clip with a picture under the target's middle: one beneath the pinned item before one above it.
fn clip_under(
    svc: &ProjectService,
    (sid, seq): (&str, &Sequence),
    pinned: (&Item, usize),
    target: &Region,
    frame: i64,
) -> Option<Found> {
    let mid = (target.x + target.w / 2.0, target.y + target.h / 2.0);
    let on = |i: &Item| -> Option<Found> {
        if !matches!(i, Item::Clip(_)) || i.id() == pinned.0.id() || !covers(i, frame) {
            return None;
        }
        let f = find_clip(svc, i.id(), Some(sid)).ok()?;
        let place = f.place_at(Some(frame as f64 / f.fps));
        geometry::to_source(mid, &place, f.out_size, f.src_size).map(|_| f)
    };
    let shown: Vec<(usize, &Item)> = (seq.tracks.iter().enumerate())
        .filter(|(_, t)| !t.muted)
        .flat_map(|(z, t)| t.items.iter().map(move |i| (z, i)))
        .collect();
    let find = |under: bool| {
        (shown.iter().rev())
            .filter(|(z, _)| (*z < pinned.1) == under)
            .find_map(|(_, i)| on(i))
    };
    find(true).or_else(|| find(false))
}

/// What the job follows, worked out before it starts so that what cannot be is said at once.
struct Plan {
    ask: Ask,
    dir: PathBuf,
    sequence: String,
    found: Found,
    /// Timeline frame pointed at.
    at: i64,
    /// Timeline frames both are there.
    range: (i64, i64),
    /// The target in the file's pixels as the clip shows it (steadied).
    area: [f64; 4],
    /// It was one point: the area is only about it.
    point: bool,
}

fn plan(svc: &ProjectService, ask: Ask) -> ApiResult<Plan> {
    let (dir, state) = svc.require()?;
    let (sid, seq, item, z) = item_of(&state, ask.sequence.as_deref(), &ask.item)?;
    let shape = (ask.shape.as_deref())
        .map(|s| shape_of(item, s))
        .transpose()?;
    if shape.is_none() && transform_of(item).is_none() {
        return Err(ApiError::invalid(format!(
            "{} cannot be moved: pin a clip, a scene, or a drawn mask",
            ask.item
        )));
    }
    let fps = state.project.fps;
    let at = match ask.at_sec {
        Some(s) => (s * fps).round() as i64,
        None => (item.start() + item.end()) / 2,
    };
    let apart = || {
        ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "NotThere",
            "Nothing to follow at that time. Pick a time at which both the item and the clip are shown.",
        )
    };
    if !covers(item, at) {
        return Err(apart());
    }
    let size = state.frame_of(sid);
    let out = (size.width as f64, size.height as f64);
    let target = match (ask.target, shape) {
        (Some(At::Box(r)), _) => r,
        (Some(At::Point(x, y)), _) => about(x, y, ABOUT, ABOUT * out.0 / out.1),
        (None, Some(s)) => {
            let [x, y, w, h] = shape_box(item, s, at, out);
            Region { x, y, w, h }
        }
        (None, None) => {
            return Err(ApiError::invalid(
                "box: {x, y, w, h} (0..1 of the frame) around what to follow, or point: {x, y} on it, is required",
            ));
        }
    };
    let found = match &ask.clip {
        Some(id) => find_clip(svc, id, Some(sid))?,
        // A mask drawn on a clip follows what that clip shows.
        None if shape.is_some() && matches!(item, Item::Clip(_)) => {
            find_clip(svc, &ask.item, Some(sid))?
        }
        None => clip_under(svc, (sid, seq), (item, z), &target, at).ok_or_else(apart)?,
    };
    if shape.is_none() && found.clip.id == ask.item {
        return Err(ApiError::invalid("a clip cannot be pinned to itself"));
    }
    let c = &found.clip;
    let range = (item.start().max(c.start), item.end().min(c.start + c.len()));
    if !(range.0..range.1).contains(&at) {
        return Err(apart());
    }
    let area = in_file(&found, &target, at).ok_or_else(|| {
        ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "OutsideClip",
            "That is not on the clip's picture (it may be moved, scaled or turned). Point at something on the clip.",
        )
    })?;
    let over = shown(&found, range);
    if ask.method == Method::Object && over.1 - over.0 > MOST {
        return Err(ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "TooLongToFollow",
            "That is too long to follow in one go (two minutes at the most). Shorten or split the item first.",
        ));
    }
    Ok(Plan {
        point: matches!(ask.target, Some(At::Point(..))),
        sequence: sid.to_string(),
        ask,
        dir,
        found,
        at,
        range,
        area,
    })
}

/// The source frames a clip shows over timeline frames `range`.
fn shown(f: &Found, (a, b): (i64, i64)) -> (i64, i64) {
    let ends = [a, b - 1].map(|t| f.clip.shown_frame_at(t - f.clip.start));
    (ends[0].min(ends[1]), ends[0].max(ends[1]) + 1)
}

/// Starts following; the job ends with the edit made: `{item, keys, fromSec, toSec, lost?: {beforeSec?, afterSec?}}` (in
/// timeline seconds; `lost` where the thing was not found any more: the good part is kept).
pub fn start(m: Arc<Models>, svc: Arc<ProjectService>, ask: Ask) -> ApiResult<Job> {
    let p = plan(&svc, ask)?;
    let still = p.found.src_kind == AssetKind::Image;
    // What is missing is said before anything starts.
    let models = match p.ask.method {
        Method::Object if !still => {
            // With their folder away they would all seem to be missing.
            crate::models::folder::use_in(&m.paths.home)?;
            Some(super::object::pick(&m)?)
        }
        _ => None,
    };
    let subject = (p.found.src_path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let size = (p.range.1 - p.range.0) as f64;
    let gpu = models.is_some();
    let jobs = svc.clone();
    let spec = JobSpec::new(
        super::FOLLOW_KIND,
        format!("Follow: {subject}"),
        gpu,
        move |ctx| async move { run(m, svc, p, models, still, ctx).await },
    );
    Ok(jobs.jobs().add(spec.with_size(size).about(subject)))
}

async fn run(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    p: Plan,
    models: Option<super::object::Followers>,
    still: bool,
    ctx: JobCtx,
) -> Result<Value, JobError> {
    still_there(&p.dir)?;
    let f = &p.found;
    let cancel = ctx.cancel_token();
    let over = shown(f, p.range);
    let source = f.clip.shown_frame_at(p.at - f.clip.start);
    if f.clip.steady.is_some() && !still {
        // Known already as a rule: it was measured when it was steadied.
        measured(f, over, &cancel).await?;
    }
    let steadying = Steadying::of(f, over);
    let area = steadying.box_to_file(source, p.area);
    let (w, h) = f.src_size;
    let share = [area[0] / w, area[1] / h, area[2] / w, area[3] / h];
    let found = if still {
        // A picture stands still; what is pinned goes with the clip's own moves.
        let path = Followed {
            at: source,
            first: over.0,
            steps: vec![
                Step {
                    motion: Motion::STILL,
                    sure: 1.0
                };
                (over.1 - over.0) as usize
            ],
            lost: (None, None),
        };
        Some((path, area))
    } else if let Some(models) = models {
        let hint = if p.point {
            Hint::Point((area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0)
        } else {
            Hint::Box(area)
        };
        super::object::follow(&m, &ctx, &models, f, hint, source, over).await?
    } else {
        let c = ctx.clone();
        let progress: Progress = Arc::new(move |v| c.progress(v.min(0.99)));
        follow_area(FollowReq {
            src: &f.src_path,
            area: share,
            at: source,
            range: over,
            fps: f.fps,
            cancel: &cancel,
            progress: Some(progress),
        })
        .await?
        .map(|path| (path, area))
    };
    let Some((path, area)) = found else {
        return Err(match p.ask.method {
            Method::Area => refused(
                "NothingToHold",
                "There is too little detail there to follow. Choose a spot with an edge or a pattern, or use Follow object.",
            ),
            Method::Object => refused(
                "ObjectNotFollowed",
                "The model could not follow it. Point at it again on a frame where it is seen well.",
            ),
        });
    };
    if path.steps.len() < 2 && over.1 - over.0 > 1 {
        return Err(refused(
            "LostAtOnce",
            "It was lost on the next frame. Choose a larger part of it, or a frame where it moves less.",
        ));
    }
    let pin = Pin {
        item: p.ask.item.clone(),
        sequence: p.sequence.clone(),
        shape: p.ask.shape.clone(),
        clip: p.found.made_for(),
        at: p.at,
        size: p.ask.size,
        turn: p.ask.turn,
        method: p.ask.method,
    };
    let (actor, run_id) = (p.ask.actor.clone(), p.ask.run_id.clone());
    // The run it was asked in may be over by now.
    let run = svc.open_run(run_id.as_deref());
    let done = put(&svc, &p.dir, &pin, &path, area, &actor, run.as_deref());
    if let Err(e) = &done
        && e.code == "NotThere"
    {
        return Err(refused(&e.code, e.message.clone()));
    }
    let out = p.dir.join("generated").join(ctx.id());
    or_wait(done, &p.dir, &out, &[], || {
        Landing::Edit(Box::new(Edit {
            actor,
            run_id,
            edit: What::Follow { pin, path, area },
        }))
    })
    .await
}

/// What is pinned to what, for the keys the job ends with.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Pin {
    item: String,
    sequence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shape: Option<String>,
    /// The clip followed.
    clip: MadeFor,
    /// The timeline frame it was pointed at.
    at: i64,
    size: bool,
    turn: bool,
    method: Method,
}

async fn measured(f: &Found, over: (i64, i64), cancel: &CancellationToken) -> Result<(), JobError> {
    match steady_moves(&f.dir, &f.src_path, over, f.fps, cancel, None).await {
        Ok(_) => Ok(()),
        Err(RenderError::Cancelled) => Err(JobError::Cancelled),
        Err(e) => Err(JobError::failed(e)),
    }
}

/// Writes the keys, for the items as they are now (they may have been changed while the job ran).
pub(crate) fn put(
    svc: &ProjectService,
    project: &Path,
    pin: &Pin,
    path: &Followed,
    area: [f64; 4],
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Value> {
    let changed = || {
        ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "NotThere",
            "The item or the clip was changed meanwhile. Follow again.",
        )
    };
    let (_, state) = svc.require_in(project)?;
    let (_, _, item, _) = item_of(&state, Some(&pin.sequence), &pin.item)?;
    let clip = pin.clip.find(svc, project)?.ok_or_else(changed)?;
    let shape = (pin.shape.as_deref())
        .map(|s| shape_of(item, s))
        .transpose()?;
    let c = &clip.clip;
    let range = (item.start().max(c.start), item.end().min(c.start + c.len()));
    if !(range.0..range.1).contains(&pin.at) {
        return Err(changed());
    }
    let steadying = Steadying::of(&clip, shown(&clip, range));
    let way = Way {
        clip: &clip,
        path,
        steadying: &steadying,
        area,
    };
    let made = pins(
        Pinned { item, shape },
        &way,
        pin.at,
        range,
        pin.size,
        pin.turn,
    )
    .ok_or_else(changed)?;
    let ops = [
        json!({ "op": "setItem", "sequence": pin.sequence, "item": pin.item, "patch": made.patch }),
    ];
    let a = svc.apply_in(project, &ops, actor, run_id, Some("Follow"))?;
    let sec = |frame: i64| frame as f64 / clip.fps;
    let mut lost = json!({});
    if made.range.0 > range.0 {
        lost["beforeSec"] = json!(sec(made.range.0));
    }
    if made.range.1 < range.1 {
        lost["afterSec"] = json!(sec(made.range.1));
    }
    let mut out = json!({
        "touched": a.touched, "rev": a.rev, "entryId": a.entry_id, "item": pin.item, "shape": pin.shape, "clip": c.id, "method": pin.method,
        "keys": made.keys, "fromSec": sec(made.range.0), "toSec": sec(made.range.1),
    });
    if lost != json!({}) {
        if pin.method == Method::Area {
            lost["hint"] = json!(
                "Follow object (method \"object\") finds things again after they were hidden."
            );
        }
        out["lost"] = lost;
    }
    Ok(out)
}
