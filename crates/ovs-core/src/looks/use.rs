//! Generating with a look (stage 3b, Decisions 2 to 5). [`prepare`] turns `/api/generate {look, withoutMissing?}` into
//! a normal generation ([`crate::models::generate::prepare`]): the version this project pinned (or the newest, which
//! the run pins), the look's model (another one is refused), its add-ons (installed and fitting; a missing one is 409
//! `LookAddonMissing` unless `withoutMissing`), its reference pictures (copied into the project once, then reused),
//! its defaults under the request's inputs and its style joined around the prompt. A pinned project runs the pinned
//! variants when installed (else the best, the card says `notExact`) and says `familyChanged` when the family's code
//! is not the pin's. A pin naming a version no longer kept runs the newest with a note: it never fails the job; a
//! pinned look that was deleted is 409 `LookDeleted`. Every check of the generation runs before a reference is imported
//! (one at a time, so two first runs import a picture once); a control map comes back as one (role `control`,
//! `meta.control`). A default the model no longer takes is left out with a note (`droppedDefaults`, `notes`).
//!
//! [`update`] moves a project's pin to the newest version and the family's version now (one undoable op); the next
//! run records the variants it loaded. [`pin_state`] is what `GET /api/looks` says of the open project's pin.
use std::path::Path;
use std::sync::Arc;

use axum::http::StatusCode;
use ovs_project::{Actor, AssetKind, LookPin};
use serde_json::{Map, Value, json};

use super::{Look, LookRef, store};
use crate::errors::{ApiError, ApiResult};
use crate::models::Models;
use crate::models::addons::fits;
use crate::models::generate::{AddonUse, LookRun, PinWrite, Request, model_version};
use crate::models::recipe_card::CardLook;
use crate::service::ProjectService;

/// The note a run (its card and the answer) carries when the pin names a version that is no longer kept.
pub const PINNED_VERSION_GONE: &str = "pinnedVersionGone";

/// Held while a look's pictures are imported into the project.
static IMPORTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A generate request with a look.
#[derive(Debug, Clone)]
pub struct Ask {
    pub look: String,
    /// The model the request names, if any: it must be the look's.
    pub model: Option<String>,
    pub inputs: Map<String, Value>,
    /// Add-ons the request adds; one the look has too replaces the look's.
    pub addons: Vec<AddonUse>,
    pub without_missing: bool,
    pub actor: Actor,
    pub run_id: Option<String>,
}

fn not_found(id: &str) -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "LookNotFound",
        format!("there is no look {id}: see GET /api/looks (list_looks)."),
    )
    .with_fields(json!({ "look": id, "whyCode": "lookNotFound" }))
}

/// 409 `LookDeleted`: this project used look `id`, which was deleted since.
fn deleted(id: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "LookDeleted",
        format!(
            "the look {id} this project used was deleted: generate without it, or save a new look (see GET /api/looks, \
             list_looks)."
        ),
    )
    .with_fields(json!({ "look": id, "whyCode": "lookDeleted" }))
}

/// The looks the open project pinned that are no longer kept (none of `listed`), as `GET /api/looks` shows them:
/// `{id, deleted: true, pin, updateAvailable: false, familyChanged: false}` (nothing to update to).
pub fn deleted_pins(svc: &ProjectService, listed: &[String]) -> Vec<Value> {
    let Ok((_, state)) = svc.require() else {
        return vec![];
    };
    state
        .project
        .look_pins
        .iter()
        .filter(|(id, _)| !listed.contains(id))
        .map(|(id, p)| {
            json!({ "id": id, "deleted": true, "pin": p, "updateAvailable": false, "familyChanged": false })
        })
        .collect()
}

/// The look version a project with `pin` runs: the pinned one, else the newest; with [`PINNED_VERSION_GONE`] when
/// the pin names a version that is no longer kept.
fn pinned_look(home: &Path, newest: Look, pin: Option<&LookPin>) -> (Look, Option<&'static str>) {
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
        Some(l) => (l, None),
        None => (newest, Some(PINNED_VERSION_GONE)),
    }
}

