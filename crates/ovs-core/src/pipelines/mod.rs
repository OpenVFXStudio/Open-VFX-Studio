//! Pipelines (stage 3c, spec 2026-12-09-model-engine-design.md, Goals 7 and 8): Python code an agent (or a person)
//! writes that runs installed models through the engine's kit (`engine/ovs_engine/kit.py`), for what no single model
//! or look does (photo → depth → ControlNet, generate → refine, frames → video).
//!
//! `POST /api/pipelines/run {code, name?, models: [id], addons?: [id], inputs?, actor?, runId?}` → the job (kind
//! `pipeline`, GPU lane). There is no approval step (the user's call, 2026-12-10), for agents and people alike; what
//! holds instead: the run is offline, the code can use only the models and add-ons it declares, and the code is on
//! every result's recipe card for anyone to read. Agent code is not sandboxed: it runs on this PC inside OVS's engine.
//!
//! Refusals before any job starts: 400 `Invalid`, `PipelineTooLong {max}`, `UnknownAsset {asset}`,
//! `AddonDoesNotFit {addon}`, `AddonRefused {whyCode}`; 409 `ModelNotInstalled {model, whyCode}`,
//! `AddonMissing {addon}`; and once those pass, 400 `PipelineCode` (not Python) and `PipelineImports {missing}` (an
//! import that is not in the engine's Python, [`imports`]). See [`run`] for the run itself.
pub mod imports;
mod kept;
pub mod run;

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Map, Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::default_actor;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/pipelines/run", post(run_pipeline))
}

type J = ApiResult<Json<Value>>;

const KEYS: [&str; 7] = [
    "code", "name", "models", "addons", "inputs", "actor", "runId",
];

/// A list of ids (`key`): strings, each at least one character.
fn ids(b: &Value, key: &str) -> ApiResult<Vec<String>> {
    match b.get(key) {
        None | Some(Value::Null) => Ok(vec![]),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| ApiError::invalid(format!("{key}: a list of ids")))
            })
            .collect(),
        Some(_) => Err(ApiError::invalid(format!("{key}: a list of ids"))),
    }
}

/// Runs a pipeline: checks it ([`run::prepare`]) and queues its job.
async fn run_pipeline(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    if let Some(k) = b
        .as_object()
        .into_iter()
        .flat_map(|o| o.keys())
        .find(|k| !KEYS.contains(&k.as_str()))
    {
        return Err(ApiError::invalid(format!("{k}: Unrecognized key")));
    }
    let code = match b.get("code") {
        Some(Value::String(s)) => s.clone(),
        _ => {
            return Err(ApiError::invalid(
                "code: the pipeline's Python code, a string",
            ));
        }
    };
    let inputs = match b.get("inputs") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(o)) => o.clone(),
        Some(_) => return Err(ApiError::invalid("inputs: Expected object")),
    };
    let ask = run::Ask {
        code,
        name: f.opt_str("name")?,
        models: ids(&b, "models")?,
        addons: ids(&b, "addons")?,
        inputs,
        actor: f.opt_actor("actor")?.unwrap_or_else(default_actor),
        run_id: f.opt_str("runId")?,
    };
    app.svc.check_stopped(&ask.actor)?;
    let req = run::prepare(&app.models, &app.svc, ask)?;
    imports::check(&app.models, &req).await?;
    Ok(Json(json!(run::start(
        app.models.clone(),
        app.svc.clone(),
        req
    ))))
}
