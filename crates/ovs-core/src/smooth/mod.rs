//! `/api/smooth`: the Smooth switch of the Speed tab (spec: Open-VFX-Studio-dev specs/2026-12-23-job-frames-between.md).
//!
//! `GET /api/smooth?sequence=&item=` → what it says about a clip:
//! - `useful`: false for one that is nowhere slower than its footage, or cannot be made smooth;
//! - `needsModel`: whether the file's own pictures do not suffice (a recording of 120 a second at 25 % needs none);
//! - `model`: the installed model that would make those in between (`{id, name}`), null without one;
//! - `ready`: whether all the clip shows is made; `seconds`: about how long making it takes here, null when that was never
//!   measured and when it is ready.
//!
//! `POST /api/smooth {items, sequence, on?, model?, again?, actor?, runId?}`: makes what is missing for the clips, then
//! switches Smooth on for all of them as one edit. Answers with the job, or with `{applied}` at once when all of it was
//! there. `on: false` switches it off; what was made stays for the next time. 409 `NeedsModel` when a model is needed.
//!
//! `GET /api/speed/smooth?asset=&speed=&from=&cut=&start=&end=` → the file the preview plays for frames `start..end` of such a
//! clip, counted from its start: `{state: "ready", path, from}` (its first picture is speed frame `from`), or `{state:
//! "unavailable"}` until it has been made.
mod change;
mod make;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use ovs_media::TempDir;
use ovs_project::{Actor, ClipItem, Item, Keyed, SpeedMap};
use ovs_render::smooth::{self as files, OWN, SmoothReq};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use self::make::Plan;
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobError, JobSpec};
use crate::landing::{Edit, Landing, What, changed, or_wait, still_there};
use crate::models::Models;
use crate::models::between::BETWEEN;
use crate::models::contract::version;
use crate::models::recipe::Recipe;
use crate::routes::{Body, Fields, Query};
use crate::server::AppState;
use crate::service::{ProjectService, default_actor};
use crate::vfx::choice;

/// The kind of its jobs.
pub const KIND: &str = "smooth";
/// Bytes of smooth files kept besides those a clip plays now: the newest that fit. One that is gone is made again.
const KEEP_BYTES: u64 = 8 << 30;
/// One this young always stays: the edit that needs it may be on its way.
const MIN_AGE: Duration = Duration::from_secs(600);

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/smooth", get(status).post(smooth))
        .route("/api/speed/smooth", get(preview))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

fn unread(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(format!("a source cannot be read: {e}"))
}

fn clip_of(svc: &ProjectService, sequence: &str, item: &str) -> ApiResult<ClipItem> {
    match svc.find_item(sequence, item)?.item {
        Item::Clip(c) => Ok(c),
        _ => Err(ApiError::invalid(format!(
            "item: {item} is not a video clip."
        ))),
    }
}

/// What `clip` needs to be smooth; none for one that Smooth does nothing for.
fn request(svc: &ProjectService, clip: &ClipItem) -> ApiResult<Option<(PathBuf, SmoothReq)>> {
    let (dir, state) = svc.require()?;
    let r = SmoothReq::of(&state, clip, &dir.to_string_lossy());
    Ok(r.map(|r| (dir, r)))
}

/// Of a clip: whether making it asks for a model, and the pixels that are made. Looked up once for the same clip and file.
async fn known(dir: &Path, r: SmoothReq) -> ApiResult<(bool, f64)> {
    type Known = HashMap<(PathBuf, (i64, i64)), (bool, f64)>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);
    let of = (r.clone(), dir.to_path_buf());
    let folder = blocking(move || of.0.folder(&of.1))
        .await?
        .map_err(unread)?;
    let key = (folder, r.needed);
    let seen = |k| {
        let all = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        all.get(k).copied()
    };
    if let Some(k) = seen(&key) {
        return Ok(k);
    }
    let p = Plan::of(r).await.map_err(unread)?;
    let is = (p.model_frames() > 0, p.megapixels());
    let mut all = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if all.len() > 500 {
        all.clear();
    }
    all.insert(key, is);
    Ok(is)
}

