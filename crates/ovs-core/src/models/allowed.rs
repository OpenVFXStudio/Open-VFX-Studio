//! What an agent's install request answers. Every request that needs the user's yes comes through here: a model OVS has
//! not verified, one the agent made, an add-on, an entry nobody tried on this kind of PC, an npm package for scenes.
//! With "install without asking" on ([`crate::settings::Settings::install_without_asking`]) it is answered yes at once,
//! with the checks a click makes (room on the disk, the commit asked for); else the studio shows it and the agent gets 409
//! `NeedsApproval`.
use axum::http::StatusCode;
use serde_json::json;

use super::store::{announce_approvals, decide_approval};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::Job;
use crate::server::AppState;
use crate::settings::load_settings;

const CODE: &str = "NeedsApproval";

/// The answer of a request put in the list as `id` (`new`: it was not there yet).
pub(crate) fn asked(id: String, new: bool, message: String) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, CODE, message)
        .with_fields(json!({ "approval": id, "new": new }))
}

/// `done` as it is, unless it is a request ([`asked`]): then the job it started, or the user is asked.
pub(crate) async fn or_ask(app: &AppState, done: ApiResult<Job>) -> ApiResult<Job> {
    let mut e = match done {
        Err(e) if e.code == CODE => e,
        done => return done,
    };
    let fields = e.fields.take().unwrap_or_default();
    let home = app.home.clone();
    let yes = tokio::task::spawn_blocking(move || load_settings(&home).install_without_asking)
        .await
        .unwrap_or(false);
    if yes
        && let Some(id) = fields.get("approval").and_then(|v| v.as_str())
        && let Some(job) = answer(app, id, true).await?
    {
        return Ok(job);
    }
    if fields.get("new") == Some(&json!(true)) {
        announce_approvals(&app.models, &app.svc);
    }
    Err(e)
}

/// The answer to request `id`: the install job of a yes, `None` of a no.
pub(crate) async fn answer(app: &AppState, id: &str, approve: bool) -> ApiResult<Option<Job>> {
    let package = (app.models.approvals.lock().unwrap().iter())
        .find(|a| a.id == id && a.kind == "scenePackage")
        .cloned();
    let Some(a) = package else {
        return decide_approval(app.models.clone(), &app.svc, id, approve).await;
    };
    // A yes that cannot start yet (no project) keeps the request, so the user can answer it again.
    let job = approve
        .then(|| crate::scene_packages::approved(app, &a))
        .transpose()?;
    app.models.approvals.lock().unwrap().retain(|x| x.id != id);
    announce_approvals(&app.models, &app.svc);
    Ok(job)
}
