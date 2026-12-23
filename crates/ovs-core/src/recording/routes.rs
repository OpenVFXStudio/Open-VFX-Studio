//! HTTP for recording. Requests from the recorder carry its key in `X-OVS-Recorder`.
//!
//! - `POST /api/recorder/register` → `{key}` (409 `RecorderTaken` while another recorder is connected); the recorder
//!   then says `{type: "hello", role: "recorder", key, live}` on its `/api/events` connection (within 10 s); `live`
//!   (`{id, dir}` or null) is the recording it is capturing, and `{type: "recorder_live", live}` says when that changes
//!   (recovery leaves that folder alone: `RecorderHub::may_be_capturing`).
//! - `GET /api/recorder` → `{available}`; `GET /api/recorder/sources` → the recorder's list (`listSources` command,
//!   answered on `POST /api/recorder/reply {requestId, result}`, key); `POST /api/recorder/adopt {recording}` (key).
//! - `POST /api/recordings {sources, note?, timeline?, sequence?, actor}` → `{recording, waitingForUser}`;
//!   `GET /api/recordings/current` → `{recording, recorder}`; `GET /api/recordings/{id}` → the view.
//! - `POST /api/recordings/{id}/answer {allow}` (key: the user's answer in the recording bar), `/started` (key),
//!   `/failed {code, message}` (key), `/resume` (key: only the bar resumes), `/pause`, `/stop` (anyone) → the view; `/saved` (key, Saving: the
//!   files are written) → the Saving view, then Done with the result or Failed (`save.rs`).
//! - A voice while the timeline plays: a start with `voice: {at}` (a frame) and the mic alone. The studio plays from there
//!   once it records and says when it began: `/played {at}` (epoch ms, anyone) → the view.

use std::path::PathBuf;

use axum::extract::{Path as UrlPath, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use ovs_project::Actor;
use serde_json::{Value, json};

use super::manifest::{RECORDINGS_DIR, folder_name, new_folder};
use super::state::{Recording, Source, Sources, Voice};
use super::{Action, RecorderHub, SaveJob};
use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields, type_name};
use crate::server::AppState;
use crate::settings::load_settings;

pub const KEY_HEADER: &str = "x-ovs-recorder";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/recorder", get(recorder))
        .route("/api/recorder/register", post(register))
        .route("/api/recorder/sources", get(sources))
        .route("/api/recorder/reply", post(reply))
        .route("/api/recorder/adopt", post(adopt))
        .route("/api/recordings", post(start))
        .route("/api/recordings/current", get(current))
        .route("/api/recordings/{id}", get(one))
        .route("/api/recordings/{id}/answer", post(answer))
        .route("/api/recordings/{id}/started", post(started))
        .route("/api/recordings/{id}/failed", post(failed))
        .route("/api/recordings/{id}/pause", post(pause))
        .route("/api/recordings/{id}/resume", post(resume))
        .route("/api/recordings/{id}/stop", post(stop))
        .route("/api/recordings/{id}/played", post(played))
        .route("/api/recordings/{id}/saved", post(saved))
}

type J = ApiResult<Json<Value>>;

fn key_of(headers: &HeaderMap) -> Option<&str> {
    headers.get(KEY_HEADER).and_then(|v| v.to_str().ok())
}

fn from_recorder(app: &AppState, headers: &HeaderMap) -> bool {
    app.recording.is_key(key_of(headers))
}

/// Only the recorder (holding its key) reports what happened to a recording.
fn need_key(app: &AppState, headers: &HeaderMap) -> ApiResult<()> {
    if from_recorder(app, headers) {
        Ok(())
    } else {
        Err(ApiError::forbidden("Only the OVS recorder sends this."))
    }
}

async fn recorder(State(app): State<AppState>) -> J {
    Ok(Json(json!({ "available": app.recording.available() })))
}

async fn register(State(app): State<AppState>) -> J {
    Ok(Json(json!({ "key": app.recording.register()? })))
}

async fn sources(State(app): State<AppState>) -> J {
    Ok(Json(app.recording.sources().await?))
}

async fn reply(State(app): State<AppState>, headers: HeaderMap, Body(b): Body) -> J {
    need_key(&app, &headers)?;
    let f = Fields::of(&b)?;
    let request_id = f.str("requestId")?;
    let result = f.raw("result").ok_or_else(|| f.required("result"))?;
    if !result.is_object() {
        return Err(ApiError::invalid(format!(
            "result: Expected object, received {}",
            type_name(result)
        )));
    }
    app.recording.reply(&request_id, result.clone())?;
    Ok(Json(json!({})))
}

