//! The public collection of model connections as this PC has it (spec: Open-VFX-Studio-dev
//! specs/2026-12-23-model-connections-design.md): its entries as this PC's builds ([`super::builds`]), what the library
//! says of each (tried here or not, withdrawn, a newer version there), and the two installs that are not the usual
//! one: an entry nobody tried on this kind of PC, and an update. [`super::registry`] fetches and checks the list.
use std::path::Path;
use std::sync::Arc;

use axum::http::StatusCode;
use ovs_project::{Actor, ActorKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::builds::{self, Here, JobOf, LeftOut, News, Pick, State};
use super::family::{self, Family};
use super::recipe::{self, ModelFiles, Recipe};
use super::{Models, agent, download, install, kept, list, registry, store};
use crate::agent_install::InstallDeps;
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobCtx, JobError, JobSpec, LANE_INSTALL};
use crate::service::ProjectService;

/// What the id of a collection entry starts with on a PC: entry `alltracker` is the model `ovs.alltracker`. An id an
/// agent gives has no dot ([`agent::valid_id`]) and a Hugging Face model's starts with `hf--`, so an entry can never
/// have the id of a model made on the PC: their files, environments and what names them stay apart.
pub const PREFIX: &str = "ovs.";

/// The id on this PC of what the list's folder `dir` holds: an entry with builds gets [`PREFIX`] ([`PLAIN`] says which not); a plain recipe (a list
/// from before the collection) keeps its own.
pub(super) fn id_here(dir: &Path) -> String {
    let id = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let entry = std::fs::read(dir.join("recipe.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Recipe>(&b).ok())
        .is_some_and(|r| !r.entry.builds.is_empty());
    if entry { own_id(&id) } else { id }
}

/// Entries OVS brought itself before the collection had them: they keep the id they had, by which what people made with
/// them, their notes and their add-ons name them. No model an agent makes gets it ([`agent::check_recipe`]).
pub(super) const PLAIN: &[&str] = &["z-image-turbo"];

/// The id on this PC of entry `id`, which has builds.
fn own_id(id: &str) -> String {
    if PLAIN.contains(&id) {
        id.to_string()
    } else {
        format!("{PREFIX}{id}")
    }
}

/// Those of [`PLAIN`] this home installed from an OVS that brought them: their downloads are here, their code comes with
/// the next list.
pub(super) fn left_behind(m: &Models) -> Vec<&'static str> {
    let of = |id: &&str| {
        m.paths.marker(id).is_file()
            && super::checked::knows(&m.paths.home, id)
            && kept::named(m, id).is_none()
            && ![m.paths.registry_recipes(), m.recipes_dir.clone()]
                .iter()
                .any(|d| d.join(id).join("recipe.json").is_file())
    };
    PLAIN.iter().copied().filter(of).collect()
}

/// The id in the collection of the model `id` here.
pub(super) fn entry_id(id: &str) -> &str {
    id.strip_prefix(PREFIX).unwrap_or(id)
}

/// `r` as read from the list, with its id here.
pub(super) fn listed(mut r: Recipe) -> Recipe {
    if !r.entry.builds.is_empty() {
        let id = own_id(&r.id);
        // Its family is called as it is here, or one the user's agent made could be taken for it.
        if r.family.as_ref() == Some(&r.id) {
            r.family = Some(id.clone());
        }
        r.id = id;
    }
    // The list is OVS's, whatever a file in it says.
    r.source = None;
    r
}

/// An entry taken back by the maintainers: no longer offered, and said on a PC that has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Withdrawn {
    pub id: String,
    pub why: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
}

/// What is known of the list as last fetched (`<home>/registry/fetched.json`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Seen {
    /// When the list here was fetched (milliseconds).
    pub at: i64,
    /// The version of OVS that fetched it: another one may know entries that this one left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ovs: Option<String>,
    /// When fetching failed last: not asked again for an hour.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_at: Option<i64>,
    /// An installed model came back from another folder and the list has another version of it, whose files are not
    /// here: the next look at the library asks for them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub again: bool,
    pub count: usize,
    /// The address the list came from: the files of its entries are beside it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// When the maintainers made it (ISO 8601 UTC).
    pub generated: Option<String>,
    /// The public key that list was signed with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The list there now is signed or written for a newer OVS than this one: the one here stays.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needs_newer: bool,
    /// Entries of the list this OVS cannot run.
    pub left_out: Vec<LeftOut>,
    pub withdrawn: Vec<Withdrawn>,
}

