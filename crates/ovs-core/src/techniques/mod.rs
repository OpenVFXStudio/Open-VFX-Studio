//! Techniques (stage 3c, Decision 6): a named pipeline — code, the models and add-ons it declares, its inputs as a form
//! (the recipe [`Input`] schema) — kept per user in `<home>/techniques/` ([`store`]), versioned and pinned per project
//! as looks are. Saved from ingredients or from a pipeline card, by people and agents alike; deleted by the user only.
//! Running one is a pipeline run ([`crate::pipelines::run`]) whose card names the technique ([`r#use`]). No approval
//! step (the user's call, 2026-12-10): the run is offline, reaches only what it declares, and its code is on the card.
//!
//! - `GET /api/techniques` → every technique's latest version, by name, each with `versions`, `missing` (its models
//!   and add-ons not installed: `[{id, kind: "model" | "addon", name, verified}]`) and, for the open project, `pin`
//!   (`{version, models}` or null), `updateAvailable`, `familyChanged` and `pinned` (the pinned version's record when
//!   it is an older one still kept); a technique the project pins that was deleted is listed after them as `{id,
//!   deleted: true, pin, updateAvailable: false, familyChanged: false}`.
//! - `POST /api/techniques` `{name, code, inputs?, models, addons?, description?, overwrite?, actor?}` (ingredients) or
//!   `{from: {asset}, name, inputs?, description?, overwrite?, actor?}` (a pipeline card: its code, models and add-ons;
//!   a form made from its inputs unless `inputs` is given; the asset as preview) → the technique as listed. A name
//!   there is already: 409 `TechniqueExists` unless `overwrite` (then its next version, the old one kept).
//! - `POST /api/techniques/{id}/run` `{inputs?, withoutMissing?, actor?, runId?}` → the job (kind `pipeline`) with
//!   `technique {id, version, pins, note?, without?, notExact?, familyChanged?}` ([`r#use::prepare`]).
//! - `POST /api/techniques/{id}/update` `{actor?}` → the technique as listed, its pin moved to the newest version.
//! - `POST /api/techniques/{id}/rename` `{name, actor?}` → the technique as listed with its new name.
//! - `DELETE /api/techniques/{id}` `{actor?}` → `{removed}`; an agent gets 403.
//! - `GET /api/techniques/{id}/code?version=` → `{id, name, version, file, code, sha256}` (the latest without
//!   `version`).
//! - `GET /api/techniques/{id}/picture/{file}` → its preview, for the studio.
//!
//! Save, rename, run and update are refused to agents after the user's Stop (409 `Stopped`); a save, rename or removal sends
//! the event `{type: "techniques"}`.
pub mod store;
pub mod r#use;

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use ovs_project::{ActorKind, AssetKind, State as ProjectState};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::looks::store::Picture;
use crate::models::Models;
use crate::models::recipe::{Input, check_form};
use crate::pipelines::run::{MAX_CODE, MAX_DECLARED, code_sha};
use crate::routes::{Body, Fields, Query};
use crate::server::AppState;
use crate::service::{ProjectService, default_actor};
use store::Draft;

/// One version of a technique (Decision 6), as `technique.json` keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Technique {
    pub id: String,
    pub name: String,
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The code's file in the technique's folder: `v<version>-pipeline.py`.
    pub code: String,
    /// The form: what a run takes (the recipe input schema; an `asset` input takes an asset of the project).
    #[serde(default)]
    pub inputs: Vec<Input>,
    /// The models the code declares, by id.
    pub models: Vec<String>,
    /// The add-ons it declares, by id.
    #[serde(default)]
    pub addons: Vec<String>,
    /// The preview picture's file in the technique's folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<TechniqueFrom>,
    /// When this version was saved (ms since the epoch).
    pub at: i64,
}

/// The asset a technique was saved from (its pipeline card).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TechniqueFrom {
    pub asset: String,
}

