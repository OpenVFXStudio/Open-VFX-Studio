//! JSON API under /api (port of the `/api` routes of `routes.ts` and `server.ts`), and the `/api/events` WebSocket.
//! Task 13 adds comments, agents, runs, undo and export-otio as their own module.
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Json;
use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as UrlPath, State};
use axum::http::{Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures::{SinkExt, StreamExt};
use ovs_project::CreateProjectOpts;
use serde_json::{Map, Value, json};
use tokio::sync::broadcast::{Receiver, error::RecvError};

use super::{Body, Fields, Query};
use crate::errors::{ApiError, ApiResult};
use crate::events::CoreEvent;
use crate::import::{import_media, is_inside_rel, relative, resolve};
use crate::jobs::CancelOwn;
use crate::new_project;
use crate::project_settings;
use crate::server::AppState;
use crate::service::{MoveTo, check_public_ops, default_actor};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/session", get(session))
        .route("/api/events", get(events))
        .route("/api/project/open", post(project_open))
        .route("/api/project/create", post(project_create))
        .route("/api/project/suggest", get(project_suggest))
        .route("/api/project/close", post(project_close))
        .route("/api/project", get(project))
        .route("/api/recent", get(recent))
        .route("/api/recent/remove", post(recent_remove))
        .route("/api/recent/find", post(recent_find))
        .route("/api/sequence/{id}", get(sequence))
        .route("/api/item/{id}", get(item))
        .route("/api/ops", post(ops))
        .route("/api/history", get(history))
        .route("/api/locks", get(locks_list).post(locks_take))
        .route("/api/locks/{item}", axum::routing::delete(locks_release))
        .route("/api/import", post(import))
        .route("/api/frame", get(frame))
        .route("/api/frame/sheet", get(frame_sheet))
        .route("/api/scenes", post(scenes))
        .route("/api/jobs", get(jobs_list))
        .route("/api/jobs/{id}", get(jobs_get))
        .route("/api/jobs/{id}/cancel", post(jobs_cancel))
        .route("/api/jobs/{id}/cancel-own", post(jobs_cancel_own))
        .route("/api/jobs/{id}/move", post(jobs_move))
        .route("/api/render", post(render))
        .route("/api/render/formats", get(render_formats))
        .route("/api/render/licences", get(render_licences))
}

type J = ApiResult<Json<Value>>;

async fn health(State(app): State<AppState>) -> Json<Value> {
    let dir = app.svc.dir().map(|d| d.to_string_lossy().into_owned());
    // `version` is additive: clients compare it with their own before they reuse this core.
    Json(
        json!({ "ok": true, "pid": std::process::id(), "project": dir, "version": crate::VERSION }),
    )
}

async fn session(State(app): State<AppState>) -> Json<Value> {
    Json(json!({ "mediaToken": app.tokens.media }))
}

fn project_reply(app: &AppState) -> J {
    let (dir, state) = app.svc.require()?;
    crate::recent::remember(&app.home, &dir, &state.project);
    app.crash.note("project", json!(dir.to_string_lossy()));
    Ok(Json(
        json!({ "dir": dir.to_string_lossy(), "project": state.project, "openSequence": app.svc.open_sequence()? }),
    ))
}

fn recording_running(message: &str) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "RecordingRunning",
        message,
    )
}

/// Whether another project (or none) may become the open one now. A recording that is recording or paused writes its
/// files into its own project's folder (the recorder opened them there) and is saved into that project, so it goes
/// on. Not while one is starting (the recorder opens its files in the open project when the countdown ends), being
/// saved, or while a recovered one is being placed (both write into the open project).
fn may_switch_project(app: &AppState) -> ApiResult<()> {
    use crate::recording::state::Phase;
    match app.recording.active().map(|r| r.phase) {
        None | Some(Phase::Recording | Phase::Paused) => {}
        Some(Phase::Saving) => {
            return Err(recording_running(
                "A recording is being saved. Wait for it to finish.",
            ));
        }
        Some(_) => {
            return Err(recording_running(
                "A recording is starting. Wait until it records, or stop it.",
            ));
        }
    }
    if app.recording.any_claimed() {
        return Err(recording_running(
            "A recording is being saved. Wait for it to finish.",
        ));
    }
    Ok(())
}

