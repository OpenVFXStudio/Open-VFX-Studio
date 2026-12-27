//! `/api/models/folder…`: where the downloads are, moving them, a drive that is not there. For the person only: an
//! agent that moved or deleted them would cost days of downloading ([`super::folder_move`]).
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use super::checked;
use super::engine::EngineHold;
use super::folder::{self, Alone, Place};
use super::folder_look::{self, Look, Pc, Refusal, Slow, drives};
use super::folder_move::{self, Left, Move, NotDeleted, Stop};
use super::kept;
use super::storage::{self, Storage};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobError, JobSpec, LANE_INSTALL};
use crate::routes::{Body, Fields};
use crate::server::AppState;

pub const KIND: &str = "move-models";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/models/folder", get(status))
        .route("/api/models/folder/look", post(look))
        .route("/api/models/folder/move", post(start))
        .route("/api/models/folder/use", post(adopt))
        .route("/api/models/folder/again", post(again))
        .route("/api/models/folder/usual", post(usual))
        .route("/api/models/folder/old/delete", post(delete_old))
        .route("/api/models/folder/old/keep", post(keep_old))
        .route("/api/models/folder/copy/delete", post(delete_copy))
        .route("/api/models/storage", get(sizes))
        .route("/api/models/storage/clear", post(clear))
}

type J = ApiResult<Json<Value>>;

/// Jobs that never touch a model. Any other kind, also one added later, counts as using them.
const NO_MODEL: &[&str] = &[
    "render",
    "proxy",
    "thumbs",
    "waveform",
    "vfx-preview",
    "export-otio",
    "install-scene-package",
    "control-pose",
    "control-reference",
    crate::audio_mix::KIND,
    crate::speed_routes::KIND,
    crate::track::PREVIEW_KIND,
    crate::track::STEADY_KIND,
];

fn person_only(f: &Fields) -> ApiResult<()> {
    let actor = f.opt_actor("actor")?;
    // An agent's own request says so in its header even when its body does not.
    if crate::jobs::starter().is_some()
        || actor.is_some_and(|a| a.kind == ovs_project::ActorKind::Agent)
    {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Forbidden",
            "Only the user moves or deletes the folder with the models (Settings › Models).",
        ));
    }
    Ok(())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

impl From<Refusal> for ApiError {
    fn from(r: Refusal) -> ApiError {
        let mut e = ApiError::new(StatusCode::CONFLICT, r.code(), r.to_string());
        if let Refusal::NoRoom { need, free } = r {
            e = e.with_fields(json!({ "need": need, "free": free }));
        } else if let Some(a) = r.about() {
            e = e.with_fields(json!({ "about": a }));
        }
        e
    }
}

/// `{folder, usual, there, moving, left?: {state: old|copy, folder, there, taken, bytes, why?, file?}}` (`taken`: another OVS
/// uses it now). Blocking.
pub fn status_of(home: &Path) -> Value {
    let place = folder::place(home);
    let usual = || home.join("models").to_string_lossy().into_owned();
    let mut v = json!({
        "folder": match &place {
            Place::Usual => json!(usual()),
            Place::Moved(n) => json!(n.folder),
            Place::Lost => Value::Null,
        },
        "usual": place == Place::Usual,
        "there": place.there(),
        "moving": folder::moving(home),
    });
    let left = folder_move::left(home);
    let left_there = left.there(home);
    let taken = !left_there && left.taken(home);
    let left = match left {
        Left::Nothing => None,
        Left::Old(j) => Some(("old", j.from.clone(), j)),
        Left::Copy(j) => Some(("copy", j.to.clone(), j)),
    };
    if let Some((state, at, j)) = left {
        v["left"] = json!({
            "state": state,
            "folder": at.map_or_else(usual, |f| f.to_string_lossy().into_owned()),
            "usual": at_usual(state, &j),
            "there": left_there,
            "taken": taken,
            "bytes": j.bytes(),
            "why": j.why,
            "file": j.file,
        });
    }
    v
}

