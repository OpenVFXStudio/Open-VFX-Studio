//! `/api/noise`: the Noise section of the Sound tab (plan 2026-12-23-pro-denoise in Open-VFX-Studio-dev).
//!
//! `GET /api/noise?sequence=&item=` → what it says about a clip:
//! - `unsteady`: true when the noise under the clip's sound comes and goes, which the filter behind "Hum and hiss" cannot
//!   take out. Null until the sound has been measured (it is when a sound with that tool is made) and never a guess: see
//!   [`ovs_media::SoundProfile::unsteady`];
//! - `model`: the installed model that removes noise (`{id, name, oneVoice}`), null without one. OVS brings none: the
//!   user's agent does ([`crate::models::contract`]);
//! - `cleaned`: `{everyone, oneVoice}`, whether all that the clip plays has been cleaned so;
//! - `seconds`: `{everyone, oneVoice}`, how long cleaning the clip so takes here; null when that was not measured on this
//!   PC and when nothing is left to clean;
//! - `older`: what the clip plays was cleaned by another model than the installed one.
//!
//! `POST /api/noise {items, sequence, amount?, oneVoice?, again?, actor?, runId?}` ("Remove noise"): cleans what the clips
//! play and no cell twice, then sets `sound.clean` on all of them as one edit. Answers with the job, or, when all of it
//! was cleaned before, with `{applied}` at once. 409 `NeedsModel` without a model: never another tool in its place.
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use ovs_media::TempDir;
use ovs_project::{Actor, Item};
use ovs_render::clean as sound;
use ovs_render::tone::ClipSoundReq;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobCtx, JobError, JobSpec};
use crate::landing::{Edit, Landing, What, changed, or_wait, still_there};
use crate::models::Models;
use crate::models::contract::{self, CLEAN_SOUND, Speed};
use crate::models::recipe::Recipe;
use crate::routes::{Body, Fields, Query};
use crate::server::AppState;
use crate::service::{ProjectService, default_actor};

/// The kind of its jobs.
pub const KIND: &str = "clean-sound";
/// Seconds of the source around the clip that are cleaned with it, so that a clip made a little longer has its sound.
const MARGIN: f64 = 3.0;
/// Cells a model gets at once: about a minute and a half. Its memory stays small, and Cancel keeps what is done.
const AT_ONCE: usize = 9;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/noise", get(status).post(remove))
}

/// A clip with sound, and its source as the render names it.
struct Heard {
    src: PathBuf,
    dir: PathBuf,
    /// The seconds of the source it plays.
    span: (f64, f64),
    /// The seconds of the source there are.
    long: f64,
    /// Who its cleaned sound keeps now; none without one.
    one_voice: Option<bool>,
}

/// None for a clip without sound.
fn heard(svc: &ProjectService, sequence: &str, item: &str) -> ApiResult<Option<Heard>> {
    let found = svc.find_item(sequence, item)?;
    let Item::Clip(clip) = found.item else {
        return Err(ApiError::invalid(format!(
            "item: {item} is not a video or sound clip."
        )));
    };
    let (dir, state) = svc.require()?;
    let a = state
        .project
        .assets
        .get(&clip.asset)
        .ok_or_else(|| ApiError::not_found(format!("asset {} not found", clip.asset)))?;
    if !a.has_audio {
        return Ok(None);
    }
    let src = PathBuf::from(ovs_render::join_path(&dir.to_string_lossy(), &a.path));
    // What it plays with the tool on.
    let mut on = clip;
    let mut s = on.sound.unwrap_or_default();
    let one_voice = (s.tone.clean).map(|_| s.tone.one_voice == Some(true));
    s.tone.clean = Some(1.0);
    on.sound = Some(s);
    let span = ClipSoundReq::of(&state, &on, src.clone())
        .map(|r| sound::heard(&r))
        .ok_or_else(|| ApiError::internal(format!("item: {item} plays nothing.")))?;
    let long = a.duration_frames as f64 / state.project.fps;
    Ok(Some(Heard {
        src,
        dir,
        span,
        long,
        one_voice,
    }))
}