async fn project_open(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let dir = f.str("dir")?;
    may_switch_project(&app)?;
    // A stopped agent may not switch the user's project either.
    app.svc
        .check_stopped(&f.opt_actor("actor")?.unwrap_or_else(default_actor))?;
    app.svc.open(Path::new(&dir)).await?;
    // Previews made at another height than the project's (older projects: 540 p) are made again.
    crate::import::refresh_stale_proxies(&app.svc);
    crate::import::make_missing_previews(&app.svc);
    crate::cover_art::put_right(&app.svc);
    crate::import::refresh_old_waveforms(&app.svc);
    // Recordings stopped while this project was closed go into it now, and what jobs made for it.
    crate::recording::save::place_waiting(&app);
    if let Some(d) = app.svc.dir() {
        let (svc, vfx) = (app.svc.clone(), app.vfx.clone());
        tokio::spawn(async move { crate::landing::land_waiting(&svc, &vfx, &d).await });
    }
    project_reply(&app)
}

/// Jobs that are not the open project's: they go on whatever is open (model, add-on and scene-package installs,
/// the models moving to another folder, and the agent making a model work). Every other kind reads or writes the project.
const APP_WIDE_JOBS: [&str; 6] = [
    "install-model",
    "install-addon",
    "install-scene-package",
    "agent-model",
    crate::models::trial::KIND,
    crate::models::folder_routes::KIND,
];

/// `POST /api/project/close {actor?}`: back to the welcome screen. Its changes are saved first; every window hears a
/// `project` event. 409 while the in-app agent's turn runs (`AgentWorking`), while the project's own jobs run
/// (`JobsRunning`, naming them: nothing is cut off), or while a recording starts or is being saved
/// (`RecordingRunning`); a recording that is recording goes on and is saved into this project. Nothing open: 200.
async fn project_close(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    if app.svc.dir().is_none() {
        return Ok(Json(json!({ "closed": false })));
    }
    may_switch_project(&app)?;
    app.svc.check_stopped(&actor)?;
    if app.chat.working() {
        return Err(ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "AgentWorking",
            "The agent is working. Stop it first, then close the project.",
        ));
    }
    let running: Vec<String> = app
        .svc
        .jobs()
        .list()
        .into_iter()
        .filter(|j| j.state.is_live() && !APP_WIDE_JOBS.contains(&j.kind.as_str()))
        .map(|j| j.label)
        .collect();
    if !running.is_empty() {
        let shown = running
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let more = match running.len() {
            n if n > 3 => format!(" and {} more", n - 3),
            _ => String::new(),
        };
        return Err(ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "JobsRunning",
            format!(
                "This project's jobs are still running: {shown}{more}. Wait for them to finish, or cancel them in Jobs."
            ),
        ));
    }
    let closed = app.svc.close_project().await?;
    app.crash.note("project", Value::Null);
    Ok(Json(json!({ "closed": closed })))
}

