//! VFX (spec: Open-VFX-Studio-dev specs/2026-12-07-vfx-compositing-design.md): masks on clips made by jobs (SAM 2.1
//! tracking, BiRefNet cut-outs), finding objects by words, and the apply rules. People (studio), people through the
//! agent and the agent on its own all use these same functions.
pub(crate) mod choice;
pub mod effects;
pub mod geometry;
pub(crate) mod new_file;
mod parts;
pub mod pick;
pub mod preview;
pub mod routes;
mod upscale;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use ovs_project::{Actor, AssetKind, ClipItem, Item, State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobCtx, JobError, JobSpec};
use crate::landing::{Edit, Landing, What, or_wait, still_there};
use crate::models::Models;
use crate::models::download;
use crate::models::pictures::CUT_OUT;
use crate::models::recipe::Recipe;
use crate::service::ProjectService;
use crate::track::steady::Steadying;

/// Extra source time a mask covers on each side of the clip, so a small trim outward keeps its mask.
pub const HANDLE_SEC: f64 = 1.0;
/// The shipped model each runner prefers (any installed model with that runner also works).
const PREFERRED: [(&str, &str); 4] = [
    ("sam-mask", "sam2-hiera-large"),
    ("matte", "birefnet"),
    ("detect", "grounding-dino-tiny"),
    ("inpaint", "big-lama"),
];

/// What to act on, as people and agents name it. Positions are 0..1 of the output frame.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Target {
    Box {
        #[serde(rename = "box")]
        region: Region,
    },
    Points {
        points: Vec<Point>,
    },
    What {
        what: String,
    },
    Comment {
        comment: String,
    },
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub struct Region {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
    #[serde(default = "yes")]
    pub keep: bool,
}

fn yes() -> bool {
    true
}

/// A target in the source picture: pixels, plus the source second to look at.
#[derive(Debug, Clone, Default)]
pub struct Hint {
    pub r#box: Option<[f64; 4]>,
    pub points: Vec<(f64, f64, bool)>,
    /// Find this first (by words), then use its box.
    pub what: Option<String>,
    pub at_sec: f64,
}

impl Hint {
    /// From the picture as it is shown to the pixels a model gets when it decodes `file`: other ones when they are not
    /// square.
    fn decoded(mut self, file: &Path) -> Self {
        if let Some(s) = ovs_media::picture_facts(file).filter(|s| s.shown != s.decoded) {
            let x = f64::from(s.decoded.0) / f64::from(s.shown.0);
            let y = f64::from(s.decoded.1) / f64::from(s.shown.1);
            self.r#box = self.r#box.map(|b| [b[0] * x, b[1] * y, b[2] * x, b[3] * y]);
            for p in &mut self.points {
                (p.0, p.1) = (p.0 * x, p.1 * y);
            }
        }
        self
    }

    fn inputs(&self) -> Value {
        let mut v = json!({ "atSec": self.at_sec });
        if let Some(b) = self.r#box {
            v["box"] = json!(b);
        }
        if !self.points.is_empty() {
            v["points"] = json!(
                self.points
                    .iter()
                    .map(|(x, y, keep)| json!({ "x": x, "y": y, "keep": keep }))
                    .collect::<Vec<_>>()
            );
        }
        v
    }
}

/// A clip found in the project, with what its geometry needs.
#[derive(Debug, Clone)]
pub struct Found {
    pub sequence: String,
    pub track: String,
    pub clip: ClipItem,
    pub fps: f64,
    pub out_size: (f64, f64),
    /// The picture's size as it is shown (the asset has the stored one).
    pub src_size: (f64, f64),
    pub src_path: PathBuf,
    pub src_kind: AssetKind,
    pub src_duration_sec: f64,
    pub dir: PathBuf,
}

impl Found {
    /// The timeline frame of a timeline time on this clip (clamped to the clip); none = its middle.
    pub(crate) fn frame_at(&self, at_sec: Option<f64>) -> i64 {
        let c = &self.clip;
        let len = c.len();
        let frame = at_sec
            .map(|s| (s * self.fps).round() as i64)
            .unwrap_or(c.start + len / 2);
        frame.clamp(c.start, c.start + len - 1)
    }

    /// Source seconds of a timeline time on this clip (clamped to the clip); none = its middle. The source frame the
    /// clip shows there ([`ClipItem::shown_frame_at`], through its time map when it has speed): picking, masks,
    /// finding and guide references all read the source at this time.
    pub fn source_sec(&self, at_sec: Option<f64>) -> f64 {
        let c = &self.clip;
        c.shown_frame_at(self.frame_at(at_sec) - c.start) as f64 / self.fps
    }

    /// The source seconds a mask of this clip covers.
    pub fn mask_range(&self) -> (f64, f64) {
        if self.src_kind == AssetKind::Image {
            return (0.0, 0.0);
        }
        let c = &self.clip;
        let from = (c.r#in as f64 / self.fps - HANDLE_SEC).max(0.0);
        let to = (c.out as f64 / self.fps + HANDLE_SEC).min(self.src_duration_sec.max(from));
        (from, to)
    }

    /// The clip's placement at a timeline time (none = its middle): its values at that frame as the preview and the
    /// render draw it (keys, preset channels, width/height scale, anchor, crop) and its flips, so a point picked on a
    /// moving, shaken or flipped picture lands on it.
    pub(crate) fn place_at(&self, at_sec: Option<f64>) -> geometry::Place {
        let t = &self.clip.transform;
        geometry::Place {
            v: ovs_render::compose::values::clip_values_at(
                &self.clip,
                self.frame_at(at_sec) as f64,
            ),
            flip_x: t.flip_x == Some(true),
            flip_y: t.flip_y == Some(true),
        }
    }
}

/// The clip a job's result is for, as long as it shows the source the result was made of.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MadeFor {
    pub sequence: String,
    pub item: String,
    /// The asset the clip showed.
    pub source: String,
}

