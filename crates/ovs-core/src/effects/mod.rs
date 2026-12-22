//! Effect pages in the core (stage 3): the catalog, a page's source, copying an effect into the project, writing a
//! page and kept effects. Agents act with `actor` as for techniques; agent-written effects need no approval (the
//! user's call, 2026-12-10). Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages (Task 4).
//!
//! - `GET /api/effects` → `{builtin, kept, project}`, each a list of cards `{use, name, title, about, settings,
//!   alpha, ko?, i18n?, path?, id?, copyOf?, error?}` ([`catalog::effect_card`]); `use` is `builtin:<name>`, `kept:<id>` or
//!   the project path. A page whose header cannot be read is listed with `error` (the message). A project effect that
//!   holds the same bytes as a built-in or kept one has `copyOf` (that one's `use`), only while it does. No project
//!   open: `project` is empty.
//! - `GET /api/effects/source?use=` → `{use, source}` (a folder: its `index.html`).
//! - `POST /api/effects/use {use, actor?}` → `{path, header}`: a built-in or kept effect is copied into the project's
//!   `effects/` ([`catalog::use_in`]: the same bytes there are reused, other bytes take `<name>-2`); a project path
//!   answers itself. The page's header must be readable.
//! - `POST /api/effects/write {path, source, actor?}` → `{path, version, header}`: the page goes to
//!   `effects/<name>.html` or `effects/<name>/index.html` ([`catalog::page_target`]; a bare name goes under
//!   `effects/`, `.html` added), at most [`catalog::MAX_PAGE_BYTES`], its first line a header that parses; written
//!   through a temporary file. `path` is the effect's project path (a folder's page: the folder); `version` the
//!   written file's, as the watcher names it.
//! - `POST /api/effects/keep {path, actor?}` → the kept card; agents may keep.
//! - `DELETE /api/effects/kept/{id} {actor?}` → `{removed}`; an agent gets 403.
//!
//! A write, a copy, a keep and a removal send `{type: "effects"}`; a write also `{type: "effect", path, version}`
//! (the file), which the watcher ([`crate::scene_watch`]) sends for any change under `effects/`. Use, write and keep
//! are refused to agents after the user's Stop (409 `Stopped`).
//!
//! Writes and copies never go through a link (`effects/` or the effect's folder a junction or symbolic link: 400),
//! never replace a different file (a write and a `use` take one lock; a copy is put in place without replacing), and
//! never name a Windows device (`nul.html`, `CON`: 400, as every effect path). A file-system error is 500.
pub mod catalog;
pub mod store;

use std::path::Path;

use axum::extract::{Path as UrlPath, State};
use axum::http::Uri;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use ovs_project::effect_page::EffectHeader;
use ovs_project::{Actor, ActorKind};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::events::CoreEvent;
use crate::routes::{Body, Fields, Query, only};
use crate::server::AppState;
use crate::service::default_actor;
use catalog::Entry;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/effects", get(list))
        .route("/api/effects/source", get(source))
        .route("/api/effects/use", post(use_effect))
        .route("/api/effects/write", post(write))
        .route("/api/effects/keep", post(keep))
        .route("/api/effects/kept/{id}", delete(remove))
}

type J = ApiResult<Json<Value>>;

fn joined(e: tokio::task::JoinError) -> ApiError {
    ApiError::internal(e.to_string())
}

fn actor_of(app: &AppState, f: &Fields) -> ApiResult<Actor> {
    let actor = f.opt_actor("actor")?.unwrap_or_else(default_actor);
    app.svc.check_stopped(&actor)?;
    Ok(actor)
}

fn changed(app: &AppState) {
    app.svc.emit(&CoreEvent::Effects {});
}

/// The card of kept effect `k`.
fn kept_card(home: &Path, k: &store::Kept) -> Value {
    let dir = store::folder(home, &k.id).unwrap_or_else(|| store::kept_dir(home).join(&k.id));
    let mut c = catalog::effect_card(&dir, "page");
    c["name"] = json!(k.id);
    c["use"] = json!(format!("kept:{}", k.id));
    c["id"] = json!(k.id);
    c
}

/// What a `use` value names: a built-in, a kept effect or an effect of the open project (its project path).
enum Source {
    Builtin(Entry),
    Kept(Entry),
    Project(Entry),
}

impl Source {
    fn entry(&self) -> &Entry {
        match self {
            Source::Builtin(e) | Source::Kept(e) | Source::Project(e) => e,
        }
    }
}

/// Resolves `use`: `builtin:<name>` (a name the built-ins list has), `kept:<id>`, or a project path (a project must be
/// open). 404 when there is no such effect.
fn resolve(app: &AppState, what: &str) -> ApiResult<Source> {
    let none = || {
        ApiError::not_found(format!(
            "there is no effect {what} (list_effects lists them)"
        ))
    };
    if let Some(name) = what.strip_prefix("builtin:") {
        return catalog::builtin(&app.playbooks, name)
            .map(Source::Builtin)
            .ok_or_else(none);
    }
    if let Some(id) = what.strip_prefix("kept:") {
        let home = &app.models.paths.home;
        return store::get(home, id)
            .and_then(|k| store::entry(home, &k))
            .map(Source::Kept)
            .ok_or_else(none);
    }
    let (dir, _) = app.svc.require()?;
    catalog::project_entry(&dir, what).map(Source::Project)
}

fn header_of(e: &Entry, what: &str) -> ApiResult<EffectHeader> {
    catalog::read_header(&e.page()).map_err(|m| ApiError::invalid(format!("{what}: {m}")))
}