/// `POST /api/project/create {name?, dir?, files?, fps?, width?, height?, style?, actor?}`: makes a project and opens it.
/// Without `dir` it gets a free name and folder ([`project_suggest`]). With `files` it is made of them: the name, shape and
/// rate of the first video where none are given, the files on its timeline, and `refused` (`[{path, why}]`) in the answer.
async fn project_create(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let dir = f.opt_str("dir")?;
    let files = match f.raw("files") {
        Some(_) => f.str_array("files")?,
        None => vec![],
    };
    let name = match files.is_empty() {
        true => Some(f.str("name")?),
        false => f.opt_str("name")?,
    };
    let style = f.opt_str("style")?;
    may_switch_project(&app)?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.check_stopped(&actor)?;
    // A style names its newest version; an unknown one refuses before any project is made.
    let pin = match style {
        Some(id) => Some(
            crate::styles::store::get(&app.models.paths.home, &id)
                .ok_or_else(|| crate::styles::store::not_found(&id))?,
        ),
        None => None,
    };
    let mut opts = CreateProjectOpts {
        fps: f.opt_num("fps", None)?,
        width: f.opt_num("width", Some(1))?.map(|x| x as i64),
        height: f.opt_num("height", Some(1))?.map(|x| x as i64),
    };
    // Files that cannot be used refuse before any project is made.
    let made_of = match files.is_empty() {
        true => None,
        false => Some(new_project::look(&files).await?),
    };
    if let Some(l) = &made_of {
        opts.fps = opts.fps.or(l.opts.fps);
        // A size is given whole or not at all.
        if opts.width.is_none() && opts.height.is_none() {
            (opts.width, opts.height) = (l.opts.width, l.opts.height);
        }
    }
    let name = name
        .or(made_of.as_ref().map(|l| l.name.clone()))
        .unwrap_or_default();
    let at = match dir {
        Some(d) => new_project::Suggested {
            name,
            dir: d.into(),
        },
        None => suggested(&app, name).await?,
    };
    app.svc.create(&at.dir, &at.name, opts).await?;
    if let Some(s) = pin {
        app.svc.apply(
            &[json!({ "op": "setStylePin", "style": s.id, "version": s.version })],
            &actor,
            None,
            Some(&format!("Use style {}", s.name)),
            None,
        )?;
    }
    let Some(l) = made_of else {
        return project_reply(&app);
    };
    let open = app.svc.require()?.0;
    new_project::fill(&app.svc, &open, &l.used, &actor).await?;
    let Json(mut r) = project_reply(&app)?;
    r["refused"] = new_project::Refused::json(&l.refused);
    Ok(Json(r))
}

/// A free name and folder for a project called `name`, where the person's projects are.
async fn suggested(app: &AppState, name: String) -> ApiResult<new_project::Suggested> {
    let app = app.clone();
    blocking(move || {
        let list = crate::recent::load_recent(&app.home);
        let seen = app.presence.look(&list, LOOK);
        new_project::suggest(&list, &seen, &name)
    })
    .await
}

/// `GET /api/project/suggest?name=`: the name and folder a new project gets when it is made without `dir`: `{name, dir,
/// parent}`. Makes nothing.
async fn project_suggest(State(app): State<AppState>, uri: Uri) -> J {
    let name = Query::of(&uri).opt_str("name")?.unwrap_or_default();
    let s = suggested(&app, name).await?;
    let parent = s.dir.parent().unwrap_or(&s.dir).to_string_lossy();
    Ok(Json(
        json!({ "name": s.name, "dir": s.dir.to_string_lossy(), "parent": parent }),
    ))
}

/// How long the home screen's list waits for the drives its projects are on.
const LOOK: std::time::Duration = std::time::Duration::from_millis(250);

/// Recent projects, newest first. `exists`: whether the folder still holds a project; null while its drive has not
/// answered (a `recent` event follows when it has). `fps`, `width` and `height` are null when they are not known,
/// `picture` while there is none (see [`crate::home_pictures`]).
async fn recent(State(app): State<AppState>) -> J {
    let projects = blocking(move || {
        let list = crate::recent::load_recent(&app.home);
        let seen = app.presence.look(&list, LOOK);
        list.into_iter()
            .zip(seen)
            .map(|(p, s)| {
                let known = s.clone().unwrap_or_default();
                json!({
                    "dir": p.dir, "name": p.name, "openedAt": p.opened_at, "id": p.id,
                    "exists": s.map(|s| s.exists),
                    "fps": p.fps.or(known.fps).map(whole),
                    "width": p.width.or(known.width), "height": p.height.or(known.height),
                    "picture": crate::home_pictures::wire(&app.home, &app.tokens.media, p.pictures.as_ref()),
                })
            })
            .collect::<Vec<Value>>()
    })
    .await?;
    Ok(Json(json!({ "projects": projects })))
}

