//! Running a technique (stage 3c, Decisions 6 and 7). [`prepare`] turns `POST /api/techniques/{id}/run {inputs,
//! withoutMissing?}` into a pipeline run ([`crate::pipelines::run::prepare`]): the version this project pinned
//! (`techniquePins`; else the newest, which the run pins with its assets), its code from the technique's folder, its
//! models and add-ons (each installed: else 409 `TechniqueNeedsModels {missing}`, add-ons left out with
//! `withoutMissing`), the inputs checked against its form (defaults filled; 400 `MissingInput {input}`), the pinned
//! variants forced per model when installed (else the best, the answer and the card's step say `notExact`), and
//! `approximate: "familyChanged"` when a model's code is not the pin's. A pin naming a version no longer kept runs the
//! newest with a note; a pinned technique that was deleted is 409 `TechniqueDeleted`.
//!
//! [`update`] moves a project's pin to the newest version and each model's version now (one undoable op); the next
//! run records the variants it loaded. [`pin_state`] is what `GET /api/techniques` says of the open project's pin.
use std::collections::BTreeMap;
use std::path::Path;

use axum::http::StatusCode;
use ovs_project::{Actor, State as ProjectState, TechniquePin};
use serde_json::{Map, Value, json};

use super::{Technique, store};
use crate::errors::{ApiError, ApiResult};
use crate::looks::store::valid_id;
use crate::models::Models;
use crate::models::generate::model_version;
use crate::models::recipe::check_form;
use crate::models::recipe_card::{Approximate, CardTechnique};
use crate::pipelines::run::{self, Request, TechniquePinWrite};
use crate::service::ProjectService;

/// The note a run carries when the pin names a version that is no longer kept (the newest ran).
pub const PINNED_VERSION_GONE: &str = "pinnedVersionGone";
/// The note a Make again carries when the card's technique version is no longer kept (the card's own code ran).
pub const VERSION_GONE: &str = "versionGone";

/// A run of a technique.
#[derive(Debug, Clone)]
pub struct Ask {
    pub technique: String,
    pub inputs: Map<String, Value>,
    pub without_missing: bool,
    pub actor: Actor,
    pub run_id: Option<String>,
}

fn not_found(id: &str) -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "TechniqueNotFound",
        format!("there is no technique {id}."),
    )
    .with_fields(json!({ "technique": id, "whyCode": "techniqueNotFound" }))
}

/// 409 `TechniqueDeleted`: this project used technique `id`, which was deleted since (named by its last name).
fn deleted(home: &Path, id: &str) -> ApiError {
    let name = store::retired_name(home, id).unwrap_or_else(|| id.to_string());
    ApiError::new(
        StatusCode::CONFLICT,
        "TechniqueDeleted",
        format!(
            "the technique {name} this project used was deleted: Make again keeps working from its results' cards, \
             or save a new technique."
        ),
    )
    .with_fields(json!({ "technique": id, "name": name, "whyCode": "techniqueDeleted" }))
}

/// The techniques the open project pinned that are no longer kept (none of `listed`), as `GET /api/techniques` shows
/// them: `{id, name?, deleted: true, pin, updateAvailable: false, familyChanged: false}` (`name` its last name, when
/// kept).
pub fn deleted_pins(home: &Path, svc: &ProjectService, listed: &[String]) -> Vec<Value> {
    let Ok((_, state)) = svc.require() else {
        return vec![];
    };
    state
        .project
        .technique_pins
        .iter()
        .filter(|(id, _)| !listed.contains(id))
        .map(|(id, p)| {
            let mut v = json!({ "id": id, "deleted": true, "pin": p, "updateAvailable": false, "familyChanged": false });
            if let Some(name) = store::retired_name(home, id) {
                v["name"] = json!(name);
            }
            v
        })
        .collect()
}

/// What of `models` and `addons` is not installed here: `[{id, kind: "model" | "addon", name, verified}]`;
/// `verified` says OVS can install it from its own list (a model's recipe that is not one made from Hugging Face or by
/// an agent; an add-on on the verified list).
pub fn missing(m: &Models, models: &[String], addons: &[String]) -> Vec<Value> {
    let mut out = Vec::new();
    for id in models.iter().filter(|id| !m.installed(id)) {
        let r = m.recipe(id);
        out.push(json!({
            "id": id, "kind": "model",
            "name": r.as_ref().map_or(id.as_str(), |r| r.name.as_str()),
            "verified": r.as_ref().is_some_and(|r| !matches!(r.source.as_deref(), Some("huggingface" | "agent"))),
        }));
    }
    let gone: Vec<&String> = addons.iter().filter(|id| m.addon(id).is_none()).collect();
    if !gone.is_empty() {
        let verified = m.verified_addons();
        for id in gone {
            let v = verified.iter().find(|a| &a.id == id);
            out.push(json!({
                "id": id, "kind": "addon", "name": v.map_or(id.as_str(), |a| a.name.as_str()),
                "verified": v.is_some(),
            }));
        }
    }
    out
}

