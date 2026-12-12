//! `GET /api/controls/{asset}/image`: the control map's picture as a PNG, for the agent's `get_control_map` (the media
//! route needs the studio's cookie; the API takes the token like every other route). Only a picture inside the
//! project folder is read (an op may point an asset anywhere), and the browser is told not to sniff it.
use axum::Router;
use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use super::make;
use crate::errors::{ApiError, ApiResult};
use crate::import::resolve;
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/controls/{asset}/image", get(image))
}

async fn image(State(app): State<AppState>, Path(id): Path<String>) -> ApiResult<Response> {
    let (asset, _) = make::control_map(&app.svc, &id)?;
    let (dir, _) = app.svc.require()?;
    if !make::inside_project(&dir, &asset.path) {
        return Err(ApiError::invalid(format!(
            "{id}'s picture ({}) is outside the project folder: OVS reads only maps it keeps in the project",
            asset.path
        )));
    }
    let file = resolve(&dir, &asset.path);
    let bytes = tokio::fs::read(&file)
        .await
        .map_err(|e| ApiError::not_found(format!("the map's picture is missing: {e}")))?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response())
}