/// 24, not 24.0, as project.json has it.
fn whole(n: f64) -> Value {
    if n.fract() == 0.0 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

async fn blocking<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> ApiResult<R> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

/// `POST /api/recent/remove {dir}`: takes a project off the list. Its files stay.
async fn recent_remove(State(app): State<AppState>, Body(b): Body) -> J {
    let dir = Fields::of(&b)?.str("dir")?;
    let bus = app.svc.bus().clone();
    let removed = blocking(move || crate::recent::remove(&app.home, &dir)).await?;
    if removed {
        bus.emit(&CoreEvent::Recent {});
    }
    Ok(Json(json!({ "removed": removed })))
}

/// `POST /api/recent/find {dir, to}`: the project that was in `dir` is in `to` now. 404 when `to` holds no project,
/// 409 `OtherProject` when it holds another one.
async fn recent_find(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let (dir, to) = (f.str("dir")?, f.str("to")?);
    let bus = app.svc.bus().clone();
    let at = to.clone();
    blocking(move || crate::recent::find(&app.home, &dir, Path::new(&to))).await??;
    bus.emit(&CoreEvent::Recent {});
    Ok(Json(json!({ "dir": at })))
}

async fn project(State(app): State<AppState>) -> J {
    let (dir, state, rev) = app.svc.snapshot()?;
    let mut v = json!({
        "dir": dir.to_string_lossy(), "project": state.project, "rev": rev, "openSequence": app.svc.open_sequence()?,
    });
    if let (Some(o), Ok(Value::Object(saved))) =
        (v.as_object_mut(), serde_json::to_value(app.svc.saved()))
    {
        o.extend(saved);
    }
    with_stopped(&app, &mut v);
    Ok(Json(v))
}

async fn sequence(State(app): State<AppState>, UrlPath(id): UrlPath<String>, uri: Uri) -> J {
    let q = Query::of(&uri);
    let start = q.int("start", 0, false)?;
    let end = q.int("end", 0, false)?;
    let svc = app.svc.clone();
    // Serializing a large sequence is CPU work: keep it off the async workers.
    let v = tokio::task::spawn_blocking(move || svc.sequence(&id, start, end))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;
    let mut v = v;
    with_stopped(&app, &mut v);
    Ok(Json(v))
}

/// Reads tell agents the user pressed Stop (spec: agent chains).
fn with_stopped(app: &AppState, v: &mut Value) {
    if let (Some(s), Some(o)) = (app.svc.agent_work().stopped, v.as_object_mut()) {
        o.insert("stopped".into(), json!({ "by": s.by, "at": s.at }));
    }
}

/// The timeline a request names, else the open one.
fn sequence_or_open(app: &AppState, given: Option<String>) -> ApiResult<String> {
    given.map_or_else(|| app.svc.open_sequence(), Ok)
}

async fn item(State(app): State<AppState>, UrlPath(id): UrlPath<String>, uri: Uri) -> J {
    let q = Query::of(&uri);
    // Without one: the timeline that holds the item.
    let seq = match q.opt_str("sequence")? {
        Some(s) => s,
        None => app.svc.sequence_of(&id)?,
    };
    let found = app.svc.find_item(&seq, &id)?;
    Ok(Json(
        json!({ "item": found.item, "track": found.track, "sequence": seq }),
    ))
}

async fn ops(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let actor = f.actor("actor")?;
    let run_id = f.opt_str("runId")?;
    let description = f.opt_str_len("description", 0, None)?;
    let client_batch_id = f.opt_str_len("clientBatchId", 1, Some(64))?;
    f.array("ops")?;
    // P15: raw JSON ops go to `apply_json`, so malformed ops get the engine's codes and items.
    let ops = check_public_ops(f.raw("ops").unwrap_or(&Value::Null))?;
    app.svc.may_edit(&actor, Some(ops), run_id.as_deref())?;
    let ops = project_settings::with_pictures(&app.svc, ops).await;
    let was = project_settings::shape(&app.svc);
    let r = app.svc.apply(
        &ops,
        &actor,
        run_id.as_deref(),
        description.as_deref(),
        client_batch_id.as_deref(),
    )?;
    project_settings::follow(&app.svc, was);
    let mut out = Map::new();
    out.insert("touched".into(), json!(r.touched));
    out.insert("rev".into(), json!(r.rev));
    // The ops as applied: with the ids the core made for any sent without one.
    if !r.ops.is_empty() {
        out.insert("ops".into(), Value::Array(r.ops));
    }
    if let Some(e) = r.entry_id {
        out.insert("entryId".into(), json!(e));
    }
    if let Some(c) = client_batch_id {
        out.insert("clientBatchId".into(), json!(c));
    }
    Ok(Json(Value::Object(out)))
}

/// I6: `?summary=1` leaves out each entry's ops/inverse/touched (what the studio needs); the full form is for tools.
async fn history(State(app): State<AppState>, uri: Uri) -> J {
    let q = Query::of(&uri);
    let summary = match q.get("summary")?.as_deref() {
        None | Some("0") | Some("false") => false,
        Some("1") | Some("true") => true,
        Some(other) => {
            return Err(ApiError::invalid(format!(
                "summary: Invalid enum value. Expected '0' | '1' | 'true' | 'false', received '{other}'"
            )));
        }
    };
    Ok(Json(if summary {
        app.svc.history_summary()?
    } else {
        app.svc.history_json()?
    }))
}

async fn locks_list(State(app): State<AppState>) -> Json<Value> {
    Json(json!({ "locks": app.svc.list_locks() }))
}

async fn locks_take(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let item = f.str("item")?;
    let actor = f.actor("actor")?;
    Ok(Json(json!(app.svc.lock_item(&item, &actor)?)))
}

async fn locks_release(
    State(app): State<AppState>,
    UrlPath(item): UrlPath<String>,
    Body(b): Body,
) -> J {
    let f = Fields::of(&b)?;
    let actor = f.actor("actor")?;
    app.svc.unlock_item(&item, &actor)?;
    Ok(Json(json!({ "ok": true })))
}

async fn import(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let paths = f.str_array("paths")?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let run_id = f.opt_str("runId")?;
    app.svc.check_stopped(&actor)?;
    let assets = import_media(&app.svc, &paths, &actor, run_id.as_deref()).await?;
    Ok(Json(json!({ "assets": assets })))
}

async fn frame(State(app): State<AppState>, uri: Uri) -> ApiResult<Response> {
    let q = Query::of(&uri);
    let seq = q.opt_str("sequence")?;
    let at = q.int("at", 0, true)?.unwrap_or(0);
    let width = q.int("width", 16, false)?;
    let seq = sequence_or_open(&app, seq)?;
    let png = app.svc.frame(&seq, at, width).await?;
    Ok(([(header::CONTENT_TYPE, "image/png")], png).into_response())
}

/// `at`: frame numbers with commas between them, in the order they are laid out.
async fn frame_sheet(State(app): State<AppState>, uri: Uri) -> ApiResult<Response> {
    let q = Query::of(&uri);
    let seq = q.opt_str("sequence")?;
    let at = q.opt_str("at")?.unwrap_or_default();
    let at: Vec<i64> = at
        .split(',')
        .map(|n| n.trim().parse().ok().filter(|n| *n >= 0))
        .collect::<Option<_>>()
        .ok_or_else(|| ApiError::invalid("at: frame numbers >= 0 with commas between them"))?;
    let seq = sequence_or_open(&app, seq)?;
    let jpg = app.svc.frame_sheet(&seq, &at).await?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg")], jpg).into_response())
}

/// Scene source files: agents may only write under <project>/scenes/ (atomic write).
async fn scenes(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let path = f.str("path")?;
    let source = f.any_str("source")?;
    let (dir, _) = app.svc.require()?;
    let rel = path.replace('\\', "/");
    if rel.contains('\0')
        || rel.contains(':')
        || rel.starts_with('/')
        || Path::new(&path).is_absolute()
    {
        return Err(ApiError::invalid(
            "scene path must be project-relative under scenes/",
        ));
    }
    let abs = resolve(&dir, &rel);
    let inner = relative(&dir.join("scenes"), &abs);
    if inner.is_empty() || !is_inside_rel(&inner) {
        return Err(ApiError::invalid("scene path must be inside scenes/"));
    }
    let to = abs.clone();
    tokio::task::spawn_blocking(move || ovs_disk::write_whole(&to, source))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let src = relative(&dir, &abs).replace('\\', "/");
    // The studio's preview reloads this scene (the same file name would otherwise keep the old one on screen). The
    // version is the one the scenes folder's poll names for this write (`scene_watch`), so it reloads once.
    let (d, s) = (dir.clone(), src.clone());
    let version = tokio::task::spawn_blocking(move || crate::scene_watch::version_of(&d, &s))
        .await
        .ok()
        .flatten()
        .unwrap_or_else(crate::jobs::random_uuid);
    app.svc.bus().emit(&crate::events::CoreEvent::Scene {
        src: src.clone(),
        version,
    });
    Ok(Json(json!({ "path": src })))
}

async fn jobs_list(State(app): State<AppState>) -> Json<Value> {
    Json(json!({ "jobs": app.svc.jobs().list() }))
}

fn job_404(id: &str) -> ApiError {
    ApiError::not_found(format!("job {id} not found"))
}

/// A job as the queue knows it, else as its record in the open project says ([`crate::job_records`]): one that ended
/// long ago, or before OVS started.
async fn jobs_get(State(app): State<AppState>, UrlPath(id): UrlPath<String>) -> J {
    if let Some(job) = app.svc.jobs().get(&id) {
        return Ok(Json(json!(job)));
    }
    let (dir, i) = (app.svc.dir(), id.clone());
    let read = move || crate::job_records::read(&dir?, &i);
    match tokio::task::spawn_blocking(read).await {
        Ok(Some(job)) => Ok(Json(json!(job))),
        _ => Err(ApiError::not_found(format!(
            "job {id} not found: the open project never had one that made something under this id (proxies, thumbnails \
             and installs are forgotten some time after they end)"
        ))),
    }
}

async fn jobs_cancel(State(app): State<AppState>, UrlPath(id): UrlPath<String>) -> J {
    if app.svc.jobs().get(&id).is_none() {
        return Err(job_404(&id));
    }
    app.svc.jobs().cancel(&id);
    let (svc, i) = (app.svc.clone(), id.clone());
    let _ = tokio::task::spawn_blocking(move || svc.cancelled(&i)).await;
    Ok(Json(json!(app.svc.jobs().get(&id))))
}

/// How long [`jobs_cancel_own`] waits for a running job to end before it answers.
const CANCEL_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

/// An agent's cancel (`cancel_job`): only a job it started itself, told by its [`crate::jobs::AGENT_HEADER`]. The job as
/// it is once it ended (a running one may take a moment: `state` is still `running` then). 403 `NotYours` for a job of
/// the user's or of another agent's.
async fn jobs_cancel_own(State(app): State<AppState>, UrlPath(id): UrlPath<String>) -> J {
    let jobs = app.svc.jobs();
    let label = jobs.get(&id).ok_or_else(|| job_404(&id))?.label;
    let agent = crate::jobs::starter().unwrap_or_default();
    let whose = match jobs.cancel_own(&id, &agent) {
        CancelOwn::Yes => None,
        CancelOwn::NotAnAgents => Some("the user or OVS itself started it"),
        CancelOwn::AnotherAgents => {
            Some("another agent started it (or you did, before you connected to OVS again)")
        }
        CancelOwn::Missing => return Err(job_404(&id)),
    };
    if let Some(whose) = whose {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            "NotYours",
            format!(
                "\"{label}\" is not your job, so it was not cancelled: {whose}. You can cancel only what you started. \
                 If it is in the way, ask the user: they can cancel it in the Jobs tab."
            ),
        ));
    }
    jobs.ended(std::slice::from_ref(&id), CANCEL_WAIT).await;
    let (svc, i) = (app.svc.clone(), id.clone());
    let _ = tokio::task::spawn_blocking(move || svc.cancelled(&i)).await;
    Ok(Json(json!(jobs.get(&id))))
}

