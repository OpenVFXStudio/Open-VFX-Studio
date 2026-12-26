//! The trial (stage 2b plan, Decision 7): right after a family OVS did not ship is installed (one OVS generated from a
//! Hugging Face repository, or one the user's agent wrote), it is run once, small, in the engine, and what it made is
//! judged. A generated family's install stays whatever the trial says (its install record keeps the answer, `trial`);
//! an agent-made family is kept only when it passes (`super::agent_family`).
//!
//! An entry of the collection nobody ran on this kind of PC gets the same when the user (asked after the install) or an
//! agent wants it ([`start`]).
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{Map, Value, json};

use super::Models;
use super::builds::State;
use super::recipe::Recipe;
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobCtx, JobError, JobSpec, LANE_GPU};
use crate::service::ProjectService;

/// What a trial sends: a plain prompt, 256×256, two steps; a video also 9 frames.
pub const PROMPT: &str = "a red circle on a white background";
pub const SIZE: u32 = 256;
pub const STEPS: u32 = 2;
pub const FRAMES: u32 = 9;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrialOutcome {
    /// It made what it says it makes.
    Ok,
    /// Stopped by the user before it ended.
    Skipped,
    /// It did not run, or what it made is not real output (why, in words for the user).
    Failed(String),
}

impl TrialOutcome {
    /// The install record's `trial`: `ok`, `skipped` or `failed: <why>`.
    pub fn marker(&self) -> String {
        match self {
            TrialOutcome::Ok => "ok".into(),
            TrialOutcome::Skipped => "skipped".into(),
            TrialOutcome::Failed(why) => format!("failed: {why}"),
        }
    }
}

/// The trial's inputs for a family that makes `output` (`image` or `video`): the names the generic module reads,
/// sent as they are (not through the recipe's form, which knows no width or height).
pub fn inputs(output: &str) -> Map<String, Value> {
    let mut i = Map::new();
    i.insert("prompt".into(), json!(PROMPT));
    i.insert("width".into(), json!(SIZE));
    i.insert("height".into(), json!(SIZE));
    i.insert("steps".into(), json!(STEPS));
    if output == "video" {
        i.insert("frames".into(), json!(FRAMES));
    }
    i
}

/// Runs `r` (no family) once on `example` into `out` and judges what it made. The value describes it for the agent.
pub(super) async fn once(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    example: &Map<String, Value>,
    out: &Path,
    span: (f64, f64),
) -> Result<Value, JobError> {
    // A model for one of OVS's own tools is tried on what OVS gives it, and held to what the tool needs.
    if super::contract::is_ours(r) {
        return super::contract::try_out(m, ctx, r, out).await;
    }
    let job = super::generate::engine_job(r, example, out);
    let python = super::install::python_for(m, r);
    let result = super::install::gpu_step(
        m,
        ctx,
        r,
        |runs| super::install::engine_spec_with(m, &python, "generate", runs),
        Some(job.to_string()),
        span,
    )
    .await?
    .ok_or_else(|| JobError::failed("the try finished without a result"))?;
    let kind = result["kind"].as_str().unwrap_or_default().to_string();
    if kind != r.output {
        return Err(JobError::failed(format!(
            "the adapter returned {kind:?}, but the recipe says it makes {:?}",
            r.output
        )));
    }
    if kind == "captions" {
        let n = result["segments"].as_array().map_or(0, Vec::len);
        if n == 0 {
            return Err(JobError::failed("the try made no captions"));
        }
        return Ok(json!({ "kind": "captions", "segments": n }));
    }
    let mut files: Vec<PathBuf> = Vec::new();
    for f in result["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let p = out.join(f);
        if !p.is_file() || !super::inside(out, &p) {
            return Err(JobError::failed(format!(
                "{f}: the adapter must write its files into out and return their names"
            )));
        }
        files.push(p);
    }
    super::agent::judge(&kind, &files)
        .await
        .map_err(JobError::failed)
}