fn at_usual(state: &str, j: &folder_move::Journal) -> bool {
    if state == "old" {
        j.from.is_none()
    } else {
        j.to.is_none()
    }
}

async fn status(State(app): State<AppState>) -> J {
    let look = move || {
        let v = status_of(&app.home);
        if v["there"] == false {
            checked::seen_away(&app.models);
        }
        v
    };
    Ok(Json(blocking(look).await?))
}

/// `{folder?}` (none: the usual place) → [`Look`], or 409 with why not.
async fn look(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    person_only(&f)?;
    let look = looked(&app, f.opt_str("folder")?).await?;
    Ok(Json(json!(look)))
}

async fn looked(app: &AppState, picked: Option<String>) -> ApiResult<Look> {
    let home = app.home.clone();
    let mut look = blocking(move || {
        folder_look::look(
            &home,
            picked.as_deref().map(Path::new),
            &Pc {
                drives: &drives(),
                app: app_folder(),
                env: &|k| std::env::var_os(k).map(PathBuf::from),
            },
        )
    })
    .await??;
    if look.slow.is_none() && folder_look::on_usb(app.spawner.clone(), &look.folder).await {
        look.slow = Some(Slow::Usb);
        look.detachable = true;
    }
    Ok(look)
}

/// The installed program's folder (the core runs from `resources` in it).
fn app_folder() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    if dir.file_name().is_some_and(|n| n == "resources") {
        return dir.parent().map(Path::to_path_buf);
    }
    Some(dir)
}

fn in_use(what: Option<&Job>) -> ApiError {
    let e = ApiError::new(
        StatusCode::CONFLICT,
        "ModelsInUse",
        match what {
            Some(j) => format!(
                "A job uses the models: {}. Try again when it ends.",
                j.label
            ),
            None => "A model is running. Try again when it ends.".into(),
        },
    );
    match what {
        Some(j) => e.with_fields(json!({ "job": j.id })),
        None => e,
    }
}

/// A live job that uses a model.
pub(super) fn busy(app: &AppState) -> Option<Job> {
    let jobs = app.svc.jobs().list();
    jobs.into_iter()
        .find(|j| j.state.is_live() && !NO_MODEL.contains(&j.kind.as_str()))
}

