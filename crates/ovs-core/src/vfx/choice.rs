//! Which model does the job of a VFX tool, or of Smooth, when several can (spec: Open-VFX-Studio-dev
//! specs/2026-12-23-jobs-for-vfx-tools.md):
//! the one the call names, the one the person picked, the one OVS ships, the one installed last.
use serde_json::{Value, json};

use super::pick_model;
use crate::errors::{ApiError, ApiResult};
use crate::models::Models;
use crate::models::between::BETWEEN;
use crate::models::contract;
use crate::models::pictures::{self, CUT_OUT, REMOVE_OBJECT, UPSCALE};
use crate::models::recipe::Recipe;
use crate::settings::{load_settings, save_settings};

/// The jobs a person can pick a model for.
const JOBS: [&str; 4] = [REMOVE_OBJECT, CUT_OUT, UPSCALE, BETWEEN];

/// The runner of the model OVS ships for `job`; it ships none for `upscale-video` and `frames-between`.
fn runner(job: &str) -> Option<&'static str> {
    pictures::other_name(job)
}

/// Whether `r` is run by OVS's own runner for `job`, and so gets the clip itself, not the parts of the contract.
pub(super) fn by_runner(r: &Recipe, job: &str) -> bool {
    r.runner.is_some() && r.runner.as_deref() == runner(job)
}

/// The installed models that do `job`, the one to take first.
fn all(m: &Models, job: &str) -> Vec<Recipe> {
    let when = |r: &Recipe| {
        std::fs::metadata(m.paths.marker(&r.id))
            .and_then(|f| f.modified())
            .ok()
    };
    let shipped = runner(job).and_then(|by| pick_model(m, by).ok());
    let mut found: Vec<Recipe> = (m.recipes().into_iter())
        .filter(|r| {
            let keeps = contract::does(r, job)
                && r.family.is_none()
                && r.runner.is_none()
                && contract::check(r).is_ok();
            (by_runner(r, job) || keeps) && m.installed(&r.id)
        })
        .collect();
    found.sort_by_key(|r| std::cmp::Reverse(when(r)));
    // Who has it keeps it, until they pick another.
    let first = |r: &Recipe| shipped.as_ref().is_some_and(|s| s.id == r.id);
    found.sort_by_key(|r| !first(r));
    let picked = load_settings(&m.paths.home).job_models.remove(job);
    found.sort_by_key(|r| Some(&r.id) != picked.as_ref());
    found
}

/// The model for `job`: `asked`, when the call names one. Without any, 409 `NeedsModel` that names the one OVS ships, if it
/// does.
pub(crate) fn choose(m: &Models, job: &str, asked: Option<&str>) -> ApiResult<Recipe> {
    let mut all = all(m, job);
    if let Some(id) = asked {
        return match all.iter().position(|r| r.id == id) {
            Some(i) => Ok(all.swap_remove(i)),
            None => Err(not_one(&all, job, id)),
        };
    }
    if all.is_empty() {
        return match runner(job) {
            Some(by) => pick_model(m, by),
            None => Err(contract::none_for(m, job)),
        };
    }
    Ok(all.swap_remove(0))
}

fn not_one(all: &[Recipe], job: &str, id: &str) -> ApiError {
    let ids: Vec<&str> = all.iter().map(|r| r.id.as_str()).collect();
    ApiError::invalid(format!(
        "{id} is not an installed model that does {job}; those here: {}",
        if ids.is_empty() {
            "none".into()
        } else {
            ids.join(", ")
        }
    ))
}

/// A model as answers name it.
pub(crate) fn named(r: &Recipe) -> Value {
    json!({ "id": r.id, "name": r.name })
}

/// `{jobs: {job: [{id, name}, …]}}`: the installed ones, the one that would do it now first. Blocking.
pub(super) fn list(m: &Models) -> Value {
    let of = |job| Value::from(all(m, job).iter().map(named).collect::<Vec<_>>());
    let jobs = JOBS.map(|job| (job.to_string(), of(job)));
    json!({ "jobs": serde_json::Map::from_iter(jobs) })
}

/// Keeps the person's pick for `job` (`None` takes it back). Blocking.
pub(super) fn keep(m: &Models, job: &str, model: Option<&str>) -> ApiResult<Value> {
    if !JOBS.contains(&job) {
        return Err(ApiError::invalid(format!(
            "job is one of {}",
            JOBS.join(", ")
        )));
    }
    if let Some(id) = model {
        choose(m, job, Some(id))?;
    }
    let home = &m.paths.home;
    let mut s = load_settings(home);
    match model {
        Some(id) => s.job_models.insert(job.into(), id.into()),
        None => s.job_models.remove(job),
    };
    save_settings(home, &s).map_err(|e| ApiError::internal(format!("settings.json: {e}")))?;
    Ok(list(m))
}