/// The technique version a project with `pin` runs: the pinned one, else the newest; with [`PINNED_VERSION_GONE`]
/// when the pin names a version that is no longer kept.
fn pinned_technique(
    home: &Path,
    newest: Technique,
    pin: Option<&TechniquePin>,
) -> (Technique, Option<&'static str>) {
    let Some(p) = pin else {
        return (newest, None);
    };
    if i64::from(newest.version) == p.version {
        return (newest, None);
    }
    match u32::try_from(p.version)
        .ok()
        .and_then(|v| store::get_version(home, &newest.id, v))
    {
        Some(t) => (t, None),
        None => (newest, Some(PINNED_VERSION_GONE)),
    }
}

/// Whether a model's code changed since the project pinned the technique: the pin names a model's version and that
/// model's version now is known and another. One rule for a run and the list.
fn family_changed(m: &Models, pin: &TechniquePin) -> bool {
    pin.models.iter().any(|(id, p)| {
        p.family_version.as_deref().is_some_and(|was| {
            m.recipe(id)
                .and_then(|r| model_version(m, &r))
                .is_some_and(|now| now != was)
        })
    })
}

/// 400 `MissingInput`: a required input of the form was not given.
fn missing_input(t: &Technique, input: &str) -> ApiError {
    let label = t
        .inputs
        .iter()
        .find(|i| i.id == input)
        .map_or(input, |i| i.label.as_str());
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "MissingInput",
        format!("{} needs {label} ({input}).", t.name),
    )
    .with_fields(json!({ "technique": t.id, "input": input, "whyCode": "missingInput" }))
}

/// `given` checked against `t`'s form: unknown inputs refused (`seed` is every run's), required ones present (400
/// `MissingInput`), types and ranges right, defaults filled in. An `asset` input takes an asset id of this project
/// (or `{"asset": id}`) of a kind it accepts (400 `UnknownAsset` for anything else), passed on as `{"asset": id}` so
/// the run gets its path and the card keeps its id.
pub fn check_inputs(
    t: &Technique,
    given: &Map<String, Value>,
    state: &ProjectState,
) -> ApiResult<Map<String, Value>> {
    if let Some(k) = given
        .keys()
        .find(|k| *k != "seed" && !t.inputs.iter().any(|i| &i.id == *k))
    {
        let known: Vec<&str> = t.inputs.iter().map(|i| i.id.as_str()).collect();
        return Err(ApiError::invalid(format!(
            "inputs.{k}: {} has no input {k}; its inputs are {}",
            t.name,
            if known.is_empty() {
                "none".to_string()
            } else {
                known.join(", ")
            }
        )));
    }
    let mut out = Map::new();
    let mut plain = Map::new();
    for i in &t.inputs {
        let v = given.get(&i.id).filter(|v| !v.is_null());
        let blank = v.is_some_and(|v| v.as_str().is_some_and(|s| s.trim().is_empty()));
        if i.required && ((v.is_none() && i.default.is_none()) || blank) {
            return Err(missing_input(t, &i.id));
        }
        if i.kind != "asset" {
            if let Some(v) = v {
                plain.insert(i.id.clone(), v.clone());
            }
            continue;
        }
        let Some(v) = v else { continue };
        let id = match v {
            Value::String(s) => s.as_str(),
            Value::Object(o) if o.len() == 1 && o.get("asset").is_some_and(Value::is_string) => {
                o["asset"].as_str().unwrap_or_default()
            }
            _ => {
                return Err(ApiError::invalid(format!(
                    "inputs.{}: an asset id of this project, as list_assets gives it",
                    i.id
                )));
            }
        };
        let a = state.project.assets.get(id).ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "UnknownAsset",
                format!(
                    "{id} is not an asset of this project: name an asset by its id, as list_assets gives it."
                ),
            )
            .with_fields(json!({ "asset": id, "input": i.id }))
        })?;
        let kind = serde_json::to_value(a.kind)
            .ok()
            .and_then(|k| k.as_str().map(str::to_string))
            .unwrap_or_default();
        if !i.accepts.is_empty() && !i.accepts.contains(&kind) {
            return Err(ApiError::invalid(format!(
                "inputs.{}: {} takes {}, and {id} is {kind}",
                i.id,
                i.label,
                i.accepts.join(" or ")
            )));
        }
        out.insert(i.id.clone(), json!({ "asset": id }));
    }
    let form: Vec<_> = t
        .inputs
        .iter()
        .filter(|i| i.kind != "asset")
        .cloned()
        .collect();
    let checked = check_form(&t.name, &form, &plain)
        .map_err(|e| ApiError::invalid(format!("inputs: {e}")))?;
    let mut ordered = Map::new();
    for i in &t.inputs {
        if let Some(v) = out.remove(&i.id).or_else(|| checked.get(&i.id).cloned()) {
            ordered.insert(i.id.clone(), v);
        }
    }
    if let Some(s) = given.get("seed").filter(|v| !v.is_null()) {
        ordered.insert("seed".into(), s.clone());
    }
    Ok(ordered)
}