/// `{before}`: a queued job of the graphics card's lane goes right before that one, or last (`null`); `{to}`: to that
/// place (0: next) among the waiting ones of its kind. 409 `NotQueued` when either of the two runs or has ended, and
/// for other lanes' jobs.
async fn jobs_move(State(app): State<AppState>, UrlPath(id): UrlPath<String>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let to = match (f.opt_num("to", Some(0))?, f.raw("before")) {
        (Some(n), None) => MoveTo::Place(n as usize),
        (None, Some(Value::Null)) => MoveTo::Before(None),
        (None, Some(_)) => MoveTo::Before(f.opt_str("before")?),
        _ => {
            return Err(ApiError::invalid(
                "before: the job it goes before (null: last); or to: its place among those of its kind, 0 for the next",
            ));
        }
    };
    let svc = app.svc.clone();
    let job = tokio::task::spawn_blocking(move || svc.move_job(&id, to))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;
    Ok(Json(json!(job)))
}

/// `range {in?, out?}`: only frames [in, out) of the video; without one of them, from its start or to its end.
pub(crate) fn range_of(f: &Fields) -> ApiResult<Option<crate::service::RenderRange>> {
    let Some(v) = f.raw("range").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let r = Fields::at(v, "range")?;
    Ok(Some(crate::service::RenderRange {
        r#in: r.opt_num("in", Some(0))?.unwrap_or(0.0) as i64,
        out: r.opt_num("out", Some(0))?.map_or(i64::MAX, |x| x as i64),
    }))
}

