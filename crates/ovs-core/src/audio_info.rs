//! `GET /api/audio/channels?asset=`: how many channels a file's sound has, for the preview's levels. The render spreads
//! one channel over left and right at -3 dB each; a browser plays it at full level on both sides.
use axum::extract::State;
use axum::http::Uri;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::routes::Query;
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/audio/channels", get(channels))
}

async fn channels(State(app): State<AppState>, uri: Uri) -> ApiResult<Json<Value>> {
    let id = Query::of(&uri)
        .opt_str("asset")?
        .ok_or_else(|| ApiError::invalid("asset: the file to read is required."))?;
    let (dir, state) = app.svc.require()?;
    let asset = state
        .project
        .assets
        .get(&id)
        .ok_or_else(|| ApiError::not_found(format!("asset {id} not found")))?;
    let file = crate::import::resolve(&dir, &asset.path);
    let n = ovs_media::channels(&file).await?;
    Ok(Json(json!({ "channels": n })))
}
