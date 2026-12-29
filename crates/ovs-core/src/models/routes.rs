//! `/api/models` (list with status, install, remove), `/api/generate` and `/api/recipes/again`.
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use super::allowed::or_ask;
use super::{again, generate, install, status_json};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::JobSpec;
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::default_actor;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/models", get(list))
        .route("/api/models/engine", get(engine_status))
        .route("/api/models/engine/free", post(engine_free))
        .route("/api/models/{id}/install", post(install_model))
        .route("/api/models/{id}/try", post(try_model))
        .route("/api/models/{id}/runs", get(runs_here))
        .route("/api/models/{id}/guide", axum::routing::put(set_guide))
        .route("/api/models/{id}", axum::routing::delete(remove_model))
        .route("/api/generate", post(generate_media))
        .route("/api/recipes/again", post(make_again))
        .route("/api/models/store", get(store_list))
        .route("/api/models/hf/install", post(hf_install))
        .route("/api/models/hf/inspect", get(hf_inspect))
        .route("/api/models/documents", get(documents))
        .route("/api/models/documents/text", get(document))
        .route("/api/models/registry/refresh", post(registry_refresh))
        .route("/api/models/updates", get(updates))
        .route("/api/models/approvals", get(approvals))
        .route("/api/models/approvals/{id}", post(decide))
        .route("/api/models/agent", post(write_model))
        .route("/api/models/families/agent", post(write_family))
        .route("/api/addons", get(addons_list))
        .route("/api/addons/hf", get(addons_hf))
        .route("/api/addons/hf/preview", get(addons_preview))
        .route("/api/addons/install", post(addons_install))
        .route("/api/addons/import", post(addons_import))
        .route("/api/addons/{id}", axum::routing::delete(addons_remove))
        .route("/api/addons/{id}/preview", get(addon_saved_preview))
}

type J = ApiResult<Json<Value>>;

/// The engine: `{running, parts[{family, part, variant, place, gb}], vramFreeGb, ramGb, busy?}`.
async fn engine_status(State(app): State<AppState>) -> J {
    Ok(Json(app.models.engines.status().await))
}

/// "Free GPU memory": the engine drops its parts and quits; its status after.
async fn engine_free(State(app): State<AppState>) -> J {
    if app.models.engines.installing() {
        return Err(crate::errors::ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "Busy",
            "A model is being installed; try again when it finishes.",
        ));
    }
    if !app.models.engines.try_free().await {
        return Err(crate::errors::ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "Busy",
            "A generation is running; free GPU memory when it ends.",
        ));
    }
    Ok(Json(app.models.engines.status().await))
}

/// `?source=&q=&capability=&runsHere=1&commercial=1&verifiedOnly=1` → `{system, cards, hfError?}`.
async fn store_list(State(app): State<AppState>, uri: axum::http::Uri) -> J {
    let q = crate::routes::Query::of(&uri);
    let text = |k: &str| -> ApiResult<Option<String>> { Ok(q.get(k)?.filter(|s| !s.is_empty())) };
    let on =
        |k: &str| -> ApiResult<bool> { Ok(q.get(k)?.is_some_and(|v| v == "1" || v == "true")) };
    let query = super::store::StoreQuery {
        source: text("source")?,
        q: text("q")?.unwrap_or_default(),
        capability: text("capability")?,
        runs_here: on("runsHere")?,
        commercial: on("commercial")?,
        verified_only: on("verifiedOnly")?,
        no_hf: on("noHf")?,
        page: text("page")?
            .and_then(|p| p.parse().ok())
            .unwrap_or(0)
            .min(50),
        sort: super::hub::Sort::parse(text("sort")?.as_deref()),
    };
    // The collection's list comes when the library is looked at and it is a day old: a person sees what is here at once
    // and is told more is coming; an agent (`wait`) gets it with the answer.
    let coming = super::registry::refresh_when_due(&app.models, on("wait")?).await;
    let mut out = super::store::store(&app.models, &query).await;
    if let Some(list) = super::collection::about_list(&app.models, coming) {
        out["list"] = list;
    }
    Ok(Json(out))
}