async fn status(State(app): State<AppState>, uri: axum::http::Uri) -> ApiResult<Json<Value>> {
    let q = Query::of(&uri);
    let sequence = q
        .opt_str("sequence")?
        .ok_or_else(|| ApiError::invalid("sequence: the sequence of the clip is required."))?;
    let item = q
        .opt_str("item")?
        .ok_or_else(|| ApiError::invalid("item: the clip to look at is required."))?;
    let clip = clip_of(&app.svc, &sequence, &item)?;
    let Some((dir, r)) = request(&app.svc, &clip)? else {
        return Ok(Json(
            json!({ "useful": false, "needsModel": false, "model": null, "ready": false, "seconds": null }),
        ));
    };
    let (needs, size) = known(&dir, r.clone()).await?;
    let models = app.models.clone();
    let (ready, model) = blocking(move || {
        let ready = r.find(&dir).ok().flatten().is_some();
        (ready, choice::choose(&models, BETWEEN, None).ok())
    })
    .await?;
    let seconds = (!ready)
        .then(|| app.svc.jobs().guess_sec(&kind(needs), Some(size)))
        .flatten();
    Ok(Json(json!({
        "useful": true,
        "needsModel": needs,
        "model": model.map(|r| choice::named(&r)),
        "ready": ready,
        "seconds": seconds,
    })))
}

/// With a model it takes another time than without one.
fn kind(model: bool) -> String {
    if model {
        KIND.into()
    } else {
        format!("{KIND}-own")
    }
}

/// Smooth as asked for.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Asked {
    items: Vec<String>,
    sequence: String,
    on: bool,
}

async fn smooth(State(app): State<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let items: Vec<String> = (b["items"].as_array().into_iter().flatten())
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    if items.is_empty() {
        return Err(ApiError::invalid("items: the clips to make smooth."));
    }
    let given = |k: &str| b.get(k).and_then(Value::as_bool);
    let again = given("again").unwrap_or(false);
    let mut asked = Asked {
        items,
        sequence: f.str("sequence")?,
        on: given("on").unwrap_or(true),
    };
    let model = b.get("model").and_then(Value::as_str).map(str::to_string);
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let run_id = b.get("runId").and_then(Value::as_str).map(str::to_string);
    app.svc.may_edit(&actor, None, None)?;
    let (dir, state) = app.svc.require()?;
    let mut reqs = vec![];
    let mut slow = vec![];
    for id in &asked.items {
        let clip = clip_of(&app.svc, &asked.sequence, id)?;
        if !asked.on {
            slow.push(id.clone());
        } else if let Some((_, r)) = request(&app.svc, &clip)? {
            slow.push(id.clone());
            reqs.push(r);
        }
    }
    if slow.is_empty() {
        return Err(ApiError::invalid(format!(
            "items: Smooth fills in the frames of a video clip that plays slower than 100 %, and {} does not (or has see-through \
             parts, which it cannot keep). Set a slower speed first.",
            asked.items.join(", ")
        )));
    }
    asked.items = slow;
    let (at, reqs) = (dir.clone(), joined(reqs));
    let missing = blocking(move || -> std::io::Result<Vec<SmoothReq>> {
        let mut out = vec![];
        for r in reqs {
            if again || r.find(&at)?.is_none() {
                out.push(r);
            }
        }
        Ok(out)
    })
    .await?
    .map_err(unread)?;
    if missing.is_empty() {
        let applied = put(&app.svc, &dir, &asked, &actor, run_id.as_deref())?;
        return Ok(Json(json!({ "applied": applied })));
    }
    let mut plans = vec![];
    for r in missing {
        plans.push(Plan::of(r).await.map_err(unread)?);
    }
    let r = if plans.iter().any(|p| p.model_frames() > 0) {
        // With their folder away a model that is installed would seem to be missing.
        crate::models::folder::use_in(&app.home)?;
        let m = app.models.clone();
        Some(blocking(move || choice::choose(&m, BETWEEN, model.as_deref())).await??)
    } else {
        None
    };
    let need = plans.iter().map(Plan::bytes).sum();
    crate::vfx::new_file::room(&dir, need, "Making this clip smooth")?;
    let by = (actor, run_id);
    let at = (dir, state.project.height);
    let job = start(app.models.clone(), app.svc.clone(), r, at, plans, asked, by);
    Ok(Json(json!(job)))
}

/// Clips that show parts of one file at one speed near each other (a clip that was split) are made as one.
fn joined(mut reqs: Vec<SmoothReq>) -> Vec<SmoothReq> {
    reqs.sort_by_key(|r| r.needed);
    let mut out: Vec<SmoothReq> = vec![];
    for r in reqs {
        let near = 2 * r.fps.round() as i64;
        let same = |o: &&mut SmoothReq| o.same_map(&r) && r.needed.0 <= o.needed.1 + near;
        match out.iter_mut().find(same) {
            Some(o) => o.needed.1 = o.needed.1.max(r.needed.1),
            None => out.push(r),
        }
    }
    out
}