/// Checks `ask` and prepares the technique's pipeline run. Returns the request and what the answer says of the
/// technique: `{id, version, pins, note?, without?, notExact?, familyChanged?}`.
pub fn prepare(m: &Models, svc: &ProjectService, ask: Ask) -> ApiResult<(Request, Value)> {
    let home = &m.paths.home;
    let id = ask.technique.clone();
    if !valid_id(&id) {
        return Err(not_found(&id));
    }
    let (_, state) = svc.require()?;
    let pin = state.project.technique_pins.get(&id).cloned();
    let newest = match (store::get(home, &id), &pin) {
        (Some(t), _) => t,
        (None, Some(_)) => return Err(deleted(home, &id)),
        (None, None) => return Err(not_found(&id)),
    };
    let (t, note) = pinned_technique(home, newest, pin.as_ref());
    let code = store::code(home, &t).ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "TechniqueCodeMissing",
            format!(
                "the code of {} (version {}) is missing from its folder.",
                t.name, t.version
            ),
        )
        .with_fields(json!({
            "technique": id, "version": t.version, "whyCode": "techniqueCodeMissing",
        }))
    })?;
    let gone = missing(m, &t.models, &t.addons);
    let models_gone = gone.iter().any(|g| g["kind"] == "model");
    if models_gone || (!gone.is_empty() && !ask.without_missing) {
        let names: Vec<&str> = gone.iter().filter_map(|g| g["name"].as_str()).collect();
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "TechniqueNeedsModels",
            format!(
                "{} needs {}, not installed here: install them first (install_model, install_addon){}.",
                t.name,
                names.join(", "),
                if models_gone {
                    ""
                } else {
                    ", or run it without the add-ons (withoutMissing)"
                }
            ),
        )
        .with_fields(json!({ "technique": id, "missing": gone, "whyCode": "techniqueNeedsModels" })));
    }
    let without: Vec<String> = gone
        .iter()
        .filter_map(|g| g["id"].as_str().map(str::to_string))
        .collect();
    let inputs = check_inputs(&t, &ask.inputs, &state)?;
    let mut req = run::prepare(
        m,
        svc,
        run::Ask {
            code,
            name: Some(t.name.clone()),
            models: t.models.clone(),
            addons: t
                .addons
                .iter()
                .filter(|a| !without.contains(a))
                .cloned()
                .collect(),
            inputs,
            actor: ask.actor.clone(),
            run_id: ask.run_id.clone(),
        },
    )?;
    req.card.technique = Some(CardTechnique {
        id: id.clone(),
        version: t.version,
        note: note.map(str::to_string),
        without: (!without.is_empty()).then(|| without.clone()),
    });
    let mut info = json!({ "id": id, "version": t.version, "pins": pin.is_none() });
    match &pin {
        None => {
            req.pin = Some(TechniquePinWrite {
                id: id.clone(),
                version: i64::from(t.version),
                expect: None,
            });
        }
        Some(p) => {
            if family_changed(m, p) {
                req.card.approximate = Some(Approximate::FamilyChanged);
                info["familyChanged"] = json!(true);
            }
            let mut force: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
            let mut not_exact: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
            let mut record = false;
            for r in &req.models {
                let Some(family) = r.family.as_deref().and_then(|f| m.family(f)) else {
                    continue;
                };
                let Some(mp) = p.models.get(&r.id) else {
                    continue;
                };
                // A pin an Update left without variants: this run records the ones it loads.
                let Some(vs) = &mp.variants else {
                    record = true;
                    continue;
                };
                let installed = m.installed_variants(&r.id);
                for (part, v) in vs {
                    if !family.parts.contains_key(part) {
                        continue;
                    }
                    let into = if installed.get(part).is_some_and(|ids| ids.contains(v)) {
                        &mut force
                    } else {
                        &mut not_exact
                    };
                    into.entry(r.id.clone())
                        .or_default()
                        .insert(part.clone(), v.clone());
                }
            }
            if record {
                req.pin = Some(TechniquePinWrite {
                    id: id.clone(),
                    version: p.version,
                    expect: Some(p.clone()),
                });
            }
            if !not_exact.is_empty() {
                info["notExact"] = json!(not_exact);
            }
            req.force = force;
            req.not_exact = not_exact;
        }
    }
    if let Some(n) = note {
        info["note"] = json!(n);
    }
    if !without.is_empty() {
        info["without"] = json!(without);
    }
    Ok((req, info))
}

