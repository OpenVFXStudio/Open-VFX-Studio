//! Making control maps as project assets (stage 2d, Decisions 3, 4, 5, 7 and 8): a clip's source frame as a
//! reference picture, a map made from a reference by a detector or OVS's own runner, and a pose edit or a remake
//! with new settings as a new file plus one `setAsset` (so Undo brings the previous map back). People and agents
//! use the same functions; nothing here downloads anything.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use axum::http::StatusCode;
use ovs_project::{Actor, Asset, AssetKind, State};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{ControlKind, default_settings, detectors};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobCtx, JobError, JobSpec};
use crate::landing::{Edit as WaitingEdit, Landing, What, or_wait, still_there};
use crate::licence;
use crate::models::Models;
use crate::models::install::{Runs, engine_spec_with, gpu_step, python_for, run_step};
use crate::models::recipe::Recipe;
use crate::service::ProjectService;
use crate::vfx::{Found, find_clip, unless_cancelled};

/// The file the engine writes a map to.
const MAP_FILE: &str = "control.png";
/// Beside the result of a pose map without a person.
const NOBODY: &str = "No person was found in the picture, so the map is empty and guides nothing. The models know photos of people best, \
     drawings often not: take another picture or the other detector, or place the joints yourself (set_pose).";

/// The licence of a map OVS's own code made (edges, soft edges, a pose drawn from given joints): nothing to follow.
const OWN: &str = "OVS";

/// Where a map's reference comes from.
#[derive(Debug, Clone)]
pub enum Source {
    /// An image asset of the project.
    Asset(String),
    /// The source frame of a clip at a timeline time (none: the clip's middle).
    Clip {
        item: String,
        at_sec: Option<f64>,
        sequence: Option<String>,
    },
}

impl Source {
    /// What `meta.control.from` says.
    fn json(&self) -> Value {
        match self {
            Source::Asset(a) => json!({ "asset": a }),
            Source::Clip { item, at_sec, .. } => json!({ "item": item, "atSec": at_sec }),
        }
    }
}

/// A pose edit or a remake.
#[derive(Debug, Clone)]
pub enum Edit {
    /// New joints (a pose map only): the picture is drawn again from them.
    Pose(Value),
    /// New settings, merged onto the map's own: the map is made again from its reference.
    Settings(Map<String, Value>),
}

fn not_installed(m: &Models, r: Option<&Recipe>, id: &str) -> ApiError {
    let msg = match r {
        Some(r) => format!(
            "This needs {} (download: {}), which is not installed yet. Install it first (install_model {}).",
            r.name,
            crate::models::download::now(m, r).text,
            r.id
        ),
        None => format!("This needs the model {id}, which is not installed (install_model {id})."),
    };
    let mut e = ApiError::new(StatusCode::CONFLICT, "ModelNotInstalled", msg);
    e.item = Some(id.to_string());
    e
}

/// The detector recipe for `kind` (the asked one, else the default), installed; none for kinds OVS makes itself.
fn detector_for(m: &Models, kind: ControlKind, asked: Option<&str>) -> ApiResult<Option<Recipe>> {
    if kind == ControlKind::Reference {
        return Err(ApiError::invalid(
            "a reference guide is the picture itself: give it to an IP-Adapter, no map is made",
        ));
    }
    let ids = detectors(kind);
    let id = match asked {
        None => match ids.first() {
            Some(id) => *id,
            None => return Ok(None),
        },
        Some(a) if ids.contains(&a) => a,
        Some(a) => {
            return Err(ApiError::invalid(if ids.is_empty() {
                format!(
                    "{} maps are made by OVS itself: no detector ({a})",
                    name(kind)
                )
            } else {
                format!(
                    "{a} does not make {} maps; use one of: {}",
                    name(kind),
                    ids.join(", ")
                )
            }));
        }
    };
    let r = m.recipe(id);
    if r.is_none() || !m.installed(id) {
        return Err(not_installed(m, r.as_ref(), id));
    }
    Ok(r)
}