pub fn seen(m: &Models) -> Seen {
    (*seen_here(m)).clone()
}

fn seen_here(m: &Models) -> Arc<Seen> {
    let file = registry::fetched_file(m);
    m.seen.get(&file, || {
        std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    })
}

/// The build an installed model was installed as, and the version of its weights (its marker says).
fn installed_build(m: &Models, id: &str) -> Option<(String, Option<String>)> {
    let text = std::fs::read_to_string(m.paths.marker(id)).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let said = |key: &str| v[key].as_str().map(str::to_string);
    Some((said("build")?, said("version")))
}

/// `r` as this PC's build: the one it was installed as, else the one for this PC's card. While the card is not known
/// yet (nobody asked) `r` stays as it is; every listing and install asks first.
pub fn here(m: &Models, r: Recipe) -> Recipe {
    if r.entry.builds.is_empty() && r.vram_gb_on.is_empty() {
        return r;
    }
    let installed = installed_build(m, &r.id).filter(|(k, _)| r.entry.builds.contains_key(k));
    if let Some((key, version)) = installed {
        let os = m.place().os;
        let platform = match key.rsplit('-').next() {
            Some("mps") => "mac".to_string(),
            Some("cuda") => format!("{os}-nvidia"),
            _ => format!("{os}-none"),
        };
        let pick = Pick {
            version: version.as_deref(),
            vram_gb: m.gpu_known().map_or(0.0, |g| g.vram_gb),
        };
        return builds::with_build(r, &key, os, &platform, pick);
    }
    match m.gpu_known() {
        Some(gpu) => builds::for_pc(r, m.place().os, &gpu),
        None => r,
    }
}

/// Whether `r` is the version of its weights that is installed (an entry has versions, another model none).
pub(super) fn installed_as(m: &Models, r: &Recipe) -> bool {
    let version = r.entry.build.as_ref().and_then(|b| b.version.as_ref());
    version.is_none() || installed_build(m, &r.id).is_none_or(|(_, v)| v.as_ref() == version)
}

/// Entry `r` in another version of its weights, as an install of that one takes it.
pub async fn in_version(m: &Models, r: &Recipe, version: &str) -> ApiResult<Recipe> {
    let build = r.entry.build.as_ref();
    let versions = build.map_or(&[][..], |b| &b.versions);
    if !versions.iter().any(|v| v.id == version) {
        let ids: Vec<&str> = versions.iter().map(|v| v.id.as_str()).collect();
        return Err(ApiError::invalid(if ids.is_empty() {
            format!("version: {} comes in one version only", r.name)
        } else {
            format!("version: {} comes as {}", r.name, ids.join(", "))
        }));
    }
    let id = entry_id(&r.id);
    let whole = match recipe::load(&r.dir) {
        Ok(whole) => whole,
        // Not installed: what the list says of it.
        Err(_) => match list::here(m).entries.get(id) {
            Some(e) => e.card.clone(),
            None => return Err(ApiError::not_found(format!("model {} not found", r.id))),
        },
    };
    let gpu = m.gpu().await;
    let whole = listed(whole);
    Ok(builds::for_pc_as(whole, m.place().os, &gpu, Some(version)))
}

/// Entry `id` as the list has it here, in the version of `r`.
pub(super) fn now(m: &Models, r: &Recipe) -> Option<Recipe> {
    let version = r.entry.build.as_ref().and_then(|b| b.version.as_deref());
    match (version, m.gpu_known()) {
        (Some(v), Some(gpu)) if r.dir.starts_with(m.paths.registry_recipes()) => {
            let whole = listed(recipe::load(&r.dir).ok()?);
            Some(builds::for_pc_as(whole, m.place().os, &gpu, Some(v)))
        }
        _ => m.recipe(&r.id),
    }
}

