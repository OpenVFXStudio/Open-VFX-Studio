//! `/api/track/*`: steadying a clip, for the studio's Video tab and the agent's `set_steady`.
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use ovs_project::{Mask, Steady};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields, Query};
use crate::server::AppState;
use crate::service::default_actor;

type J = ApiResult<Json<Value>>;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/track/steady", post(steady))
        .route("/api/track/steadied", get(steadied))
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
