//! `/api/vfx/*`: what the studio's VFX tab and the MCP tools call.
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use super::{Method, Target};
use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::default_actor;

type J = ApiResult<Json<Value>>;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/vfx/mask", post(mask))
        .route("/api/vfx/mask/set", post(set_mask))
        .route("/api/vfx/models", get(models).post(pick_model))
        .route("/api/vfx/find", post(find))
        .route("/api/vfx/subject-on-top", post(subject_on_top))
        .route("/api/vfx/replace-background", post(replace_background))
        .route("/api/vfx/remove-object", post(remove_object))
        .route("/api/vfx/upscale", get(can_upscale).post(upscale))
        .route("/api/vfx/preview", get(preview))
        .route("/api/vfx/pick/start", post(pick_start))
        .route("/api/vfx/pick/point", post(pick_point))
        .route("/api/vfx/pick/stop", post(pick_stop))
        .route("/api/vfx/offers", get(offers))
        .route("/api/vfx/offers/{id}/apply", post(apply_offer))
        .route("/api/vfx/offers/{id}/dismiss", post(dismiss_offer))
}

fn target(b: &Value) -> ApiResult<Option<Target>> {
    match b.get("target") {
        None | Some(Value::Null) => Ok(None),
        Some(t) => serde_json::from_value(t.clone())
            .map(Some)
            .map_err(|_| ApiError::invalid("target is {box}, {points}, {what} or {comment}")),
    }
}

/// `{item, sequence?, target?, method: "select"|"cutout", atSec?, model?, actor?, runId?}` → the mask job. `model`: which
/// of the installed ones cuts out, for this time.
async fn mask(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let item = f.str("item")?;
    let method: Method =
        serde_json::from_value(b.get("method").cloned().unwrap_or(json!("select")))
            .map_err(|_| ApiError::invalid("method is select or cutout"))?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.may_edit(&actor, None, None)?;
    let job = super::start_mask(
        app.models.clone(),
        app.svc.clone(),
        app.vfx.clone(),
        &item,
        b.get("sequence").and_then(Value::as_str),
        target(&b)?.as_ref(),
        method,
        b.get("atSec").and_then(Value::as_f64),
        b.get("model").and_then(Value::as_str),
        actor,
        b.get("runId").and_then(Value::as_str).map(str::to_string),
        super::After::PutOnClip,
    )?;
    Ok(Json(json!(job)))
}

/// `{item, invert?, feather?, grow?, remove?, actor?, runId?}`.
async fn set_mask(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let item = f.str("item")?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.may_edit(&actor, None, None)?;
    Ok(Json(super::set_mask(
        &app.svc,
        &item,
        b.get("sequence").and_then(Value::as_str),
        b.get("invert").and_then(Value::as_bool),
        b.get("feather").and_then(Value::as_f64),
        b.get("grow").and_then(Value::as_f64),
        b.get("remove").and_then(Value::as_bool).unwrap_or(false),
        &actor,
        b.get("runId").and_then(Value::as_str),
    )?))
}

/// `{item, query, atSec?}` → `{objects, image}`.
async fn find(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let (item, query) = (f.str("item")?, f.str("query")?);
    Ok(Json(
        super::find(
            app.models.clone(),
            app.svc.clone(),
            &item,
            b.get("sequence").and_then(Value::as_str),
            &query,
            b.get("atSec").and_then(Value::as_f64),
        )
        .await?,
    ))
}

/// The installed models for each tool's job, the one that would do it first.
async fn models(State(app): State<AppState>) -> J {
    let m = app.models.clone();
    let list = tokio::task::spawn_blocking(move || super::choice::list(&m)).await;
    Ok(Json(list.map_err(|e| ApiError::internal(e.to_string()))?))
}

/// `{job, model}`: the person's pick (`null` takes it back) → the list as it is then.
async fn pick_model(State(app): State<AppState>, Body(b): Body) -> J {
    let job = Fields::of(&b)?.str("job")?;
    let model = b.get("model").and_then(Value::as_str).map(str::to_string);
    let m = app.models.clone();
    let kept = tokio::task::spawn_blocking(move || super::choice::keep(&m, &job, model.as_deref()));
    Ok(Json(
        kept.await
            .map_err(|e| ApiError::internal(e.to_string()))??,
    ))
}

async fn offers(State(app): State<AppState>) -> J {
    Ok(Json(json!({ "offers": app.vfx.offers() })))
}

async fn apply_offer(State(app): State<AppState>, Path(id): Path<String>) -> J {
    Ok(Json(app.vfx.apply_offer(&app.svc, &id)?))
}

async fn dismiss_offer(State(app): State<AppState>, Path(id): Path<String>) -> J {
    app.vfx.dismiss(&app.svc, &id);
    Ok(Json(json!({ "dismissed": id })))
}

/// `{item, target?, model?, actor?, runId?}` → the edit, or the mask job that does it.
async fn subject_on_top(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let item = f.str("item")?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.may_edit(&actor, None, None)?;
    Ok(Json(super::effects::subject_on_top(
        app.models.clone(),
        app.svc.clone(),
        app.vfx.clone(),
        &item,
        b.get("sequence").and_then(Value::as_str),
        target(&b)?.as_ref(),
        b.get("model").and_then(Value::as_str),
        actor,
        b.get("runId").and_then(Value::as_str).map(str::to_string),
    )?))
}