/// The kind of the job that tries an installed entry of the collection once.
pub const KIND: &str = "try-model";

/// What a model that wants only words is tried with, by what it does.
const WORDS: [(&str, &str); 6] = [
    (
        "text-to-speech",
        "Hello. This is a short test of this voice.",
    ),
    ("text-to-music", "A calm piano melody with soft strings."),
    (
        "text-to-sound-effects",
        "Rain falls on a tin roof, with distant thunder.",
    ),
    (
        "text-to-audio",
        "Rain falls on a tin roof, with distant thunder.",
    ),
    ("text-to-image", PROMPT),
    ("text-to-video", PROMPT),
];

/// The steps a first try takes of a model that would take more: enough to see that it runs (on a Mac one made 100 in over
/// eight minutes).
const FEW_STEPS: f64 = 20.0;

/// The inputs of a first try of `r`: its one required input is words, a length is kept short and the steps few. `None`: it wants
/// something OVS has no fair sample of.
fn example_of(r: &Recipe) -> Option<Map<String, Value>> {
    let words = WORDS
        .iter()
        .find(|(does, _)| super::contract::does(r, does))?
        .1;
    let mut asked = r.inputs.iter().filter(|i| i.required);
    let text = asked.next().filter(|i| i.kind == "text")?;
    if asked.next().is_some() {
        return None;
    }
    let mut out = Map::from_iter([(text.id.clone(), json!(words))]);
    if let Some(d) = r.inputs.iter().find(|i| i.id == "duration") {
        out.insert(
            d.id.clone(),
            json!(5f64.clamp(d.min.unwrap_or(0.0), d.max.unwrap_or(f64::MAX))),
        );
    }
    let steps = r.inputs.iter().find(|i| i.id == "steps");
    if let Some((i, usual)) = steps.and_then(|i| Some((i, i.default.as_ref()?.as_f64()?))) {
        let few = FEW_STEPS.max(i.min.unwrap_or(0.0));
        if usual > few {
            out.insert(i.id.clone(), json!(few as i64));
        }
    }
    Some(out)
}

/// Whether installed `r` is an entry of the collection nobody ran on this kind of PC, whose first try OVS can run and
/// has not seen work here.
pub(super) fn can(m: &Models, r: &Recipe) -> bool {
    let untried = (r.entry.build.as_ref()).is_some_and(|b| b.state == State::NotTried);
    let able = || r.family.is_some() || super::contract::is_ours(r) || example_of(r).is_some();
    untried
        && m.installed(&r.id)
        && able()
        && super::store::marker_field(m, &r.id, "trial")
            .is_none_or(|t| t != TrialOutcome::Ok.marker())
}

/// Tries installed model `id` once, small. It fails with why the model does not work here, which its card then says.
pub async fn start(m: Arc<Models>, svc: &ProjectService, id: &str) -> ApiResult<Job> {
    let conflict = |code: &str, msg: String| ApiError::new(StatusCode::CONFLICT, code, msg);
    let _ = m.gpu().await;
    let r = m
        .recipe(id)
        .ok_or_else(|| ApiError::not_found(format!("model {id} not found")))?;
    if !m.installed(&r.id) {
        return Err(conflict(
            "ModelNotInstalled",
            format!("{} is not installed.", r.name),
        ));
    }
    if !can(&m, &r) {
        return Err(conflict(
            "NothingToTry",
            format!("{} has no first try to run here.", r.name),
        ));
    }
    let same =
        |j: &Job| j.kind == KIND && j.subject.as_deref() == Some(&r.name) && j.state.is_live();
    if let Some(j) = svc.jobs().list().into_iter().find(same) {
        return Ok(j);
    }
    let (label, subject) = (format!("Try {}", r.name), r.name.clone());
    let spec = JobSpec::new(KIND, label, true, move |ctx| async move {
        let outcome = first_try(&m, &ctx, &r).await;
        if outcome != TrialOutcome::Skipped {
            super::store::set_marker_field(&m, &r.id, "trial", json!(outcome.marker()));
        }
        match outcome {
            TrialOutcome::Ok => Ok(json!({ "model": r.id, "works": true })),
            TrialOutcome::Skipped => Err(JobError::Cancelled),
            TrialOutcome::Failed(why) => Err(JobError::failed(why)),
        }
    });
    Ok(svc.jobs().add(spec.about(subject).in_lane(LANE_GPU)))
}