/// What `GET /api/techniques` says of technique `t` (its newest version) in the open project: `pin` (null when it has
/// none), `updateAvailable` (the pin is not the newest version) and `familyChanged` (a model's code is not the pin's);
/// and the pinned version's record when it is an older one still kept.
pub fn pin_state(m: &Models, svc: &ProjectService, t: &Technique) -> (Value, Option<Technique>) {
    let pin = svc
        .require()
        .ok()
        .and_then(|(_, s)| s.project.technique_pins.get(&t.id).cloned());
    let Some(p) = pin else {
        return (
            json!({ "pin": null, "updateAvailable": false, "familyChanged": false }),
            None,
        );
    };
    let pinned = u32::try_from(p.version)
        .ok()
        .filter(|n| *n != t.version)
        .and_then(|n| store::get_version(&m.paths.home, &t.id, n));
    (
        json!({
            "pin": p,
            "updateAvailable": p.version != i64::from(t.version),
            "familyChanged": family_changed(m, &p),
        }),
        pinned,
    )
}

/// Moves the open project's pin of technique `id` to its newest version and each of its models' version now, in one
/// undoable op; the variants are left for the next run to record. 404 `TechniqueNotFound`; 409 `TechniqueNotPinned`
/// when the project has not used it, `TechniqueDeleted` when it was deleted. Nothing changes when the pin is already
/// the newest version with the models' code now. Existing assets keep their cards.
pub fn update(m: &Models, svc: &ProjectService, id: &str, actor: &Actor) -> ApiResult<Technique> {
    if !valid_id(id) {
        return Err(not_found(id));
    }
    let (_, state) = svc.require()?;
    let t = match store::get(&m.paths.home, id) {
        Some(t) => t,
        None if state.project.technique_pins.contains_key(id) => {
            return Err(deleted(&m.paths.home, id));
        }
        None => return Err(not_found(id)),
    };
    let Some(old) = state.project.technique_pins.get(id).cloned() else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "TechniqueNotPinned",
            format!(
                "this project has not used the technique {} yet: its first run uses the newest version.",
                t.name
            ),
        )
        .with_fields(json!({ "technique": id, "whyCode": "techniqueNotPinned" })));
    };
    let now: Vec<(String, Option<String>)> = t
        .models
        .iter()
        .map(|mid| {
            let v = m
                .recipe(mid)
                .and_then(|r| model_version(m, &r))
                .or_else(|| old.models.get(mid).and_then(|p| p.family_version.clone()));
            (mid.clone(), v)
        })
        .collect();
    let moved = old.version != i64::from(t.version)
        || now
            .iter()
            .any(|(mid, v)| old.models.get(mid).is_some_and(|p| p.family_version != *v));
    if moved {
        let models: Map<String, Value> = now
            .into_iter()
            .map(|(mid, v)| {
                let mut p = json!({});
                if let Some(v) = v {
                    p["familyVersion"] = json!(v);
                }
                (mid, p)
            })
            .collect();
        svc.apply(
            &[json!({
                "op": "setTechniquePin", "technique": id,
                "pin": { "version": t.version, "models": models },
            })],
            actor,
            None,
            Some(&format!("Update technique {}", t.name)),
            None,
        )?;
    }
    Ok(t)
}
