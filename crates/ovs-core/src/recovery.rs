//! What a crash left behind, for the studio's "closed unexpectedly" notice and for agents (MCP `get_recovery`):
//! - `GET /api/recovery` -> `{ crashes, renders, runs, recordings, restored }`: unseen crash reports (crash.rs), renders a crash
//!   interrupted (render_journal.rs), agent runs a crash interrupted, each with the steps it got done, and the open
//!   project's recordings that never finished (`[{id, dir, startedAt, sources, bytes}]`, newest first; not the live
//!   one, nor one being saved, nor one a recorder may still be writing: `RecorderHub::may_be_capturing`);
//!   `restored`: the project files found damaged as the open project was opened and put back from its history
//!   (`[{file, kept, to}]`: `kept` the damaged file, `to` `lastSave` or `lastOpened`; `asItIs`: a save that was cut off could not be
//!   finished, nothing was put back, `kept` is its list), until
//!   `POST /api/recovery/restored/seen`;
//! - `POST /api/crashes/{id}/seen`, `POST /api/recovery/renders/{id}/resume` and `.../dismiss`;
//! - `POST /api/recovery/recordings/{id}/place {sequence?}` (remux what was saved, import it and put it on the
//!   sequence asked for, else the one it was started for, else the main sequence, as saving does: the result) and `.../delete` (removes that folder). `id` is the folder's name; anything that is not
//!   such a recording of the open project is 404.
//!
//! An interrupted run is settled with the existing routes: `POST /api/runs/{id}/end` (keep its steps) or
//! `POST /api/undo { runId }` (take them back).
use std::path::PathBuf;

use axum::extract::{Path as UrlPath, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::recording::manifest::{self, RECORDINGS_DIR};
use crate::recording::routes::recording_dir;
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::default_actor;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/recovery", get(recovery))
        .route("/api/crashes/{id}/seen", post(seen))
        .route("/api/recovery/restored/seen", post(seen_restored))
        .route("/api/recovery/renders/{id}/resume", post(resume))
        .route("/api/recovery/renders/{id}/dismiss", post(dismiss))
        .route("/api/recovery/recordings/{id}/place", post(place))
        .route("/api/recovery/recordings/{id}/delete", post(delete))
}

type J = ApiResult<Json<Value>>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

/// The live recording's folder when it is in `project` (its project unknown counts as this one).
fn live_dir(app: &AppState, project: &std::path::Path) -> Option<String> {
    app.recording
        .active_folder()
        .filter(|(p, _)| {
            p.as_deref()
                .is_none_or(|p| crate::recording::same_folder(p, project))
        })
        .map(|(_, dir)| dir)
}

/// The open project's interrupted recordings, minus the live one, those being saved or waiting to be (stopped while
/// their project was closed), and one whose manifest says `recording` while a recorder may still be writing it
/// (`RecorderHub::may_be_capturing`).
async fn interrupted_recordings(app: &AppState) -> ApiResult<Vec<Value>> {
    let Some(project) = app.svc.dir() else {
        return Ok(vec![]);
    };
    let live = live_dir(app, &project);
    let p = project.clone();
    let list = blocking(move || manifest::interrupted(&p, live.as_deref())).await?;
    Ok(list
        .into_iter()
        .filter(|r| {
            !(r.state == "recording" && app.recording.may_be_capturing(&r.dir, &r.recording_id))
        })
        .filter(|r| {
            let folder = project.join(&r.dir);
            // Waiting first: taking a waiting one claims it before it stops waiting, so it is always one or the other.
            !app.recording.is_waiting(&folder) && !app.recording.claimed(&folder)
        })
        .map(|r| json!(r))
        .collect())
}

fn may_be_adopted() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "RecordingBusy",
        "The recorder may still be recording this. Try again once it has finished.",
    )
}

async fn recovery(State(app): State<AppState>) -> J {
    let home = app.home.clone();
    let crashes: Vec<Value> = blocking(move || {
        crate::crash::list_reports(&home)
            .into_iter()
            .filter(|r| !r.seen)
            .map(|r| crate::crash::report_json(&home, &r))
            .collect()
    })
    .await?;
    let svc = app.svc.clone();
    let renders = blocking(move || svc.interrupted_renders()).await?;
    Ok(Json(json!({
        "crashes": crashes,
        "renders": renders,
        "runs": app.svc.interrupted_runs(),
        "recordings": interrupted_recordings(&app).await?,
        "restored": app.svc.restored(),
    })))
}