/// Checks `ask` and prepares the generation; reference pictures not yet in the project are imported (one undoable
/// step) only once everything else is checked. Returns the request and what the answer says of the look:
/// `{id, version, pins, note?, without?, notExact?, familyChanged?}`.
pub async fn prepare(
    m: &Models,
    svc: &Arc<ProjectService>,
    ask: Ask,
) -> ApiResult<(Request, Value)> {
    let home = m.paths.home.clone();
    let id = ask.look.clone();
    if !store::valid_id(&id) {
        return Err(not_found(&id));
    }
    let newest = {
        let (h, i) = (home.clone(), id.clone());
        tokio::task::spawn_blocking(move || store::get(&h, &i))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
    };
    let (_, state) = svc.require()?;
    let pin = state.project.look_pins.get(&id).cloned();
    let newest = match (newest, &pin) {
        (Some(l), _) => l,
        (None, Some(_)) => return Err(deleted(&id)),
        (None, None) => return Err(not_found(&id)),
    };
    let (look, note) = pinned_look(&home, newest, pin.as_ref());
    if let Some(given) = ask.model.as_deref().filter(|g| *g != look.model) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "LookOtherModel",
            format!(
                "the look {} belongs to the model {}, not {given}: leave model out, or generate without the look.",
                look.name, look.model
            ),
        )
        .with_fields(json!({ "look": id, "model": look.model, "whyCode": "lookOtherModel" })));
    }
    let recipe = match m.recipe(&look.model) {
        Some(r) if m.installed(&look.model) => r,
        Some(r) => {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "ModelNotInstalled",
                format!(
                    "the look {} uses {}, which is not installed here. Install it first (POST /api/models/{}/install, \
                     install_model).",
                    look.name, r.name, look.model
                ),
            )
            .with_fields(json!({
                "look": id, "model": look.model, "modelName": r.name, "whyCode": "modelNotInstalled",
            })));
        }
        // A model this OVS does not know (an agent's or a Hugging Face model made on another PC): nothing to install.
        None => {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "ModelNotInstalled",
                format!(
                    "the look {} uses the model {}, which is not available on this PC: generate without the look, or \
                     with another model.",
                    look.name, look.model
                ),
            )
            .with_fields(json!({ "look": id, "model": look.model, "whyCode": "modelUnavailable" })));
        }
    };
    let family = recipe.family.as_deref().and_then(|f| m.family(f));
    let support = family.as_ref().map(|f| m.addon_support(f));

    // The look's add-ons: installed and fitting the model, else refused or (withoutMissing) left out.
    let mut uses: Vec<AddonUse> = Vec::new();
    let mut without: Vec<String> = Vec::new();
    for a in &look.addons {
        let installed = m.addon(&a.id);
        let fit = installed
            .as_ref()
            .is_some_and(|x| support.as_ref().is_some_and(|s| fits(x, s).is_ok()));
        if !fit {
            if ask.without_missing {
                without.push(a.id.clone());
                continue;
            }
            let why = if installed.is_some() {
                format!("does not fit {}", recipe.name)
            } else {
                "is not installed (it may have been removed from its source)".to_string()
            };
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "LookAddonMissing",
                format!(
                    "the add-on {} of the look {} {why}: install it, or generate without it (withoutMissing).",
                    a.id, look.name
                ),
            )
            .with_fields(json!({
                "look": id, "addon": a.id, "installed": installed.is_some(), "whyCode": "lookAddonMissing",
            })));
        }
        uses.push(AddonUse {
            id: a.id.clone(),
            strength: Some(a.strength),
            image: None,
            mode: a.mode.clone(),
            start: a.start,
            end: a.end,
        });
    }
    // The request's own add-ons: one the look has too replaces it.
    for u in &ask.addons {
        match uses.iter_mut().find(|x| x.id == u.id) {
            Some(x) => *x = u.clone(),
            None => uses.push(u.clone()),
        }
    }
    // The defaults under the request's inputs. A default the model no longer takes is left out, with a note.
    let mut inputs = Map::new();
    let mut dropped: Vec<String> = Vec::new();
    for (k, v) in &look.defaults {
        if recipe
            .inputs
            .iter()
            .any(|i| i.id == *k && i.kind != "asset")
        {
            inputs.insert(k.clone(), v.clone());
        } else {
            dropped.push(k.clone());
        }
    }
    for (k, v) in &ask.inputs {
        inputs.insert(k.clone(), v.clone());
    }

    // The references, each for the add-on it guides (one the request gave its own picture keeps that).
    let wanted: Vec<(usize, LookRef)> = look
        .references
        .iter()
        .filter_map(|r| {
            let addon = r.addon.as_deref()?;
            let at = uses
                .iter()
                .position(|u| u.id == addon && u.image.is_none())?;
            Some((at, r.clone()))
        })
        .collect();
    // Every check the generation makes, before anything is imported: a refusal leaves the project as it was.
    let later: Vec<String> = wanted.iter().map(|(at, _)| uses[*at].id.clone()).collect();
    crate::models::generate::check(m, svc, &look.model, &inputs, &uses, &later)?;
    if !wanted.is_empty() {
        let refs: Vec<LookRef> = wanted.iter().map(|(_, r)| r.clone()).collect();
        let assets = references(m, svc, &look, &refs, &ask.actor, ask.run_id.as_deref()).await?;
        for ((at, _), aid) in wanted.iter().zip(assets) {
            uses[*at].image = Some(aid);
        }
    }

    let mut req = crate::models::generate::prepare(
        m,
        svc,
        &look.model,
        &inputs,
        &uses,
        ask.actor.clone(),
        ask.run_id.clone(),
    )?;
    req.join_style(&look.style);
    req.card.look = Some(CardLook {
        id: id.clone(),
        version: look.version,
        note: note.map(str::to_string),
        without: (!without.is_empty()).then(|| without.clone()),
    });

    // The pin: its variants, forced when installed; the family's code compared; what this run pins as it lands.
    let mut run = LookRun {
        id: id.clone(),
        ..Default::default()
    };
    match &pin {
        None => {
            run.pin = Some(PinWrite {
                version: i64::from(look.version),
                family_version: None,
                expect: None,
            });
        }
        Some(p) => {
            run.family_changed = family_changed(p, model_version(m, &recipe).as_deref());
            match (&p.variants, &family) {
                (Some(vs), Some(f)) => {
                    let installed = m.installed_variants(&look.model);
                    for (part, v) in vs {
                        if !f.parts.contains_key(part) {
                            continue;
                        }
                        if installed.get(part).is_some_and(|ids| ids.contains(v)) {
                            run.force.insert(part.clone(), v.clone());
                        } else {
                            run.not_exact.insert(part.clone(), v.clone());
                        }
                    }
                }
                // A pin an Update left without variants: this run records the ones it loads.
                (None, Some(_)) => {
                    run.pin = Some(PinWrite {
                        version: p.version,
                        family_version: p.family_version.clone(),
                        expect: Some(p.clone()),
                    });
                }
                _ => {}
            }
        }
    }
    let mut info = json!({ "id": id, "version": look.version, "pins": pin.is_none() });
    if let Some(n) = note {
        info["note"] = json!(n);
    }
    if !without.is_empty() {
        info["without"] = json!(without);
    }
    if !run.not_exact.is_empty() {
        info["notExact"] = json!(run.not_exact);
    }
    if run.family_changed {
        info["familyChanged"] = json!(true);
    }
    if !dropped.is_empty() {
        info["droppedDefaults"] = json!(dropped);
        info["notes"] = json!([format!(
            "The look {} sets {}, which {} no longer takes: left out.",
            look.name,
            dropped.join(", "),
            recipe.name
        )]);
    }
    req.look = Some(run);
    Ok((req, info))
}