async fn current(State(app): State<AppState>) -> J {
    Ok(Json(app.recording.current()))
}

async fn one(State(app): State<AppState>, UrlPath(id): UrlPath<String>) -> J {
    Ok(Json(app.recording.view(&id)?))
}

/// The sources named in a start, resolved through the recorder's list.
struct Picks {
    screen: Option<String>,
    system_sound: bool,
    webcam: Option<String>,
    mic: Option<String>,
}

fn unknown(what: &str, id: &str) -> ApiError {
    ApiError::invalid(format!(
        "sources.{what}: no source '{id}'. Call list_recording_sources for the ids."
    ))
}

fn source_of(v: &Value) -> Option<Source> {
    Some(Source {
        id: v.get("id")?.as_str()?.to_string(),
        name: v
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    })
}

fn entries<'a>(list: &'a Value, groups: &[&str]) -> Vec<&'a Value> {
    groups
        .iter()
        .flat_map(|g| list.get(*g).and_then(Value::as_array).into_iter().flatten())
        .collect()
}

/// A device: absent or `none` = none; `default` = the device with id `default`, else the first; else by id.
fn device(list: &Value, group: &str, what: &str, want: Option<&str>) -> ApiResult<Option<Source>> {
    let all = entries(list, &[group]);
    let found = match want {
        None | Some("none") => return Ok(None),
        Some("default") => all
            .iter()
            .find(|d| d.get("id") == Some(&json!("default")))
            .or(all.first()),
        Some(id) => all.iter().find(|d| d.get("id") == Some(&json!(id))),
    };
    found
        .and_then(|d| source_of(d))
        .map(Some)
        .ok_or_else(|| unknown(what, want.unwrap_or_default()))
}

fn resolve(list: &Value, p: &Picks) -> ApiResult<Sources> {
    let screen = match p.screen.as_deref() {
        Some("none") => None,
        None | Some("primary") => Some(
            entries(list, &["screens"])
                .first()
                .and_then(|s| source_of(s))
                .ok_or_else(|| unknown("screen", "primary"))?,
        ),
        Some(id) => Some(
            entries(list, &["screens", "windows"])
                .into_iter()
                .find(|s| s.get("id") == Some(&json!(id)))
                .and_then(source_of)
                .ok_or_else(|| unknown("screen", id))?,
        ),
    };
    let sources = Sources {
        screen,
        system_sound: p.system_sound,
        webcam: device(list, "cameras", "webcam", p.webcam.as_deref())?,
        mic: device(list, "mics", "mic", p.mic.as_deref())?,
    };
    if sources.screen.is_none()
        && !sources.system_sound
        && sources.webcam.is_none()
        && sources.mic.is_none()
    {
        return Err(ApiError::invalid(
            "sources: Record at least one of screen, systemSound, webcam, mic",
        ));
    }
    Ok(sources)
}

/// `POST /api/recordings`. With the recorder's key (the user's own Record), or when the user lets agents record
/// without asking, it counts down at once; otherwise it asks the user first.
async fn start(State(app): State<AppState>, headers: HeaderMap, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let actor = f.actor("actor")?;
    let note = f
        .opt_str_len("note", 0, Some(1000))?
        .filter(|n| !n.trim().is_empty());
    let timeline = f.opt_bool("timeline")?.unwrap_or(true);
    let sequence = f.opt_str("sequence")?;
    let empty = json!({});
    let s = Fields::at(f.raw("sources").unwrap_or(&empty), "sources")?;
    let picks = Picks {
        screen: s.opt_str("screen")?,
        system_sound: s.opt_bool("systemSound")?.unwrap_or(false),
        webcam: s.opt_str("webcam")?,
        mic: s.opt_str("mic")?,
    };
    let voice = match f.raw("voice") {
        None | Some(Value::Null) => None,
        Some(v) => Some(voice_of(v, &picks, timeline)?),
    };
    let (project, state) = app.svc.require()?;
    let sequence = sequence.unwrap_or_else(|| state.project.main_sequence.clone());
    if !state.sequences.contains_key(&sequence) {
        return Err(ApiError::invalid(format!(
            "sequence: no sequence '{sequence}' in this project"
        )));
    }
    app.svc.check_stopped(&actor)?;
    if app.recording.active().is_some() {
        return Err(super::busy());
    }
    let list = app.recording.sources().await?;
    let sources = resolve(&list, &picks)?;
    let utc_offset_min = list
        .get("utcOffsetMin")
        .and_then(Value::as_i64)
        .filter(|m| m.abs() <= 18 * 60)
        .unwrap_or(0) as i32;
    let home = app.home.clone();
    let without_asking = blocking(move || load_settings(&home).record_without_asking).await?;
    let asks = !(from_recorder(&app, &headers) || without_asking);
    let now = app.recording.now();
    let name = folder_name(now, utc_offset_min);
    let p = project.clone();
    let dir = blocking(move || new_folder(&p, &name))
        .await?
        .map_err(|e| ApiError::internal(format!("could not make the recording folder: {e}")))?;
    let rec = Recording::new(
        crate::jobs::random_uuid(),
        actor,
        sources,
        note,
        timeline,
        sequence,
        dir.clone(),
        utc_offset_min,
        now,
        asks,
    )
    .with_voice(voice);
    let svc = app.svc.clone();
    let open = project.clone();
    match app.recording.begin(rec, project.clone(), move || {
        svc.dir().as_ref() == Some(&open)
    }) {
        Ok(view) => Ok(Json(json!({ "recording": view, "waitingForUser": asks }))),
        Err(e) => {
            // Another start won the race, or another project opened: this empty folder goes.
            let _ = std::fs::remove_dir(project.join(&dir));
            Err(e)
        }
    }
}

