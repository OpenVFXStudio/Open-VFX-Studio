//! The trial (stage 2b plan, Decision 7): right after a family OVS did not ship is installed (one OVS generated from a
//! Hugging Face repository, or one the user's agent wrote), it is run once, small, in the engine, and what it made is
//! judged. A generated family's install stays whatever the trial says (its install record keeps the answer, `trial`);
//! an agent-made family is kept only when it passes (`super::agent_family`).
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::Models;
use super::recipe::Recipe;
use crate::jobs::{JobCtx, JobError};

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