fn name(kind: ControlKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// `kind` from its name.
pub fn kind_of(s: &str) -> ApiResult<ControlKind> {
    serde_json::from_value(json!(s)).map_err(|_| {
        ApiError::invalid(format!(
            "kind is pose, depth, edges, softedge, normal or reference, not {s}"
        ))
    })
}

/// The settings a map of `kind` made by `detector` takes.
fn setting_keys(kind: ControlKind, detector: Option<&str>) -> &'static [&'static str] {
    match kind {
        ControlKind::Edges => &["low", "high"],
        ControlKind::Softedge => &["strength"],
        ControlKind::Pose if detector == Some("dwpose") => &["hands", "face"],
        _ => &[],
    }
}

/// Checks `given` for `kind` made by `detector` (edges `low`/`high` 0 to 255, soft edge `strength` 0 to 1, DWPose
/// `hands`/`face` on or off; any other key is refused, so a misspelt one is not silently ignored) and lays it over
/// `base`.
fn settings(
    kind: ControlKind,
    detector: Option<&str>,
    base: &Map<String, Value>,
    given: &Map<String, Value>,
) -> ApiResult<Map<String, Value>> {
    let keys = setting_keys(kind, detector);
    if let Some(k) = given.keys().find(|k| !keys.contains(&k.as_str())) {
        let what = match detector {
            Some(d) => format!("{} maps made by {d}", name(kind)),
            None => format!("{} maps", name(kind)),
        };
        return Err(ApiError::invalid(if keys.is_empty() {
            format!("settings.{k}: {what} take no settings")
        } else {
            format!("settings.{k}: {what} take {}", keys.join(", "))
        }));
    }
    let number = |k: &str, hi: f64| -> ApiResult<()> {
        match given.get(k) {
            None => Ok(()),
            Some(v)
                if v.as_f64()
                    .is_some_and(|x| x.is_finite() && (0.0..=hi).contains(&x)) =>
            {
                Ok(())
            }
            Some(_) => Err(ApiError::invalid(format!(
                "settings.{k} is a number from 0 to {hi}"
            ))),
        }
    };
    match kind {
        ControlKind::Edges => {
            number("low", 255.0)?;
            number("high", 255.0)?;
        }
        ControlKind::Softedge => number("strength", 1.0)?,
        ControlKind::Pose => {
            for k in ["hands", "face"] {
                if given.get(k).is_some_and(|v| !v.is_boolean()) {
                    return Err(ApiError::invalid(format!("settings.{k} is true or false")));
                }
            }
        }
        _ => {}
    }
    let mut out = base.clone();
    out.extend(given.clone());
    Ok(out)
}

/// The settings of a request (`null` or absent: none).
pub fn settings_arg(v: Option<&Value>) -> ApiResult<Map<String, Value>> {
    match v {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(m)) => Ok(m.clone()),
        Some(_) => Err(ApiError::invalid("settings is an object")),
    }
}

/// The picture the engine reads, as `(asset id, absolute file)`.
fn picture(dir: &Path, a: &Asset) -> ApiResult<(String, PathBuf)> {
    if a.kind != AssetKind::Image {
        return Err(ApiError::invalid(format!(
            "{} is not a picture: give an image asset, or a clip and a time",
            a.id
        )));
    }
    Ok((a.id.clone(), crate::import::resolve(dir, &a.path)))
}

/// What a map is made from, checked before the job starts.
enum Origin {
    /// An image asset (also an image clip's own picture).
    Picture(String, PathBuf),
    /// A video clip's frame at this source second.
    Frame(Box<Found>, f64),
}

fn from_of(svc: &ProjectService, source: &Source) -> ApiResult<Origin> {
    let (dir, state) = svc.require()?;
    match source {
        Source::Asset(id) => {
            let a = state
                .project
                .assets
                .get(id)
                .ok_or_else(|| ApiError::not_found(format!("asset {id} not found")))?;
            let (id, path) = picture(&dir, a)?;
            Ok(Origin::Picture(id, path))
        }
        Source::Clip {
            item,
            at_sec,
            sequence,
        } => {
            let f = find_clip(svc, item, sequence.as_deref())?;
            if f.src_kind == AssetKind::Image {
                return Ok(Origin::Picture(f.clip.asset.clone(), f.src_path.clone()));
            }
            let at = f.source_sec(*at_sec);
            Ok(Origin::Frame(Box::new(f), at))
        }
    }
}

