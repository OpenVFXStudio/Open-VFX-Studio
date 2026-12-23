//! Requests that start, install or remove a model answer 409 while the models cannot be used: their folder is not there
//! (`ModelsAway`), or it is being moved (`ModelsMoving`). Until the request is answered nobody moves them. A job it
//! started is found by the move in the list of jobs, and each engine process holds them itself ([`super::folder`]).
use axum::extract::{MatchedPath, Request, State};
use axum::http::Method;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use super::folder;
use crate::errors::ApiError;
use crate::server::AppState;

/// What needs the models. A request left out here that starts one all the same is refused where its process starts.
const POSTS: &[&str] = &[
    "/api/models/{id}/install",
    "/api/models/hf/install",
    "/api/models/approvals/{id}",
    "/api/models/agent",
    "/api/models/families/agent",
    "/api/addons/install",
    "/api/addons/import",
    "/api/generate",
    "/api/recipes/again",
    "/api/pipelines/run",
    "/api/techniques/{id}/run",
    "/api/vfx/mask",
    "/api/vfx/find",
    "/api/vfx/pick/start",
    "/api/vfx/remove-object",
    "/api/vfx/upscale",
    "/api/controls/make",
    "/api/controls/remake",
];
const DELETES: &[&str] = &["/api/models/{id}", "/api/addons/{id}"];

fn needs_models(method: &Method, path: &str) -> bool {
    match *method {
        Method::POST => POSTS.contains(&path),
        Method::DELETE => DELETES.contains(&path),
        _ => false,
    }
}

pub async fn gate(State(app): State<AppState>, req: Request, next: Next) -> Response {
    let needed = req
        .extensions()
        .get::<MatchedPath>()
        .is_some_and(|p| needs_models(req.method(), p.as_str()));
    if !needed {
        return next.run(req).await;
    }
    let home = app.models.paths.home.clone();
    match tokio::task::spawn_blocking(move || folder::use_in(&home)).await {
        Ok(Ok(_held)) => next.run(req).await,
        Ok(Err(closed)) => {
            if matches!(closed, folder::Closed::Away(_)) {
                super::checked::seen_away(&app.models);
            }
            ApiError::from(closed).into_response()
        }
        Err(e) => ApiError::internal(e.to_string()).into_response(),
    }
}