impl Found {
    pub(crate) fn made_for(&self) -> MadeFor {
        MadeFor {
            sequence: self.sequence.clone(),
            item: self.clip.id.clone(),
            source: self.clip.asset.clone(),
        }
    }
}

impl MadeFor {
    /// The clip now, in `project` (409 `ProjectChanged` when another is open); none when it was deleted or shows
    /// another source.
    pub(crate) fn find(&self, svc: &ProjectService, project: &Path) -> ApiResult<Option<Found>> {
        let (dir, state) = svc.require_in(project)?;
        let found = locate(&dir, &state, &self.item, Some(&self.sequence)).ok();
        Ok(found.filter(|f| f.clip.asset == self.source))
    }
}

/// Finds a clip by id (in `sequence`, else in any sequence of the open project).
pub fn find_clip(svc: &ProjectService, item: &str, sequence: Option<&str>) -> ApiResult<Found> {
    let (dir, state) = svc.require()?;
    locate(&dir, &state, item, sequence)
}

fn locate(dir: &Path, state: &State, item: &str, sequence: Option<&str>) -> ApiResult<Found> {
    for (sid, seq) in &state.sequences {
        if sequence.is_some_and(|s| s != sid.as_str()) {
            continue;
        }
        for t in &seq.tracks {
            for it in &t.items {
                if it.id() != item {
                    continue;
                }
                let Item::Clip(c) = it else {
                    return Err(ApiError::invalid(format!(
                        "{item} is not a video or image clip"
                    )));
                };
                let a =
                    state.project.assets.get(&c.asset).ok_or_else(|| {
                        ApiError::not_found(format!("asset {} not found", c.asset))
                    })?;
                if a.kind == AssetKind::Audio {
                    return Err(ApiError::invalid(format!("{item} is sound, not a picture")));
                }
                let p = &state.project;
                let size = p.frame_of(seq);
                let (w, h) = (size.width as f64, size.height as f64);
                let src_path = crate::import::resolve(dir, &a.path);
                let shown = (a.kind == AssetKind::Video).then_some(&src_path);
                let shown = shown.and_then(|f| ovs_media::shown_size(f));
                return Ok(Found {
                    sequence: sid.clone(),
                    track: t.id.clone(),
                    clip: c.clone(),
                    fps: p.fps,
                    out_size: (w, h),
                    src_size: match shown {
                        Some((w, h)) => (f64::from(w), f64::from(h)),
                        None => (a.width.unwrap_or(w), a.height.unwrap_or(h)),
                    },
                    src_path,
                    src_kind: a.kind,
                    // Asset lengths are in project frames.
                    src_duration_sec: a.duration_frames as f64 / p.fps,
                    dir: dir.to_path_buf(),
                });
            }
        }
    }
    Err(ApiError::not_found(format!("clip {item} not found")))
}

fn outside() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "OutsideClip",
        "That point is not on the clip's picture (it may be moved, scaled or turned). Pick a point on the clip.",
    )
}

/// Turns a target into a hint in the pixels of the decoded source (words are found later, inside the job).
pub fn resolve_target(
    svc: &ProjectService,
    f: &Found,
    target: Option<&Target>,
    at_sec: Option<f64>,
) -> ApiResult<Hint> {
    let (t, out, src) = (f.place_at(at_sec), f.out_size, f.src_size);
    let mut h = Hint {
        at_sec: f.source_sec(at_sec),
        ..Default::default()
    };
    // The picture is seen steadied: a place on it is somewhere else in the file.
    let (steadying, frame) = Steadying::at(f, h.at_sec);
    match target {
        None => {}
        Some(Target::Points { points }) => {
            for p in points {
                let p_at = geometry::to_source((p.x, p.y), &t, out, src).ok_or_else(outside)?;
                let (x, y) = steadying.to_file(frame, p_at);
                h.points.push((x, y, p.keep));
            }
        }
        Some(Target::Box { region: r }) => {
            let b = geometry::box_to_source((r.x, r.y, r.w, r.h), &t, out, src);
            h.r#box = Some(steadying.box_to_file(frame, b.ok_or_else(outside)?));
        }
        Some(Target::What { what }) => h.what = Some(what.clone()),
        Some(Target::Comment { comment }) => {
            let (_, state) = svc.require()?;
            let c = state
                .sequences
                .get(&f.sequence)
                .and_then(|s| s.comments.iter().find(|c| &c.id == comment))
                .ok_or_else(|| ApiError::not_found(format!("comment {comment} not found")))?;
            let r = c.region.as_ref().ok_or_else(|| {
                ApiError::invalid(format!("comment {comment} has no box drawn on the frame"))
            })?;
            // The box was drawn on the comment's frame: the clip is placed as it was there.
            let when = Some(c.at as f64 / f.fps);
            h.at_sec = f.source_sec(when);
            let b = geometry::box_to_source((r.x, r.y, r.w, r.h), &f.place_at(when), out, src);
            let (steadying, frame) = Steadying::at(f, h.at_sec);
            h.r#box = Some(steadying.box_to_file(frame, b.ok_or_else(outside)?));
        }
    }
    Ok(match f.src_kind {
        AssetKind::Video => h.decoded(&f.src_path),
        _ => h,
    })
}