/// The list's entries for this PC: as installed, else as the list says of them. One this OVS cannot run (since OVS itself changed), and one OVS brings itself
/// (`shipped`), is left out unless it is installed.
pub fn entries(m: &Models, shipped: &[Recipe]) -> Vec<Recipe> {
    let here_whole = recipe::load_recipes(&m.paths.registry_recipes()).0;
    let mut all: std::collections::BTreeMap<String, Recipe> =
        here_whole.into_iter().map(|r| (r.id.clone(), r)).collect();
    for (id, e) in &list::here(m).entries {
        all.entry(id.clone()).or_insert_with(|| e.card.clone());
    }
    all.into_values()
        .map(listed)
        .filter(|r| {
            (left_out(&r.id, r).is_none() && !shipped.iter().any(|s| s.id == entry_id(&r.id)))
                || m.paths.marker(&r.id).is_file()
        })
        .map(|r| here(m, r))
        .collect()
}

pub(super) fn left_out(id: &str, r: &Recipe) -> Option<LeftOut> {
    builds::left_out(
        id,
        r.entry.needs_ovs.as_deref(),
        r.entry.job.as_ref(),
        env!("CARGO_PKG_VERSION"),
    )
}

/// What a card says of an entry beyond the recipe.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<Here>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job: Option<JobOf>,
    /// Its page in the collection.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// Installed, and the list has another version of what this PC uses of it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub newer: bool,
    /// What the other version brings that this one lacks, the newest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub news: Vec<News>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub withdrawn: Option<Withdrawn>,
}

/// [`Info`] of `r`: `None` for a model that is neither from the list nor withdrawn by it.
pub fn info(m: &Models, r: &Recipe) -> Option<Info> {
    let listed = from_list(m, r);
    let withdrawn = withdrawn(m, r);
    (listed || withdrawn.is_some()).then(|| {
        let newer = newer(m, &r.id).filter(|_| listed && withdrawn.is_none());
        Info {
            build: r.entry.build.clone(),
            job: r.entry.job.clone(),
            page: registry::page(entry_id(&r.id)).filter(|_| listed),
            newer: newer.is_some(),
            news: newer.map(|n| news_since(r, n)).unwrap_or_default(),
            withdrawn,
        }
    })
}

/// What `newer` says it changed and the installed `r` does not.
fn news_since(r: &Recipe, newer: Recipe) -> Vec<News> {
    let mut news = newer.entry.news;
    news.retain(|n| !r.entry.news.contains(n));
    news
}

/// A newer version of an installed entry that this PC can take: what the studio says by itself.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    pub id: String,
    pub name: String,
    /// Which version it is: another one is said again to who put this one off.
    pub version: String,
    pub news: Vec<News>,
}

/// The installed entries of the list, by the recipe they run with.
fn installed_entries(m: &Models) -> Vec<Recipe> {
    let mut all = m.recipes();
    all.retain(|r| from_list(m, r) && m.installed(&r.id));
    all
}

/// Whether anything here can have a newer version one day.
pub(super) fn any_installed(m: &Models) -> bool {
    !installed_entries(m).is_empty()
}

pub(super) fn updates(m: &Models) -> Vec<Update> {
    let of = |r: Recipe| {
        if withdrawn(m, &r).is_some() {
            return None;
        }
        let n = newer(m, &r.id)?;
        let runs = |b: &Here| b.state != State::DoesNotRun;
        if !n.entry.build.as_ref().is_none_or(runs) {
            return None;
        }
        let entry = entry_id(&r.id);
        Some(Update {
            version: kept::version_of(entry, &m.paths.registry_newer().join(entry))?,
            id: r.id.clone(),
            name: n.name.clone(),
            news: news_since(&r, n),
        })
    };
    installed_entries(m).into_iter().filter_map(of).collect()
}

/// The family of `r`, an entry of the list: the one beside its recipe, else (nothing of it is here) what the list says.
pub(super) fn family_of(m: &Models, r: &Recipe) -> Option<Family> {
    let mut f = match family::load(&r.dir) {
        Ok(f) => f,
        Err(_) => list::here(m).entries.get(entry_id(&r.id))?.family.clone()?,
    };
    f.id = r.family.clone()?;
    Some(f)
}