/// Grabs a clip's source frame at `src_sec` into `out/reference.png` and returns it as a reference asset (not added
/// yet): `role: "reference"`, `of` the clip's asset, `meta.reference = {item, atSec}`.
async fn grab_reference(
    f: &Found,
    src_sec: f64,
    at_sec: Option<f64>,
    out: &Path,
) -> Result<Asset, JobError> {
    std::fs::create_dir_all(out).map_err(JobError::failed)?;
    let file = out.join("reference.png");
    // The picture shown at that frame, which in a still stretch is an earlier one.
    let grid = ovs_media::read_shown(&f.src_path, (src_sec * f.fps).round() as i64, 1, f.fps)
        .await
        .map_err(JobError::failed)?;
    let mut args: Vec<std::ffi::OsString> = ovs_media::KEEP_FILTERS.map(Into::into).into();
    args.extend([
        "-ss".into(),
        grid.ss.into(),
        "-t".into(),
        grid.t.into(),
        "-i".into(),
        f.src_path.clone().into_os_string(),
        "-frames:v".into(),
        "1".into(),
    ]);
    let read = ovs_media::probe(&f.src_path)
        .await
        .map_or(ovs_media::Colours::Said, |p| p.colours())
        .read_picture()
        .map_err(JobError::failed)?;
    let vf = format!("{},{read}", grid.filters.join(","));
    args.extend(["-vf", &vf].map(Into::into));
    crate::vfx::ffmpeg(&args, &file).await.map_err(|e| {
        JobError::failed(format!(
            "no frame at {src_sec:.2} s of the clip's source ({})",
            e.message().unwrap_or_default()
        ))
    })?;
    let mut a = crate::import::probe_asset(&f.dir, f.fps, &file.to_string_lossy())
        .await
        .map_err(|e| JobError::failed(e.message))?;
    a.role = Some("reference".into());
    a.of = Some(f.clip.asset.clone());
    a.meta.insert(
        "reference".into(),
        json!({ "item": f.clip.id, "atSec": at_sec, "sourceSec": src_sec }),
    );
    Ok(a)
}

/// Adds assets to `project` (409 `ProjectChanged` when another is open) as one change, in the run when it is still open.
pub(crate) fn add_assets(
    svc: &ProjectService,
    project: &Path,
    assets: &[&Asset],
    actor: &Actor,
    run_id: Option<&str>,
    label: &str,
) -> ApiResult<()> {
    let ops: Vec<Value> = assets
        .iter()
        .map(|a| json!({ "op": "addAsset", "asset": a }))
        .collect();
    let run = svc.open_run(run_id);
    svc.apply_in(project, &ops, actor, run.as_deref(), Some(label))?;
    Ok(())
}

/// How a job that made `assets` in its folder `out` ends: with them in `project` and the answer `made`, or waiting for
/// that project ([`crate::landing`]).
#[allow(clippy::too_many_arguments)]
async fn assets_made(
    svc: &ProjectService,
    project: &Path,
    out: &Path,
    assets: &[&Asset],
    actor: &Actor,
    run_id: Option<String>,
    label: &str,
    made: Value,
) -> Result<Value, JobError> {
    let files: Vec<String> = assets.iter().map(|a| a.path.clone()).collect();
    let added = add_assets(svc, project, assets, actor, run_id.as_deref(), label);
    or_wait(added.map(|()| made), project, out, &files, || {
        Landing::Edit(Box::new(WaitingEdit {
            actor: actor.clone(),
            run_id,
            edit: What::Assets {
                assets: assets.iter().map(|a| (*a).clone()).collect(),
                label: label.to_string(),
            },
        }))
    })
    .await
}