/// The installed model for a runner (the shipped one first), or 409 `NeedsModel` naming the one to install.
pub fn pick_model(m: &Models, runner: &str) -> ApiResult<Recipe> {
    let preferred = PREFERRED
        .iter()
        .find(|(r, _)| *r == runner)
        .map(|(_, id)| *id);
    let all = m.recipes();
    let with_runner: Vec<&Recipe> = all
        .iter()
        .filter(|r| r.runner.as_deref() == Some(runner))
        .collect();
    if let Some(r) = with_runner
        .iter()
        .find(|r| Some(r.id.as_str()) == preferred && m.installed(&r.id))
        .or_else(|| with_runner.iter().find(|r| m.installed(&r.id)))
    {
        return Ok((*r).clone());
    }
    let want = with_runner
        .iter()
        .find(|r| Some(r.id.as_str()) == preferred)
        .or(with_runner.first());
    let (id, msg) = match want {
        Some(r) => (
            r.id.clone(),
            format!(
                "This needs {} (download: {}), which is not installed yet. Install it first (install_model {}).",
                r.name,
                download::now(m, r).text,
                r.id
            ),
        ),
        None => (
            preferred.unwrap_or(runner).to_string(),
            format!("No model that can do this ({runner}) is available."),
        ),
    };
    let mut e = ApiError::new(StatusCode::CONFLICT, "NeedsModel", msg);
    if let Some(r) = want {
        e = e.with_fields(json!({"modelName": r.name, "download": download::now(m, r)}));
    }
    e.item = Some(id);
    Err(e)
}

/// Runs one engine `generate` call for `r` with `inputs`, writing into `out`.
pub(crate) async fn engine(
    m: &Arc<Models>,
    ctx: &JobCtx,
    r: &Recipe,
    out: &Path,
    inputs: Value,
    span: (f64, f64),
) -> Result<Value, JobError> {
    std::fs::create_dir_all(out).map_err(JobError::failed)?;
    let given = inputs.as_object().cloned().unwrap_or_default();
    let given = crate::models::reads::with_read(&given).await?;
    let job = crate::models::generate::engine_job(r, &given, out);
    // An agent's model runs in the environment made for it.
    let python = crate::models::install::python_for(m, r);
    crate::models::install::gpu_step(
        m,
        ctx,
        r,
        |runs| crate::models::install::engine_spec_with(m, &python, "generate", runs),
        Some(job.to_string()),
        span,
    )
    .await?
    .ok_or_else(|| JobError::failed("the model finished without a result"))
}

/// Runs ffmpeg with `args`, writing `dest` (it appears only when finished). Dropping the future ends ffmpeg and removes
/// what it had written, so a job runs it in [`unless_cancelled`]. A hung encoder is ended by [`ovs_media::run`].
pub(crate) async fn ffmpeg(args: &[std::ffi::OsString], dest: &Path) -> Result<(), JobError> {
    let ff = ovs_media::ffmpeg_path().map_err(|e| JobError::failed(format!("ffmpeg: {e}")))?;
    let mut all: Vec<std::ffi::OsString> = ["-nostdin", "-y", "-hide_banner", "-loglevel", "error"]
        .map(Into::into)
        .into();
    all.extend_from_slice(args);
    ovs_media::with_temp_output(dest, |tmp| async move {
        all.push(tmp.clone().into_os_string());
        ovs_media::run(&ff, &all, ovs_media::RunOpts::default()).await?;
        // ffmpeg calls it a success when there was nothing to write (a time past the end).
        if !tmp.is_file() {
            return Err(ovs_media::MediaError::Failed {
                bin: "ffmpeg".into(),
                code: "0".into(),
                stderr_tail: "it wrote nothing".into(),
            });
        }
        Ok(())
    })
    .await
    .map_err(|e| match e {
        ovs_media::MediaError::Failed { stderr_tail, .. } => {
            JobError::failed(format!("ffmpeg: {}", stderr_tail.trim()))
        }
        e => JobError::failed(e),
    })
}

/// [`ffmpeg`], ended after `limit` however busy it is (for an encoder that has another to fall back on).
pub(crate) async fn ffmpeg_within(
    args: &[std::ffi::OsString],
    dest: &Path,
    limit: std::time::Duration,
) -> Result<(), JobError> {
    tokio::time::timeout(limit, ffmpeg(args, dest))
        .await
        .map_err(|_| {
            JobError::failed(format!(
                "ffmpeg did not finish within {} s",
                limit.as_secs()
            ))
        })?
}

/// Does `work` until the job is cancelled: then `work` is dropped where it waits (ending the ffmpeg it runs) and the
/// job ends as cancelled.
pub(crate) async fn unless_cancelled<T>(
    ctx: &JobCtx,
    work: impl Future<Output = Result<T, JobError>>,
) -> Result<T, JobError> {
    let cancel = ctx.cancel_token();
    tokio::select! {
        r = work => r,
        () = cancel.cancelled() => Err(JobError::Cancelled),
    }
}