/// `voice` of a start: the frame it plays from. The mic alone, and always on the timeline.
fn voice_of(v: &Value, picks: &Picks, timeline: bool) -> ApiResult<Voice> {
    let f = Fields::at(v, "voice")?;
    let at = f
        .raw("at")
        .and_then(Value::as_i64)
        .filter(|at| *at >= 0)
        .ok_or_else(|| {
            ApiError::invalid("voice.at: Expected a frame of the timeline (0 or more)")
        })?;
    let none = |s: &Option<String>| matches!(s.as_deref(), None | Some("none"));
    if picks.screen.as_deref() != Some("none")
        || picks.system_sound
        || !none(&picks.webcam)
        || none(&picks.mic)
    {
        return Err(ApiError::invalid(
            "voice: a voice recorded while the timeline plays is the mic alone (screen \"none\", a mic, nothing else)",
        ));
    }
    if !timeline {
        return Err(ApiError::invalid(
            "voice: a voice recorded while the timeline plays goes on the timeline",
        ));
    }
    Ok(Voice {
        at,
        played_at: None,
    })
}

/// The studio began to play for a voice.
async fn played(State(app): State<AppState>, UrlPath(id): UrlPath<String>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let at = f
        .raw("at")
        .and_then(Value::as_f64)
        .filter(|at| at.is_finite() && *at > 0.0)
        .ok_or_else(|| f.required("at"))?;
    Ok(Json(app.recording.act(&id, Action::Played(at))?))
}

async fn answer(
    State(app): State<AppState>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
    Body(b): Body,
) -> J {
    if !from_recorder(&app, &headers) {
        return Err(ApiError::forbidden(
            "Only the user answers, in the recording bar.",
        ));
    }
    let f = Fields::of(&b)?;
    let allow = f.opt_bool("allow")?.ok_or_else(|| f.required("allow"))?;
    Ok(Json(app.recording.act(&id, Action::Answer(allow))?))
}

