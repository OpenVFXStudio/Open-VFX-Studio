//! Runs and undo routes (port of `/api/runs`, `/api/runs/:id/end` and `/api/undo` in `routes.ts`). The undo itself,
//! with the R35 guards on comments, tracks, markers, sequences and assets, is `ProjectService::undo`.
use axum::extract::{Path as UrlPath, State};
use axum::routing::post;
use axum::{Json, Router};
use ovs_project::{RunSide, UndoTarget};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::default_actor;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/runs", post(begin))
        .route("/api/runs/{id}/end", post(end))
        .route("/api/undo", post(undo))
}

type J = ApiResult<Json<Value>>;

/// `{actor, description, side?: "inApp" | "external", session?}`: `side` and `session` are what the agent's OVS tools
/// say of themselves; a run of a session that goes away ends (`agents.rs`).
async fn begin(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let actor = f.actor("actor")?;
    let description = f.any_str("description")?;
    let side = f
        .opt_str("side")?
        .and_then(|s| RunSide::parse(&s))
        .filter(|_| actor.kind == ovs_project::ActorKind::Agent);
    let session = f.opt_str("session")?;
    let run = app
        .svc
        .begin_run_of(&actor, &description, side, session.as_deref())?;
    // What an agent's run works on where a call names no timeline, whatever the user opens meanwhile.
    let mut run = json!(run);
    run["timeline"] = json!(app.svc.open_sequence()?);
    Ok(Json(run))
}

async fn end(State(app): State<AppState>, UrlPath(id): UrlPath<String>) -> J {
    Ok(Json(json!(app.svc.end_run(&id)?)))
}

/// `{ runId | entryId, force?, actor? }` -> `{ undone, conflicts }`. With conflicts and no `force`, nothing is
/// applied; `force` applies the non-conflicting part. Conflict ids are item ids, or `track:`/`comment:`/`marker:`/
/// `sequence:`/`asset:`/`look:`/`technique:` prefixed ids, or `project`/`style`/`folders`, for non-item effects (R35).
async fn undo(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let run_id = f.opt_str("runId")?;
    let entry_id = f.opt_str("entryId")?;
    let force = f.opt_bool("force")?.unwrap_or(false);
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let target = match (run_id, entry_id) {
        (Some(r), None) => UndoTarget::run(r),
        (None, Some(e)) => UndoTarget::entry(e),
        _ => {
            return Err(ApiError::invalid(
                "body: give exactly one of runId or entryId",
            ));
        }
    };
    let was = crate::project_settings::shape(&app.svc);
    let undone = app.svc.undo(&target, force, &actor)?;
    crate::project_settings::follow(&app.svc, was);
    Ok(Json(json!(undone)))
}