/// `POST /api/controls/reference`: a `control-reference` job whose result is `{asset, grabbed}`: the clip's source
/// frame at `at_sec`, added as a reference asset (`grabbed: true`), or an image clip's own picture, which is its
/// reference already (`grabbed: false`, nothing added).
pub fn reference(
    svc: Arc<ProjectService>,
    item: &str,
    sequence: Option<&str>,
    at_sec: Option<f64>,
    actor: Actor,
    run_id: Option<String>,
) -> ApiResult<Job> {
    reference_job(svc, item, sequence, at_sec, actor, run_id, false)
}

/// `make_control_map` with `kind: "reference"` (an IP-Adapter's picture): from a clip, its source frame as
/// [`reference`] grabs it; from an image asset, that asset (a job that ends at once, nothing added). No detector, no
/// settings. Its result is a make result: `{asset, reference, grabbed, kind: "reference", path?}`.
fn make_reference(
    svc: Arc<ProjectService>,
    source: Source,
    detector: Option<&str>,
    given: &Map<String, Value>,
    actor: Actor,
    run_id: Option<String>,
) -> ApiResult<Job> {
    if let Some(d) = detector {
        return Err(ApiError::invalid(format!(
            "a reference is the picture itself: it takes no detector ({d})"
        )));
    }
    settings(ControlKind::Reference, None, &Map::new(), given)?;
    match source {
        Source::Clip {
            item,
            at_sec,
            sequence,
        } => reference_job(svc, &item, sequence.as_deref(), at_sec, actor, run_id, true),
        Source::Asset(_) => {
            let Origin::Picture(id, path) = from_of(&svc, &source)? else {
                return Err(ApiError::invalid("from is {asset} or {item, atSec}"));
            };
            let subject = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            Ok(svc.jobs().add(
                JobSpec::new(
                    "control-reference",
                    format!("Reference: {subject}"),
                    false,
                    move |_ctx| async move {
                        Ok(json!({ "asset": id, "reference": id, "grabbed": false, "kind": "reference" }))
                    },
                )
                .about(subject),
            ))
        }
    }
}

/// The `control-reference` job; `make`: its result also says `reference` and `kind` as a make result does.
fn reference_job(
    svc: Arc<ProjectService>,
    item: &str,
    sequence: Option<&str>,
    at_sec: Option<f64>,
    actor: Actor,
    run_id: Option<String>,
    make: bool,
) -> ApiResult<Job> {
    let f = find_clip(&svc, item, sequence)?;
    let src = f.source_sec(at_sec);
    let svc2 = svc.clone();
    let subject = f
        .src_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok(svc.jobs().add(
        JobSpec::new(
            "control-reference",
            format!("Reference: {subject}"),
            false,
            move |ctx| async move {
                let as_made = |mut v: Value| {
                    if make {
                        v["reference"] = v["asset"].clone();
                        v["kind"] = json!("reference");
                    }
                    v
                };
                if f.src_kind == AssetKind::Image {
                    return Ok(as_made(json!({ "asset": f.clip.asset, "grabbed": false })));
                }
                still_there(&f.dir)?;
                let grab = f.dir.join(format!("generated/{}", ctx.id()));
                let mut work = ovs_media::TempDir::at(grab.clone()).map_err(JobError::failed)?;
                let a = unless_cancelled(&ctx, grab_reference(&f, src, at_sec, &grab)).await?;
                let made = as_made(json!({ "asset": a.id, "grabbed": true, "path": a.path }));
                let what = "Reference picture";
                let r =
                    assets_made(&svc2, &f.dir, &grab, &[&a], &actor, run_id, what, made).await?;
                work.keep();
                Ok(r)
            },
        )
        .about(subject),
    ))
}