/// The families the list brings, by their ids on this PC.
pub(super) fn families(m: &Models) -> impl Iterator<Item = Family> {
    let of = m.recipes().into_iter().filter(|r| from_list(m, r));
    of.filter_map(|r| family_of(m, &r))
}

pub(super) fn from_list(m: &Models, r: &Recipe) -> bool {
    r.dir.starts_with(m.paths.registry_recipes()) || r.dir.starts_with(m.paths.registry_newer())
}

/// The withdrawal of `r`, the list's or one OVS brings (a model made on this PC that is called the same is not meant).
pub(super) fn withdrawn(m: &Models, r: &Recipe) -> Option<Withdrawn> {
    if !from_list(m, r) && !r.dir.starts_with(&m.recipes_dir) {
        return None;
    }
    let id = entry_id(&r.id);
    let seen = seen_here(m);
    seen.withdrawn.iter().find(|w| w.id == id).cloned()
}

/// The version of installed entry `id` that waits for the user, as this PC's build.
pub(super) fn newer(m: &Models, id: &str) -> Option<Recipe> {
    if !m.paths.marker(id).is_file() {
        return None;
    }
    let r = recipe::load_recipes(&m.paths.registry_newer())
        .0
        .into_iter()
        .map(listed)
        .find(|r| r.id == id)?;
    let version = installed_build(m, id).and_then(|(_, version)| version);
    Some(match m.gpu_known() {
        Some(gpu) => builds::for_pc_as(r, m.place().os, &gpu, version.as_deref()),
        None => r,
    })
}

/// Everything of the entry in `dir` that an install as build `key` puts on the PC or runs: two versions that agree in
/// it differ in words only (another card was tried), which is no update to this PC. `None`: it does not read.
fn material(dir: &Path, as_: Option<&(String, Option<String>)>, os: &str) -> Option<Value> {
    let text = std::fs::read_to_string(dir.join("recipe.json")).ok()?;
    let mut r: Recipe = serde_json::from_str(&text).ok()?;
    if let Some((key, version)) = as_ {
        let pick = Pick {
            version: version.as_deref(),
            vram_gb: 0.0,
        };
        r = builds::with_build(r, key, os, "", pick);
    }
    let file = |name: &str| {
        std::fs::read(dir.join(name))
            .ok()
            .map(|b| registry::hex(&Sha256::digest(&b)))
    };
    let lock = r
        .python
        .lock
        .as_deref()
        .filter(|l| registry::plain(l))
        .and_then(file);
    Some(json!({
        "files": r.files, "releases": r.releases, "python": r.python, "lock": lock, "adapter": file(builds::adapter_file(&r)),
        "settings": r.entry.build.as_ref().and_then(|b| b.settings.clone()), "job": r.entry.job,
        "state": r.entry.build.as_ref().is_some_and(|b| b.state == State::DoesNotRun),
        "inputs": r.inputs, "output": r.output, "runner": r.runner, "family": r.family, "repo": r.repo,
        "revision": r.revision, "remoteCode": r.remote_code, "keepLoaded": r.keep_loaded,
        "parts": [file("family.json"), file("family.py")],
    }))
}

/// Whether the fetched version of installed entry `id` (`new`) changes what this PC has of it (`old`).
pub(super) fn is_update(m: &Models, id: &str, old: &Path, new: &Path) -> bool {
    let key = installed_build(m, id);
    let os = m.place().os;
    material(old, key.as_ref(), os) != material(new, key.as_ref(), os)
}

/// What the collection adds to the rules of an install ([`store::check_install`] comes first): a withdrawn entry is not
/// installed. One nobody ran on this kind of PC installs like any other and can be tried after ([`super::trial::start`]).
pub fn check_install(m: &Models, r: &Recipe) -> ApiResult<()> {
    match withdrawn(m, r) {
        None => Ok(()),
        Some(w) => Err(ApiError::new(
            StatusCode::CONFLICT,
            "Withdrawn",
            format!("{} was withdrawn from the collection: {}", r.name, w.why),
        )),
    }
}