/// `?again=1` → `{measuring, sizes?: {rows, total, python, at}, free, homeFree?, folder}`; each row of a model or an
/// add-on says what uses it (`usedBy`). The first question starts the measuring, `again` a new one.
async fn sizes(State(app): State<AppState>, uri: axum::http::Uri) -> J {
    let again = crate::routes::Query::of(&uri).get("again")?.is_some();
    let (last, measuring) = Storage::read(&app.models, again);
    let v = blocking(move || {
        let (free, home_free) = storage::free(&app.models);
        let mut v = json!({
            "measuring": measuring,
            "free": free,
            "folder": status_of(&app.home),
        });
        if let Some(f) = home_free {
            v["homeFree"] = json!(f);
        }
        if let Some(s) = last {
            let (models, addons) = storage::used_by(&app.home);
            v["sizes"] = json!(*s);
            for (row, r) in v["sizes"]["rows"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .zip(&s.rows)
            {
                let by = match r.kind {
                    storage::Kind::Model => models.get(&r.id),
                    storage::Kind::Addon => addons.get(&r.id),
                    _ => None,
                };
                if let Some(by) = by {
                    row["usedBy"] = json!(by);
                }
            }
        }
        v
    })
    .await?;
    Ok(Json(v))
}

/// `{id, python?}`: deletes files (or an environment) no installed model uses.
async fn clear(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    person_only(&f)?;
    let id = f.str("id")?;
    let python = f.opt_bool("python")?.unwrap_or(false);
    // A download or a model being made may be writing them, here or in another OVS.
    let (alone, hold) = take(&app).await?;
    blocking(move || {
        let (_alone, _hold) = (alone, hold);
        let place = folder::place(&app.home);
        if !place.there() {
            return Err(folder::Closed::Away(place.folder().map(Path::to_path_buf)).into());
        }
        storage::clear_left(&app.models, &id, python)?;
        storage::sweep(&app.models.paths.hf().join("hub"));
        Ok(Json(json!({ "removed": id })))
    })
    .await?
}

/// Nothing uses the models from here on, in any OVS on this home: no job, no engine, no picking session.
async fn take(app: &AppState) -> ApiResult<(Alone, EngineHold)> {
    if let Some(j) = busy(app) {
        if j.kind == KIND {
            return Err(folder::Closed::Moving.into());
        }
        return Err(in_use(Some(&j)));
    }
    let crash = app.crash.clone();
    if blocking(move || crash.others_now()).await? {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "OtherOvs",
            "Another OVS is running on this PC. Close it first.",
        ));
    }
    let Some(hold) = app.models.engines.try_hold_stopped(|| {}).await else {
        return Err(in_use(None));
    };
    app.vfx.picks.stop(None).await;
    // A process that was just stopped may take a moment to be gone.
    for _ in 0..30 {
        let home = app.home.clone();
        let (got, moving) =
            blocking(move || folder::alone(&home).map(|a| (a, folder::moving(&home))))
                .await?
                .map_err(internal)?;
        if let Some(alone) = got {
            // One that began between the first look and the lock.
            return match busy(app) {
                Some(j) => Err(in_use(Some(&j))),
                None => Ok((alone, hold)),
            };
        }
        if moving {
            return Err(folder::Closed::Moving.into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(in_use(None))
}

/// `{folder?}` → the job that moves them. The folder is looked at again here.
async fn start(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    person_only(&f)?;
    let look = looked(&app, f.opt_str("folder")?).await?;
    if look.holds.is_some() {
        return Err(Refusal::NotEmpty(look.folder).into());
    }
    let (alone, hold) = take(&app).await?;
    let to = (!look.usual).then(|| look.folder.clone());
    let shown = look.folder.to_string_lossy().into_owned();
    let home = app.home.clone();
    let job = app.svc.jobs().add(
        JobSpec::new(
            KIND,
            format!("Move the models to {shown}"),
            false,
            move |ctx| async move {
                let r = tokio::task::spawn_blocking(move || {
                    // Both live as long as the move does, whatever happens to the job.
                    let (alone, _hold) = (alone, hold);
                    let r = Move {
                        home: &home,
                        to: to.as_deref(),
                        cancelled: &|| ctx.is_cancelled(),
                        said: &|done, all| {
                            if all > 0 {
                                ctx.progress(done as f64 / all as f64);
                            }
                        },
                        hook: None,
                    }
                    .run(&alone);
                    if let Ok(m) = &r {
                        for o in &m.others {
                            ctx.log(format!("Left where it is, not OVS's: {}", o.display()));
                        }
                    }
                    r
                })
                .await
                .map_err(JobError::failed)?;
                match r {
                    Ok(m) => Ok(json!({ "files": m.files, "bytes": m.bytes })),
                    Err(Stop::Cancelled) => Err(JobError::Cancelled),
                    Err(s) => Err(JobError::Refused {
                        code: format!("ModelsMove.{}", s.code()),
                        message: format!("{s} Nothing is lost: the models are where they were."),
                        url: None,
                        settings: Some("models".into()),
                    }),
                }
            },
        )
        .about(shown)
        .in_lane(LANE_INSTALL),
    );
    Ok(Json(json!(job)))
}

async fn changed(app: &AppState, f: impl FnOnce(&Path) -> ApiResult<()> + Send + 'static) -> J {
    let home = app.home.clone();
    let v = blocking(move || f(&home).map(|()| status_of(&home))).await??;
    Ok(Json(v))
}

fn internal(e: std::io::Error) -> ApiError {
    ApiError::internal(e.to_string())
}

/// `{folder}`: a folder that already holds OVS's models is used from now on.
async fn adopt(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    person_only(&f)?;
    let look = looked(&app, Some(f.str("folder")?)).await?;
    if look.holds.is_none() {
        return Err(ApiError::invalid("That folder holds no models of OVS."));
    }
    let (alone, hold) = take(&app).await?;
    let models = app.models.clone();
    changed(&app, move |home| {
        let _hold = hold;
        folder_move::adopt(home, &look.folder, &alone).map_err(internal)?;
        kept::bring_back(&models);
        checked::look_again(&models);
        Ok(())
    })
    .await
    .inspect(|_| fetch_list(&app))
}

/// An entry that came with the folder waits for this home's first list, or a model of it for its code: the list is asked
/// for now, not waited for.
fn fetch_list(app: &AppState) {
    let models = app.models.clone();
    tokio::spawn(async move {
        if kept::waits(&models) {
            super::registry::refresh_when_due(&models, false).await;
        }
        super::registry::bring_left_behind(models).await;
    });
}

/// Looks for the folder again, also under another drive letter.
async fn again(State(app): State<AppState>, Body(b): Body) -> J {
    person_only(&Fields::of(&b)?)?;
    let home = app.home.clone();
    let there = blocking(move || {
        if folder::place(&home).there() {
            return None;
        }
        folder_look::elsewhere(&home, &drives())
    })
    .await?;
    if let Some(at) = there {
        let (alone, _hold) = take(&app).await?;
        let models = app.models.clone();
        return changed(&app, move |home| {
            folder_move::adopt(home, &at, &alone).map_err(internal)?;
            kept::bring_back(&models);
            checked::look_again(&models);
            Ok(())
        })
        .await
        .inspect(|_| fetch_list(&app));
    }
    changed(&app, |_| Ok(())).await
}

/// Goes back to the usual place while the folder is not there. Its files stay on the drive.
async fn usual(State(app): State<AppState>, Body(b): Body) -> J {
    person_only(&Fields::of(&b)?)?;
    let (alone, hold) = take(&app).await?;
    let models = app.models.clone();
    changed(&app, move |home| {
        let _hold = hold;
        if folder::place(home).there() {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "FolderIsThere",
                "The folder with the models is there. Move them instead.",
            ));
        }
        folder_move::go_usual(home, &alone).map_err(internal)?;
        kept::bring_back(&models);
        checked::look_again(&models);
        Ok(())
    })
    .await
}

