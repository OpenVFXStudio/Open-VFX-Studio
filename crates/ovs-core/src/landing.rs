//! A job belongs to the project it was asked in. Its folder is fixed when it is queued (`<project>/generated/<job>/`),
//! and what it makes goes into that project only. When another one is open as the job ends, the job is done all the same:
//! what it still had to do there waits in its folder (`landing.json`), and is done when the project is opened again
//! ([`land_waiting`]). Nothing is made a second time for it.
//!
//! Files a model made (`generate`, `pipeline`) become assets; a control map or a reference is added with what it was
//! made from; a pose edit or a remake changes its map; a mask or a cleaned video goes on its clip, and captions on the
//! clips of the file they were heard in (or their words' times on the captions there); a clip is steadied, has its noise
//! removed, or something is pinned to what it shows: each by the very function the job itself ends with.
use std::path::Path;
use std::sync::Arc;

use ovs_media::track::Followed;
use ovs_project::{Actor, Asset, Steady};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::controls::make::MapChange;
use crate::errors::{ApiError, ApiResult};
use crate::jobs::JobError;
use crate::models::generate::{Made, import_files};
use crate::models::recipe_card::RecipeCard;
use crate::noise::Asked;
use crate::service::ProjectService;
use crate::track::follow::Pin;
use crate::track::reframe::Reframed;
use crate::vfx::new_file::New;
use crate::vfx::{After, MadeFor, Vfx};

/// The file a result waits in, inside its job's folder.
const LANDING: &str = "landing.json";

/// What waits, as its file says it.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Landing {
    Edit(Box<Edit>),
    Media(Box<Media>),
}

/// Files a model made, for [`import_files`]. The run they were made in is not kept (it is over by the time the project
/// opens again), nor a look's pin (the project's pins may have moved since).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Media {
    pub files: Vec<String>,
    pub rel: String,
    pub actor: Actor,
    pub meta: Map<String, Value>,
    pub card: RecipeCard,
}

/// An edit a job ends with. It keeps its run: a mask an agent made in a run that is over is offered, not applied; what else
/// it asked for is done outside the run.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Edit {
    pub actor: Actor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub edit: What,
}

#[derive(Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum What {
    /// `crate::controls::make::add_assets`.
    Assets { assets: Vec<Asset>, label: String },
    /// `crate::controls::make::change_map`.
    Map(MapChange),
    /// `crate::vfx::land_mask`.
    Mask {
        made_for: MadeFor,
        asset: Value,
        after: After,
    },
    /// `crate::vfx::new_file`.
    Cleaned(New),
    /// `crate::models::captions::place`.
    Captions {
        inputs: Map<String, Value>,
        segments: Value,
        label: String,
        #[serde(flatten)]
        at: crate::models::captions::CaptionsAt,
    },
    /// `crate::track::steady::land`.
    Steady { made_for: MadeFor, steady: Steady },
    /// `crate::track::follow::put`.
    Follow {
        pin: Pin,
        path: Followed,
        area: [f64; 4],
    },
    /// `crate::track::reframe::put`.
    Reframe(Reframed),
    /// `crate::noise::put`: the cleaned sound is in the project already.
    CleanSound(Asked),
    /// `crate::smooth::put`: the smooth pictures are in the project already.
    Smooth(crate::smooth::Asked),
}

/// Checked as a job starts: the project it was asked in may have been deleted, or be on a drive that is gone, while the
/// job waited in the queue. No model runs then, and its folder is not made again.
pub(crate) fn still_there(project: &Path) -> Result<(), JobError> {
    if project.is_dir() {
        return Ok(());
    }
    Err(JobError::failed(format!(
        "The project this was asked in is not there any more ({}), so nothing was made.",
        project.display()
    )))
}

/// Whether a job's result says that it waits for its project.
pub(crate) fn waits(result: &Value) -> bool {
    result["waitingFor"].is_string()
}

/// How a job ends whose last step was `done`: with its answer; or, when another project is open
/// ([`ProjectService::require_in`], [`ProjectService::apply_in`]), with `what` waiting in the job's folder `out` for
/// `project`: `{waitingFor, waitingForName, files}` (`files` as the project names them). The folder must stay then.
pub(crate) async fn or_wait(
    done: ApiResult<Value>,
    project: &Path,
    out: &Path,
    files: &[String],
    what: impl FnOnce() -> Landing,
) -> Result<Value, JobError> {
    match done {
        Ok(v) => Ok(v),
        Err(e) if changed(&e) => {
            // Never makes the folder of a deleted project again.
            still_there(project)?;
            // On the disk before landing.json names it.
            for f in files {
                let p = crate::import::resolve(project, f);
                crate::import::on_disk(&p).await.map_err(JobError::failed)?;
            }
            let body = serde_json::to_vec_pretty(&what()).map_err(JobError::failed)?;
            ovs_disk::write_whole(&out.join(LANDING), body).map_err(JobError::failed)?;
            Ok(json!({
                "waitingFor": project.to_string_lossy(),
                "waitingForName": crate::recording::project_name(project),
                "files": files,
            }))
        }
        Err(e) => Err(JobError::failed(e.message)),
    }
}