/// A mask the user may still put on a clip (its job ended when it could not be applied).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub id: String,
    pub item: String,
    pub sequence: String,
    /// The folder of the project the clip is in: another one may hold a clip by the same id (a copy of it).
    #[serde(skip)]
    pub project: PathBuf,
    /// The mask asset, ready to add.
    pub asset: Value,
    /// Who asked for it.
    pub by: String,
    pub at: i64,
}

/// VFX state the core keeps (in memory).
#[derive(Default)]
pub struct Vfx {
    offers: Mutex<Vec<Offer>>,
    /// The picking session of the Select tool.
    pub picks: Arc<pick::Picks>,
}

impl Vfx {
    pub fn offers(&self) -> Vec<Offer> {
        self.offers.lock().unwrap().clone()
    }

    fn announce(&self, svc: &ProjectService) {
        svc.emit(&crate::events::CoreEvent::VfxOffers {
            offers: self.offers().iter().map(|o| json!(o)).collect(),
        });
    }

    /// Puts an offered mask on its clip, as the user.
    pub fn apply_offer(&self, svc: &ProjectService, id: &str) -> ApiResult<Value> {
        let o = self
            .offers()
            .into_iter()
            .find(|o| o.id == id)
            .ok_or_else(|| ApiError::not_found(format!("offer {id} not found")))?;
        let user = crate::service::default_actor();
        let r = put_mask(
            svc,
            &o.project,
            &o.sequence,
            &o.item,
            o.asset.clone(),
            &user,
            None,
        )?;
        self.dismiss(svc, id);
        Ok(r)
    }

    pub fn dismiss(&self, svc: &ProjectService, id: &str) {
        self.offers.lock().unwrap().retain(|o| o.id != id);
        self.announce(svc);
    }
}

/// Adds the mask asset and puts it on the clip (one history entry), keeping the clip's mask settings if it had some;
/// 409 `ProjectChanged` when `project` is not the open one.
fn put_mask(
    svc: &ProjectService,
    project: &Path,
    sequence: &str,
    item: &str,
    asset: Value,
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Value> {
    let (dir, state) = svc.require_in(project)?;
    let f = locate(&dir, &state, item, Some(sequence))?;
    if asset["of"].as_str() != Some(f.clip.asset.as_str()) {
        return Err(ApiError::invalid(format!(
            "the clip {item} shows another source now"
        )));
    }
    let (invert, feather, grow) = f
        .clip
        .mask
        .as_ref()
        .map(|m| (m.invert, m.feather, m.grow))
        .unwrap_or((false, 2.0, 0.0));
    let ops = vec![
        json!({ "op": "addAsset", "asset": asset }),
        json!({ "op": "setItem", "sequence": sequence, "item": item,
            "patch": { "mask": { "asset": asset["id"], "invert": invert, "feather": feather, "grow": grow } } }),
    ];
    svc.apply_in(project, &ops, actor, run_id, Some("Mask"))?;
    Ok(json!({ "item": item, "mask": asset["id"] }))
}

/// What a finished mask job ends with: its mask `asset` goes on the clip it was made for, or the effect that asked for
/// it is finished. Only in `project`: 409 `ProjectChanged` when another is open (then it waits: [`crate::landing`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn land_mask(
    vfx: &Vfx,
    svc: &ProjectService,
    project: &Path,
    clip: &MadeFor,
    asset: Value,
    after: &After,
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Value> {
    match after {
        After::PutOnClip => apply_result(vfx, svc, project, clip, asset, actor, run_id),
        _ => effects::finish(vfx, svc, project, clip, asset, after, actor, run_id),
    }
}

/// Applies a job's mask by the apply rules: only to the clip it was made for, still showing the same source, by an
/// actor who may still edit (its run still open). Otherwise it becomes an offer the user can apply (when the clip is
/// still there with that source).
fn apply_result(
    vfx: &Vfx,
    svc: &ProjectService,
    project: &Path,
    clip: &MadeFor,
    asset: Value,
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Value> {
    if clip.find(svc, project)?.is_none() {
        return Ok(gone());
    }
    let (sequence, item) = (&clip.sequence, &clip.item);
    Ok(
        match put_mask(svc, project, sequence, item, asset.clone(), actor, run_id) {
            Ok(v) => json!({ "applied": true, "mask": v["mask"] }),
            Err(e) if crate::landing::changed(&e) => return Err(e),
            Err(e) => {
                let o = Offer {
                    id: crate::jobs::random_uuid(),
                    item: item.clone(),
                    sequence: sequence.clone(),
                    project: project.to_path_buf(),
                    asset,
                    by: actor.name.clone(),
                    at: crate::jobs::now_ms(),
                };
                vfx.offers.lock().unwrap().push(o.clone());
                vfx.announce(svc);
                json!({ "applied": false, "offer": o.id, "reason": e.message })
            }
        },
    )
}

/// The answer when a result's clip is not there any more.
fn gone() -> Value {
    json!({ "applied": false, "reason": "the clip was deleted or shows another source" })
}

/// What a finished mask job does with its mask.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum After {
    /// Puts it on the clip.
    PutOnClip,
    /// Subject on top: a masked, silent copy of the clip on a new track above it.
    SubjectOnTop,
    /// Replace background: the mask on the clip, this asset on a new track below it.
    ReplaceBackground(String),
}

/// How a mask is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    /// SAM 2.1: the picked object, followed through the clip.
    Select,
    /// BiRefNet: people / the main subject, no picking.
    Cutout,
}