async fn first_try(m: &Arc<Models>, ctx: &JobCtx, r: &Recipe) -> TrialOutcome {
    if r.family.is_some() {
        return trial(m, ctx, r).await;
    }
    let out = std::env::temp_dir().join(format!("ovs-trial-{}", crate::jobs::random_uuid()));
    if let Err(e) = std::fs::create_dir_all(&out) {
        return TrialOutcome::Failed(format!("could not make a folder for the trial: {e}"));
    }
    let example = example_of(r).unwrap_or_default();
    let ran = once(m, ctx, r, &example, &out, (0.0, 1.0)).await;
    let _ = std::fs::remove_dir_all(&out);
    match ran {
        Ok(_) => TrialOutcome::Ok,
        Err(JobError::Cancelled) => TrialOutcome::Skipped,
        Err(e) => TrialOutcome::Failed(e.message().unwrap_or("it did not run").to_string()),
    }
}

/// Runs family recipe `r` once, small, in the engine, and judges its output ([`super::agent::judge`]). Its files go
/// to a folder of their own, removed after.
pub async fn trial(m: &Arc<Models>, ctx: &JobCtx, r: &Recipe) -> TrialOutcome {
    trial_of(m, ctx, r, None).await
}

/// [`trial`] of `only`: (part, variant) the run takes for that part (the version the install just put in).
pub async fn trial_of(
    m: &Arc<Models>,
    ctx: &JobCtx,
    r: &Recipe,
    only: Option<&(String, String)>,
) -> TrialOutcome {
    let how = super::engine::RunWith {
        only,
        ..Default::default()
    };
    trial_with(m, ctx, r, &inputs(&r.output), how).await
}

/// [`trial`] with these `inputs`, the family and its parts taken as `how` says.
pub async fn trial_with(
    m: &Arc<Models>,
    ctx: &JobCtx,
    r: &Recipe,
    inputs: &Map<String, Value>,
    how: super::engine::RunWith<'_>,
) -> TrialOutcome {
    let out = std::env::temp_dir().join(format!("ovs-trial-{}", crate::jobs::random_uuid()));
    if let Err(e) = std::fs::create_dir_all(&out) {
        return TrialOutcome::Failed(format!("could not make a folder for the trial: {e}"));
    }
    let ran = m.engines.run_with(m, ctx, r, inputs, &out, how).await;
    let outcome = match ran {
        Err(JobError::Cancelled) => TrialOutcome::Skipped,
        Err(e) => TrialOutcome::Failed(e.message().unwrap_or("it did not run").to_string()),
        Ok(result) => match judged(r, &result, &out).await {
            Ok(()) => TrialOutcome::Ok,
            Err(why) => TrialOutcome::Failed(why),
        },
    };
    let _ = std::fs::remove_dir_all(&out);
    outcome
}

/// Whether `result` is real output of the kind `r` makes, in files inside `out`.
async fn judged(r: &Recipe, result: &Value, out: &std::path::Path) -> Result<(), String> {
    let kind = result["kind"].as_str().unwrap_or_default();
    if kind != r.output {
        return Err(format!(
            "it returned {kind:?}, but {} makes {:?}",
            r.name, r.output
        ));
    }
    let mut files = Vec::new();
    for f in result["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let p = out.join(f);
        if !p.is_file() || !super::inside(out, &p) {
            return Err(format!("{f}: not a file it made"));
        }
        files.push(p);
    }
    super::agent::judge(kind, &files).await.map(|_| ())
}