/// The job one engine `generate` call gets: a detector's recipe, model and pinned files (`modelFiles`: the pose
/// runner reads its person detector from it), or OVS's own `controlmap` runner, which needs no model.
fn engine_job(r: Option<&Recipe>, inputs: &Value, out: &Path) -> Value {
    match r {
        Some(r) => {
            let files: Map<String, Value> = r
                .files
                .iter()
                .map(|f| (f.repo.clone(), json!(f.revision)))
                .collect();
            json!({
                "recipe": r.dir.to_string_lossy(), "model": r.id, "inputs": inputs, "runner": r.runner,
                "repo": r.repo, "revision": r.revision, "remoteCode": r.remote_code,
                "out": out.to_string_lossy(), "modelFiles": files,
            })
        }
        None => json!({ "runner": "controlmap", "inputs": inputs, "out": out.to_string_lossy() }),
    }
}

/// Runs the engine once, writing `control.png` into `out`: a detector in the GPU lane (the family engine parks
/// first), OVS's own runner on the processor.
async fn run_engine(
    m: &Models,
    ctx: &JobCtx,
    r: Option<&Recipe>,
    inputs: Value,
    out: &Path,
) -> Result<Value, JobError> {
    std::fs::create_dir_all(out).map_err(JobError::failed)?;
    let job = engine_job(r, &inputs, out).to_string();
    let python = match r {
        Some(r) => python_for(m, r),
        None => m.paths.python(),
    };
    let spec = |runs| engine_spec_with(m, &python, "generate", runs);
    // A detector's files were installed with consent: a run never downloads (a missing file is an error).
    let offline = |runs| spec(runs).env("HF_HUB_OFFLINE", "1".to_string());
    let result = match r {
        Some(r) => gpu_step(m, ctx, r, offline, Some(job), (0.05, 0.9)).await?,
        None => run_step(m, ctx, spec(Runs::NoModel), Some(job), (0.05, 0.9)).await?,
    }
    .ok_or_else(|| JobError::failed("the engine finished without a result"))?;
    if !out.join(MAP_FILE).is_file() {
        return Err(JobError::failed("the engine wrote no control map"));
    }
    crate::import::on_disk(&out.join(MAP_FILE))
        .await
        .map_err(JobError::failed)?;
    Ok(result)
}

/// `meta.control` of a new map (Decision 3).
fn control_meta(
    kind: ControlKind,
    detector: Option<&Recipe>,
    settings: &Map<String, Value>,
    from: Value,
    pose: Option<&Value>,
) -> Value {
    let mut c = json!({ "kind": kind, "settings": settings, "from": from });
    match detector {
        Some(r) => {
            c["detector"] = json!(r.id);
            c["detectorName"] = json!(r.name);
            c["licence"] = json!(r.license);
            if let Some(n) = &r.license_name {
                c["licenceName"] = json!(n);
            }
            c["label"] = json!(licence::recipe_label(r));
        }
        None => {
            c["detector"] = Value::Null;
            c["licence"] = json!(OWN);
            c["label"] = json!(licence::Label {
                use_: licence::Use::Commercial,
                credit: false,
            });
        }
    }
    if let Some(p) = pose.filter(|p| p.is_object()) {
        c["pose"] = p.clone();
    }
    c
}

fn engine_inputs(kind: ControlKind, image: &Path, settings: &Map<String, Value>) -> Value {
    json!({ "kind": kind, "image": image.to_string_lossy(), "settings": settings })
}