/// The install job of `r`, or the one that runs already.
pub fn start_install(m: Arc<Models>, svc: &ProjectService, r: Recipe) -> Job {
    let label = format!("Install {} ({})", r.name, download::now(&m, &r).text);
    let subject = r.name.clone();
    if let Some(j) = store::installing(svc, &r.name) {
        return j;
    }
    let deps = Arc::new(InstallDeps {
        spawner: m.spawner.clone(),
        fetch: m.fetch.clone(),
        node_dist: None,
    });
    let update = r.dir.starts_with(m.paths.registry_newer());
    svc.jobs().add(
        JobSpec::new("install-model", label, false, move |ctx| async move {
            let (of, r) = if update {
                (r.clone(), r)
            } else {
                let r = list::bring(&m, r).await?;
                (r.clone(), r)
            };
            let mut done = if update {
                install_update(m.clone(), deps, r, ctx).await?
            } else {
                install::install(m.clone(), deps, None, r, ctx).await?
            };
            // Nobody saw it work on such a PC: the studio asks whether to try it.
            if super::trial::can(&m, &of) {
                done["canTry"] = json!(true);
            }
            Ok(done)
        })
        .about(subject)
        .in_lane(LANE_INSTALL),
    )
}

/// The update of installed entry `id`: the user's to take, never an agent's or OVS's own.
pub async fn take_update(
    m: Arc<Models>,
    svc: &ProjectService,
    id: &str,
    actor: &Actor,
) -> ApiResult<Job> {
    let conflict = |code: &str, msg: String| ApiError::new(StatusCode::CONFLICT, code, msg);
    if actor.kind == ActorKind::Agent {
        return Err(conflict(
            "UpdateIsTheUsers",
            "The user takes a model's update, in the model library: tell them it is there.".into(),
        ));
    }
    let _ = m.gpu().await;
    let r = m
        .recipe(id)
        .filter(|r| info(&m, r).is_some_and(|i| i.newer))
        .and_then(|_| newer(&m, id))
        .ok_or_else(|| conflict("NoUpdate", format!("There is no newer version of {id}.")))?;
    if let Some(b) = r
        .entry
        .build
        .as_ref()
        .filter(|b| b.state == State::DoesNotRun)
    {
        let why = b.why.clone().unwrap_or_default();
        return Err(conflict(
            "UnsupportedHere",
            format!("The newer version does not run on this kind of PC. {why}"),
        ));
    }
    store::check_install(&m, &r, actor).await?;
    room_for_update(&m, &r).await?;
    Ok(start_install(m, svc, r))
}

/// Refuses the update `r` when what it brings does not fit beside the version it replaces, which stays until the new one
/// is in its place. ([`store::check_install`] asks for no room: to it the entry is installed.) Files the installed
/// version has as well are not downloaded again.
async fn room_for_update(m: &Models, r: &Recipe) -> ApiResult<()> {
    let (sys, prefs) = (m.system().await, m.prefs().await);
    let family = m.family_of(r);
    let needs = store::recipe_card(m, r, &sys, prefs).verdict.reasons.disk;
    let files = install::files_of(r, family.as_ref(), &sys, prefs).0;
    let here = std::fs::read(m.paths.marker(&r.id))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or_default();
    let releases = here["releases"].as_array().cloned().unwrap_or_default();
    let had: Vec<ModelFiles> = serde_json::from_value(here["files"].clone()).unwrap_or_default();
    // An older OVS wrote down the commit only: a file of the same one is the same file.
    let is_here = |f: &ModelFiles| {
        had.iter().any(|h| {
            let commit = h.repo == f.repo && h.revision.is_some() && h.revision == f.revision;
            h == f || (commit && h.sha256.is_empty())
        })
    };
    let files_gb = if files.iter().all(is_here) && json!(r.releases) == json!(releases) {
        0.0
    } else {
        needs.need_gb - needs.env_gb
    };
    super::storage::room(m, &r.name, files_gb, needs.env_gb).await
}