/// The newer versions of installed models that wait for the user ([`super::collection::Update`]). Asks nobody.
async fn updates(State(app): State<AppState>) -> J {
    // An entry is this PC's build of it: the card must be known.
    let _ = app.models.gpu().await;
    let m = app.models.clone();
    let list = tokio::task::spawn_blocking(move || super::collection::updates(&m))
        .await
        .map_err(|e| crate::errors::ApiError::internal(e.to_string()))?;
    Ok(Json(json!(list)))
}

/// The installed add-ons and the verified ones not installed: `[{...record, label, installed, verified, blocked?}]`.
async fn addons_list(State(app): State<AppState>) -> J {
    let m = app.models.clone();
    let list = tokio::task::spawn_blocking(move || super::addon_store::list(&m))
        .await
        .map_err(|e| crate::errors::ApiError::internal(e.to_string()))?;
    Ok(Json(Value::Array(list)))
}

/// `?family=&kind=&q=` → the add-on cards ([`super::addon_store::AddonCard`]) for what the family takes.
async fn addons_hf(State(app): State<AppState>, uri: axum::http::Uri) -> J {
    use super::addons::AddonKind;
    let q = crate::routes::Query::of(&uri);
    let family = q
        .get("family")?
        .filter(|s| !s.is_empty())
        .ok_or_else(|| crate::errors::ApiError::invalid("family: Required"))?;
    let kind = match q.get("kind")?.filter(|s| !s.is_empty()).as_deref() {
        None => None,
        Some("lora") => Some(AddonKind::Lora),
        Some("controlnet") => Some(AddonKind::Controlnet),
        Some("ipadapter") => Some(AddonKind::Ipadapter),
        Some(o) => {
            return Err(crate::errors::ApiError::invalid(format!(
                "kind: Expected lora | controlnet | ipadapter, received '{o}'"
            )));
        }
    };
    let text = q.get("q")?.unwrap_or_default();
    let cards = super::addon_store::addon_cards(&app.models, &family, kind, &text).await?;
    Ok(Json(json!(cards)))
}

/// `?repo=org/name` → the repository's first small picture, as the picture.
async fn addons_preview(
    State(app): State<AppState>,
    uri: axum::http::Uri,
) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse;
    let q = crate::routes::Query::of(&uri);
    let repo = q
        .get("repo")?
        .filter(|s| !s.is_empty())
        .ok_or_else(|| crate::errors::ApiError::invalid("repo: Required"))?;
    let (bytes, content_type) = super::addon_store::preview(&app.models, &repo).await?;
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, content_type),
            (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response())
}

/// An installed add-on's saved preview picture (`preview.<ext>` in its folder). 404 when it has none; 403 for an adult
/// add-on while Settings does not show them.
async fn addon_saved_preview(
    State(app): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse;
    let m = app.models.clone();
    let (bytes, ct) =
        tokio::task::spawn_blocking(move || super::addon_install::saved_preview(&m, &id))
            .await
            .map_err(|e| crate::errors::ApiError::internal(e.to_string()))??;
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, ct),
            (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response())
}

fn addon_kind(s: &str) -> ApiResult<super::addons::AddonKind> {
    use super::addons::AddonKind;
    match s {
        "lora" => Ok(AddonKind::Lora),
        "controlnet" => Ok(AddonKind::Controlnet),
        "ipadapter" => Ok(AddonKind::Ipadapter),
        o => Err(crate::errors::ApiError::invalid(format!(
            "kind: Expected lora | controlnet | ipadapter, received '{o}'"
        ))),
    }
}

/// `{repo?, verified?, file?, family, actor?}` → the install job, or 409 `NeedsApproval` (an agent's request went to
/// the user), `AddonRefused` (`whyCode`), `NeedsFile` (`choices`), `AlreadyInstalled`, `Blocked`, `ModelNotInstalled`;
/// 403 `AdultOff`.
async fn addons_install(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let req = super::addon_install::AddonInstall {
        repo: f.opt_str("repo")?.filter(|s| !s.is_empty()),
        verified: f.opt_str("verified")?.filter(|s| !s.is_empty()),
        file: f.opt_str("file")?.filter(|s| !s.is_empty()),
        family: f.str("family")?,
    };
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let done = super::addon_install::install_addon(app.models.clone(), &app.svc, req, &actor).await;
    Ok(Json(json!(or_ask(&app, done).await?)))
}