/// `POST /api/controls/make`: a `control-make` job that makes a map of `kind` from `source` and adds it (with the
/// reference grabbed from a clip, when it is one) as one change. Its result: `{asset, reference, grabbed, kind,
/// path}` (`grabbed`: a frame of a video clip was taken as a new reference asset). A `reference` is the picture
/// itself: a `control-reference` job, no map ([`make_reference`]).
#[allow(clippy::too_many_arguments)]
pub fn make(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    source: Source,
    kind: ControlKind,
    detector: Option<&str>,
    given: &Map<String, Value>,
    actor: Actor,
    run_id: Option<String>,
) -> ApiResult<Job> {
    if kind == ControlKind::Reference {
        return make_reference(svc, source, detector, given, actor, run_id);
    }
    let recipe = detector_for(&m, kind, detector)?;
    let base = default_settings(kind)
        .as_object()
        .cloned()
        .unwrap_or_default();
    let settings = settings(kind, recipe.as_ref().map(|r| r.id.as_str()), &base, given)?;
    // The map belongs to the project it is asked in, whatever is open when the job runs.
    let (dir, state) = svc.require()?;
    let fps = state.project.fps;
    let from = from_of(&svc, &source)?;
    let at_sec = match &source {
        Source::Clip { at_sec, .. } => *at_sec,
        Source::Asset(_) => None,
    };
    let from_json = source.json();
    let label = format!("Control map: {}", name(kind));
    let gpu = recipe.is_some();
    let subject = recipe
        .as_ref()
        .map(|r| r.name.clone())
        .unwrap_or_else(|| name(kind));
    Ok(svc.clone().jobs().add(
        JobSpec::new("control-make", label, gpu, move |ctx| async move {
            still_there(&dir)?;
            let out = dir.join(format!("generated/{}", ctx.id()));
            let mut work = ovs_media::TempDir::at(out.clone()).map_err(JobError::failed)?;
            let (reference, image, grabbed) = match from {
                Origin::Picture(id, path) => (id, path, None),
                Origin::Frame(f, src) => {
                    ctx.log("Taking the clip's frame…".to_string());
                    let a =
                        unless_cancelled(&ctx, grab_reference(&f, src, at_sec, &out)).await?;
                    let path = crate::import::resolve(&dir, &a.path);
                    (a.id.clone(), path, Some(a))
                }
            };
            ctx.log(format!("Making the {} map…", name(kind)));
            let r = run_engine(
                &m,
                &ctx,
                recipe.as_ref(),
                engine_inputs(kind, &image, &settings),
                &out,
            )
            .await?;
            let mut a = crate::import::probe_asset(
                &dir,
                fps,
                &out.join(MAP_FILE).to_string_lossy(),
            )
            .await
            .map_err(|e| JobError::failed(e.message))?;
            a.role = Some("control".into());
            a.of = Some(reference.clone());
            a.meta.insert(
                "control".into(),
                control_meta(kind, recipe.as_ref(), &settings, from_json, r.get("pose")),
            );
            let mut adds: Vec<&Asset> = grabbed.iter().collect();
            adds.push(&a);
            let mut made = json!({ "asset": a.id, "reference": reference, "grabbed": adds.len() > 1, "kind": kind, "path": a.path });
            if r["pose"]["people"].as_array().is_some_and(Vec::is_empty) {
                ctx.log("No person was found in the picture.".to_string());
                made["note"] = json!(NOBODY);
            }
            let r = assets_made(&svc, &dir, &out, &adds, &actor, run_id, "Control map", made).await?;
            work.keep();
            Ok(r)
        })
        .about(subject),
    ))
}

/// A control map of the open project and its `meta.control`.
pub fn control_map(svc: &ProjectService, id: &str) -> ApiResult<(Asset, Value)> {
    map_in(&svc.require()?.1, id)
}

fn map_in(state: &State, id: &str) -> ApiResult<(Asset, Value)> {
    let a = state
        .project
        .assets
        .get(id)
        .ok_or_else(|| ApiError::not_found(format!("asset {id} not found")))?;
    let c = a
        .meta
        .get("control")
        .filter(|c| a.role.as_deref() == Some("control") && c["kind"].is_string())
        .ok_or_else(|| ApiError::invalid(format!("{id} is not a control map")))?;
    Ok((a.clone(), c.clone()))
}

/// `GET /api/controls/{asset}`: what the map is.
pub fn describe(svc: &ProjectService, id: &str) -> ApiResult<Value> {
    let (a, c) = control_map(svc, id)?;
    let mut v = json!({
        "asset": a.id, "path": a.path, "of": a.of, "kind": c["kind"],
        "detector": c.get("detector").cloned().unwrap_or(Value::Null),
        "settings": c.get("settings").cloned().unwrap_or_else(|| json!({})),
        "label": c["label"], "licence": c["licence"], "from": c["from"],
    });
    for k in ["detectorName", "licenceName", "pose", "edited"] {
        if let Some(x) = c.get(k).filter(|x| !x.is_null()) {
            v[k] = x.clone();
        }
    }
    Ok(v)
}