async fn render(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let seq = f.opt_str("sequence")?;
    let named = f.opt_str("preset")?;
    let out_file = f.str("outFile")?;
    // Render options (spec 2026-12-12-render-dialog): the output's short side, and a quality. The timeline's own size is
    // always one to choose, however small or large.
    let size = f.opt_num("size", Some(1))?.map(|s| s as i64);
    if let Some(s) = size
        && !(240..=4320).contains(&s)
    {
        let p = app
            .svc
            .require()?
            .1
            .frame_of(&sequence_or_open(&app, seq.clone())?);
        if s != p.width.min(p.height) {
            return Err(ApiError::invalid(
                "size: the short side, 240 to 4320 (or the timeline's own)",
            ));
        }
    }
    let mut size = size.map(|s| s as u32);
    let quality = match f.opt_str("quality")? {
        None => ovs_render::Quality::default(),
        Some(q) => ovs_render::Quality::parse(&q)
            .ok_or_else(|| ApiError::invalid("quality: standard, high or small"))?,
    };
    let range = range_of(&f)?;
    let name_part = f.opt_bool("namePart")?.unwrap_or(false);
    let (format, alpha) = export_format(&f)?;
    if format == ovs_render::Format::H264
        // Any other trouble with ffmpeg is the job's to tell.
        && let Err(e @ ovs_media::MediaError::NoEncoder) = ovs_media::h264_encoder().await
    {
        return Err(e.into());
    }
    let seq = sequence_or_open(&app, seq)?;
    if named.is_none() && size.is_none() && format != ovs_render::Format::Gif {
        // Nothing said about the picture: the timeline as it is, whatever its shape. (A GIF has a size of its own.)
        let own = app.svc.require()?.1.frame_of(&seq);
        size = Some(own.width.min(own.height).max(1) as u32);
    }
    let preset = named.unwrap_or_else(|| "youtube".into());
    let opts = crate::service::RenderOpts {
        size,
        quality,
        range,
        name_part,
        format,
        alpha,
        subtitles: f.opt_bool("subtitles")?.unwrap_or(false),
    };
    if format == ovs_render::Format::H265 {
        // Said now, not when its turn in the queue comes.
        let (w, h) = app.svc.render_size(&seq, &preset, &opts)?;
        ovs_media::hevc_for(w, h).await?;
    }
    // Only this off the task: the job is made on it, where it is known who asked.
    let (svc, file) = (app.svc.clone(), out_file.clone());
    tokio::task::spawn_blocking(move || svc.ready_folder(&file))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;
    Ok(Json(json!(app.svc.render(&seq, &preset, &out_file, opts)?)))
}

