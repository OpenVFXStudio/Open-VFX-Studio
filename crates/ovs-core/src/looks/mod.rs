//! Looks (stage 3b): a named set of ingredients, no code — a model, add-ons with strengths, a style text joined to
//! prompts, reference pictures and default settings — kept per user in `<home>/looks/` ([`store`]). Saved from a
//! recipe card or from ingredients, by people and agents alike; deleted by the user only.
//!
//! - `GET /api/looks` → every look's latest version, by name, each with `versions` (the ones kept, latest included).
//! - `POST /api/looks` `{from: {asset}, name, overwrite?, actor?}` (a card: its model, add-ons, guide and IP-Adapter
//!   pictures, its inputs but the prompt and seed, the asset as preview) or `{name, model, addons?, style?,
//!   references?, defaults?, overwrite?, actor?}` (ingredients) → the look. A name there is already: 409
//!   `LookExists` unless `overwrite` (then its next version, the old one kept). Each ingredient reference goes to
//!   one ControlNet or IP-Adapter among `addons` (named, or the only one that takes such a picture), one picture each:
//!   else 400, so what a look shows is what it runs. A card keeps its `style` (a picture made with a look).
//! - `DELETE /api/looks/{id}` `{actor?}` → `{removed}`; an agent gets 403.
//! - Save and rename are refused to agents after the user's Stop (409 `Stopped`); a save, rename or removal sends the
//!   event `{type: "looks"}`.
//! - `GET /api/looks` also says, for the open project, each look's `pin` (`{version, familyVersion?, variants?}` or
//!   null), `updateAvailable` and `familyChanged` ([`r#use::pin_state`]); a look it pins that was deleted is listed
//!   after them as `{id, deleted: true, pin, updateAvailable: false, familyChanged: false}`.
//! - `POST /api/looks/{id}/update` `{actor?}` → the look as listed, its pin moved to the newest version (one undoable
//!   op; 409 `LookNotPinned` when the project has not used it, `LookDeleted` when it was deleted).
//! - `GET /api/looks` gives a look the open project pins at an older version that is still kept `pinned`: that
//!   version's record (what the project's generations use), beside the newest for the Update line.
//! - `POST /api/looks/{id}/rename` `{name, actor?}` → the look as listed with its new name (every kept version's
//!   too); the id, versions and ingredients stay. Another look's name is 409 `LookExists`.
//! - `GET /api/looks/{id}/picture/{file}` → one of its pictures (a reference or the preview), for the studio.
//!
//! Generating with a look is [`r#use`] (`POST /api/generate {look, withoutMissing?}`).
pub mod store;
pub mod r#use;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use ovs_project::{ActorKind, AssetKind, State as ProjectState};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::models::Models;
use crate::models::addons::AddonKind;
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::ProjectService;
use store::{Draft, Picture};

/// One version of a look (Decision 1), as `look.json` keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    pub id: String,
    pub name: String,
    pub version: u32,
    pub model: String,
    #[serde(default)]
    pub addons: Vec<LookAddon>,
    #[serde(default)]
    pub style: LookStyle,
    #[serde(default)]
    pub references: Vec<LookRef>,
    /// Recipe inputs but the prompt, the seed and pictures.
    #[serde(default)]
    pub defaults: Map<String, Value>,
    /// The preview picture's file in the look's folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<LookFrom>,
    /// When this version was saved (ms since the epoch).
    pub at: i64,
}

/// An add-on of a look, by id, with how it is used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookAddon {
    pub id: String,
    pub strength: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
}

/// Text joined before and after the user's prompt.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookStyle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// A reference picture: a guide for a ControlNet (`control`) or a picture for an IP-Adapter (`reference`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RefKind {
    Reference,
    Control,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookRef {
    /// The picture's file in the look's folder (a plain name).
    pub file: String,
    pub kind: RefKind,
    /// The add-on it is given to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addon: Option<String>,
    /// A control map's `meta.control` as it was saved (`{kind, detector, detectorName?, settings, licence,
    /// licenceName?, label, pose?}`, without `from`): the copy imported into a project is a control map again, so the
    /// engine fits it by its kind and the result keeps its licence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<Value>,
}

/// The keys of a control map's `meta.control` a look keeps.
const CONTROL_KEYS: &[&str] = &[
    "kind",
    "detector",
    "detectorName",
    "settings",
    "licence",
    "licenceName",
    "label",
    "pose",
];