/// A pose's outline is checked here (an object with a `people` list of objects); the engine checks the rest.
fn check_pose(p: &Value) -> ApiResult<()> {
    let ok = p["people"]
        .as_array()
        .is_some_and(|people| people.iter().all(Value::is_object));
    if ok {
        Ok(())
    } else {
        Err(ApiError::invalid(
            "pose is {width, height, people: [{body, hands?, face?}]}",
        ))
    }
}

/// A side of the picture, as the engine takes it: a whole number of pixels from 1 to 8192.
fn side(v: Option<f64>) -> u64 {
    v.filter(|x| x.is_finite())
        .map_or(512.0, |x| x.round())
        .clamp(1.0, 8192.0) as u64
}

/// The control maps being edited now, by project folder and asset id: one edit of a map at a time.
static EDITING: LazyLock<Mutex<HashSet<(PathBuf, String)>>> = LazyLock::new(Default::default);

/// One map's edit slot, held from the request until its job ends (or is dropped unrun).
struct Editing((PathBuf, String));

impl Editing {
    fn take(dir: &Path, id: &str) -> ApiResult<Editing> {
        let key = (dir.to_path_buf(), id.to_string());
        if !EDITING.lock().unwrap().insert(key.clone()) {
            let mut e = ApiError::new(
                StatusCode::CONFLICT,
                "Busy",
                format!("{id} is being made again already; edit it when that finishes."),
            );
            e.item = Some(id.to_string());
            return Err(e);
        }
        Ok(Editing(key))
    }
}

impl Drop for Editing {
    fn drop(&mut self) {
        EDITING.lock().unwrap().remove(&self.0);
    }
}

/// Whether `path` (an asset's) is a file inside the project folder `dir`.
pub(super) fn inside_project(dir: &Path, path: &str) -> bool {
    let rel = crate::import::relative(dir, &crate::import::resolve(dir, path));
    !rel.is_empty() && crate::import::is_inside_rel(&rel)
}

/// The refusal of [`change_map`] when the map is not what the edit started from.
pub(crate) const MAP_CHANGED: &str = "MapChanged";

/// A pose edit or a remake that is made: the map `asset`, which had `was_path` and `was_meta` when it was asked, gets
/// `path` and `meta`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MapChange {
    asset: String,
    was_path: String,
    was_meta: Map<String, Value>,
    path: String,
    meta: Map<String, Value>,
    label: String,
}

/// Applies `c` in `project` (409 `ProjectChanged` when another is open), only over the map the edit started from: an
/// undo or another change since then wins (409 [`MAP_CHANGED`]).
pub(crate) fn change_map(
    svc: &ProjectService,
    project: &Path,
    c: &MapChange,
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Value> {
    let (_, state) = svc.require_in(project)?;
    let now = map_in(&state, &c.asset).ok();
    if now.is_none_or(|(a, _)| a.path != c.was_path || a.meta != c.was_meta) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            MAP_CHANGED,
            format!(
                "{} changed while it was being made again (an undo or another edit), so this result was not applied. \
                 Edit it again.",
                c.asset
            ),
        ));
    }
    let ops = [
        json!({ "op": "setAsset", "asset": c.asset, "patch": { "path": c.path, "meta": c.meta } }),
    ];
    let run = svc.open_run(run_id);
    svc.apply_in(project, &ops, actor, run.as_deref(), Some(&c.label))?;
    Ok(json!({ "asset": c.asset, "path": c.path }))
}