fn not_deleted(e: NotDeleted) -> ApiError {
    let code = match e {
        NotDeleted::Nothing => "NothingToDelete",
        NotDeleted::Away => "ModelsAway",
        NotDeleted::Same => "SameFolder",
    };
    ApiError::new(StatusCode::CONFLICT, code, e.to_string())
}

/// The old folder's copies go → `{files, bytes, kept, away}`.
async fn delete_old(State(app): State<AppState>, Body(b): Body) -> J {
    person_only(&Fields::of(&b)?)?;
    blocking(move || {
        let (held, _) = folder::use_in(&app.home)?;
        let d = folder_move::delete_old(&app.home, &held).map_err(not_deleted)?;
        Ok(Json(json!(d)))
    })
    .await?
}

/// What a stopped move had copied goes → `{files, bytes, kept, away}`.
async fn delete_copy(State(app): State<AppState>, Body(b): Body) -> J {
    person_only(&Fields::of(&b)?)?;
    blocking(move || {
        let (held, _) = folder::use_in(&app.home)?;
        let d = folder_move::delete_copy(&app.home, &held).map_err(not_deleted)?;
        Ok(Json(json!(d)))
    })
    .await?
}

/// What the last move left stays as it is and OVS asks no more.
async fn keep_old(State(app): State<AppState>, Body(b): Body) -> J {
    person_only(&Fields::of(&b)?)?;
    changed(&app, |home| folder_move::keep_left(home).map_err(internal)).await
}