/// What a look keeps of `asset`'s `meta.control` when it is a control map (role `control`, a kind given).
pub fn control_snapshot(asset: &ovs_project::Asset) -> Option<Value> {
    let c = asset
        .meta
        .get("control")
        .filter(|c| asset.role.as_deref() == Some("control") && c["kind"].is_string())?;
    let kept: Map<String, Value> = CONTROL_KEYS
        .iter()
        .filter_map(|k| Some((k.to_string(), c.get(*k).filter(|v| !v.is_null())?.clone())))
        .collect();
    Some(Value::Object(kept))
}

/// The asset a look was saved from (its card).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookFrom {
    pub asset: String,
}

/// The longest name and style text.
const MAX_NAME: usize = 80;
const MAX_STYLE: usize = 1000;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/looks", get(list).post(save))
        .route("/api/looks/{id}", axum::routing::delete(remove))
        .route("/api/looks/{id}/update", axum::routing::post(update))
        .route("/api/looks/{id}/rename", axum::routing::post(rename))
        .route("/api/looks/{id}/picture/{file}", get(picture))
}

type J = ApiResult<Json<Value>>;

/// A look as the API shows it: its record and `versions`.
pub fn entry(home: &std::path::Path, l: &Look) -> Value {
    let mut v = json!(l);
    v["versions"] = json!(store::versions(home, &l.id));
    v
}

/// [`entry`] with what the open project pinned of it ([`r#use::pin_state`]), and `pinned`: the record of the version
/// the project pins when that is an older one still kept (what its generations use).
fn listed(m: &Models, svc: &ProjectService, l: &Look) -> Value {
    let mut v = entry(&m.paths.home, l);
    let (state, older) = r#use::pin_state(m, svc, l);
    if let (Value::Object(o), Value::Object(p)) = (&mut v, state) {
        o.extend(p);
        if let Some(old) = older {
            o.insert("pinned".into(), json!(old));
        }
    }
    v
}