/// The project's image assets for the look's pictures `files`: one imported from it before (its `meta.lookRef` names
/// the look, the file and the picture's sha256, and its file is still there), else a copy made into
/// `<project>/looks/<id>/` and imported now — all new ones in one undoable step.
async fn references(
    m: &Models,
    svc: &Arc<ProjectService>,
    look: &Look,
    refs: &[LookRef],
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Vec<String>> {
    // One import at a time, the project read under the lock: two first runs never import the same picture twice.
    let _g = IMPORTING.lock().await;
    let (dir, state) = svc.require()?;
    let home = m.paths.home.clone();
    let mut out = Vec::new();
    let mut new = Vec::new();
    for r in refs {
        let file = &r.file;
        let src = store::picture(&home, &look.id, file).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "LookPictureMissing",
                format!(
                    "the picture {file} of the look {} is missing from its folder.",
                    look.name
                ),
            )
            .with_fields(json!({ "look": look.id, "file": file, "whyCode": "lookPictureMissing" }))
        })?;
        let sha = {
            let s = src.clone();
            tokio::task::spawn_blocking(move || crate::safetensors_check::sha256_file(&s))
                .await
                .map_err(|e| ApiError::internal(e.to_string()))?
                .map_err(|e| ApiError::internal(format!("could not read {src:?}: {e}")))?
        };
        let found = state.project.assets.values().find(|a| {
            a.kind == AssetKind::Image
                && a.meta.get("lookRef").is_some_and(|r| {
                    r["look"] == look.id.as_str()
                        && r["file"] == file.as_str()
                        && r["sha256"] == sha.as_str()
                })
                && crate::import::resolve(&dir, &a.path).is_file()
        });
        if let Some(a) = found {
            out.push(a.id.clone());
            continue;
        }
        if let Some(a) = new.iter().find(|a: &&ovs_project::Asset| {
            a.meta
                .get("lookRef")
                .is_some_and(|r| r["file"] == file.as_str() && r["sha256"] == sha.as_str())
        }) {
            out.push(a.id.clone());
            continue;
        }
        // The copy: `looks/<id>/<file>`, or with the picture's hash before it when another picture is there by that
        // name (a look deleted and saved again under the same id).
        let folder = dir.join("looks").join(&look.id);
        std::fs::create_dir_all(&folder)
            .map_err(|e| ApiError::internal(format!("could not make {folder:?}: {e}")))?;
        let mut dest = folder.join(file);
        if dest.exists()
            && crate::safetensors_check::sha256_file(&dest).ok().as_deref() != Some(sha.as_str())
        {
            dest = folder.join(format!("{}-{file}", &sha[..12]));
        }
        if !dest.exists() {
            std::fs::copy(&src, &dest).map_err(|e| {
                ApiError::internal(format!("could not copy the look's picture {file}: {e}"))
            })?;
        }
        let mut a =
            crate::import::probe_asset(&dir, state.project.fps, &dest.to_string_lossy()).await?;
        a.meta.insert(
            "lookRef".into(),
            json!({ "look": look.id, "file": file, "sha256": sha }),
        );
        // A control map stays one: the engine fits it by its kind, the result keeps its licence (no `of`: its reference
        // is not in this project).
        if let Some(c) = r.control.as_ref().filter(|c| c["kind"].is_string()) {
            a.role = Some("control".into());
            a.meta.insert("control".into(), c.clone());
        }
        out.push(a.id.clone());
        new.push(a);
    }
    if !new.is_empty() {
        let ops: Vec<Value> = new
            .iter()
            .map(|a| json!({ "op": "addAsset", "asset": a }))
            .collect();
        let run = svc.open_run(run_id);
        svc.apply(
            &ops,
            actor,
            run.as_deref(),
            Some(&format!("Look references: {}", look.name)),
            None,
        )?;
    }
    Ok(out)
}