fn start(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    r: Option<Recipe>,
    (project, tall): (PathBuf, i64),
    plans: Vec<Plan>,
    asked: Asked,
    (actor, run_id): (Actor, Option<String>),
) -> Job {
    let subject = (plans[0].req.src.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let total: f64 = plans.iter().map(Plan::megapixels).sum();
    let label = format!("Smooth: {subject}");
    let jobs = svc.clone();
    let gpu = r.is_some();
    let spec = JobSpec::new(&kind(gpu), label, gpu, move |ctx| async move {
        still_there(&project)?;
        if let Some(r) = &r {
            ctx.log(format!("Making the frames in between with {}…", r.name));
        }
        let work = TempDir::new_in(&project.join("cache").join("smooth"), "smooth")
            .await
            .map_err(JobError::failed)?;
        let mut done = 0.0;
        for (n, p) in plans.iter().enumerate() {
            let long = p.megapixels();
            let span = (done / total, (done + long) / total);
            let by = match &r {
                Some(r) if p.model_frames() > 0 => version(r),
                _ => OWN.into(),
            };
            let folder = p.req.folder(&project).map_err(JobError::failed)?.join(by);
            let step = work.path().join(n.to_string());
            std::fs::create_dir_all(&step).map_err(JobError::failed)?;
            let height = crate::import::proxy_height(tall, Some(f64::from(p.size.1)));
            make::make(&m, &ctx, r.as_ref(), p, &folder, &step, height, span).await?;
            ovs_media::remove_dir_soon(&step);
            done += long;
        }
        // What was made stays, whatever becomes of the edit: asked again, it is there at once.
        // The run it was asked in may be over by now.
        let run = svc.open_run(run_id.as_deref());
        let done = put(&svc, &project, &asked, &actor, run.as_deref())
            .map(|applied| json!({ "applied": applied, "model": r.as_ref().map(|r| &r.id) }));
        if let Err(e) = &done
            && !changed(e)
        {
            return Err(JobError::failed(format!(
                "The frames are made, but the clip could not be changed: {} Switch Smooth on again: it takes no time now.",
                e.message
            )));
        }
        if done.is_ok() {
            prune(&svc).await;
        }
        let out = project.join("generated").join(ctx.id());
        or_wait(done, &project, &out, &[], || {
            Landing::Edit(Box::new(Edit {
                actor,
                run_id,
                edit: What::Smooth(asked),
            }))
        })
        .await
    })
    .with_size(total)
    .about(subject);
    jobs.jobs().add(spec)
}

/// Switches Smooth on (or off) for every asked clip that is still there and has a speed, as one edit: their ids.
pub(crate) fn put(
    svc: &ProjectService,
    project: &Path,
    asked: &Asked,
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Vec<String>> {
    // The clips of another project may have the same ids, or none of them.
    svc.require_in(project)?;
    let mut there = vec![];
    let mut ops = vec![];
    for id in &asked.items {
        let Ok(c) = clip_of(svc, &asked.sequence, id) else {
            continue;
        };
        if c.speed.is_none() {
            continue;
        }
        there.push(id.clone());
        if c.smooth.is_some() != asked.on {
            let value = asked.on.then_some(true);
            ops.push(json!({ "op": "setItem", "sequence": asked.sequence, "item": id, "patch": { "smooth": value },
                "expect": c.version }));
        }
    }
    if !ops.is_empty() {
        let what = if asked.on { "Smooth" } else { "Smooth off" };
        svc.apply_in(project, &ops, actor, run_id, Some(what))?;
    }
    Ok(there)
}

/// The smooth files no clip of any timeline plays go, but for the newest: an undo finds its own again.
async fn prune(svc: &ProjectService) {
    let busy = |j: &Job| j.kind == "render" && j.state.is_live();
    if svc.jobs().list().iter().any(busy) {
        return;
    }
    let Ok((dir, state)) = svc.require() else {
        return;
    };
    let _ = tokio::task::spawn_blocking(move || {
        let mut used = HashSet::new();
        for i in (state.sequences.values()).flat_map(|q| q.tracks.iter().flat_map(|t| &t.items)) {
            if let Item::Clip(c) = i
                && let Some(s) = files::smoothed(&state, c, &dir)
            {
                used.insert(PathBuf::from(s.file));
            }
        }
        prune_in(&files::folders(&dir), &used, KEEP_BYTES, MIN_AGE);
    })
    .await;
}

fn prune_in(all: &Path, used: &HashSet<PathBuf>, keep: u64, min_age: Duration) {
    let inside = |d: &Path| -> Vec<PathBuf> {
        let entries = std::fs::read_dir(d).into_iter().flatten().flatten();
        entries.map(|e| e.path()).collect()
    };
    let mut others: Vec<(SystemTime, u64, PathBuf)> = (inside(all).iter())
        .flat_map(|d| inside(d))
        .flat_map(|d| inside(&d))
        .filter(|f| files::span_of(f).is_some() && !used.contains(f))
        .filter_map(|f| {
            let m = f.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), f))
        })
        .collect();
    others.sort_by_key(|o| std::cmp::Reverse(o.0));
    let mut bytes = 0;
    for (at, len, f) in others {
        bytes += len;
        let old = at.elapsed().is_ok_and(|a| a >= min_age);
        if bytes > keep && old && !ovs_render::speed_media::media_held(&f) {
            for ext in ["mkv", "mp4", "webm"] {
                let _ = std::fs::remove_file(f.with_extension(ext));
            }
            // Gone when they are empty.
            for d in f.ancestors().skip(1).take(2) {
                let _ = std::fs::remove_dir(d);
            }
        }
    }
}