/// Starts a mask job for a clip. The result goes on the clip by the apply rules. `model`: the one to cut out with, for this
/// time ([`choice`]).
#[allow(clippy::too_many_arguments)]
pub fn start_mask(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    vfx: Arc<Vfx>,
    item: &str,
    sequence: Option<&str>,
    target: Option<&Target>,
    method: Method,
    at_sec: Option<f64>,
    model: Option<&str>,
    actor: Actor,
    run_id: Option<String>,
    after: After,
) -> ApiResult<Job> {
    let f = find_clip(&svc, item, sequence)?;
    let recipe = match (method, model) {
        (Method::Cutout, _) => choice::choose(&m, CUT_OUT, model)?,
        (Method::Select, None) => pick_model(&m, "sam-mask")?,
        (Method::Select, Some(_)) => {
            return Err(ApiError::invalid(
                "model is for a cut-out of the main subject: leave it out when a target is given",
            ));
        }
    };
    let finder = match target {
        Some(Target::What { .. }) => Some(pick_model(&m, "detect")?),
        _ => None,
    };
    let hint = resolve_target(&svc, &f, target, at_sec)?;
    let subject = f
        .src_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let label = format!("Mask: {subject}");
    let size = (f.clip.out - f.clip.r#in).max(1) as f64;
    Ok(svc.clone().jobs().add(JobSpec::new("vfx-mask", label, true, move |ctx| async move {
        still_there(&f.dir)?;
        let rel = format!("generated/{}", ctx.id());
        let out = f.dir.join(&rel);
        let mut work = ovs_media::TempDir::at(out.clone()).map_err(JobError::failed)?;
        let mut hint = hint;
        if let (Some(what), Some(finder)) = (hint.what.clone(), finder) {
            ctx.log(format!("Looking for \"{what}\"…"));
            let r = engine(&m, &ctx, &finder, &out.join("find"), json!({
                "source": { "path": f.src_path.to_string_lossy() }, "query": what, "atSec": hint.at_sec, "fps": f.fps }), (0.0, 0.1)).await?;
            let best = r["objects"].as_array().and_then(|o| o.first()).cloned();
            let Some(best) = best else {
                return Err(JobError::failed(format!("Nothing like \"{what}\" was found on that frame.")));
            };
            let b: Vec<f64> = best["box"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
            if b.len() == 4 {
                hint.r#box = Some([b[0], b[1], b[2], b[3]]);
            }
        }
        ctx.log(format!("Making the mask with {}…", recipe.name));
        let asset = if method == Method::Cutout && !choice::by_runner(&recipe, CUT_OUT) {
            cut_out_asset(&m, &ctx, &recipe, &f, &out, &rel).await?
        } else {
            let (from, to) = f.mask_range();
            let mut inputs = hint.inputs();
            inputs["source"] = json!({ "path": f.src_path.to_string_lossy() });
            inputs["fromSec"] = json!(from);
            inputs["toSec"] = json!(to);
            inputs["fps"] = json!(f.fps);
            if method == Method::Cutout {
                inputs["output"] = json!("mask");
            }
            let r = engine(&m, &ctx, &recipe, &out, inputs, (0.1, 0.9)).await?;
            unless_cancelled(&ctx, encode_mask(&f, &out, &rel, &r)).await?
        };
        work.keep();
        let _ = std::fs::remove_dir_all(out.join("find"));
        let clip = f.made_for();
        let files = [asset["path"].as_str().unwrap_or_default().to_string()];
        let done = land_mask(&vfx, &svc, &f.dir, &clip, asset.clone(), &after, &actor, run_id.as_deref());
        or_wait(done, &f.dir, &out, &files, || {
            Landing::Edit(Box::new(Edit { actor, run_id, edit: What::Mask { made_for: clip, asset, after } }))
        })
        .await
        .map(|v| made_with(v, &recipe))
    }).with_size(size).about(subject)))
}

/// A job's result with the model that did it.
fn made_with(mut result: Value, r: &Recipe) -> Value {
    if result.is_object() {
        result["model"] = choice::named(r);
    }
    result
}

/// The mask asset of a cut-out by a model that keeps the contract ([`parts`]).
async fn cut_out_asset(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    f: &Found,
    out: &Path,
    rel: &str,
) -> Result<Value, JobError> {
    let image = f.src_kind == AssetKind::Image;
    let made = out.join("mask.mkv");
    parts::cut_out(m, ctx, r, f, out, &made, (0.1, 0.95)).await?;
    let name = if image { "mask.png" } else { "mask.mkv" };
    if image {
        parts::still(ctx, &made, &out.join(name)).await?;
        let _ = std::fs::remove_file(&made);
    }
    (crate::import::on_disk(&out.join(name)).await).map_err(JobError::failed)?;
    let (n, (from, _)) = (parts::range(f).frames, f.mask_range());
    let over = (from, from + n as f64 / f.fps);
    Ok(mask_asset(
        f,
        format!("{rel}/{name}"),
        n as i64,
        f.fps,
        over,
    ))
}

/// The asset JSON of a mask of `f`: `n` frames at `fps`, over these seconds of the source.
fn mask_asset(f: &Found, path: String, n: i64, fps: f64, (from, to): (f64, f64)) -> Value {
    let image = f.src_kind == AssetKind::Image;
    json!({
        "id": ovs_project::new_id("a"),
        "path": path,
        "kind": if image { "image" } else { "video" },
        "durationFrames": if image { 0 } else { n },
        "srcFps": if image { Value::Null } else { json!(fps) },
        "width": f.src_size.0, "height": f.src_size.1,
        "hasAudio": false, "vfr": false, "proxy": null, "meta": {},
        "role": "mask", "of": f.clip.asset,
        "maskFromSec": from, "maskToSec": if image { 0.0 } else { to },
    })
}

/// Removes the frames `frames` (a pattern in the job's folder `out`) once they are encoded.
pub(crate) fn clear_frames(out: &Path, frames: &str) {
    let Some(dir) = Path::new(frames).parent().map(|d| out.join(d)) else {
        return;
    };
    let own = |p: &Path| p.canonicalize().ok();
    if own(&dir) != own(out) && crate::models::inside(out, &dir) {
        ovs_media::remove_dir_soon(&dir);
    }
}

/// Mask frames → the mask asset's file (FFV1 grayscale, or one PNG for a picture) and its asset JSON.
pub(crate) async fn encode_mask(
    f: &Found,
    out: &Path,
    rel: &str,
    r: &Value,
) -> Result<Value, JobError> {
    let frames = r["frames"]
        .as_str()
        .ok_or_else(|| JobError::failed("the model gave no mask frames"))?;
    let fps = r["fps"].as_f64().unwrap_or(f.fps);
    let (from, to) = (
        r["fromSec"].as_f64().unwrap_or(0.0),
        r["toSec"].as_f64().unwrap_or(0.0),
    );
    let frames_dir = out.join(Path::new(frames).parent().unwrap_or(Path::new("mask")));
    let n = std::fs::read_dir(&frames_dir)
        .map(|d| d.count())
        .unwrap_or(0) as i64;
    let image = f.src_kind == AssetKind::Image;
    let name = if image { "mask.png" } else { "mask.mkv" };
    if image {
        std::fs::copy(frames_dir.join("00001.png"), out.join(name)).map_err(JobError::failed)?;
        crate::import::on_disk(&out.join(name))
            .await
            .map_err(JobError::failed)?;
    } else {
        ffmpeg(
            &[
                "-framerate".into(),
                format!("{fps}").into(),
                "-i".into(),
                ovs_media::frame_pattern(out, frames),
                "-c:v".into(),
                "ffv1".into(),
                "-pix_fmt".into(),
                "gray".into(),
            ],
            &out.join(name),
        )
        .await?;
    }
    clear_frames(out, frames);
    let ends = (!image)
        .then(|| ovs_media::picture_facts(&f.src_path)?.pictures_end)
        .flatten();
    let to = mask_end(to, f.mask_range().1, ends, fps);
    Ok(mask_asset(f, format!("{rel}/{name}"), n, fps, (from, to)))
}

/// Up to which second of the source a mask holds that was asked for up to `asked` and has pictures up to `to`: all of it
/// when the source has no more pictures either (`ends`), for its last one stands still there.
fn mask_end(to: f64, asked: f64, ends: Option<f64>, fps: f64) -> f64 {
    if ends.is_some_and(|end| to + 1.5 / fps > end) {
        to.max(asked)
    } else {
        to
    }
}

#[cfg(test)]
mod mask_end {
    #[test]
    fn a_mask_of_the_last_picture_holds_as_long_as_it_stands() {
        use super::mask_end;
        assert_eq!(mask_end(2.0, 2.06, Some(2.0), 30.0), 2.06);
        // It stopped before, or it is not known where the pictures end.
        assert_eq!(mask_end(1.0, 2.06, Some(2.0), 30.0), 1.0);
        assert_eq!(mask_end(2.0, 2.06, None, 30.0), 2.0);
    }
}

/// Changes or removes a clip's mask (`setItem`).
#[allow(clippy::too_many_arguments)]
pub fn set_mask(
    svc: &ProjectService,
    item: &str,
    sequence: Option<&str>,
    invert: Option<bool>,
    feather: Option<f64>,
    grow: Option<f64>,
    remove: bool,
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Value> {
    let f = find_clip(svc, item, sequence)?;
    let patch = if remove {
        json!({ "mask": null })
    } else {
        let m = f
            .clip
            .mask
            .as_ref()
            .ok_or_else(|| ApiError::invalid(format!("clip {item} has no mask")))?;
        json!({ "mask": { "asset": m.asset, "invert": invert.unwrap_or(m.invert),
            "feather": feather.unwrap_or(m.feather), "grow": grow.unwrap_or(m.grow) } })
    };
    let ops = [json!({ "op": "setItem", "sequence": f.sequence, "item": item, "patch": patch })];
    let a = svc.apply(
        &ops,
        actor,
        run_id,
        Some(if remove {
            "Remove mask"
        } else {
            "Mask settings"
        }),
        None,
    )?;
    Ok(json!({ "touched": a.touched }))
}

/// Finds objects by words on one frame of a clip: every match with its box (0..1 of the output frame) and the frame
/// with the boxes numbered, as a PNG in base64.
pub async fn find(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    item: &str,
    sequence: Option<&str>,
    query: &str,
    at_sec: Option<f64>,
) -> ApiResult<Value> {
    let f = find_clip(&svc, item, sequence)?;
    let recipe = pick_model(&m, "detect")?;
    let at = f.source_sec(at_sec);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let q = query.to_string();
    let f2 = f.clone();
    svc.jobs().add(
        JobSpec::new(
            "vfx-find",
            format!("Find: {query}"),
            true,
            move |ctx| async move {
                let out = std::env::temp_dir().join(format!("ovs-find-{}", ctx.id()));
                let r = engine(
                    &m,
                    &ctx,
                    &recipe,
                    &out,
                    json!({
            "source": { "path": f2.src_path.to_string_lossy() }, "query": q, "atSec": at, "fps": f2.fps }),
                    (0.0, 1.0),
                )
                .await;
                let picture = match &r {
                    Ok(v) => unless_cancelled(&ctx, numbered(&out, v)).await.ok(),
                    Err(_) => None,
                };
                let _ = std::fs::remove_dir_all(&out);
                let sent = match &r {
                    Ok(v) => Ok(v.clone()),
                    Err(JobError::Cancelled) => Err("cancelled".to_string()),
                    Err(e) => Err(e.message().unwrap_or_default().to_string()),
                };
                let _ = tx.send((sent, picture));
                r.map(
                    |v| json!({ "objects": v["objects"].as_array().map(|a| a.len()).unwrap_or(0) }),
                )
            },
        )
        .about(query.to_string()),
    );
    let (r, picture) = rx
        .await
        .map_err(|_| ApiError::internal("the search stopped"))?;
    let r = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, "FindFailed", e))?;
    // The detector's picture (as decoded: a phone video's turn applied), else the size the asset says.
    let src = match (r["width"].as_f64(), r["height"].as_f64()) {
        (Some(w), Some(h)) if w > 0.0 && h > 0.0 => (w, h),
        _ => f.src_size,
    };
    let (t, out) = (f.place_at(at_sec), f.out_size);
    let (steadying, frame) = Steadying::at(&f, at);
    let objects: Vec<Value> = r["objects"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, o)| {
            let b: Vec<f64> = o["box"].as_array()?.iter().filter_map(Value::as_f64).collect();
            // A malformed box is skipped (ids still match the numbers on the picture).
            let &[x0, y0, x1, y1] = b.as_slice() else {
                return None;
            };
            let shown = steadying.box_to_shown(frame, [x0, y0, x1, y1]);
            let (x, y, w, h) = geometry::box_to_output(shown, &t, out, src);
            // `crop`: the box on the found picture (0..1), for a thumbnail of each.
            let crop = json!({ "x": x0 / src.0, "y": y0 / src.1, "w": (x1 - x0) / src.0, "h": (y1 - y0) / src.1 });
            Some(json!({ "id": i + 1, "label": o["label"], "score": o["score"], "box": { "x": x, "y": y, "w": w, "h": h }, "crop": crop }))
        })
        .collect();
    Ok(
        json!({ "objects": objects, "image": picture.unwrap_or_default(), "size": { "w": src.0, "h": src.1 } }),
    )
}