async fn seen_restored(State(app): State<AppState>) -> J {
    app.svc.seen_restored();
    Ok(Json(json!({ "ok": true })))
}

async fn seen(State(app): State<AppState>, UrlPath(id): UrlPath<String>) -> J {
    let home = app.home.clone();
    if blocking(move || crate::crash::mark_seen(&home, &id)).await? {
        Ok(Json(json!({ "ok": true })))
    } else {
        Err(ApiError::not_found("no such crash report"))
    }
}

async fn resume(State(app): State<AppState>, UrlPath(id): UrlPath<String>) -> J {
    let svc = app.svc.clone();
    let job = blocking(move || svc.resume_render(&id)).await??;
    Ok(Json(json!(job)))
}

async fn dismiss(State(app): State<AppState>, UrlPath(id): UrlPath<String>) -> J {
    let svc = app.svc.clone();
    blocking(move || svc.dismiss_render(&id)).await??;
    Ok(Json(json!({ "ok": true })))
}

/// The open project and the project-relative folder of interrupted recording `id`; 404 for anything else (not one
/// folder name, no such folder, no manifest, finished, or the live recording); 409 `RecordingBusy` for one a
/// recorder may still be writing (`RecorderHub::may_be_capturing`).
async fn interrupted_one(app: &AppState, id: &str) -> ApiResult<(PathBuf, String)> {
    let (project, _) = app.svc.require()?;
    let dir = format!("{RECORDINGS_DIR}/{id}");
    let missing = || ApiError::not_found(format!("no interrupted recording {id}"));
    if !recording_dir(&dir) || live_dir(app, &project).as_deref() == Some(dir.as_str()) {
        return Err(missing());
    }
    let folder = project.join(&dir);
    if app.recording.is_waiting(&folder) {
        return Err(missing());
    }
    let m = blocking(move || manifest::read(&folder)).await?;
    match m {
        Ok(m) if m.state == "recording" && app.recording.may_be_capturing(&dir, &m.id) => {
            Err(may_be_adopted())
        }
        Ok(m) if m.state == "recording" || m.state == "stopped" => Ok((project, dir)),
        _ => Err(missing()),
    }
}

/// `{sequence?}`: the sequence to place it on (the studio sends the one it shows). Else the one the manifest says it
/// was started for, while that still exists; else the main sequence. 400 for a requested sequence that is not there.
async fn place(State(app): State<AppState>, UrlPath(id): UrlPath<String>, Body(b): Body) -> J {
    let asked = Fields::of(&b)?.opt_str("sequence")?;
    let (project, dir) = interrupted_one(&app, &id).await?;
    let folder = project.join(&dir);
    let recorded_for = blocking(move || manifest::read(&folder))
        .await?
        .ok()
        .and_then(|m| m.sequence);
    let (_, state) = app.svc.require()?;
    let sequence = match asked {
        Some(s) if !state.sequences.contains_key(&s) => {
            return Err(ApiError::invalid(format!(
                "sequence: no sequence '{s}' in this project"
            )));
        }
        Some(s) => s,
        None => recorded_for
            .filter(|s| state.sequences.contains_key(s))
            .unwrap_or_else(|| state.project.main_sequence.clone()),
    };
    let result =
        crate::recording::save::finish(&app, &project, &dir, &default_actor(), true, &sequence)
            .await?;
    Ok(Json(result))
}

/// Removes everything in the folder, `recording.json` last (a delete cut short is still offered), then the folder.
fn remove_recording(folder: &std::path::Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(folder)? {
        let e = e?;
        if e.file_name() == manifest::MANIFEST {
            continue;
        }
        if e.file_type()?.is_dir() {
            std::fs::remove_dir_all(e.path())?;
        } else {
            std::fs::remove_file(e.path())?;
        }
    }
    let m = folder.join(manifest::MANIFEST);
    if m.exists() {
        std::fs::remove_file(m)?;
    }
    std::fs::remove_dir(folder)
}

async fn delete(State(app): State<AppState>, UrlPath(id): UrlPath<String>) -> J {
    let (project, dir) = interrupted_one(&app, &id).await?;
    let folder = project.join(&dir);
    // Not while it is being placed.
    let claim = app.recording.claim(folder.clone())?;
    blocking(move || remove_recording(&folder))
        .await?
        .map_err(|e| ApiError::internal(format!("could not delete {dir}: {e}")))?;
    drop(claim);
    Ok(Json(json!({ "ok": true })))
}