/// The longest name and description; the most inputs a form has.
const MAX_NAME: usize = 80;
const MAX_DESCRIPTION: usize = 1000;
const MAX_INPUTS: usize = 32;
/// The input types a form takes.
const INPUT_TYPES: &[&str] = &["text", "choice", "integer", "number", "asset"];
/// The asset kinds an `asset` input may accept.
const ASSET_KINDS: &[&str] = &["image", "video", "audio"];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/techniques", get(list).post(save))
        .route("/api/techniques/{id}", axum::routing::delete(remove))
        .route("/api/techniques/{id}/run", post(run))
        .route("/api/techniques/{id}/update", post(update))
        .route("/api/techniques/{id}/rename", post(rename))
        .route("/api/techniques/{id}/code", get(code))
        .route("/api/techniques/{id}/picture/{file}", get(picture))
}

type J = ApiResult<Json<Value>>;

/// A technique as the API shows it: its record, `versions` and `missing`.
pub fn entry(m: &Models, t: &Technique) -> Value {
    let mut v = json!(t);
    v["versions"] = json!(store::versions(&m.paths.home, &t.id));
    v["missing"] = json!(r#use::missing(m, &t.models, &t.addons));
    v
}

/// [`entry`] with what the open project pinned of it ([`r#use::pin_state`]), and `pinned`: the record of the version
/// the project pins when that is an older one still kept (what its runs use).
fn listed(m: &Models, svc: &ProjectService, t: &Technique) -> Value {
    let mut v = entry(m, t);
    let (state, older) = r#use::pin_state(m, svc, t);
    if let (Value::Object(o), Value::Object(p)) = (&mut v, state) {
        o.extend(p);
        if let Some(old) = older {
            let mut pinned = json!(old);
            pinned["missing"] = json!(r#use::missing(m, &old.models, &old.addons));
            o.insert("pinned".into(), pinned);
        }
    }
    v
}

/// Tells the studio the techniques changed (a save, rename or removal, whoever made it).
fn changed(app: &AppState) {
    app.svc.emit(&crate::events::CoreEvent::Techniques {});
}

/// A body's keys must be among `keys`.
fn only(b: &Value, keys: &[&str]) -> ApiResult<()> {
    match b
        .as_object()
        .into_iter()
        .flat_map(|o| o.keys())
        .find(|k| !keys.contains(&k.as_str()))
    {
        Some(k) => Err(ApiError::invalid(format!("{k}: Unrecognized key"))),
        None => Ok(()),
    }
}

async fn list(State(app): State<AppState>) -> J {
    let (m, svc) = (app.models.clone(), app.svc.clone());
    let out = tokio::task::spawn_blocking(move || {
        let all = store::list(&m.paths.home);
        let ids: Vec<String> = all.iter().map(|t| t.id.clone()).collect();
        let mut out: Vec<Value> = all.iter().map(|t| listed(&m, &svc, t)).collect();
        // A technique the project still pins but the user deleted: shown as deleted, its pin with it.
        out.extend(r#use::deleted_pins(&m.paths.home, &svc, &ids));
        out
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(Value::Array(out)))
}

const INGREDIENTS: &[&str] = &["code", "models", "addons"];

async fn save(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    only(
        &b,
        &[
            "name",
            "from",
            "inputs",
            "description",
            "overwrite",
            "actor",
            "code",
            "models",
            "addons",
        ],
    )?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.check_stopped(&actor)?;
    let name = f.str("name")?;
    check_name(&name)?;
    let overwrite = f.opt_bool("overwrite")?.unwrap_or(false);
    let description = f
        .opt_str_len("description", 0, Some(MAX_DESCRIPTION))?
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty());
    let inputs: Option<Vec<Input>> =
        match b.get("inputs") {
            None | Some(Value::Null) => None,
            Some(v) => Some(serde_json::from_value(v.clone()).map_err(|e| {
                ApiError::invalid(format!("inputs: a form (id, type, label, …): {e}"))
            })?),
        };
    let (m, svc) = (app.models.clone(), app.svc.clone());
    let mut draft = match f.raw("from") {
        Some(from) => {
            if let Some(k) = INGREDIENTS.iter().find(|k| f.raw(k).is_some()) {
                return Err(ApiError::invalid(format!(
                    "from: a technique is saved from a pipeline card or from ingredients, not both (remove {k})"
                )));
            }
            let asset = Fields::at(from, "from")?.str("asset")?;
            from_card(&m.paths.home, &svc, &asset, inputs)?
        }
        None => from_ingredients(&m, &b, inputs)?,
    };
    draft.keep_description = b.get("description").is_none_or(Value::is_null);
    draft.description = description;
    let l = tokio::task::spawn_blocking(move || {
        store::save(&m.paths.home, &name, draft, overwrite).map(|t| listed(&m, &svc, &t))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    changed(&app);
    Ok(Json(l))
}

/// Runs a technique with a form's inputs ([`r#use::prepare`]) and queues its pipeline job.
async fn run(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    only(&b, &["inputs", "withoutMissing", "actor", "runId"])?;
    let inputs = match b.get("inputs") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(o)) => o.clone(),
        Some(_) => return Err(ApiError::invalid("inputs: Expected object")),
    };
    let ask = r#use::Ask {
        technique: id,
        inputs,
        without_missing: f.opt_bool("withoutMissing")?.unwrap_or(false),
        actor: f.opt_actor("actor")?.unwrap_or_else(default_actor),
        run_id: f.opt_str("runId")?,
    };
    app.svc.check_stopped(&ask.actor)?;
    let (req, info) = r#use::prepare(&app.models, &app.svc, ask)?;
    let mut out = json!(crate::pipelines::run::start(
        app.models.clone(),
        app.svc.clone(),
        req
    ));
    out["technique"] = info;
    Ok(Json(out))
}

/// Moves this project's pin of the technique to its newest version; people and agents alike.
async fn update(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    only(&b, &["actor"])?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.check_stopped(&actor)?;
    let (m, svc) = (app.models.clone(), app.svc.clone());
    let out = tokio::task::spawn_blocking(move || {
        r#use::update(&m, &svc, &id, &actor).map(|t| listed(&m, &svc, &t))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    Ok(Json(out))
}

/// Renames a technique (its name only: the id, versions and code stay); people and agents alike.
async fn rename(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    only(&b, &["name", "actor"])?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.check_stopped(&actor)?;
    let name = f.str("name")?;
    check_name(&name)?;
    let (m, svc) = (app.models.clone(), app.svc.clone());
    let out = tokio::task::spawn_blocking(move || {
        store::rename(&m.paths.home, &id, &name).map(|t| listed(&m, &svc, &t))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    changed(&app);
    Ok(Json(out))
}

/// Only the user deletes techniques (like looks): an agent is refused.
async fn remove(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    if Fields::of(&b)?
        .opt_actor("actor")?
        .is_some_and(|a| a.kind == ActorKind::Agent)
    {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            "Forbidden",
            "Only the user deletes techniques (in Settings › Models).",
        ));
    }
    let home = app.models.paths.home.clone();
    let rid = id.clone();
    tokio::task::spawn_blocking(move || store::remove(&home, &rid))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;
    changed(&app);
    Ok(Json(json!({ "removed": id })))
}

/// A version's code (`?version=n`, else the latest): `{id, name, version, file, code, sha256}`; 404 when there is no
/// such version or its code file is not there.
async fn code(State(app): State<AppState>, Path(id): Path<String>, uri: axum::http::Uri) -> J {
    let version = Query::of(&uri).int("version", 1, false)?;
    let home = app.models.paths.home.clone();
    let out = tokio::task::spawn_blocking(move || {
        let t = match version {
            Some(n) => u32::try_from(n)
                .ok()
                .and_then(|n| store::get_version(&home, &id, n)),
            None => store::get(&home, &id),
        };
        let none = || ApiError::not_found(format!("technique {id} has no such version"));
        let t = t.ok_or_else(none)?;
        let code = store::code(&home, &t).ok_or_else(none)?;
        Ok::<_, ApiError>(json!({
            "id": t.id, "name": t.name, "version": t.version, "file": t.code, "sha256": code_sha(&code),
            "code": code,
        }))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    Ok(Json(out))
}

/// A technique's preview picture: a picture file in its folder, else 404.
async fn picture(
    State(app): State<AppState>,
    Path((id, file)): Path<(String, String)>,
) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse;
    let content_type = match file
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("gif") => "image/gif",
        Some("tif" | "tiff") => "image/tiff",
        _ => return Err(ApiError::not_found(format!("no picture {file}"))),
    };
    let home = app.models.paths.home.clone();
    let bytes = tokio::task::spawn_blocking(move || {
        let p = store::picture(&home, &id, &file)
            .ok_or_else(|| ApiError::not_found(format!("technique {id} has no picture {file}")))?;
        std::fs::read(&p).map_err(|e| ApiError::internal(e.to_string()))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, content_type),
            (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response())
}

fn check_name(name: &str) -> ApiResult<()> {
    let t = name.trim();
    if t.is_empty() {
        return Err(ApiError::invalid("name: a technique needs a name"));
    }
    if t.chars().count() > MAX_NAME {
        return Err(ApiError::invalid(format!(
            "name: at most {MAX_NAME} characters"
        )));
    }
    if t.chars().any(char::is_control) {
        return Err(ApiError::invalid("name: no control characters"));
    }
    Ok(())
}

/// The code a technique keeps: not blank, at most 64 KiB (400 `PipelineTooLong`, as a run).
fn check_code(code: &str) -> ApiResult<()> {
    if code.len() > MAX_CODE {
        return Err(ApiError::new(
            axum::http::StatusCode::BAD_REQUEST,
            "PipelineTooLong",
            format!(
                "the technique's code is {} bytes; it may be at most {MAX_CODE} (64 KiB).",
                code.len()
            ),
        )
        .with_fields(json!({ "max": MAX_CODE })));
    }
    if code.trim().is_empty() {
        return Err(ApiError::invalid(
            "code: the pipeline's Python code, with a function pipeline(kit, inputs)",
        ));
    }
    Ok(())
}

/// A form a technique declares: at most [`MAX_INPUTS`] inputs, each with a plain id (letters, digits, `_`, `-`; not
/// OVS's own `addons`; `seed` only as a whole number), a label, a known type, options for a choice, a range that is
/// one, a default its own check passes, and none for an asset (an asset belongs to a project).
pub fn check_form_decl(form: &[Input]) -> ApiResult<()> {
    if form.len() > MAX_INPUTS {
        return Err(ApiError::invalid(format!("inputs: at most {MAX_INPUTS}")));
    }
    for (n, i) in form.iter().enumerate() {
        let at = format!("inputs[{n}]");
        let plain = !i.id.is_empty()
            && i.id.len() <= 64
            && i.id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !plain {
            return Err(ApiError::invalid(format!(
                "{at}.id: letters, digits, _ and - only"
            )));
        }
        if form[..n].iter().any(|o| o.id == i.id) {
            return Err(ApiError::invalid(format!(
                "{at}.id: {} is there twice",
                i.id
            )));
        }
        if i.id == "addons" {
            return Err(ApiError::invalid(format!(
                "{at}.id: \"addons\" is OVS's own (the add-ons of a run): name the input otherwise"
            )));
        }
        if i.id == "seed" && i.kind != "integer" {
            return Err(ApiError::invalid(format!(
                "{at}: a seed is a whole number (type integer)"
            )));
        }
        if i.label.trim().is_empty() || i.label.chars().count() > 120 {
            return Err(ApiError::invalid(format!(
                "{at}.label: 1 to 120 characters"
            )));
        }
        if !INPUT_TYPES.contains(&i.kind.as_str()) {
            return Err(ApiError::invalid(format!(
                "{at}.type: one of {}",
                INPUT_TYPES.join(", ")
            )));
        }
        if i.kind == "choice" && i.options.is_empty() {
            return Err(ApiError::invalid(format!(
                "{at}.options: a choice needs its options"
            )));
        }
        if let (Some(lo), Some(hi)) = (i.min, i.max)
            && lo > hi
        {
            return Err(ApiError::invalid(format!("{at}: min is above max")));
        }
        if i.kind == "asset" {
            if i.default.is_some() {
                return Err(ApiError::invalid(format!(
                    "{at}.default: an asset input has none (an asset belongs to a project)"
                )));
            }
            if let Some(k) = i
                .accepts
                .iter()
                .find(|k| !ASSET_KINDS.contains(&k.as_str()))
            {
                return Err(ApiError::invalid(format!(
                    "{at}.accepts: {k} is not one of {}",
                    ASSET_KINDS.join(", ")
                )));
            }
        } else if let Some(d) = &i.default {
            let mut alone = i.clone();
            alone.required = false;
            let mut given = Map::new();
            given.insert(i.id.clone(), d.clone());
            check_form("the technique", &[alone], &given)
                .map_err(|e| ApiError::invalid(format!("{at}.default: {e}")))?;
        }
    }
    Ok(())
}

/// A list of ids (`key`): strings, each at least one character, at most [`MAX_DECLARED`], none twice.
fn ids(b: &Value, key: &str) -> ApiResult<Vec<String>> {
    let list: Vec<String> = match b.get(key) {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| ApiError::invalid(format!("{key}: a list of ids")))
            })
            .collect::<ApiResult<_>>()?,
        Some(_) => return Err(ApiError::invalid(format!("{key}: a list of ids"))),
    };
    if list.len() > MAX_DECLARED {
        return Err(ApiError::invalid(format!("{key}: at most {MAX_DECLARED}")));
    }
    if let Some((_, id)) = list
        .iter()
        .enumerate()
        .find(|(i, id)| list[..*i].contains(id))
    {
        return Err(ApiError::invalid(format!("{key}: {id} is there twice")));
    }
    Ok(list)
}

/// Ingredients: the code, the models (each one this OVS knows; installed or not: a run names what is missing), the
/// add-ons (installed, or on the verified list) and the form.
fn from_ingredients(m: &Models, b: &Value, inputs: Option<Vec<Input>>) -> ApiResult<Draft> {
    let code = match b.get("code") {
        Some(Value::String(s)) => s.clone(),
        _ => {
            return Err(ApiError::invalid(
                "code: the pipeline's Python code, a string",
            ));
        }
    };
    check_code(&code)?;
    let models = ids(b, "models")?;
    if models.is_empty() {
        return Err(ApiError::invalid(
            "models: declare every model the code runs (at least one)",
        ));
    }
    if let Some(id) = models.iter().find(|id| m.recipe(id).is_none()) {
        return Err(ApiError::invalid(format!(
            "models: OVS has no model {id} (see list_models, find_models)"
        )));
    }
    let addons = ids(b, "addons")?;
    let verified = m.verified_addons();
    if let Some(id) = addons
        .iter()
        .find(|id| m.addon(id).is_none() && !verified.iter().any(|a| &a.id == *id))
    {
        return Err(ApiError::invalid(format!(
            "addons: the add-on {id} is neither installed nor on the verified list"
        )));
    }
    let inputs = inputs.unwrap_or_default();
    check_form_decl(&inputs)?;
    Ok(Draft {
        code,
        inputs,
        models,
        addons,
        description: None,
        keep_description: false,
        preview: None,
        from: None,
    })
}

/// A pipeline card's technique: its code (its `sha256` must be the code's: 409 `CardInvalid`), its models and add-ons
/// (by id), the form given, else the form of the technique's version that made it (kept here with that code), else
/// one made from its inputs ([`form_of`]); the asset as the preview (a picture only).
fn from_card(
    home: &std::path::Path,
    svc: &ProjectService,
    asset: &str,
    inputs: Option<Vec<Input>>,
) -> ApiResult<Draft> {
    let card = crate::models::again::card_of(svc, asset)?;
    let Some(p) = card.pipeline else {
        return Err(ApiError::invalid(format!(
            "from: {asset} was not made by a pipeline (a look keeps a model's settings: save_look)"
        )));
    };
    if code_sha(&p.code) != p.sha256 {
        return Err(ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "CardInvalid",
            format!(
                "{asset}'s recipe card names code it does not hold (its sha256 is not its code's)."
            ),
        )
        .with_fields(json!({ "asset": asset, "whyCode": "cardInvalid" })));
    }
    check_code(&p.code)?;
    let (dir, state) = svc.require()?;
    let made_by = card
        .technique
        .as_ref()
        .and_then(|t| store::get_version(home, &t.id, t.version))
        .filter(|t| store::code(home, t).is_some_and(|c| code_sha(&c) == p.sha256));
    let inputs = match (inputs, made_by) {
        (Some(i), _) => i,
        (None, Some(t)) => t.inputs,
        (None, None) => form_of(&card.inputs, &state)?,
    };
    check_form_decl(&inputs)?;
    let preview = state
        .project
        .assets
        .get(asset)
        .filter(|a| a.kind == AssetKind::Image)
        .and_then(|a| Picture::of(crate::import::resolve(&dir, &a.path), "preview").ok());
    Ok(Draft {
        code: p.code,
        inputs,
        models: p.models,
        addons: p.addons.into_iter().map(|a| a.id).collect(),
        description: None,
        keep_description: false,
        preview,
        from: Some(TechniqueFrom {
            asset: asset.to_string(),
        }),
    })
}

/// `key` as a label: `control_strength` → `Control strength`.
fn label_of(key: &str) -> String {
    let words = key.replace(['_', '-'], " ");
    let mut c = words.trim().chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => key.to_string(),
    }
}