async fn preview(State(app): State<AppState>, uri: axum::http::Uri) -> ApiResult<Json<Value>> {
    let q = Query::of(&uri);
    let need = |k: &str| ApiError::invalid(format!("{k}: required."));
    let asset = q.opt_str("asset")?.ok_or_else(|| need("asset"))?;
    let speed = q.get("speed")?.ok_or_else(|| need("speed"))?;
    let speed: Keyed = serde_json::from_str(&speed)
        .map_err(|e| ApiError::invalid(format!("speed: not a clip's speed as JSON ({e}).")))?;
    let number = |k: &str| -> ApiResult<i64> { q.int(k, i64::MIN, true)?.ok_or_else(|| need(k)) };
    let map = SpeedMap {
        speed,
        from: number("from")?,
        cut: number("cut")?,
    };
    let shown = (number("start")?, number("end")?);
    let (dir, state) = app.svc.require()?;
    let a = (state.project.assets.get(&asset))
        .ok_or_else(|| ApiError::not_found(format!("asset {asset} not found")))?;
    let r = SmoothReq::over(
        a,
        &state,
        map,
        shown,
        a.duration_frames,
        &dir.to_string_lossy(),
    );
    let found = blocking(move || {
        let s = r?.find(&dir).ok()??;
        let file = PathBuf::from(&s.file);
        let plays = (["mp4", "webm"].iter())
            .map(|e| file.with_extension(e))
            .find(|f| f.is_file())?;
        let rel = plays
            .strip_prefix(&dir)
            .ok()?
            .to_string_lossy()
            .replace('\\', "/");
        Some(json!({ "state": "ready", "path": rel, "from": s.from }))
    })
    .await?;
    Ok(Json(found.unwrap_or_else(
        || json!({ "state": "unavailable", "message": "not made yet" }),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_no_clip_plays_goes_but_for_the_newest() {
        let dir = std::env::temp_dir().join(format!("ovs-smooth-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let at = |speed: &str, name: &str| dir.join(speed).join("own").join(name);
        let old = SystemTime::now() - Duration::from_secs(5000);
        for (k, (speed, name)) in [
            ("a", "0_9.mkv"),
            ("a", "-3_9.mkv"),
            ("b", "0_9.mkv"),
            ("c", "0_9.mkv"),
        ]
        .into_iter()
        .enumerate()
        {
            let f = at(speed, name);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, [1u8; 10]).unwrap();
            std::fs::write(f.with_extension("mp4"), [1u8; 3]).unwrap();
            let f = std::fs::File::options().write(true).open(&f).unwrap();
            f.set_modified(old + Duration::from_secs(k as u64)).unwrap();
        }
        let used = HashSet::from([at("a", "0_9.mkv")]);
        prune_in(&dir, &used, 20, Duration::from_secs(10_000));
        assert!(at("a", "-3_9.mkv").is_file(), "too young");
        prune_in(&dir, &used, 20, Duration::ZERO);
        let there = |s, n| (at(s, n).is_file(), at(s, n).with_extension("mp4").is_file());
        assert_eq!(there("a", "0_9.mkv"), (true, true));
        assert_eq!(there("a", "-3_9.mkv"), (false, false));
        assert_eq!(
            (there("b", "0_9.mkv"), there("c", "0_9.mkv")),
            ((true, true), (true, true))
        );
        prune_in(&dir, &used, 0, Duration::ZERO);
        assert!(!dir.join("b").exists() && at("a", "0_9.mkv").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