/// Only the user adds or removes add-ons themselves: an agent asks to install one instead.
fn user_only(f: &Fields, what: &str) -> ApiResult<()> {
    if f.opt_actor("actor")?
        .is_some_and(|a| a.kind == ovs_project::ActorKind::Agent)
    {
        return Err(crate::errors::ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            "Forbidden",
            format!("Only the user {what} add-ons (in the model library)."),
        ));
    }
    Ok(())
}

/// `{path, kind, family, licence?, actor?}` → the add-on's record (a LoRA from the user's disk, copied in). The user
/// only: an agent is refused (403) before anything on disk is read.
async fn addons_import(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    user_only(&f, "adds files as")?;
    let path = f.str("path")?;
    let kind = addon_kind(&f.str("kind")?)?;
    let family = f.str("family")?;
    let licence = f.opt_str("licence")?;
    let a = super::addon_install::import_addon(
        app.models.clone(),
        std::path::Path::new(&path),
        kind,
        &family,
        licence.as_deref(),
    )
    .await?;
    Ok(Json(json!(a)))
}

/// `{actor?}` → removes an installed add-on (the user only: an agent gets 403). The engine stops first (it may hold a
/// ControlNet's files open); refused with `Busy` while a generation runs.
async fn addons_remove(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    user_only(&Fields::of(&b)?, "removes")?;
    super::addon_install::removable(&app.models, &id)?;
    let hold = app
        .models
        .engines
        .try_hold_stopped(|| eprintln!("Stopping the engine to remove the add-on {id}…"))
        .await
        .ok_or_else(|| {
            crate::errors::ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "Busy",
                "A generation is running; remove the add-on when it ends.",
            )
        })?;
    let (m, rid) = (app.models.clone(), id.clone());
    let removed = tokio::task::spawn_blocking(move || {
        let _hold = hold;
        super::addon_install::remove_addon(&m, &rid)
    })
    .await;
    removed.map_err(|e| crate::errors::ApiError::internal(e.to_string()))??;
    Ok(Json(json!({ "removed": id })))
}

/// Fetches the verified list now (`OVS_REGISTRY_URL`); `{count}`.
async fn registry_refresh(State(app): State<AppState>) -> J {
    let Some(url) = super::registry::registry_url() else {
        return Err(crate::errors::ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "NoRegistry",
            "No online model list is set up (OVS_REGISTRY_URL); the list that came with OVS is used.",
        ));
    };
    let n = super::registry::refresh(&app.models, &url)
        .await
        .map_err(|e| {
            crate::errors::ApiError::new(
                axum::http::StatusCode::BAD_GATEWAY,
                "RegistryUnavailable",
                e,
            )
        })?;
    Ok(Json(json!({ "count": n })))
}

/// `{repo, version?, allowCode?, actor?}` → the install job. `version`: of a repository OVS makes a family of, the
/// inspection's id of the version to install (none: the one this PC would take).
async fn hf_install(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let repo = f.str("repo")?;
    let version = f.opt_str("version")?;
    let allow = f.opt_bool("allowCode")?.unwrap_or(false);
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let done = super::store::hf_install(
        app.models.clone(),
        &app.svc,
        &repo,
        allow,
        &actor,
        None,
        version.as_deref(),
    )
    .await;
    Ok(Json(json!(or_ask(&app, done).await?)))
}

/// `?repo=org/name` → the repository inspected for this PC: `{repo, connect, why, task, versions, best, license,
/// commercial, gated}`. A gated repository with no account, or terms not accepted, answers 409 with what to do.
async fn hf_inspect(State(app): State<AppState>, uri: axum::http::Uri) -> J {
    let repo = crate::routes::Query::of(&uri)
        .get("repo")?
        .unwrap_or_default();
    if !super::store::plain_repo(&repo) {
        return Err(crate::errors::ApiError::invalid(format!(
            "{repo:?} is not a Hugging Face model id (org/name)"
        )));
    }
    let i = super::inspect::inspect(app.models.clone(), &repo)
        .await
        .map_err(|e| e.into_api("HubUnavailable"))?;
    Ok(Json(json!(i)))
}