/// The detector's frame with each box drawn and numbered (1, 2, …), as base64 PNG.
async fn numbered(out: &Path, r: &Value) -> Result<String, JobError> {
    let frame = out.join(r["frame"].as_str().unwrap_or("frame.png"));
    let font = std::env::var("OVS_FONT")
        .ok()
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| "C:/Windows/Fonts/malgun.ttf".into());
    let font = crate::vfx::escape(&font.replace('\\', "/"));
    let mut draw: Vec<String> = Vec::new();
    for (i, o) in r["objects"].as_array().into_iter().flatten().enumerate() {
        let b: Vec<f64> = o["box"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_f64)
            .collect();
        if b.len() != 4 {
            continue;
        }
        let (x, y, w, h) = (
            b[0].round(),
            b[1].round(),
            (b[2] - b[0]).round(),
            (b[3] - b[1]).round(),
        );
        draw.push(format!("drawbox=x={x}:y={y}:w={w}:h={h}:color=yellow:t=3"));
        draw.push(format!(
            "drawtext=fontfile={font}:text={}:x={x}+6:y={y}+4:fontsize=28:fontcolor=black:box=1:boxcolor=yellow",
            i + 1
        ));
    }
    let dest = out.join("numbered.png");
    let vf = if draw.is_empty() {
        "null".to_string()
    } else {
        draw.join(",")
    };
    let run = ffmpeg(
        &[
            "-i".into(),
            frame.clone().into_os_string(),
            "-vf".into(),
            vf.into(),
        ],
        &dest,
    )
    .await;
    if run.is_err() {
        // No font: the boxes alone.
        let boxes: Vec<String> = draw
            .into_iter()
            .filter(|d| d.starts_with("drawbox"))
            .collect();
        let vf = if boxes.is_empty() {
            "null".to_string()
        } else {
            boxes.join(",")
        };
        ffmpeg(
            &["-i".into(), frame.into_os_string(), "-vf".into(), vf.into()],
            &dest,
        )
        .await?;
    }
    Ok(base64(&std::fs::read(&dest).map_err(JobError::failed)?))
}