/// `{formats}`: what this PC can export as. All of them, H.265 only where a graphics card can make it.
async fn render_formats() -> Json<Value> {
    let h265 = ovs_media::detect_hevc().await.is_ok();
    let ids = ovs_render::Format::ALL
        .into_iter()
        .filter(|f| h265 || *f != ovs_render::Format::H265)
        .map(|f| f.id());
    Json(json!({ "formats": ids.collect::<Vec<_>>() }))
}

/// `format` (default `h264`) and `alpha` of a render.
fn export_format(f: &Fields) -> ApiResult<(ovs_render::Format, bool)> {
    let format = match f.opt_str("format")? {
        None => ovs_render::Format::default(),
        Some(s) => ovs_render::Format::parse(&s).ok_or_else(|| {
            let ids = ovs_render::Format::ALL.map(|f| f.id());
            ApiError::invalid(format!("format: one of {}", ids.join(", ")))
        })?,
    };
    let alpha = f.opt_bool("alpha")?.unwrap_or(false);
    if alpha && !format.takes_alpha() {
        return Err(ApiError::invalid(
            "alpha: only a prores or gif file can have a transparent background",
        ));
    }
    Ok((format, alpha))
}

static CONN_SEQ: AtomicU64 = AtomicU64::new(1);

async fn events(State(app): State<AppState>, ws: WebSocketUpgrade) -> Response {
    // Before the answer: a client that is connected misses nothing.
    let rx = app.svc.bus().subscribe();
    ws.on_upgrade(move |socket| client(socket, app, rx))
}