async fn list(State(app): State<AppState>) -> J {
    let home = app.models.paths.home.clone();
    let playbooks = app.playbooks.clone();
    let project = app.svc.dir();
    let out = tokio::task::spawn_blocking(move || {
        let listed = store::list(&home);
        let kept: Vec<Value> = listed.iter().map(|k| kept_card(&home, k)).collect();
        let project = match project.as_deref() {
            // What a project effect may be a copy of: every built-in and kept effect.
            Some(dir) => {
                let sources: Vec<(String, Entry)> = catalog::entries(&playbooks.join("effects"))
                    .into_iter()
                    .map(|e| (format!("builtin:{}", e.name), e))
                    .chain(listed.iter().filter_map(|k| {
                        store::entry(&home, k).map(|e| (format!("kept:{}", k.id), e))
                    }))
                    .collect();
                catalog::project_cards(dir, &sources)
            }
            None => Vec::new(),
        };
        json!({
            "builtin": catalog::builtin_cards(&playbooks),
            "kept": kept,
            "project": project,
        })
    })
    .await
    .map_err(joined)?;
    Ok(Json(out))
}

async fn source(State(app): State<AppState>, uri: Uri) -> J {
    let what = Query::of(&uri)
        .opt_str("use")?
        .ok_or_else(|| ApiError::invalid("use: Required"))?;
    let out = tokio::task::spawn_blocking(move || {
        let src = resolve(&app, &what)?;
        let text = catalog::read_page(&src.entry().page())
            .map_err(|m| ApiError::invalid(format!("{what}: {m}")))?;
        Ok::<_, ApiError>(json!({ "use": what, "source": text }))
    })
    .await
    .map_err(joined)??;
    Ok(Json(out))
}

async fn use_effect(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    only(&b, &["use", "actor"])?;
    actor_of(&app, &f)?;
    let what = f.str("use")?;
    let a = app.clone();
    let (path, header, made) = tokio::task::spawn_blocking(move || {
        let src = resolve(&a, &what)?;
        let header = header_of(src.entry(), &what)?;
        let (path, made) = match &src {
            Source::Project(e) => (e.project_path(), false),
            Source::Builtin(e) | Source::Kept(e) => {
                let (dir, _) = a.svc.require()?;
                catalog::use_in(&dir, e, &e.name)?
            }
        };
        Ok::<_, ApiError>((path, header, made))
    })
    .await
    .map_err(joined)??;
    if made {
        changed(&app);
    }
    Ok(Json(json!({ "path": path, "header": header })))
}

async fn write(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    only(&b, &["path", "source", "actor"])?;
    actor_of(&app, &f)?;
    let path = f.str("path")?;
    let text = f.any_str("source")?;
    let (dir, _) = app.svc.require()?;
    let (file, effect) = catalog::page_target(&path).map_err(ApiError::invalid)?;
    if text.len() as u64 > catalog::MAX_PAGE_BYTES {
        return Err(ApiError::invalid(format!(
            "source: the page is {} bytes; an effect page is at most {} KiB",
            text.len(),
            catalog::MAX_PAGE_BYTES >> 10
        )));
    }
    let header = ovs_project::effect_page::parse_effect_header(&text)
        .map_err(|m| ApiError::invalid(format!("source: {m}")))?;
    let (d, r, e) = (dir.clone(), file.clone(), effect.clone());
    // Written under the lock `use` takes; the version is the one the watcher names for this write, so a preview
    // reloads once.
    let version = tokio::task::spawn_blocking(move || {
        catalog::write_page(&d, &r, &e, &text)?;
        Ok::<_, ApiError>(crate::scene_watch::version_of(&d, &r))
    })
    .await
    .map_err(joined)??
    .unwrap_or_else(crate::jobs::random_uuid);
    app.svc.emit(&CoreEvent::Effect {
        path: file,
        version: version.clone(),
    });
    changed(&app);
    Ok(Json(
        json!({ "path": effect, "version": version, "header": header }),
    ))
}

async fn keep(State(app): State<AppState>, Body(b): Body) -> J {
    let f = Fields::of(&b)?;
    only(&b, &["path", "actor"])?;
    actor_of(&app, &f)?;
    let path = f.str("path")?;
    let (dir, _) = app.svc.require()?;
    let home = app.models.paths.home.clone();
    let card = tokio::task::spawn_blocking(move || {
        let e = catalog::project_entry(&dir, &path)?;
        let header = header_of(&e, &path)?;
        let k = store::keep(&home, &e, &header.title, &e.project_path())?;
        Ok::<_, ApiError>(kept_card(&home, &k))
    })
    .await
    .map_err(joined)??;
    changed(&app);
    Ok(Json(card))
}

/// Only the user removes kept effects (as techniques): an agent is refused.
async fn remove(State(app): State<AppState>, UrlPath(id): UrlPath<String>, Body(b): Body) -> J {
    if Fields::of(&b)?
        .opt_actor("actor")?
        .is_some_and(|a| a.kind == ActorKind::Agent)
    {
        return Err(ApiError::forbidden(
            "Only the user removes kept effects (in the clip's Add effect list).",
        ));
    }
    let home = app.models.paths.home.clone();
    let rid = id.clone();
    tokio::task::spawn_blocking(move || store::remove(&home, &rid))
        .await
        .map_err(joined)??;
    changed(&app);
    Ok(Json(json!({ "removed": id })))
}