/// `?model=` or `?repo=` → `{documents: [{url, title, needed, characters?, left?}]}`: what its makers wrote about using it
/// ([`super::documents`]).
async fn documents(State(app): State<AppState>, uri: axum::http::Uri) -> J {
    let q = crate::routes::Query::of(&uri);
    let repo = match q.get("model")?.filter(|m| !m.is_empty()) {
        Some(id) => {
            let r = app
                .models
                .recipe(&id)
                .or_else(|| super::agent::next_recipe(&app.models.paths, &id).map(|(r, _)| r))
                .ok_or_else(|| ApiError::not_found(format!("model {id} not found")))?;
            match super::makers_repo(&r) {
                Some(r) => r.to_string(),
                None => return Ok(Json(json!({ "documents": [] }))),
            }
        }
        None => q.get("repo")?.unwrap_or_default(),
    };
    if !super::store::plain_repo(&repo) {
        return Err(ApiError::invalid(format!(
            "{repo:?} is not a Hugging Face model id (org/name)"
        )));
    }
    let docs = app.models.documents(&repo).await;
    let docs =
        docs.map_err(|e| ApiError::new(axum::http::StatusCode::BAD_GATEWAY, "HubUnavailable", e))?;
    Ok(Json(json!({ "documents": app.models.shown(&docs) })))
}

/// `?url=&part=` → one part of a document as it stands: `{url, part, parts, text, left}`.
async fn document(State(app): State<AppState>, uri: axum::http::Uri) -> J {
    let q = crate::routes::Query::of(&uri);
    let url = q.get("url")?.unwrap_or_default();
    let part = match q.get("part")?.filter(|p| !p.is_empty()) {
        None => 1,
        Some(p) => p
            .parse()
            .map_err(|_| ApiError::invalid("part: a number from 1"))?,
    };
    let given = app.models.document(&url, part).await;
    Ok(Json(json!(given.map_err(ApiError::invalid)?)))
}

/// The agents' install requests waiting for the user: `{approvals: [...]}`.
async fn approvals(State(app): State<AppState>) -> J {
    Ok(Json(
        json!({ "approvals": super::store::approvals(&app.models) }),
    ))
}

/// `{approve}` → the install job when approved, else `{declined: true}`.
async fn decide(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    let approve = Fields::of(&b)?.opt_bool("approve")?.unwrap_or(false);
    match super::allowed::answer(&app, &id, approve).await? {
        Some(job) => Ok(Json(json!(job))),
        None => Ok(Json(json!({ "declined": true }))),
    }
}