/// One WS client: every core event, as JSON text. Incoming text goes to the registered listeners (Task 13: the
/// MCP `hello` that registers a connected agent).
async fn client(socket: WebSocket, app: AppState, mut rx: Receiver<Arc<str>>) {
    let conn = CONN_SEQ.fetch_add(1, Ordering::Relaxed);
    let (mut tx, mut incoming) = socket.split();
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(text) => {
                    if tx.send(Message::Text(text.as_ref().into())).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            },
            msg = incoming.next() => match msg {
                Some(Ok(Message::Text(t))) => {
                    for l in app.ws_listeners.iter() {
                        l.on_text(conn, t.as_str());
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
            () = app.shutdown.cancelled() => {
                let _ = tx.send(Message::Close(None)).await;
                break;
            }
        }
    }
    for l in app.ws_listeners.iter() {
        l.on_close(conn);
    }
}

/// What the generated media on a sequence's timeline was made with, for the licence check before a render.
async fn render_licences(State(app): State<AppState>, uri: Uri) -> J {
    let q = Query::of(&uri);
    let seq = sequence_or_open(&app, q.opt_str("sequence")?)?;
    let (_, state) = app.svc.require()?;
    if !state.sequences.contains_key(&seq) {
        return Err(ApiError::not_found(format!("sequence {seq} not found")));
    }
    Ok(Json(json!(crate::licence_notes::licence_notes(
        &state, &seq
    ))))
}
