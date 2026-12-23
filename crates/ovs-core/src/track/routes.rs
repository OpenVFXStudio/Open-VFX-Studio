//! `/api/track/*`: steadying a clip and following something in it, for the studio's Video tab and the agent's
//! `set_steady`, `track_object` and `reframe`.
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use ovs_project::{Mask, Steady};
use serde_json::{Value, json};

use super::follow::{At, Method};
use super::reframe::Keep;
use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields, Query};
use crate::server::AppState;
use crate::service::default_actor;
use crate::vfx::Region;

type J = ApiResult<Json<Value>>;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/track/steady", post(steady))
        .route("/api/track/steadied", get(steadied))
        .route("/api/track/follow", post(follow))
        .route("/api/track/reframe", post(reframe))
        .route(
            crate::auth::SOURCE_FRAME_ROUTE,
            get(super::picture::picture),
        )
}

/// `{item, sequence?, amount: 0..1 | null, actor?, runId?}` → the edit, or `{job}` that measures the clip first.
async fn steady(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let item = f.str("item")?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.may_edit(&actor, None, None)?;
    let amount = match b.get("amount") {
        None => Some(super::steady::USUAL),
        Some(Value::Null) => None,
        Some(v) => Some(
            v.as_f64()
                .filter(|a| (0.0..=1.0).contains(a))
                .ok_or_else(|| {
                    ApiError::invalid("amount is from 0 to 1, or null to take it off")
                })?,
        ),
    };
    Ok(Json(
        super::steady::set_steady(
            &app.svc,
            &item,
            b.get("sequence").and_then(Value::as_str),
            amount,
            actor,
            b.get("runId").and_then(Value::as_str).map(str::to_string),
        )
        .await?,
    ))
}

/// `{item, sequence?, shape?, clip?, box? | point?, method?: "object" | "area", atSec?, size?, turn?, actor?, runId?}` →
/// the job that follows it and writes the keys ([`super::follow::start`]).
async fn follow(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.may_edit(&actor, None, None)?;
    let text = |k: &str| b.get(k).and_then(Value::as_str).map(str::to_string);
    let on = |k: &str| b.get(k).and_then(Value::as_bool).unwrap_or(false);
    let (target, method) = (target(&b)?, method(&b)?);
    let ask = super::follow::Ask {
        item: f.str("item")?,
        sequence: text("sequence"),
        shape: text("shape"),
        clip: text("clip"),
        target,
        method,
        at_sec: b.get("atSec").and_then(Value::as_f64),
        size: on("size"),
        turn: on("turn"),
        actor,
        run_id: text("runId"),
    };
    let job = super::follow::start(app.models.clone(), app.svc.clone(), ask)?;
    Ok(Json(json!(job)))
}

/// `box` or `point`, 0..1.
fn target(b: &Value) -> ApiResult<Option<At>> {
    let in_frame = |v: f64| (0.0..=1.0).contains(&v);
    match (b.get("box"), b.get("point")) {
        (Some(v), _) if !v.is_null() => serde_json::from_value::<Region>(v.clone())
            .ok()
            .filter(|r| {
                in_frame(r.x) && in_frame(r.y) && r.w > 0.0 && r.h > 0.0 && r.w <= 1.0 && r.h <= 1.0
            })
            .map(At::Box)
            .ok_or_else(|| ApiError::invalid("box: {x, y, w, h}, each 0..1 of the frame"))
            .map(Some),
        (_, Some(v)) if !v.is_null() => match (v["x"].as_f64(), v["y"].as_f64()) {
            (Some(x), Some(y)) if in_frame(x) && in_frame(y) => Ok(Some(At::Point(x, y))),
            _ => Err(ApiError::invalid("point: {x, y}, each 0..1 of the frame")),
        },
        _ => Ok(None),
    }
}

fn method(b: &Value) -> ApiResult<Method> {
    match b.get("method").and_then(Value::as_str) {
        None | Some("object") => Ok(Method::Object),
        Some("area") => Ok(Method::Area),
        Some(o) => Err(ApiError::invalid(format!(
            "method: \"object\" or \"area\", not {o:?}"
        ))),
    }
}

/// `{items?, sequence?, find? | box? | point? | whole?: "bars" | "blur", onPicture?, method?: "object" | "area", atSec?,
/// actor?, runId?}` → the job that keeps them in the frame ([`super::reframe::start`]). Without `items`: every clip that
/// reaches over the frame. `onPicture`: `box` and `point` are shares of the file's picture, not of the frame.
async fn reframe(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.may_edit(&actor, None, None)?;
    let text = |k: &str| b.get(k).and_then(Value::as_str).map(str::to_string);
    let items = match b.get("items") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            serde_json::from_value::<Vec<String>>(v.clone())
                .map_err(|_| ApiError::invalid("items: the ids of the clips"))?,
        ),
    };
    let find = text("find").filter(|w| !w.trim().is_empty());
    let at = target(&b)?;
    let whole = match text("whole").as_deref() {
        None => None,
        Some("bars") => Some(false),
        Some("blur") => Some(true),
        Some(o) => {
            return Err(ApiError::invalid(format!(
                "whole: \"bars\" or \"blur\", not {o:?}"
            )));
        }
    };
    let keep = match (whole, at, find) {
        (Some(blur), None, None) => Keep::Whole { blur },
        (None, Some(at), None) => Keep::At {
            at,
            picture: b.get("onPicture").and_then(Value::as_bool).unwrap_or(false),
            method: method(&b)?,
        },
        (None, None, find) => Keep::Find(find.unwrap_or_else(|| "person".into())),
        _ => return Err(ApiError::invalid("give one of find, box, point and whole")),
    };
    let ask = super::reframe::Ask {
        items,
        sequence: text("sequence"),
        keep,
        at_sec: b.get("atSec").and_then(Value::as_f64),
        actor,
        run_id: text("runId"),
    };
    let job = super::reframe::start(app.models.clone(), app.svc.clone(), ask)?;
    Ok(Json(json!(job)))
}

/// `?asset&from&to&amount&zoom[&mask&invert&feather&grow]` → the steadied file: ready, or being made.
async fn steadied(State(app): State<AppState>, uri: axum::http::Uri) -> J {
    let q = Query::of(&uri);
    let num = |k: &str, lo: f64, hi: f64, usual: f64| -> ApiResult<f64> {
        let v: f64 = q.get(k)?.and_then(|v| v.parse().ok()).unwrap_or(usual);
        Ok(if v.is_finite() {
            v.clamp(lo, hi)
        } else {
            usual
        })
    };
    let mask = match q.opt_str("mask")? {
        None => None,
        Some(asset) => Some(Mask {
            asset,
            invert: q.get("invert")?.is_some_and(|v| v == "1" || v == "true"),
            feather: num("feather", 0.0, 50.0, 0.0)?,
            grow: num("grow", -20.0, 20.0, 0.0)?,
        }),
    };
    let ask = super::preview::Ask {
        asset: q
            .opt_str("asset")?
            .ok_or_else(|| ApiError::invalid("asset: the video to steady is required"))?,
        range: (
            q.int("from", 0, true)?.unwrap_or(0),
            q.int("to", 0, true)?.unwrap_or(0),
        ),
        steady: Steady {
            amount: num("amount", 0.0, 1.0, 1.0)?,
            zoom: num("zoom", 1.0, 2.0, 1.0)?,
        },
        mask,
    };
    Ok(Json(super::preview::ask(&app.svc, ask).await?))
}