/// Escapes for an ffmpeg filter option value.
fn escape(s: &str) -> String {
    ovs_render::compose::graph::escape_filter_text(s)
}

/// Standard base64 with padding.
pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        s.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    s
}

#[cfg(test)]
mod tests {
    /// Only a folder inside the job's own goes: a model may name frames beside its result, or anywhere at all.
    #[test]
    fn encoded_frames_go_but_never_the_result_or_a_folder_elsewhere() {
        let root = std::env::temp_dir().join(format!("ovs-frames-{}", std::process::id()));
        let (out, other) = (root.join("job"), root.join("other"));
        for d in [out.join("frames"), out.clone(), other.clone()] {
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("00001.png"), "").unwrap();
        }
        let elsewhere = other.join("%05d.png").to_string_lossy().into_owned();
        for frames in ["%05d.png", "../other/%05d.png", &elsewhere] {
            super::clear_frames(&out, frames);
            assert!(out.join("frames").join("00001.png").is_file(), "{frames}");
            assert!(other.join("00001.png").is_file(), "{frames}");
        }
        super::clear_frames(&out, "frames/%05d.png");
        assert!(!out.join("frames").exists());
        assert!(out.join("00001.png").is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(super::base64(b"Man"), "TWFu");
        assert_eq!(super::base64(b"Ma"), "TWE=");
        assert_eq!(super::base64(b"M"), "TQ==");
        assert_eq!(super::base64(&[0x89, b'P', b'N', b'G']), "iVBORw==");
    }