/// The form a card's inputs make (the seed left out, as every run gets one): an asset (`{"asset": id}`) a required
/// `asset` input accepting its kind; text a `text` input (the prompt required) and a number an `integer` or `number`
/// input, each with the card's value as its default. Anything else cannot be a form field: 400, give `inputs`.
fn form_of(inputs: &Map<String, Value>, state: &ProjectState) -> ApiResult<Vec<Input>> {
    let mut out = Vec::new();
    for (k, v) in inputs {
        if k == "seed" {
            continue;
        }
        let mut i = Input {
            id: k.clone(),
            kind: String::new(),
            label: label_of(k),
            required: false,
            options: vec![],
            default: None,
            min: None,
            max: None,
            accepts: vec![],
            hint: None,
        };
        match v {
            Value::Object(o) if o.len() == 1 && o.get("asset").is_some_and(Value::is_string) => {
                i.kind = "asset".into();
                i.required = true;
                let kind = o["asset"]
                    .as_str()
                    .and_then(|id| state.project.assets.get(id))
                    .and_then(|a| serde_json::to_value(a.kind).ok())
                    .and_then(|k| k.as_str().map(str::to_string))
                    .filter(|k| ASSET_KINDS.contains(&k.as_str()));
                i.accepts = kind.into_iter().collect();
            }
            Value::String(_) => {
                i.kind = "text".into();
                i.required = k == "prompt";
                i.default = Some(v.clone());
            }
            Value::Number(n) => {
                i.kind = if n.is_i64() || n.is_u64() {
                    "integer"
                } else {
                    "number"
                }
                .into();
                i.default = Some(v.clone());
            }
            _ => {
                return Err(ApiError::invalid(format!(
                    "from: the card's input {k} cannot be a form field (text, a number or an asset): give the form \
                     as inputs"
                )));
            }
        }
        out.push(i);
    }
    Ok(out)
}
