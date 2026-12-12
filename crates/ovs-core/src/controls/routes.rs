//! `/api/controls/*` (stage 2d, Decision 8): references, control maps and pose edits, for the studio's Guides and
//! the agent's tools alike. Agents need no consent: nothing is downloaded (a detector that is not installed answers
//! 409 `ModelNotInstalled` naming its recipe).
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use super::make::{self, Edit, Source};
use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::default_actor;

type J = ApiResult<Json<Value>>;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/controls/reference", post(reference))
        .route("/api/controls/make", post(make_map))
        .route("/api/controls/pose", post(pose))
        .route("/api/controls/remake", post(remake))
        .route("/api/controls/guides", get(guides))
        .route("/api/controls/{asset}", get(describe))
}

fn run_id(b: &Value) -> Option<String> {
    b.get("runId").and_then(Value::as_str).map(str::to_string)
}

/// `{item, atSec?, sequence?, actor?, runId?}` → the `control-reference` job (result `{asset, grabbed, path?}`).
async fn reference(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let item = f.str("item")?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let run = run_id(&b);
    app.svc.may_edit(&actor, None, run.as_deref())?;
    let job = make::reference(
        app.svc.clone(),
        &item,
        b.get("sequence").and_then(Value::as_str),
        b.get("atSec").and_then(Value::as_f64),
        actor,
        run,
    )?;
    Ok(Json(json!(job)))
}

/// `{from: {asset} | {item, atSec?, sequence?}, kind, detector?, settings?, actor?, runId?}` → the `control-make` job
/// (`kind: "reference"`: the `control-reference` job whose result is the reference itself).
async fn make_map(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let kind = make::kind_of(&f.str("kind")?)?;
    let from = b
        .get("from")
        .filter(|v| v.is_object())
        .ok_or_else(|| ApiError::invalid("from is {asset} or {item, atSec}"))?;
    let source = match (
        from.get("asset").and_then(Value::as_str),
        from.get("item").and_then(Value::as_str),
    ) {
        (Some(a), None) => Source::Asset(a.to_string()),
        (None, Some(i)) => Source::Clip {
            item: i.to_string(),
            at_sec: from.get("atSec").and_then(Value::as_f64),
            sequence: from
                .get("sequence")
                .and_then(Value::as_str)
                .map(str::to_string),
        },
        _ => return Err(ApiError::invalid("from is {asset} or {item, atSec}")),
    };
    let settings = make::settings_arg(b.get("settings"))?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let run = run_id(&b);
    app.svc.may_edit(&actor, None, run.as_deref())?;
    let job = make::make(
        app.models.clone(),
        app.svc.clone(),
        source,
        kind,
        f.opt_str("detector")?.as_deref(),
        &settings,
        actor,
        run,
    )?;
    Ok(Json(json!(job)))
}

/// `{asset, pose, actor?, runId?}` → the `control-pose` job.
async fn pose(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let asset = f.str("asset")?;
    let pose = b
        .get("pose")
        .filter(|p| p.is_object())
        .cloned()
        .ok_or_else(|| ApiError::invalid("pose is {width, height, people}"))?;
    edit(app, &b, &asset, Edit::Pose(pose))
}

/// `{asset, settings, actor?, runId?}` → the `control-remake` job.
async fn remake(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let asset = f.str("asset")?;
    let settings = make::settings_arg(b.get("settings"))?;
    edit(app, &b, &asset, Edit::Settings(settings))
}

fn edit(app: AppState, b: &Value, asset: &str, e: Edit) -> J {
    let actor = Fields::of(b)?
        .opt_actor("actor")?
        .unwrap_or_else(default_actor);
    let run = run_id(b);
    app.svc.may_edit(&actor, None, run.as_deref())?;
    let job = make::edit(app.models.clone(), app.svc.clone(), asset, e, actor, run)?;
    Ok(Json(json!(job)))
}

/// `?model=<model id>` → which add-on serves each guide kind for that model, and what to install for the others
/// ([`super::guides_for`]).
async fn guides(State(app): State<AppState>, uri: axum::http::Uri) -> J {
    let q = crate::routes::Query::of(&uri);
    let model = q
        .get("model")?
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::invalid("model: Required"))?;
    let m = app.models.clone();
    let v = tokio::task::spawn_blocking(move || {
        let recipe = m
            .recipe(&model)
            .ok_or_else(|| ApiError::not_found(format!("There is no model {model}.")))?;
        let family = recipe.family.as_deref().and_then(|f| m.family(f));
        Ok::<Value, ApiError>(super::guides_for(&m, family.as_ref()))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    Ok(Json(v))
}

/// → `{asset, path, of, kind, detector, detectorName?, settings, pose?, label, licence, licenceName?, from}`.
async fn describe(State(app): State<AppState>, Path(asset): Path<String>) -> J {
    Ok(Json(make::describe(&app.svc, &asset)?))
}