    /// A 640×360 clip at timeline 30 from source frame 10 (30 fps) on a 1920×1080 frame.
    fn found(transform: serde_json::Value, effects: serde_json::Value) -> super::Found {
        super::Found {
            sequence: "s".into(),
            track: "t".into(),
            clip: serde_json::from_value(serde_json::json!({
                "id": "c", "start": 30, "version": 1, "asset": "a", "in": 10, "out": 70, "volumeDb": 0,
                "transform": transform, "effects": effects
            }))
            .unwrap(),
            fps: 30.0,
            out_size: (1920.0, 1080.0),
            src_size: (640.0, 360.0),
            src_path: "a.mp4".into(),
            src_kind: ovs_project::AssetKind::Video,
            src_duration_sec: 10.0,
            dir: ".".into(),
        }
    }

    #[test]
    fn a_sped_clip_is_read_at_the_source_frame_its_map_shows() {
        // Half speed: timeline frame 4 of the clip (30 + 4) shows source frame in + 2. Picking, masks, finding and
        // guide references all load the frame at this time.
        let mut f = found(
            serde_json::json!({"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}),
            serde_json::json!([]),
        );
        (f.clip.speed, f.clip.speed_from, f.clip.duration) =
            (Some(ovs_project::Keyed::Num(0.5)), Some(10), Some(120));
        assert_eq!(f.source_sec(Some(34.0 / 30.0)), 12.0 / 30.0);
        // Reversed: its first frame shows the last of its range (out - 1).
        (f.clip.speed, f.clip.speed_from, f.clip.duration) =
            (Some(ovs_project::Keyed::Num(-1.0)), Some(70), Some(60));
        assert_eq!(f.source_sec(Some(1.0)), 69.0 / 30.0);
        // The middle (no time given) is the clip's middle on the timeline: frame 30 of 60 shows 70 - 30 - 1.
        assert_eq!(f.source_sec(None), 39.0 / 30.0);
    }

    fn source_of(f: &super::Found, pt: (f64, f64), at_sec: f64) -> Option<(f64, f64)> {
        super::geometry::to_source(pt, &f.place_at(Some(at_sec)), f.out_size, f.src_size)
    }

    #[test]
    fn a_shaken_clip_is_picked_where_it_is_drawn() {
        // The shake moves the picture 192 px right at source frame 20 (timeline 40): the frame's 0.6 is its centre.
        let f = found(
            serde_json::json!({"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}),
            serde_json::json!([{"id": "e1", "effect": "shake", "on": true,
                "settings": {"at": 0, "length": 30, "strength": 1},
                "channels": {"x": [{"f": 10, "v": 0}, {"f": 20, "v": 192}, {"f": 30, "v": 0}]}}]),
        );
        let s = source_of(&f, (0.6, 0.5), 40.0 / 30.0).unwrap();
        assert!(
            (s.0 - 320.0).abs() < 1e-6 && (s.1 - 180.0).abs() < 1e-6,
            "{s:?}"
        );
        // Pushed in (scale keys of its own) as well: the clip's own keys count at the same key time.
        let f = found(
            serde_json::json!({"x": 0, "y": 0, "scale": {"keys": [{"f": 10, "v": 1}, {"f": 20, "v": 0.5}]},
                "rotation": 0, "opacity": 1}),
            serde_json::json!([]),
        );
        assert!(source_of(&f, (0.2, 0.5), 40.0 / 30.0).is_none());
        assert!(source_of(&f, (0.2, 0.5), 1.0).is_some());
    }

    #[test]
    fn a_flipped_anchored_stretched_clip_is_picked_where_it_is_drawn() {
        let f = found(
            serde_json::json!({"x": 0, "y": 0, "scale": 0.5, "rotation": 0, "opacity": 1, "scaleX": 2,
                "anchorX": -960, "anchorY": -540, "flipX": true}),
            serde_json::json!([]),
        );
        // The picture fills the frame's top half, mirrored: the frame's (0.25, 0.25) is the source's (480, 180).
        let s = source_of(&f, (0.25, 0.25), 1.5).unwrap();
        assert!(
            (s.0 - 480.0).abs() < 1e-6 && (s.1 - 180.0).abs() < 1e-6,
            "{s:?}"
        );
        assert!(source_of(&f, (0.25, 0.75), 1.5).is_none());
    }
}