/// The edit could not be made because its project is not the open one.
pub(crate) fn changed(e: &ApiError) -> bool {
    e.code == "ProjectChanged"
}

/// Lands the results waiting in `project` (just opened): each `generated/<job>/landing.json` is done as its job would
/// have, one undoable step each, and removed. A folder is taken first (the file renamed), so a second open at the same
/// time lands nothing twice; one that fails keeps its file for the next open.
pub async fn land_waiting(svc: &Arc<ProjectService>, vfx: &Vfx, project: &Path) {
    let Ok(dirs) = std::fs::read_dir(project.join("generated")) else {
        return;
    };
    for d in dirs.flatten() {
        let out = d.path();
        let taking = out.join("landing.taking");
        // Not flushed: the file was when it was written; only its name changes, here and back.
        if std::fs::rename(out.join(LANDING), &taking).is_err() {
            continue;
        }
        let read = std::fs::read(&taking).map_err(|e| e.to_string());
        let landed = match read
            .and_then(|b| serde_json::from_slice(&b).map_err(|e| format!("cannot be read: {e}")))
        {
            Ok(what) => land(svc, vfx, project, &out, what).await,
            Err(e) => Err(e),
        };
        match landed {
            Ok(()) => {
                let _ = std::fs::remove_file(&taking);
                // Captions leave no folder; one with files stays.
                let _ = std::fs::remove_dir(&out);
            }
            Err(e) => {
                eprintln!("warning: {} did not land: {e}", out.display());
                // Not flushed: as above.
                let _ = std::fs::rename(&taking, out.join(LANDING));
            }
        }
    }
}

/// What an edit was for is not there any more, or was changed: that will not change by itself, so the edit is left out
/// for good.
fn or_gone(r: ApiResult<Value>) -> ApiResult<Value> {
    match r {
        Err(e) if matches!(e.code.as_str(), "NotFound" | "NotThere") => {
            eprintln!("warning: {}", e.message);
            Ok(Value::Null)
        }
        r => r,
    }
}

async fn land(
    svc: &Arc<ProjectService>,
    vfx: &Vfx,
    project: &Path,
    out: &Path,
    what: Landing,
) -> Result<(), String> {
    let e = match what {
        Landing::Media(w) => {
            let made = Made {
                project,
                out,
                rel: &w.rel,
                files: &w.files,
                actor: &w.actor,
                run_id: None,
                meta: &w.meta,
                card: &w.card,
            };
            // Another project opened meanwhile: import_files wrote landing.json again.
            return import_files(svc, made, Vec::new)
                .await
                .map(|_| ())
                .map_err(|e| e.message().unwrap_or("cancelled").to_string());
        }
        Landing::Edit(e) => *e,
    };
    let (actor, run_id) = (&e.actor, e.run_id.as_deref());
    let done = match e.edit {
        What::Assets { assets, label } => {
            let assets: Vec<&Asset> = assets.iter().collect();
            crate::controls::make::add_assets(svc, project, &assets, actor, run_id, &label)
                .map(|()| Value::Null)
        }
        What::Map(change) => {
            match crate::controls::make::change_map(svc, project, &change, actor, run_id) {
                // The map moved on since: that will not change by itself, so the edit is left out for good.
                Err(e) if e.code == crate::controls::make::MAP_CHANGED => {
                    eprintln!("warning: {}", e.message);
                    Ok(Value::Null)
                }
                r => r,
            }
        }
        What::Mask {
            made_for,
            asset,
            after,
        } => crate::vfx::land_mask(vfx, svc, project, &made_for, asset, &after, actor, run_id),
        What::Cleaned(new) => new.put(svc, project, actor, run_id).await,
        What::Captions {
            inputs,
            segments,
            label,
            at,
        } => {
            let heard = crate::models::captions::Heard {
                inputs: &inputs,
                segments: &segments,
                label: &label,
                at: &at,
            };
            let r = crate::models::captions::place(svc, project, heard, actor, run_id, Vec::new());
            if at == Default::default() {
                r
            } else {
                or_gone(r)
            }
        }
        What::Steady { made_for, steady } => {
            let run = svc.open_run(run_id);
            or_gone(crate::track::steady::land(
                svc,
                project,
                &made_for,
                steady,
                actor,
                run.as_deref(),
            ))
        }
        What::Follow { pin, path, area } => {
            let run = svc.open_run(run_id);
            or_gone(crate::track::follow::put(
                svc,
                project,
                &pin,
                &path,
                area,
                actor,
                run.as_deref(),
            ))
        }
        What::Reframe(made) => {
            let run = svc.open_run(run_id);
            or_gone(crate::track::reframe::put(
                svc,
                project,
                &made,
                actor,
                run.as_deref(),
            ))
        }
        What::CleanSound(asked) => {
            let run = svc.open_run(run_id);
            crate::noise::put(svc, project, &asked, actor, run.as_deref())
                .map(|items| json!({ "applied": items }))
        }
        What::Smooth(asked) => {
            let run = svc.open_run(run_id);
            crate::smooth::put(svc, project, &asked, actor, run.as_deref())
                .map(|items| json!({ "applied": items }))
        }
    };
    done.map(|_| ()).map_err(|e| e.message)
}