/// `POST /api/controls/pose` and `/remake`: a `control-pose` (drawn again from new joints, on the processor) or
/// `control-remake` job (made again from its reference with new settings). The new picture is the job's own
/// `generated/<job>/control.png`; the asset's `path` and `meta` change in one `setAsset`, so Undo brings the previous
/// map back. One edit of a map runs at a time (a second is 409 `Busy`), and a job whose map changed meanwhile (an
/// undo, another change) fails without applying. A map whose file is outside the project is not edited. Its result:
/// `{asset, path}`.
pub fn edit(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    id: &str,
    edit: Edit,
    actor: Actor,
    run_id: Option<String>,
) -> ApiResult<Job> {
    let (asset, control) = control_map(&svc, id)?;
    let kind = kind_of(control["kind"].as_str().unwrap_or_default())?;
    let (dir, state) = svc.require()?;
    if !inside_project(&dir, &asset.path) {
        return Err(ApiError::invalid(format!(
            "{id}'s picture ({}) is outside the project folder: OVS edits only maps it keeps in the project",
            asset.path
        )));
    }
    let old: Map<String, Value> = control.as_object().cloned().unwrap_or_default();
    let (job_kind, label, recipe, inputs, mut next) = match edit {
        Edit::Pose(pose) => {
            if kind != ControlKind::Pose {
                return Err(ApiError::invalid(format!(
                    "{id} is a {} map: only a pose map takes joints",
                    name(kind)
                )));
            }
            check_pose(&pose)?;
            let (w, h) = (side(asset.width), side(asset.height));
            // Joints are 0–1 of the picture: the map's own size is the pose's, whatever the request said (an agent
            // need not send it).
            let mut pose = pose;
            pose["width"] = json!(w);
            pose["height"] = json!(h);
            let inputs = json!({ "kind": "pose", "pose": &pose, "width": w, "height": h });
            let mut next = old.clone();
            next.insert("pose".into(), pose.clone());
            // Edited by hand (or by an agent): the studio asks before a fresh frame replaces it.
            next.insert("edited".into(), json!(true));
            ("control-pose", "Pose edit", None, inputs, next)
        }
        Edit::Settings(given) => {
            let detector = control.get("detector").and_then(Value::as_str);
            let recipe = detector_for(&m, kind, detector)?;
            let base = old
                .get("settings")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let settings = settings(kind, detector, &base, &given)?;
            let of = asset.of.as_deref().ok_or_else(|| {
                ApiError::invalid(format!("{id} has no reference to make it from"))
            })?;
            let reference = state.project.assets.get(of).ok_or_else(|| {
                ApiError::not_found(format!("the reference {of} of {id} is not in the project"))
            })?;
            let (_, image) = picture(&dir, reference)?;
            let mut next = old.clone();
            next.insert("settings".into(), Value::Object(settings.clone()));
            (
                "control-remake",
                "Control map again",
                recipe,
                engine_inputs(kind, &image, &settings),
                next,
            )
        }
    };
    let slot = Editing::take(&dir, id)?;
    let gpu = recipe.is_some();
    let id = id.to_string();
    let subject = Path::new(&asset.path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok(svc.clone().jobs().add(
        JobSpec::new(
            job_kind,
            format!("{label}: {subject}"),
            gpu,
            move |ctx| async move {
                let _slot = slot;
                still_there(&dir)?;
                let rel = format!("generated/{}", ctx.id());
                let out = dir.join(&rel);
                let mut work = ovs_media::TempDir::at(out.clone()).map_err(JobError::failed)?;
                let r = run_engine(&m, &ctx, recipe.as_ref(), inputs, &out).await?;
                if let Some(p) = r.get("pose").filter(|p| p.is_object()) {
                    next.insert("pose".into(), p.clone());
                }
                let mut meta = asset.meta.clone();
                meta.insert("control".into(), Value::Object(next));
                let change = MapChange {
                    asset: id,
                    was_path: asset.path,
                    was_meta: asset.meta,
                    path: format!("{rel}/{MAP_FILE}"),
                    meta,
                    label: label.to_string(),
                };
                let done = change_map(&svc, &dir, &change, &actor, run_id.as_deref());
                let files = [change.path.clone()];
                let r = or_wait(done, &dir, &out, &files, || {
                    Landing::Edit(Box::new(WaitingEdit {
                        actor,
                        run_id,
                        edit: What::Map(change),
                    }))
                })
                .await?;
                work.keep();
                Ok(r)
            },
        )
        .about(subject),
    ))
}