/// Whether the model's code changed since a project pinned a look: the pin names the code it started with, and the
/// model's code now (`now`, of the model the pinned version uses) is known and another. One rule for a run and the list.
fn family_changed(pin: &LookPin, now: Option<&str>) -> bool {
    match (pin.family_version.as_deref(), now) {
        (Some(was), Some(now)) => was != now,
        _ => false,
    }
}

/// What `GET /api/looks` says of look `l` (its newest version) in the open project: `pin` (null when it has none),
/// `updateAvailable` (the pin is not the newest version) and `familyChanged` (the code of the model the project's
/// version uses is not the pin's); `pinned`: that version's record when it is an older one still kept.
pub fn pin_state(m: &Models, svc: &ProjectService, l: &Look) -> (Value, Option<Look>) {
    let pin = svc
        .require()
        .ok()
        .and_then(|(_, s)| s.project.look_pins.get(&l.id).cloned());
    let Some(p) = pin else {
        return (
            json!({ "pin": null, "updateAvailable": false, "familyChanged": false }),
            None,
        );
    };
    let pinned = u32::try_from(p.version)
        .ok()
        .filter(|n| *n != l.version)
        .and_then(|n| store::get_version(&m.paths.home, &l.id, n));
    let model = pinned.as_ref().map_or(&l.model, |x| &x.model);
    let now = m.recipe(model).and_then(|r| model_version(m, &r));
    (
        json!({
            "pin": p,
            "updateAvailable": p.version != i64::from(l.version),
            "familyChanged": family_changed(&p, now.as_deref()),
        }),
        pinned,
    )
}

/// Moves the open project's pin of look `id` to its newest version and the model's code now, in one undoable op
/// (Decision 5); the variants are left for the next run to record. 404 `LookNotFound`; 409 `LookNotPinned` when the
/// project has not used the look. Existing assets keep their cards.
pub fn update(m: &Models, svc: &ProjectService, id: &str, actor: &Actor) -> ApiResult<Look> {
    if !store::valid_id(id) {
        return Err(not_found(id));
    }
    let (_, state) = svc.require()?;
    let look = match store::get(&m.paths.home, id) {
        Some(l) => l,
        None if state.project.look_pins.contains_key(id) => return Err(deleted(id)),
        None => return Err(not_found(id)),
    };
    let Some(old) = state.project.look_pins.get(id).cloned() else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "LookNotPinned",
            format!(
                "this project has not used the look {} yet: its first generation with it uses the newest version.",
                look.name
            ),
        )
        .with_fields(json!({ "look": id, "whyCode": "lookNotPinned" })));
    };
    let family_version = m
        .recipe(&look.model)
        .and_then(|r| model_version(m, &r))
        .or(old.family_version.clone());
    // Already on the newest version with the model's code now: nothing to move (its variants stay).
    if old.version != i64::from(look.version) || old.family_version != family_version {
        let pin = LookPin {
            version: i64::from(look.version),
            family_version,
            variants: None,
        };
        svc.apply(
            &[json!({ "op": "setLookPin", "look": id, "pin": pin })],
            actor,
            None,
            Some(&format!("Update look {}", look.name)),
            None,
        )?;
    }
    Ok(look)
}