async fn started(
    State(app): State<AppState>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> J {
    need_key(&app, &headers)?;
    Ok(Json(app.recording.act(&id, Action::Started)?))
}

async fn failed(
    State(app): State<AppState>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
    Body(b): Body,
) -> J {
    need_key(&app, &headers)?;
    let f = Fields::of(&b)?;
    let code = f.str("code")?;
    let message = f.any_str("message")?;
    Ok(Json(
        app.recording.act(&id, Action::Fail { code, message })?,
    ))
}

async fn pause(State(app): State<AppState>, UrlPath(id): UrlPath<String>) -> J {
    Ok(Json(app.recording.act(&id, Action::Pause)?))
}

/// Only the recording bar resumes (the recorder's key): the user resumes what they or an agent paused; the studio and
/// agents have no resume. Pause and stop stay open to anyone (pausing or stopping is always safe).
async fn resume(
    State(app): State<AppState>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> J {
    need_key(&app, &headers)?;
    Ok(Json(app.recording.act(&id, Action::Resume)?))
}

async fn stop(State(app): State<AppState>, UrlPath(id): UrlPath<String>) -> J {
    Ok(Json(app.recording.act(&id, Action::Stop)?))
}

/// `media/recordings/<one folder>`, nothing else.
pub fn recording_dir(dir: &str) -> bool {
    dir.strip_prefix(RECORDINGS_DIR)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|leaf| {
            !leaf.is_empty()
                && leaf != "."
                && leaf != ".."
                && !leaf.contains(['/', '\\', ':', '\0'])
        })
}

/// A recording view from the recorder, as a running recording of this core.
fn adopted(hub: &RecorderHub, v: &Value) -> ApiResult<Recording> {
    let f = Fields::at(v, "recording")?;
    let id = f.str("id")?;
    let paused = match f.str("phase")?.as_str() {
        "recording" => false,
        "paused" => true,
        other => {
            return Err(ApiError::invalid(format!(
                "recording.phase: Expected 'recording' | 'paused', received '{other}'"
            )));
        }
    };
    let by: Actor = f.actor("by")?;
    let sources: Sources = serde_json::from_value(f.raw("sources").cloned().unwrap_or_default())
        .map_err(|e| ApiError::invalid(format!("recording.sources: {e}")))?;
    let dir = f.str("dir")?;
    if !recording_dir(&dir) {
        return Err(ApiError::invalid(format!(
            "recording.dir: Expected a folder in {RECORDINGS_DIR}/, received '{dir}'"
        )));
    }
    let int = |key: &str| -> ApiResult<Option<i64>> {
        match f.raw(key) {
            None | Some(Value::Null) => Ok(None),
            Some(x) => x.as_i64().map(Some).ok_or_else(|| {
                ApiError::invalid(format!("{}: Expected integer, received {x}", f.path(key)))
            }),
        }
    };
    let now = hub.now();
    let started_at = int("startedAt")?.ok_or_else(|| f.required("startedAt"))?;
    let at = int("at")?.unwrap_or(now);
    let mut elapsed = int("elapsedMs")?.unwrap_or(0).max(0);
    // Time went on in the recorder since that view was made.
    if !paused {
        elapsed += (now - at).max(0);
    }
    let utc_offset_min = int("utcOffsetMin")?.unwrap_or(0).clamp(-18 * 60, 18 * 60) as i32;
    let rec = Recording::new(
        id,
        by,
        sources,
        // A view says `note: null` when there is none.
        match f.raw("note") {
            Some(Value::Null) => None,
            _ => f.opt_str_len("note", 0, None)?,
        },
        f.opt_bool("timeline")?.unwrap_or(true),
        f.str("sequence")?,
        dir,
        utc_offset_min,
        int("askedAt")?.unwrap_or(started_at),
        false,
    )
    .with_voice(
        f.raw("voice")
            .and_then(|v| serde_json::from_value(v.clone()).ok()),
    );
    Ok(rec.adopted(started_at, paused, elapsed, now))
}

async fn adopt(State(app): State<AppState>, headers: HeaderMap, Body(b): Body) -> J {
    need_key(&app, &headers)?;
    let f = Fields::of(&b)?;
    let v = f.raw("recording").ok_or_else(|| f.required("recording"))?;
    let rec = adopted(&app.recording, v)?;
    let named = v.get("project").and_then(Value::as_str).map(PathBuf::from);
    let project = match named {
        Some(p) => own_project(p, rec.dir.clone(), rec.id.clone()).await?,
        None => None,
    };
    // The open project, spelled as it was opened, when the view names the same folder another way (Windows case).
    let open = app.svc.dir();
    let project = match (project, &open) {
        (Some(p), Some(o)) if super::same_folder(&p, o) => Some(o.clone()),
        (p, _) => p,
    };
    Ok(Json(app.recording.adopt(rec, project.or(open))?))
}

/// The project a recorder's view names for a recording, when that folder really holds it (an absolute local folder,
/// not a UNC or `\\?\` one, with a `project.json` and a `<dir>/recording.json` that names `id`): a restarted core then
/// keeps it in its own project, whatever the shell reopened. Anything else: `None` (the open project, as before).
async fn own_project(project: PathBuf, dir: String, id: String) -> ApiResult<Option<PathBuf>> {
    blocking(move || {
        let s = project.to_string_lossy();
        if !project.is_absolute() || s.starts_with("\\\\") || s.starts_with("//") {
            return None;
        }
        if !project.join("project.json").is_file() {
            return None;
        }
        let m = super::manifest::read(&project.join(&dir)).ok()?;
        (m.id == id).then_some(project)
    })
    .await
}

/// `POST /api/recordings/{id}/saved` (key; Saving): the recorder's files are written and the manifest says
/// `stopped`. Answers at once with the Saving view; the remux and import run in the background and end in Done
/// (with the result) or Failed. When the recording's project is not the open one (it was closed while recording),
/// it is Done at once with `{waitingFor: <project>}` and saved into that project when it opens.
async fn saved(State(app): State<AppState>, headers: HeaderMap, UrlPath(id): UrlPath<String>) -> J {
    need_key(&app, &headers)?;
    let job = app.recording.save_job(&id, app.svc.dir())?;
    let Some(project) = job.project.clone() else {
        return Ok(Json(app.recording.act(
            &id,
            Action::Fail {
                code: "NoProject".into(),
                message: "No project is open to save the recording into.".into(),
            },
        )?));
    };
    // Its project was closed (or another opened) while it recorded: the files stay in its own project's folder and
    // go into that project when it opens next (`save::place_waiting`).
    let project = match app.svc.dir() {
        // Spelled as the project was opened (imports go by path).
        Some(open) if super::same_folder(&open, &project) => open,
        _ => {
            let view = app.recording.wait_for_project(&id, job)?;
            // That project may have opened just now, before it was waiting.
            super::save::place_waiting(&app);
            return Ok(Json(view));
        }
    };
    let view = app.recording.view(&id)?;
    let app2 = app.clone();
    tokio::spawn(async move {
        let SaveJob {
            dir,
            by,
            timeline,
            sequence,
            claim,
            ..
        } = job;
        let w = super::Waiting {
            id: id.clone(),
            project,
            dir,
            by,
            timeline,
            sequence,
        };
        let (app3, w3) = (app2.clone(), w.clone());
        // In its own task: a panic there fails the recording instead of leaving it saving.
        let work = tokio::spawn(async move {
            super::save::finish_claimed(
                &app3,
                &w3.project,
                &w3.dir,
                &w3.by,
                w3.timeline,
                &w3.sequence,
            )
            .await
        });
        let out = work
            .await
            .unwrap_or_else(|e| Err(ApiError::internal(format!("saving failed: {e}"))));
        match out {
            // Its project stopped being the open one while it was saved: it waits for that project, as one stopped
            // while it was closed (nothing went into the other).
            Err(e) if e.code == "ProjectChanged" => {
                let _ = app2.recording.wait(&id, w, claim);
                super::save::place_waiting(&app2);
            }
            out => {
                app2.recording.saved(&id, out);
                drop(claim);
            }
        }
    });
    Ok(Json(view))
}

/// Blocking work (settings file, folders) off the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_dir_is_one_folder_in_media_recordings() {
        assert!(recording_dir("media/recordings/2026-12-09_10-00-00"));
        assert!(recording_dir("media/recordings/녹화 2"));
        for bad in [
            "media/recordings",
            "media/recordings/",
            "media/recordings/..",
            "media/recordings/a/b",
            "media/recordings/a\\b",
            "media/recordingsx/a",
            "C:/x",
            "media/recordings/C:x",
        ] {
            assert!(!recording_dir(bad), "{bad}");
        }
    }

    #[test]
    fn sources_resolve_through_the_recorders_list() {
        let list = json!({
            "screens": [{ "id": "s1", "name": "Screen 1" }],
            "windows": [{ "id": "w1", "name": "Notepad" }],
            "cameras": [{ "id": "c1", "name": "Cam" }],
            "mics": [{ "id": "m1", "name": "USB" }, { "id": "default", "name": "Default" }]
        });
        let picks = |screen: Option<&str>, webcam: Option<&str>, mic: Option<&str>| Picks {
            screen: screen.map(str::to_string),
            system_sound: false,
            webcam: webcam.map(str::to_string),
            mic: mic.map(str::to_string),
        };
        let s = resolve(&list, &picks(None, Some("default"), Some("default"))).unwrap();
        assert_eq!(s.screen.unwrap().id, "s1");
        assert_eq!(s.webcam.unwrap().id, "c1");
        assert_eq!(s.mic.unwrap().id, "default");
        let s = resolve(&list, &picks(Some("w1"), None, Some("m1"))).unwrap();
        assert_eq!(s.screen.unwrap().name, "Notepad");
        assert!(s.webcam.is_none());
        assert!(resolve(&list, &picks(Some("none"), None, None)).is_err());
        let e = resolve(&list, &picks(Some("c1"), None, None)).unwrap_err();
        assert!(e.message.contains("list_recording_sources"));
        let no_cams = json!({ "screens": [], "cameras": [] });
        assert!(resolve(&no_cams, &picks(Some("none"), Some("default"), None)).is_err());
        assert!(resolve(&no_cams, &picks(None, None, Some("m1"))).is_err());
    }
}