/// The `notes` of a model being written, checked against its recipe's inputs before anything else happens. A new model,
/// and one brought up to newer rules, says what its connection leaves out.
async fn notes_given(
    app: &AppState,
    b: &Value,
) -> Result<Option<(String, super::notes::Notes)>, ApiError> {
    let id = b["recipe"]["id"].as_str().unwrap_or_default();
    let there = match app.models.recipe(id) {
        Some(r) => app.models.rules_behind(&r).is_empty(),
        None => super::agent::next_recipe(&app.models.paths, id).is_some(),
    };
    if !there && !super::notes::says_what_it_leaves_out(&b["notes"]) {
        return Err(ApiError::invalid(super::notes::SAY_LEAVES_OUT));
    }
    let Some(given) = b.get("notes").filter(|n| !n.is_null()) else {
        return Ok(None);
    };
    let r = &b["recipe"];
    let id = r["id"].as_str().unwrap_or_default().to_string();
    let inputs: Vec<&str> = r["inputs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| i["id"].as_str())
        .collect();
    let now = super::notes::read(&app.models.paths, &id);
    let n = super::notes::patched(now, given, &inputs).map_err(ApiError::invalid)?;
    let repo = r["files"][0]["repo"].as_str();
    let repo = repo.filter(|r| super::store::plain_repo(r));
    Ok(Some((id, app.models.check_notes(repo, n).await.0)))
}

/// Saves them once the model was taken: its job started, or the user is asked.
fn save_notes<T>(
    app: &AppState,
    notes: Option<(String, super::notes::Notes)>,
    done: &Result<T, ApiError>,
) -> Result<(), ApiError> {
    let taken = done
        .as_ref()
        .err()
        .is_none_or(|e| e.code == "NeedsApproval");
    match notes.filter(|_| taken) {
        Some((id, n)) => super::notes::save(&app.models.paths, &id, &n)
            .map_err(|e| ApiError::internal(format!("the notes could not be saved: {e}"))),
        None => Ok(()),
    }
}

/// What a model being written answers: its job, with the `note` to pass on.
async fn submitted(
    app: &AppState,
    done: Result<(crate::jobs::Job, Option<String>), ApiError>,
) -> J {
    let (done, note) = match done {
        Ok((job, note)) => (Ok(job), note.map(Value::String)),
        Err(e) => {
            let note = e.fields.as_deref().and_then(|f| f.get("note")).cloned();
            (Err(e), note)
        }
    };
    let mut v = json!(or_ask(app, done).await?);
    if let Some(n) = note {
        v["note"] = n;
    }
    Ok(Json(v))
}

/// `write_model`: `{recipe, adapter, example, notes?, actor}` → the install-and-try job, or 409 `NeedsApproval` (the user is
/// asked first), `Stopped`, `NeedsAccount`; 400 `Invalid` with what to fix.
async fn write_model(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let adapter = f.str("adapter")?;
    let example = b
        .get("example")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let recipe = b.get("recipe").cloned().unwrap_or(Value::Null);
    let notes = notes_given(&app, &b).await?;
    let s = super::agent::Submitted {
        recipe,
        adapter,
        example,
    };
    let done = super::agent::submit(app.models.clone(), &app.svc, s, &actor).await;
    save_notes(&app, notes, &done)?;
    submitted(&app, done.map(|d| (d.job, d.note))).await
}

/// `write_family`: `{family, familyPy, recipe, example, notes?, actor}` → the install-and-trial job, or 409 `NeedsApproval`
/// (the user is asked first), `Stopped`, `NeedsAccount`; 400 `Invalid` with what to fix.
async fn write_family(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let family_py = f.str("familyPy")?;
    let example = b
        .get("example")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let notes = notes_given(&app, &b).await?;
    let s = super::agent_family::FamilySubmitted {
        family: b.get("family").cloned().unwrap_or(Value::Null),
        family_py,
        recipe: b.get("recipe").cloned().unwrap_or(Value::Null),
        example,
    };
    let done = super::agent_family::submit(app.models.clone(), &app.svc, s, &actor).await;
    save_notes(&app, notes, &done)?;
    submitted(&app, done.map(|d| (d.job, d.note))).await
}

async fn list(State(app): State<AppState>) -> J {
    let (gpu, list) = app.models.list().await;
    let at = super::folder::place(&app.home);
    let dir = at.folder().map(Into::into);
    let dir = dir.unwrap_or_else(|| app.models.paths.models());
    let mut v = status_json(&gpu, &list, &dir);
    let m = app.models.clone();
    v["storage"] = tokio::task::spawn_blocking(move || {
        let s = super::folder_routes::status_of(&m.paths.home);
        json!({
            "folder": s["folder"],
            "there": s["there"],
            "moving": s["moving"],
            "freeGb": (super::storage::free(&m).0 as f64 / 107_374_182.4).round() / 10.0,
        })
    })
    .await
    .unwrap_or_default();
    Ok(Json(v))
}

/// `PUT /api/models/{id}/guide {notes}`: what the maker's documents say about the model (`set_model_guide`): an object's
/// fields replace those of the saved notes, a text is how to prompt it, an empty text clears everything
/// ([`super::notes`]).
async fn set_guide(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    let given = b.get("notes").cloned().unwrap_or(Value::Null);
    match app.models.set_notes(&id, &given).await {
        Err(None) => Err(ApiError::not_found(format!("model {id} not found"))),
        Err(Some(e)) => Err(ApiError::invalid(e)),
        Ok((n, odd)) => Ok(Json(json!({
            "model": id, "promptNotes": n.prompting, "notes": n, "notQuoted": odd,
        }))),
    }
}

/// Which variant of each part a run takes here, beside the ones installed by choice ([`super::Models::runs_here`]).
async fn runs_here(State(app): State<AppState>, Path(id): Path<String>) -> J {
    app.models
        .runs_here(&id)
        .await
        .map(Json)
        .ok_or_else(|| crate::errors::ApiError::not_found(format!("model {id} not found")))
}

/// Starts the install job (or returns the one already running for this model).
/// `{actor?, version?}`: the install follows the model's verdict here; agents install only what OVS verified.
async fn install_model(State(app): State<AppState>, Path(id): Path<String>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let update = f.opt_bool("update")?;
    let version = f.opt_str("version")?;
    let m = app.models.clone();
    if update == Some(true) {
        let job = super::collection::take_update(m, &app.svc, &id, &actor).await?;
        return Ok(Json(json!(job)));
    }
    // An entry of the collection is this PC's build of it: the card must be known.
    let _ = m.gpu().await;
    let r = m
        .recipe(&id)
        .ok_or_else(|| crate::errors::ApiError::not_found(format!("model {id} not found")))?;
    let r = match version {
        Some(v) => super::collection::in_version(&m, &r, &v).await?,
        None => r,
    };
    let checked = match super::store::check_install(&m, &r, &actor).await {
        Ok(()) => super::collection::check_install(&m, &r),
        no => no,
    };
    let done = checked.map(|()| super::collection::start_install(m, &app.svc, r));
    Ok(Json(json!(or_ask(&app, done).await?)))
}

/// Tries an installed model once, small ([`super::trial::start`]): the job.
async fn try_model(State(app): State<AppState>, Path(id): Path<String>) -> J {
    let job = super::trial::start(app.models.clone(), &app.svc, &id).await?;
    Ok(Json(json!(job)))
}

async fn remove_model(State(app): State<AppState>, Path(id): Path<String>) -> J {
    // Deleting a model's environment and files can take seconds (gigabytes): off the async workers.
    // The hold keeps a generation from starting an engine until the files are gone.
    // A family that never worked, while its install-and-trial job runs (downloading or trying): not now.
    if super::agent_family::unfinished(&app.models.paths, &id)
        && super::agent::running(&app.models, app.svc.jobs(), &id).is_some()
    {
        return Err(crate::errors::ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "Busy",
            format!("{id} is being installed and tried; remove it when that job ends."),
        ));
    }
    let hold = install::stop_engine_to_remove(&app.models, &id).await?;
    let (m, rid) = (app.models.clone(), id.clone());
    // The hold moves into the closure: it lasts as long as the deletion, even if this handler is dropped.
    let removed = tokio::task::spawn_blocking(move || {
        let _hold = hold;
        install::remove(&m, &rid)?;
        // No job that may download, here or in another OVS. One that starts now writes nothing into the store.
        if super::folder_routes::busy(&app).is_none() && !app.crash.others_now() {
            super::storage::sweep(&m.paths.hf().join("hub"));
        }
        Ok::<_, crate::errors::ApiError>(())
    })
    .await;
    removed.map_err(|e| crate::errors::ApiError::internal(e.to_string()))??;
    Ok(Json(json!({ "removed": id })))
}