/// Installs the newer version beside the one that is there, then puts it in its place: a failed update leaves the old
/// one working, and one that is cut short is put right at the next start ([`kept::bring_back`]), for the marker still
/// names the old one until everything of the new one is in its place.
async fn install_update(
    m: Arc<Models>,
    deps: Arc<InstallDeps>,
    r: Recipe,
    ctx: JobCtx,
) -> Result<Value, JobError> {
    let next = agent::next_env_of(&m.paths, &r.id, true);
    let out = match install::make_ready(m.clone(), deps, None, r.clone(), None, None, &ctx).await {
        Ok(ready) => {
            let done = ready.done();
            put_in_place(&m, &r, ready).await.map(|()| done)
        }
        Err(e) => Err(e),
    };
    if out.is_err() && super::inside(&m.paths.envs(), &next) {
        let _ = std::fs::remove_dir_all(&next);
    }
    out
}

async fn put_in_place(m: &Models, r: &Recipe, ready: install::Ready) -> Result<(), JobError> {
    let _one_at_a_time = m.registry_lock.lock().await;
    // So that the marker names the old version, also one an older OVS installed.
    kept::heal(m, &r.id).map_err(JobError::failed)?;
    ready.still_listed(m, &r.dir)?;
    // Repositories only the old version used, its parts' among them (read now: the folders change places below).
    let mut gone = m
        .recipe(&r.id)
        .map_or(Vec::new(), |old| install::repos_of(m, &old));
    let now = install::repos_of(m, r);
    gone.retain(|of| !now.contains(of));
    let (env, next) = (
        m.paths.model_env(&r.id),
        agent::next_env_of(&m.paths, &r.id, true),
    );
    // Under the name [`kept`] looks for the old version's.
    let aside = kept::env_aside(m, &r.id);
    let swap_env = next.is_dir();
    if swap_env {
        let _ = std::fs::remove_dir_all(&aside);
        if env.is_dir() {
            // Not flushed: an environment (gigabytes of packages) can be installed again.
            std::fs::rename(&env, &aside).map_err(|e| {
                JobError::failed(format!(
                    "{} is being used, so the old version stays. Try again when it is done. ({e})",
                    r.name
                ))
            })?;
        }
        // Not flushed: as above.
        if let Err(e) = std::fs::rename(&next, &env) {
            // Not flushed: as above.
            let _ = std::fs::rename(&aside, &env);
            return Err(JobError::failed(e));
        }
    }
    if let Err(e) = registry::swap_in(&r.dir, &m.paths.registry_recipes().join(entry_id(&r.id))) {
        if swap_env {
            let _ = std::fs::remove_dir_all(&env);
            // Not flushed: as above.
            let _ = std::fs::rename(&aside, &env);
        }
        return Err(JobError::failed(e));
    }
    if let Err(e) = ready.write_as_listed(m) {
        // The marker names the old version: its files and its environment come back.
        let bad = kept::env_aside(m, &r.id);
        if let Err(e) = kept::heal(m, &r.id) {
            eprintln!("warning: the old version of {} is not back: {e}", r.id);
        } else if swap_env && bad != aside {
            let _ = std::fs::remove_dir_all(bad);
        }
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(&aside);
    install::drop_unused(m, r, gone);
    Ok(())
}

/// An installed entry was removed: its files go, and the list offers it as it is now (or not any more).
pub(super) fn removed(m: &Models, id: &str) {
    // A list coming in at this moment sees that it is not installed any more, and does the same.
    let Ok(_one_at_a_time) = m.registry_lock.try_lock() else {
        return;
    };
    let id = entry_id(id);
    if !registry::plain(id) {
        return;
    }
    for of in [m.paths.registry_newer(), m.paths.registry_recipes()] {
        let _ = std::fs::remove_dir_all(of.join(id));
    }
}

/// What a listing says of the list itself: when it was made and fetched, and which entries need a newer OVS. `None`:
/// there is none and none is set up.
pub fn about_list(m: &Models, coming: bool) -> Option<Value> {
    let s = seen(m);
    (coming || s.at > 0 || registry::registry_url().is_some()).then(
        || json!({ "generated": s.generated, "at": s.at, "coming": coming, "leftOut": s.left_out, "needsNewer": s.needs_newer }),
    )
}