/// Renames a look (its name only: the id, versions and ingredients stay); people and agents alike.
async fn rename(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    if let Some(k) = b
        .as_object()
        .into_iter()
        .flat_map(|o| o.keys())
        .find(|k| *k != "name" && *k != "actor")
    {
        return Err(ApiError::invalid(format!("{k}: Unrecognized key")));
    }
    let actor = f
        .opt_actor("actor")?
        .unwrap_or_else(crate::service::default_actor);
    app.svc.check_stopped(&actor)?;
    let name = f.str("name")?;
    check_name(&name)?;
    let (m, svc) = (app.models.clone(), app.svc.clone());
    let out = tokio::task::spawn_blocking(move || {
        store::rename(&m.paths.home, &id, &name).map(|l| listed(&m, &svc, &l))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    changed(&app);
    Ok(Json(out))
}

/// Tells the studio the looks changed (a save, rename or removal, whoever made it).
fn changed(app: &AppState) {
    app.svc.emit(&crate::events::CoreEvent::Looks {});
}

async fn list(State(app): State<AppState>) -> J {
    let (m, svc) = (app.models.clone(), app.svc.clone());
    let out = tokio::task::spawn_blocking(move || {
        let looks = store::list(&m.paths.home);
        let ids: Vec<String> = looks.iter().map(|l| l.id.clone()).collect();
        let mut out: Vec<Value> = looks.iter().map(|l| listed(&m, &svc, l)).collect();
        // A look the project still pins but the user deleted: shown as deleted, its pin with it.
        out.extend(r#use::deleted_pins(&svc, &ids));
        out
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(Value::Array(out)))
}

/// Moves this project's pin of the look to its newest version (Decision 5); people and agents alike.
async fn update(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    if let Some(k) = b
        .as_object()
        .into_iter()
        .flat_map(|o| o.keys())
        .find(|k| *k != "actor")
    {
        return Err(ApiError::invalid(format!("{k}: Unrecognized key")));
    }
    let actor = f
        .opt_actor("actor")?
        .unwrap_or_else(crate::service::default_actor);
    app.svc.check_stopped(&actor)?;
    let (m, svc) = (app.models.clone(), app.svc.clone());
    let out = tokio::task::spawn_blocking(move || {
        r#use::update(&m, &svc, &id, &actor).map(|l| listed(&m, &svc, &l))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    Ok(Json(out))
}

/// One picture of a look (a reference or its preview): a picture file in its folder, else 404.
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
            .ok_or_else(|| ApiError::not_found(format!("look {id} has no picture {file}")))?;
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

const INGREDIENTS: &[&str] = &["model", "addons", "style", "references", "defaults"];

async fn save(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    for k in b.as_object().into_iter().flat_map(|o| o.keys()) {
        if !matches!(k.as_str(), "name" | "from" | "overwrite" | "actor")
            && !INGREDIENTS.contains(&k.as_str())
        {
            return Err(ApiError::invalid(format!("{k}: Unrecognized key")));
        }
    }
    let actor = f
        .opt_actor("actor")?
        .unwrap_or_else(crate::service::default_actor);
    app.svc.check_stopped(&actor)?;
    let name = f.str("name")?;
    check_name(&name)?;
    let overwrite = f.opt_bool("overwrite")?.unwrap_or(false);
    let (m, svc) = (app.models.clone(), app.svc.clone());
    let draft = match f.raw("from") {
        Some(from) => {
            if let Some(k) = INGREDIENTS.iter().find(|k| f.raw(k).is_some()) {
                return Err(ApiError::invalid(format!(
                    "from: a look is saved from a card or from ingredients, not both (remove {k})"
                )));
            }
            let asset = Fields::at(from, "from")?.str("asset")?;
            from_card(&m, &svc, &asset)?
        }
        None => from_ingredients(&m, &svc, &b)?,
    };
    let home = m.paths.home.clone();
    let l = tokio::task::spawn_blocking(move || {
        store::save(&home, &name, draft, overwrite).map(|l| entry(&home, &l))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    changed(&app);
    Ok(Json(l))
}

/// Only the user deletes looks (like removing add-ons): an agent is refused.
async fn remove(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    if Fields::of(&b)?
        .opt_actor("actor")?
        .is_some_and(|a| a.kind == ActorKind::Agent)
    {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            "Forbidden",
            "Only the user deletes looks (in Settings › Models).",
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

fn check_name(name: &str) -> ApiResult<()> {
    let t = name.trim();
    if t.is_empty() {
        return Err(ApiError::invalid("name: a look needs a name"));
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

/// The picture of image asset `id` of the open project, checked; `what` names it in messages.
fn asset_picture(
    dir: &std::path::Path,
    state: &ProjectState,
    id: &str,
    what: &str,
) -> ApiResult<Picture> {
    let a = state
        .project
        .assets
        .get(id)
        .ok_or_else(|| ApiError::invalid(format!("{what}: no asset {id} in this project")))?;
    if a.kind != AssetKind::Image {
        return Err(ApiError::invalid(format!("{what}: {id} is not a picture")));
    }
    Picture::of(crate::import::resolve(dir, &a.path), what)
}

/// What a reference picture is to an add-on of `kind`.
fn ref_kind(kind: AddonKind) -> Option<RefKind> {
    match kind {
        AddonKind::Controlnet => Some(RefKind::Control),
        AddonKind::Ipadapter => Some(RefKind::Reference),
        AddonKind::Lora => None,
    }
}

/// The card of `asset`: its model, add-ons (strength, mode, part of the run), the pictures that guided them, its
/// inputs but the prompt, the seed and pictures, its style (a picture made with a look keeps the look's text); the
/// asset itself as the preview (a picture only).
fn from_card(m: &Models, svc: &ProjectService, asset: &str) -> ApiResult<Draft> {
    let card = crate::models::again::card_of(svc, asset)?;
    // A pipeline's card names code, not one model's settings: its `model` is only the first model the code declared.
    if card.pipeline.is_some() {
        return Err(ApiError::new(
            axum::http::StatusCode::BAD_REQUEST,
            "PipelineCard",
            format!(
                "{asset} was made by a pipeline: keep it as a technique (save_technique), not as a look."
            ),
        )
        .with_fields(json!({ "asset": asset, "whyCode": "pipelineCard" })));
    }
    let (dir, state) = svc.require()?;
    let mut references = Vec::new();
    let mut addons = Vec::new();
    for a in &card.addons {
        addons.push(LookAddon {
            id: a.id.clone(),
            strength: a.strength,
            mode: a.mode.clone(),
            start: a.start,
            end: a.end,
        });
        let Some(img) = a.image.as_deref() else {
            continue;
        };
        if !state.project.assets.contains_key(img) {
            return Err(ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "GuideMissing",
                format!(
                    "the picture {img} that guided the add-on {} is no longer in the project.",
                    a.id
                ),
            )
            .with_fields(json!({ "asset": img, "addon": a.id, "whyCode": "guideMissing" })));
        }
        let pic = asset_picture(&dir, &state, img, &format!("the picture of {}", a.id))?;
        let kind = ref_kind(a.kind).unwrap_or(RefKind::Reference);
        let control = (kind == RefKind::Control)
            .then(|| state.project.assets.get(img).and_then(control_snapshot))
            .flatten();
        references.push((pic, kind, Some(a.id.clone()), control));
    }
    let recipe = m.recipe(&card.model);
    let picture_input = |k: &str| {
        recipe
            .as_ref()
            .is_some_and(|r| r.inputs.iter().any(|i| i.id == k && i.kind == "asset"))
    };
    let defaults = card
        .inputs
        .iter()
        .filter(|(k, v)| {
            !matches!(k.as_str(), "prompt" | "seed")
                && !picture_input(k)
                && !v
                    .as_str()
                    .is_some_and(|s| state.project.assets.contains_key(s))
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let preview = state
        .project
        .assets
        .get(asset)
        .filter(|a| a.kind == AssetKind::Image)
        .and_then(|a| Picture::of(crate::import::resolve(&dir, &a.path), "preview").ok());
    Ok(Draft {
        model: card.model.clone(),
        addons,
        style: card.style.clone().unwrap_or_default(),
        references,
        defaults,
        preview,
        from: Some(LookFrom {
            asset: asset.to_string(),
        }),
    })
}

/// An add-on as ingredients name it: its id and, optionally, how it is used (pictures are `references`).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AddonIn {
    id: String,
    #[serde(default)]
    strength: Option<f64>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    start: Option<f64>,
    #[serde(default)]
    end: Option<f64>,
}

/// A reference as ingredients name it: an asset id, or `{asset, addon?}`.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RefIn {
    Id(String),
    Full {
        asset: String,
        #[serde(default)]
        addon: Option<String>,
    },
}

/// Ingredients: the model (one this OVS knows), installed add-ons (a strength given or the kind's default, in range),
/// a style, pictures of the open project, defaults that are inputs of the model (the prompt and seed are dropped).
fn from_ingredients(m: &Models, svc: &ProjectService, b: &Value) -> ApiResult<Draft> {
    let f = Fields::of(b)?;
    let model = f.str("model")?;
    let recipe = m
        .recipe(&model)
        .ok_or_else(|| ApiError::invalid(format!("model: no model {model} in OVS")))?;
    let mut addons = Vec::new();
    let mut kinds = Vec::new();
    let given: Vec<AddonIn> = match b.get("addons") {
        None | Some(Value::Null) => vec![],
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|e| ApiError::invalid(format!("addons: {e}")))?,
    };
    for (i, a) in given.into_iter().enumerate() {
        let at = format!("addons[{i}]");
        let rec = m.addon(&a.id).ok_or_else(|| {
            ApiError::invalid(format!("{at}: the add-on {} is not installed", a.id))
        })?;
        let (default, top) = match rec.kind {
            AddonKind::Lora => (1.0, 2.0),
            AddonKind::Controlnet => (0.8, 2.0),
            AddonKind::Ipadapter => (0.6, 1.0),
        };
        let strength = a.strength.unwrap_or(default);
        if !(0.0..=top).contains(&strength) {
            return Err(ApiError::invalid(format!(
                "{at}.strength: 0 to {top} for {}",
                a.id
            )));
        }
        for (k, x) in [("start", a.start), ("end", a.end)] {
            if x.is_some_and(|x| !(0.0..=1.0).contains(&x)) {
                return Err(ApiError::invalid(format!("{at}.{k}: 0 to 1")));
            }
        }
        kinds.push((a.id.clone(), rec.kind));
        addons.push(LookAddon {
            id: a.id,
            strength,
            mode: a.mode,
            start: a.start,
            end: a.end,
        });
    }
    let style = match b.get("style") {
        None | Some(Value::Null) => LookStyle::default(),
        Some(v) => {
            let s = Fields::at(v, "style")?;
            if let Some(k) = v
                .as_object()
                .into_iter()
                .flat_map(|o| o.keys())
                .find(|k| *k != "before" && *k != "after")
            {
                return Err(ApiError::invalid(format!(
                    "style.{k}: Unrecognized key (before, after)"
                )));
            }
            let text = |k: &str| -> ApiResult<Option<String>> {
                let t = s.opt_str_len(k, 0, Some(MAX_STYLE))?;
                Ok(t.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()))
            };
            LookStyle {
                before: text("before")?,
                after: text("after")?,
            }
        }
    };
    let refs: Vec<RefIn> = match b.get("references") {
        None | Some(Value::Null) => vec![],
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| {
            ApiError::invalid(format!("references: asset ids, or {{asset, addon?}} ({e})"))
        })?,
    };
    let mut references: Vec<(Picture, RefKind, Option<String>, Option<Value>)> = Vec::new();
    if !refs.is_empty() {
        let (dir, state) = svc.require()?;
        for (i, r) in refs.into_iter().enumerate() {
            let at = format!("references[{i}]");
            let (asset, addon) = match r {
                RefIn::Id(a) => (a, None),
                RefIn::Full { asset, addon } => (asset, addon),
            };
            let pic = asset_picture(&dir, &state, &asset, &at)?;
            let (kind, addon) = match addon {
                Some(id) => {
                    let k = kinds
                        .iter()
                        .find(|(a, _)| *a == id)
                        .and_then(|(_, k)| ref_kind(*k))
                        .ok_or_else(|| {
                            ApiError::invalid(format!(
                                "{at}.addon: {id} is not a ControlNet or IP-Adapter of this look"
                            ))
                        })?;
                    (k, id)
                }
                None => {
                    let control = state
                        .project
                        .assets
                        .get(&asset)
                        .is_some_and(|a| a.role.as_deref() == Some("control"));
                    let kind = if control {
                        RefKind::Control
                    } else {
                        RefKind::Reference
                    };
                    // The one add-on of the look that takes such a picture: none or two is refused, so what the look
                    // shows is what it runs.
                    let takers: Vec<&String> = kinds
                        .iter()
                        .filter(|(_, k)| ref_kind(*k) == Some(kind))
                        .map(|(a, _)| a)
                        .collect();
                    let what = match kind {
                        RefKind::Control => "a ControlNet",
                        RefKind::Reference => "an IP-Adapter",
                    };
                    match takers.as_slice() {
                        [one] => (kind, (*one).clone()),
                        [] => {
                            return Err(ApiError::invalid(format!(
                                "{at}: no ControlNet or IP-Adapter among addons takes this picture (add {what} to \
                                 addons, or leave the picture out)"
                            )));
                        }
                        [a, b, ..] => {
                            return Err(ApiError::invalid(format!(
                                "{at}: {a} and {b} could both take this picture: name one with {{asset, addon}}"
                            )));
                        }
                    }
                }
            };
            // One picture per add-on: a second would never be used.
            if let Some(j) = references
                .iter()
                .position(|r| r.2.as_deref() == Some(addon.as_str()))
            {
                return Err(ApiError::invalid(format!(
                    "{at}.addon: {addon} already takes references[{j}] (one picture each)"
                )));
            }
            let control = (kind == RefKind::Control)
                .then(|| state.project.assets.get(&asset).and_then(control_snapshot))
                .flatten();
            references.push((pic, kind, Some(addon), control));
        }
    }
    let mut defaults = Map::new();
    if let Some(v) = b.get("defaults").filter(|v| !v.is_null()) {
        let Value::Object(d) = v else {
            return Err(ApiError::invalid("defaults: Expected object"));
        };
        for (k, x) in d {
            if matches!(k.as_str(), "prompt" | "seed") {
                continue;
            }
            match recipe.inputs.iter().find(|i| i.id == *k) {
                Some(i) if i.kind != "asset" => {
                    defaults.insert(k.clone(), x.clone());
                }
                Some(_) => {
                    return Err(ApiError::invalid(format!(
                        "defaults.{k}: a picture is a reference, not a default"
                    )));
                }
                None => {
                    return Err(ApiError::invalid(format!(
                        "defaults.{k}: not an input of {}",
                        recipe.name
                    )));
                }
            }
        }
    }
    Ok(Draft {
        model,
        addons,
        style,
        references,
        defaults,
        preview: None,
        from: None,
    })
}