/// `{model, inputs, addons?: [{id, strength?, image?, mode?, start?, end?}], actor?, runId?}` → the generate job (its result names the new assets, or the captions added).
/// For a speech model: `sequence` (an id) puts the captions there and not on the open one, `clips` (item ids) only on
/// those clips; `typed` (`replace` or `newTrack`) says what becomes of captions somebody typed there (those a model
/// wrote are replaced anyway); `wordsOf` (a caption track): no new captions, the lines there get the times of their words;
/// `wordsOf: "file"`: nothing goes on the timeline, the file's words are kept for `GET /api/media/said`; `"ums"`: the same,
/// with the ums, for `GET /api/audio/pauses`.
///
/// With a look (stage 3b): `{look, model? (the look's), inputs, addons?, withoutMissing?, actor?, runId?}` → the job
/// and `look: {id, version, pins, note?, without?, notExact?, familyChanged?}` ([`crate::looks::r#use`]).
async fn generate_media(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let look = f.opt_str("look")?;
    let without_missing = f.opt_bool("withoutMissing")?;
    // `false` asks nothing: only `true` needs a look.
    if look.is_none() && without_missing == Some(true) {
        return Err(crate::errors::ApiError::invalid(
            "withoutMissing: only with a look",
        ));
    }
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    let takes = match b.get("takes") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0)),
    };
    if look.is_some() && takes.is_some() {
        return Err(ApiError::invalid(
            "takes: not with a look (make its result again with mode more)",
        ));
    }
    if let Some(look) = look {
        let ask = crate::looks::r#use::Ask {
            look,
            model: f.opt_str("model")?,
            inputs: b
                .get("inputs")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            addons: match b.get("addons") {
                None | Some(Value::Null) => vec![],
                Some(v) => serde_json::from_value(v.clone())
                    .map_err(|e| crate::errors::ApiError::invalid(format!("addons: {e}")))?,
            },
            without_missing: without_missing.unwrap_or(false),
            actor: actor.clone(),
            run_id: f.opt_str("runId")?,
        };
        app.svc.check_stopped(&actor)?;
        let (req, info) = crate::looks::r#use::prepare(&app.models, &app.svc, ask).await?;
        let mut out = json!(start_generate(&app, req));
        out["look"] = info;
        return Ok(Json(out));
    }
    let id = f.str("model")?;
    let inputs = b
        .get("inputs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let run_id = f.opt_str("runId")?;
    let addons: Vec<generate::AddonUse> = match b.get("addons") {
        None | Some(Value::Null) => vec![],
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|e| crate::errors::ApiError::invalid(format!("addons: {e}")))?,
    };
    app.svc.check_stopped(&actor)?;
    if let Some(n) = takes {
        // Every take is checked before the first starts.
        let reqs = again::takes(&app.models, &id, &inputs, n)?
            .iter()
            .map(|i| {
                let (actor, run_id) = (actor.clone(), run_id.clone());
                generate::prepare(&app.models, &app.svc, &id, i, &addons, actor, run_id)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let jobs: Vec<_> = reqs.into_iter().map(|r| start_generate(&app, r)).collect();
        return Ok(Json(json!({ "jobs": jobs })));
    }
    let mut req = generate::prepare(&app.models, &app.svc, &id, &inputs, &addons, actor, run_id)?;
    let clips = match b.get("clips") {
        None | Some(Value::Null) => vec![],
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|_| crate::errors::ApiError::invalid("clips: Expected a list of item ids"))?,
    };
    req.captions = super::captions::CaptionsAt {
        words_of: f.opt_str("wordsOf")?,
        sequence: f.opt_str("sequence")?,
        clips,
        typed: super::captions::Typed::of(f.opt_str("typed")?)?,
    };
    super::captions::check(&app.svc, &mut req)?;
    Ok(Json(json!(start_generate(&app, req))))
}