/// `{item, asset, target?, model?, actor?, runId?}` → the edit, or the mask job that does it.
async fn replace_background(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let (item, asset) = (f.str("item")?, f.str("asset")?);
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.may_edit(&actor, None, None)?;
    Ok(Json(super::effects::replace_background(
        app.models.clone(),
        app.svc.clone(),
        app.vfx.clone(),
        &item,
        b.get("sequence").and_then(Value::as_str),
        &asset,
        target(&b)?.as_ref(),
        b.get("model").and_then(Value::as_str),
        actor,
        b.get("runId").and_then(Value::as_str).map(str::to_string),
    )?))
}

/// `{item, target, atSec?, model?, actor?, runId?}` → the removal job.
async fn remove_object(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let item = f.str("item")?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.may_edit(&actor, None, None)?;
    let t = target(&b)?
        .ok_or_else(|| ApiError::invalid("remove_object needs a target: what to remove"))?;
    Ok(Json(json!(super::effects::remove_object(
        app.models.clone(),
        app.svc.clone(),
        &item,
        b.get("sequence").and_then(Value::as_str),
        &t,
        b.get("atSec").and_then(Value::as_f64),
        b.get("model").and_then(Value::as_str),
        actor,
        b.get("runId").and_then(Value::as_str).map(str::to_string),
    )?)))
}

/// `?item&sequence` → how large the clip's picture is and can be made ([`super::upscale::status`]).
async fn can_upscale(State(app): State<AppState>, uri: axum::http::Uri) -> J {
    let q = crate::routes::Query::of(&uri);
    let item = (q.opt_str("item")?).ok_or_else(|| ApiError::invalid("item is required"))?;
    let sequence = q.opt_str("sequence")?;
    Ok(Json(super::upscale::status(
        &app.svc,
        &item,
        sequence.as_deref(),
    )?))
}

/// `{item, sequence?, size?: "project"|"2x"|"4x", model?, actor?, runId?}` → the job; `{applied, asset, model, takenOff?,
/// note?}` at once when the same was made before.
async fn upscale(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let item = f.str("item")?;
    let size = b.get("size").filter(|s| !s.is_null()).cloned();
    let size = serde_json::from_value(size.unwrap_or(json!("project")))
        .map_err(|_| ApiError::invalid("size is project, 2x or 4x"))?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.may_edit(&actor, None, None)?;
    let text = |k: &str| b.get(k).and_then(Value::as_str).map(str::to_string);
    let (sequence, model, run) = (text("sequence"), text("model"), text("runId"));
    let (m, svc) = (app.models.clone(), app.svc.clone());
    // Within the runtime: it starts a job.
    let start = move || {
        let (sequence, model) = (sequence.as_deref(), model.as_deref());
        super::upscale::start(m, svc, &item, sequence, size, model, actor, run)
    };
    let done = tokio::task::spawn_blocking(start).await;
    Ok(Json(done.map_err(|e| ApiError::internal(e.to_string()))??))
}

/// `?asset&mask&invert&feather&grow` → the masked preview proxy: ready, or being made.
async fn preview(State(app): State<AppState>, uri: axum::http::Uri) -> J {
    let q = crate::routes::Query::of(&uri);
    let text = |k: &str| -> ApiResult<String> {
        q.get(k)?
            .ok_or_else(|| ApiError::invalid(format!("{k} is required")))
    };
    // Held to the mask's own ranges (feather 0..50, grow -20..20); junk is 0.
    let num = |k: &str, lo: f64, hi: f64| -> ApiResult<f64> {
        let v: f64 = q.get(k)?.and_then(|v| v.parse().ok()).unwrap_or(0.0);
        Ok(if v.is_finite() { v.clamp(lo, hi) } else { 0.0 })
    };
    let ask = super::preview::Ask {
        asset: text("asset")?,
        mask: text("mask")?,
        invert: q.get("invert")?.is_some_and(|v| v == "1" || v == "true"),
        feather: num("feather", 0.0, 50.0)?,
        grow: num("grow", -20.0, 20.0)?,
    };
    Ok(Json(super::preview::ask(&app.svc, ask)?))
}

/// `{item, atSec?}` → `{session, atSec}` (SAM loaded and waiting for clicks).
async fn pick_start(State(app): State<AppState>, Body(b): Body) -> J {
    let item = Fields::of(&b)?.str("item")?;
    let picks = app.vfx.picks.clone();
    // `idleMs`: how long it may sit unused (default 2 minutes).
    let idle = b
        .get("idleMs")
        .and_then(Value::as_u64)
        .map(|ms| std::time::Duration::from_millis(ms.clamp(100, 600_000)));
    // `timeoutMs`: how long one click may take (default 60 s).
    let limit = b
        .get("timeoutMs")
        .and_then(Value::as_u64)
        .map(|ms| std::time::Duration::from_millis(ms.clamp(100, 600_000)));
    Ok(Json(
        picks
            .start(
                &app.models,
                &app.svc,
                &item,
                b.get("sequence").and_then(Value::as_str),
                b.get("atSec").and_then(Value::as_f64),
                idle,
                limit,
            )
            .await?,
    ))
}

/// `{session, target}` → `{mask}` (a picture of the mask on the session's frame).
async fn pick_point(State(app): State<AppState>, Body(b): Body) -> J {
    let session = Fields::of(&b)?.str("session")?;
    let t = target(&b)?.ok_or_else(|| ApiError::invalid("target is needed"))?;
    Ok(Json(app.vfx.picks.point(&app.svc, &session, &t).await?))
}

/// `{session?}` → ends it.
async fn pick_stop(State(app): State<AppState>, Body(b): Body) -> J {
    app.vfx
        .picks
        .stop(b.get("session").and_then(Value::as_str))
        .await;
    Ok(Json(json!({ "stopped": true })))
}