fn silent(item: &str) -> ApiError {
    ApiError::invalid(format!("item: {item} has no sound."))
}

impl Heard {
    fn needed(&self) -> Range<i64> {
        sound::cells(self.span)
    }

    /// What is cleaned when some of it is not yet: a little around it too, as far as there is sound.
    fn wanted(&self) -> Range<i64> {
        let to = (self.span.1 + MARGIN).min(self.long).max(self.span.1);
        sound::cells(((self.span.0 - MARGIN).max(0.0), to))
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

async fn status(State(app): State<AppState>, uri: axum::http::Uri) -> ApiResult<Json<Value>> {
    let q = Query::of(&uri);
    let sequence = q
        .opt_str("sequence")?
        .ok_or_else(|| ApiError::invalid("sequence: the sequence of the clip is required."))?;
    let item = q
        .opt_str("item")?
        .ok_or_else(|| ApiError::invalid("item: the clip to look at is required."))?;
    let h = heard(&app.svc, &sequence, &item)?.ok_or_else(|| silent(&item))?;
    let known = ovs_render::tone::known_profile(&h.src, &h.dir).await;
    let one_now = h.one_voice;
    let models = app.models.clone();
    let (cleaned, older, model, seconds) = blocking(move || {
        let by = |one: bool| {
            let f = sound::folder(&h.dir, &h.src, one).ok()?;
            sound::complete(&f, h.needed())
        };
        let model = contract::pick(&models, CLEAN_SOUND).ok();
        let older = (model.as_ref())
            .zip(one_now.and_then(by))
            .is_some_and(|(r, was)| !was.ends_with(contract::version(r)));
        let seconds = model.as_ref().and_then(|r| {
            let speed = Speed::known(&models.paths.models(), &r.id)?;
            let of = |one: bool| {
                let dir = sound::folder(&h.dir, &h.src, one)
                    .ok()?
                    .join(contract::version(r));
                let runs = runs_of(&sound::missing(&dir, h.wanted()));
                (!runs.is_empty())
                    .then(|| runs.iter().map(|c| speed.of_sound(length(c))).sum::<f64>())
            };
            Some((of(false), of(true)))
        });
        let (everyone, one) = seconds.unzip();
        let seconds = json!({ "everyone": everyone.flatten(), "oneVoice": one.flatten() });
        let cleaned = json!({ "everyone": by(false).is_some(), "oneVoice": by(true).is_some() });
        (cleaned, older, model, seconds)
    })
    .await?;
    Ok(Json(json!({
        "unsteady": known.map(|p| p.unsteady()),
        "model": model.map(|r| json!({ "id": r.id, "name": r.name, "oneVoice": contract::keeps_one(&r) })),
        "cleaned": cleaned,
        "seconds": seconds,
        "older": older,
    })))
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The seconds of sound a model gets for `cells`.
fn length(cells: &Range<i64>) -> f64 {
    let (from, to) = sound::span(cells, i64::MAX);
    (to - from) as f64 / f64::from(sound::RATE)
}

/// Cells side by side, as many as go to the model at once.
fn runs_of(cells: &[i64]) -> Vec<Range<i64>> {
    let mut out: Vec<Range<i64>> = vec![];
    for &c in cells {
        match out.last_mut() {
            Some(r) if r.end == c && ((r.end - r.start) as usize) < AT_ONCE => r.end += 1,
            _ => out.push(c..c + 1),
        }
    }
    out
}

/// One source to clean: where from, where to, and the cells.
struct Work {
    src: PathBuf,
    dir: PathBuf,
    /// Samples there are of it (what lies past them is silence nobody needs cleaned).
    end: i64,
    runs: Vec<Range<i64>>,
}

/// "Remove noise" as asked for.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Asked {
    items: Vec<String>,
    sequence: String,
    amount: f64,
    one_voice: bool,
    /// Also what is cleaned already (by this model or another).
    again: bool,
}

async fn remove(State(app): State<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let items: Vec<String> = (b["items"].as_array().into_iter().flatten())
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    if items.is_empty() {
        return Err(ApiError::invalid(
            "items: the clips to remove the noise of.",
        ));
    }
    let amount = match b.get("amount") {
        None | Some(Value::Null) => 1.0,
        Some(v) => v
            .as_f64()
            .filter(|a| *a > 0.0 && *a <= 1.0)
            .ok_or_else(|| ApiError::invalid("amount: a number above 0, at most 1."))?,
    };
    let one = |k: &str| b.get(k).and_then(Value::as_bool).unwrap_or(false);
    let mut asked = Asked {
        items,
        sequence: f.str("sequence")?,
        amount,
        one_voice: one("oneVoice"),
        again: one("again"),
    };
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let run_id = b.get("runId").and_then(Value::as_str).map(str::to_string);
    app.svc.may_edit(&actor, None, None)?;
    // Of several (a whole track) the ones without sound are left out.
    let mut clips = vec![];
    let mut with_sound = vec![];
    for id in std::mem::take(&mut asked.items) {
        if let Some(h) = heard(&app.svc, &asked.sequence, &id)? {
            clips.push(h);
            with_sound.push(id);
        } else {
            asked.items.push(id);
        }
    }
    if clips.is_empty() {
        return Err(silent(&asked.items.join(", ")));
    }
    asked.items = with_sound;
    let (models, again, one_voice) = (app.models.clone(), asked.again, asked.one_voice);
    let model = contract::pick(&app.models, CLEAN_SOUND);
    if let Ok(r) = &model
        && one_voice
        && !contract::keeps_one(r)
    {
        return Err(ApiError::invalid(format!(
            "oneVoice: {} keeps everyone who speaks and cannot keep the main voice alone.",
            r.name
        )));
    }
    let version = model.as_ref().ok().map(contract::version);
    let project = clips[0].dir.clone();
    let works = blocking(move || work_of(&clips, version.as_deref(), one_voice, again))
        .await?
        .map_err(|e| ApiError::internal(format!("a source cannot be read: {e}")))?;
    if works.is_empty() {
        let applied = put(&app.svc, &project, &asked, &actor, run_id.as_deref())?;
        return Ok(Json(json!({ "applied": applied })));
    }
    // With their folder away a model that is installed would seem to be missing.
    crate::models::folder::use_in(&app.home)?;
    let by = (actor, run_id);
    let job = start(models, app.svc.clone(), model?, project, works, asked, by);
    Ok(Json(json!(job)))
}

/// What is not cleaned yet of the sources of `clips`, a source once. `version`: the model's folder; none of a source that
/// some model has cleaned all of, unless `again`.
fn work_of(
    clips: &[Heard],
    version: Option<&str>,
    one_voice: bool,
    again: bool,
) -> std::io::Result<Vec<Work>> {
    let mut of: BTreeMap<PathBuf, (PathBuf, f64, Vec<i64>)> = BTreeMap::new();
    for h in clips {
        let folder = sound::folder(&h.dir, &h.src, one_voice)?;
        if !again && sound::complete(&folder, h.needed()).is_some() {
            continue;
        }
        let dir = folder.join(version.unwrap_or("none"));
        let e = of
            .entry(dir)
            .or_insert_with(|| (h.src.clone(), h.long, vec![]));
        e.2.extend(h.wanted());
    }
    Ok(of
        .into_iter()
        .filter_map(|(dir, (src, long, mut cells))| {
            cells.sort_unstable();
            cells.dedup();
            cells.retain(|c| again || !sound::missing(&dir, *c..*c + 1).is_empty());
            let end = (long * f64::from(sound::RATE)).ceil() as i64;
            let runs = runs_of(&cells);
            (!runs.is_empty()).then_some(Work {
                src,
                dir,
                end,
                runs,
            })
        })
        .collect())
}

fn start(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    r: Recipe,
    project: PathBuf,
    works: Vec<Work>,
    asked: Asked,
    (actor, run_id): (Actor, Option<String>),
) -> Job {
    let subject = file_name(&works[0].src);
    let total: f64 = works.iter().flat_map(|w| &w.runs).map(length).sum();
    let label = format!("Remove noise: {subject}");
    let jobs = svc.clone();
    let spec = JobSpec::new(KIND, label, true, move |ctx| async move {
        still_there(&project)?;
        ctx.log(format!("Removing noise with {}…", r.name));
        let work = TempDir::new_in(&project.join("cache").join("sound"), "clean")
            .await
            .map_err(JobError::failed)?;
        let (mut done, mut n) = (0.0, 0);
        for w in &works {
            for cells in &w.runs {
                n += 1;
                // Another job may have cleaned it while this one waited.
                if !asked.again && sound::missing(&w.dir, cells.clone()).is_empty() {
                    done += length(cells);
                    continue;
                }
                let step = work.path().join(n.to_string());
                std::fs::create_dir_all(&step).map_err(JobError::failed)?;
                let long = length(cells);
                let span = (done / total, (done + long) / total);
                clean_run(&m, &ctx, &r, w, cells, asked.one_voice, &step, span).await?;
                ovs_media::remove_dir_soon(&step);
                done += long;
            }
        }
        // What was cleaned stays, whatever becomes of the edit: asked again, it is there at once.
        // The run it was asked in may be over by now.
        let run = svc.open_run(run_id.as_deref());
        let done = put(&svc, &project, &asked, &actor, run.as_deref())
            .map(|applied| json!({ "applied": applied, "model": r.id }));
        if let Err(e) = &done
            && !changed(e)
        {
            return Err(JobError::failed(format!(
                "The noise is removed, but the clip could not be changed: {} Do Remove noise again: it takes no time now.",
                e.message
            )));
        }
        let out = project.join("generated").join(ctx.id());
        or_wait(done, &project, &out, &[], || {
            Landing::Edit(Box::new(Edit {
                actor,
                run_id,
                edit: What::CleanSound(asked),
            }))
        })
        .await
    })
    .with_size(total)
    .about(subject);
    jobs.jobs().add(spec)
}

#[allow(clippy::too_many_arguments)]
async fn clean_run(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    w: &Work,
    cells: &Range<i64>,
    one_voice: bool,
    step: &Path,
    span: (f64, f64),
) -> Result<(), JobError> {
    let needed = cells.start * sound::CELL + 1;
    let (from, to) = sound::span(cells, w.end.max(needed));
    let raw = step.join("own.raw");
    crate::vfx::unless_cancelled(ctx, async {
        sound::decode(&w.src, from, to - from, &raw)
            .await
            .map_err(JobError::failed)
    })
    .await?;
    let given = sound::raw(&raw).map_err(JobError::failed)?;
    let (made, secs) = contract::clean(m, ctx, r, given, one_voice, step, span).await?;
    Speed::measured(
        &m.paths.models(),
        &r.id,
        (to - from) as f64 / f64::from(sound::RATE),
        secs,
    );
    let (dir, cells) = (w.dir.clone(), cells.clone());
    tokio::task::spawn_blocking(move || sound::keep(&dir, cells, from, &made))
        .await
        .map_err(JobError::failed)?
        .map_err(JobError::failed)
}

/// Sets the tool on every asked clip that is still there, as one edit: their ids.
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
        let Ok(found) = svc.find_item(&asked.sequence, id) else {
            continue;
        };
        let sound = json!({ "clean": asked.amount, "oneVoice": asked.one_voice });
        ops.push(json!({ "op": "setItem", "sequence": asked.sequence, "item": id, "patch": { "sound": sound },
            "expect": found.item.version() }));
        there.push(id.clone());
    }
    if !ops.is_empty() {
        svc.apply_in(project, &ops, actor, run_id, Some("Remove noise"))?;
    }
    Ok(there)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_side_by_side_go_to_the_model_together_and_never_too_many() {
        assert!(runs_of(&[]).is_empty());
        assert_eq!(runs_of(&[2, 3, 5]), [2..4, 5..6]);
        let many: Vec<i64> = (0..20).collect();
        assert_eq!(runs_of(&many), [0..9, 9..18, 18..20]);
    }
}