/// Queues one generation in the GPU lane.
fn start_generate(app: &AppState, req: generate::Request) -> crate::jobs::Job {
    let (m, svc) = (app.models.clone(), app.svc.clone());
    let label = match summary(&req.recipe, &req.inputs) {
        s if s.is_empty() => req.recipe.name.clone(),
        s => format!("{}: {s}", req.recipe.name),
    };
    let subject = summary(&req.recipe, &req.inputs);
    let work = svc.require().ok().map(|(_, s)| {
        super::work::of_generation(&req.recipe, req.addons.len(), &req.card.inputs, &s.project)
    });
    let spec = JobSpec::new("generate", label, true, move |ctx| {
        generate::run(m, svc, req, ctx)
    })
    .about(subject);
    app.svc.jobs().add(match work {
        Some(w) => spec.work(w),
        None => spec,
    })
}

/// Make again (Decision 4): `{asset, mode: "exact" | "more" | "change", count?: 1..4 (more), inputs?: {..} (change),
/// allowNotExact?, actor?, runId?}` → `{jobs: [job], notExact?: {part: variant}}`, one generate job per picture (`more`:
/// `count`). Refusals (409, each with `whyCode`): `NoRecipe`, `ModelNotInstalled`, `AddonMissing`, `GuideMissing`,
/// `InputMissing`, `VariantMissing {part, variant, missing}`; a generation's own (`AddonRefused`, `Invalid`) too.
/// A pipeline card (stage 3c) starts `pipeline` jobs, its `notExact` per model (`{model: {part: variant}}`) and its
/// `VariantMissing` naming the `model` too; a pipeline's own refusals apply, `PipelineImports` too, and 409 `CardInvalid {asset}` when the
/// card's `sha256` is not its code's. A technique's card answers `technique {id, version, note?}` too (`note:
/// "versionGone"` when that version is no longer kept and the card's own code runs).
async fn make_again(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    let mode = match f.str("mode")?.as_str() {
        "exact" => super::recipe_card::AgainMode::Exact,
        "more" => super::recipe_card::AgainMode::More,
        "change" => super::recipe_card::AgainMode::Change,
        other => {
            return Err(crate::errors::ApiError::invalid(format!(
                "mode: Invalid enum value. Expected 'exact' | 'more' | 'change', received '{other}'"
            )));
        }
    };
    let count = match b.get("count") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| crate::errors::ApiError::invalid("count: a whole number, 1 to 4"))?,
        ),
    };
    let inputs = match b.get("inputs") {
        None | Some(Value::Null) => None,
        Some(Value::Object(o)) => Some(o.clone()),
        Some(_) => return Err(crate::errors::ApiError::invalid("inputs: Expected object")),
    };
    let ask = again::Ask {
        asset: f.str("asset")?,
        mode,
        count,
        inputs,
        allow_not_exact: f.opt_bool("allowNotExact")?.unwrap_or(false),
        actor: f.opt_actor("actor")?.unwrap_or_else(default_actor),
        run_id: f.opt_str("runId")?,
    };
    app.svc.check_stopped(&ask.actor)?;
    let plan = again::plan(&app.models, &app.svc, &ask)?;
    // One card is one code, however many runs of it are asked for.
    if let Some(req) = plan.pipelines.first() {
        crate::pipelines::imports::check(&app.models, req).await?;
    }
    let mut jobs: Vec<_> = plan
        .requests
        .into_iter()
        .map(|req| start_generate(&app, req))
        .collect();
    jobs.extend(
        plan.pipelines
            .into_iter()
            .map(|req| crate::pipelines::run::start(app.models.clone(), app.svc.clone(), req)),
    );
    let mut out = json!({ "jobs": jobs });
    if !plan.not_exact.is_empty() {
        out["notExact"] = json!(plan.not_exact);
    }
    if !plan.pipeline_not_exact.is_empty() {
        out["notExact"] = json!(plan.pipeline_not_exact);
    }
    if let Some(t) = &plan.technique {
        out["technique"] = json!(t);
    }
    Ok(Json(out))
}

/// A short label for the Jobs tab: the prompt, else the first words given (what a voice says), else the first file.
fn summary(r: &super::recipe::Recipe, inputs: &serde_json::Map<String, Value>) -> String {
    let words = |id: &str| inputs.get(id)?.as_str().filter(|s| !s.trim().is_empty());
    let mut texts = r.inputs.iter().filter(|i| i.kind == "text");
    let s = words("prompt")
        .or_else(|| texts.find_map(|i| words(&i.id)))
        .map(str::to_string)
        .or_else(|| {
            inputs.values().find_map(|v| {
                v.get("path")
                    .and_then(Value::as_str)
                    .map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string())
            })
        })
        .unwrap_or_default();
    let mut out: String = s.chars().take(48).collect();
    if s.chars().count() > 48 {
        out.push('…');
    }
    out
}
