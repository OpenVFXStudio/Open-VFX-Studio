//! Installing, importing and removing add-ons (Open-VFX-Studio-dev plans/2026-12-10-model-engine-stage-2c-add-ons.md,
//! Decisions 2, 3 and 7 to 12).
//!
//! Who may install what follows the models' rules: the person at the keyboard installs (the store's Install is the
//! consent); an agent installs a verified entry, and asks the user (an approval of kind `addon`) for anything else, and
//! always for a gated or adult one. Adult add-ons are refused for everyone while Settings hides them.
//!
//! Nothing unchecked is kept: an install downloads exactly the chosen files at the pinned commit into
//! `<home>/addons/.partial/<id>/files/`, checks every `.safetensors` header, hashes every file, compares a verified
//! entry's SHA-256s, checks the blocked list, writes `addon.json` last, then moves the folder into `<home>/addons/<id>/`
//! in one rename (files and record arrive together). Any failure (or a cancel) removes the partial folder; what an app
//! that ended mid-way left in `.partial` goes at the next core start ([`clear_leftovers`]).
//!
//! Layout of an installed add-on: `addon.json`, `preview.<ext>` (when the repository has a small picture) and
//! `files/`. Every [`AddonFile::path`], `weight` and `encoder` is relative to `files/` ([`files_dir`]): for a Hugging
//! Face add-on it is the file's path in the repository, as in a verified entry.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::http::StatusCode;
use ovs_project::{Actor, ActorKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Models;
use super::addon_store::{
    Choice, adult_name, cap, choose_files, is_adult, offered, search_addon_id, without_adult_files,
};
use super::addons::{Addon, AddonFile, AddonKind, AddonSource, fits, plain_id};
use super::hub::{self, HF, HfRepo};
use super::install;
use super::recipe::{ModelFiles, Recipe};
use super::store::{self, hub_repo, plain_repo};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobCtx, JobError, JobSpec, LANE_INSTALL};
use crate::licence::{Label, label};
use crate::safetensors_check::{check_file, sha256_file};
use crate::service::ProjectService;

/// The folder of an add-on that holds its files.
const FILES: &str = "files";
/// Downloads and imports being checked, and removed add-ons being deleted (a dot folder: never listed).
const PARTIAL: &str = ".partial";
/// The largest JSON file an add-on keeps (a ControlNet's or image encoder's `config.json`).
const JSON_MAX: u64 = 10_000_000;
/// How long the card's text (trigger words) is waited for.
const CARD_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// What to install: a verified entry by id, or a Hugging Face repository (and, for a repository with several LoRA
/// files, which one), for a family.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct AddonInstall {
    pub repo: Option<String>,
    pub verified: Option<String>,
    pub file: Option<String>,
    pub family: String,
}

/// An agent's request to install an add-on, as the user is asked about it (and what installing it again needs).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonAsk {
    /// The add-on's id once installed.
    pub id: String,
    pub name: String,
    pub kind: AddonKind,
    pub label: Label,
    pub licence: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub licence_name: Option<String>,
    /// The size of what would be downloaded.
    pub bytes: u64,
    pub page: String,
    /// The core route that serves the repository's preview picture (the studio fetches it with its token).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    pub adult: bool,
    pub gated: bool,
    /// The family it was asked for.
    pub family: String,
    /// The verified entry it is (none: a Hugging Face repository OVS has not verified).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified: Option<String>,
    /// The file picked in a repository with several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The files it would download (paths in the repository).
    pub files: Vec<String>,
}

/// The folder holding add-on `id`'s files: what every path of its record is relative to.
pub fn files_dir(m: &Models, id: &str) -> PathBuf {
    m.paths.addons().join(id).join(FILES)
}

/// What an add-on is and where it comes from, as the verified list or Hugging Face says.
#[derive(Debug, Clone)]
struct Found {
    /// The record to write: `files` carry the expected sizes (and a verified entry's SHA-256s); the rest is filled in
    /// once the download is checked.
    addon: Addon,
    repo: String,
    revision: String,
    verified: bool,
    gated: bool,
}

/// What an install will do, worked out before anything is asked or downloaded.
#[derive(Debug, Clone)]
struct Plan {
    found: Found,
    /// The family's installed model, whose environment downloads (and later runs) the add-on.
    recipe: Recipe,
    family: String,
    file: Option<String>,
}

fn refused(code: &str, why: &str) -> ApiError {
    let message = match code {
        "onlyPickle" => {
            "it has only pickled weights (.ckpt, .pt, .pth, .bin, .pkl), which can run code when loaded".to_string()
        }
        "noSafetensors" => "it has no .safetensors file OVS can use".into(),
        "notDiffusersControlnet" => "it is not a diffusers ControlNet (no config.json)".into(),
        "tooBig" => "its files are bigger than OVS allows for this kind of add-on".into(),
        "otherBase" => "it was made for another model".into(),
        "badPath" => "one of its file names is not a plain path".into(),
        "kindNotTaken" => "this model does not take this kind of add-on".into(),
        "agentFamily" => {
            "it is for a model your agent made, and such a model takes no add-ons (its own code does not apply them)"
                .into()
        }
        "ipadapterNotVerified" => {
            "it holds IP-Adapter files, and OVS installs IP-Adapters only from its verified list".into()
        }
        _ => code.to_string(),
    };
    refused_saying(code, why, &message)
}

/// [`refused`] with its own words.
fn refused_saying(code: &str, why: &str, message: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "AddonRefused",
        format!("OVS cannot install {why}: {message}."),
    )
    .with_fields(json!({ "whyCode": code }))
}

fn hub_error(e: String) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, "HubUnavailable", e)
}

fn adult_off() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "AdultOff",
        "Adult add-ons are off in Settings.",
    )
}

fn already_installed(name: &str, id: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "AlreadyInstalled",
        format!("{name} is already installed (id {id})."),
    )
}

fn repo_name(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

/// A path of a file to keep: relative, plain parts, and a `.safetensors` weight or a `.json` config (anything else,
/// pickled weights above all, is never downloaded).
fn keepable(path: &str) -> bool {
    let lower = path.to_lowercase();
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains(['\\', ':'])
        && path
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
        && (lower.ends_with(".safetensors") || lower.ends_with(".json"))
}

/// The refusal for a file [`keepable`] does not take: pickled weights, or a name that is not a plain path.
fn unkeepable(name: &str, path: &str) -> ApiError {
    let lower = path.to_lowercase();
    let pickle = [".ckpt", ".pt", ".pth", ".bin", ".pkl"]
        .iter()
        .any(|e| lower.ends_with(e));
    refused(
        if pickle { "onlyPickle" } else { "badPath" },
        &format!("{name} ({path})"),
    )
}

/// A ControlNet's diffusers class names one OVS runs.
fn controlnet_class(class: &str) -> bool {
    class.ends_with("ControlNetModel") || class.ends_with("ControlNetUnionModel")
}

/// A file of an IP-Adapter: named so (`ip-adapter_sd15.safetensors`), or in its image encoder's folder.
fn ipadapter_file(path: &str) -> bool {
    let p = path.to_lowercase();
    ["ip-adapter", "ip_adapter", "ipadapter"]
        .iter()
        .any(|w| p.contains(w))
        || p.split('/').any(|part| part == "image_encoder")
}

/// The installed model of family `family`, if any.
fn installed_recipe(m: &Models, family: &str) -> Option<Recipe> {
    m.recipes()
        .into_iter()
        .find(|r| r.family.as_deref() == Some(family) && m.installed(&r.id))
}

/// A repository read for an install: anonymously, and with the user's account when it is gated (refused with what to
/// do when the account cannot read it).
async fn read(m: &Models, repo: &str, allow: &[String]) -> ApiResult<HfRepo> {
    store::read_repo(m, repo, allow)
        .await
        .map_err(|e| e.into_api("HubUnavailable"))
}

/// The `_class_name` of a repository's `config.json`.
async fn config_class(m: &Models, r: &HfRepo) -> ApiResult<Option<String>> {
    let v = if r.model.gated {
        store::read_gated_json(m, &r.model.id, &r.sha, "config.json")
            .await
            .map_err(|e| e.into_api("HubUnavailable"))?
    } else {
        hub::file_json(m.fetch.clone(), &r.model.id, &r.sha, "config.json")
            .await
            .map_err(hub_error)?
    };
    Ok(v["_class_name"].as_str().map(str::to_string))
}

/// Works out what an install of `req` takes, refusing (with the reason) what may not be installed, for everyone.
async fn plan(m: &Models, req: &AddonInstall) -> ApiResult<Plan> {
    let fam = m
        .family(&req.family)
        .ok_or_else(|| ApiError::not_found(format!("There is no model family {}.", req.family)))?;
    if m.family_made_by_agent(&fam) {
        return Err(refused("agentFamily", &format!("add-ons for {}", fam.name)));
    }
    let support = m.addon_support(&fam);
    let show_adult = m.settings().await.show_adult_addons;
    // A repository on the verified list is its verified entry (and a file of it, when one is named).
    let entry = match (&req.verified, &req.repo) {
        (Some(id), None) => Some(
            m.verified_addons()
                .into_iter()
                .find(|a| a.id == *id)
                .ok_or_else(|| {
                    ApiError::not_found(format!("{id} is not on OVS's verified add-on list."))
                })?,
        ),
        (None, Some(repo)) => {
            if !plain_repo(repo) {
                return Err(ApiError::invalid(format!(
                    "{repo:?} is not a Hugging Face model id (org/name)"
                )));
            }
            m.verified_addons().into_iter().find(|a| {
                a.repo
                    .as_deref()
                    .is_some_and(|r| r.eq_ignore_ascii_case(repo))
                    && req.file.as_deref().is_none_or(|f| {
                        a.weight.as_deref() == Some(f) || a.files.iter().any(|x| x.path == f)
                    })
                    // One repository can have entries for several models: the one this family takes.
                    && fits(a, &support).is_ok()
            })
        }
        _ => {
            return Err(ApiError::invalid(
                "Name either repo (a Hugging Face repository) or verified (an id on the verified list).",
            ));
        }
    };
    let found = match entry {
        Some(a) => found_verified(m, a, show_adult).await?,
        None => {
            let repo = req.repo.clone().unwrap_or_default();
            found_repo(m, &repo, req.file.as_deref(), &support, show_adult).await?
        }
    };
    let a = &found.addon;
    fits(a, &support).map_err(|code| refused(code, &a.name))?;
    if a.kind == AddonKind::Controlnet {
        let class = a.class.as_deref().unwrap_or("");
        if !super::addons::controlnet_pairs(fam.pipeline.as_deref(), class) {
            // Found before any weight downloads or loads (the engine would refuse the pair only after loading it).
            return Err(refused_saying(
                "controlnetUnpaired",
                &a.name,
                &format!(
                    "OVS has no ControlNet pipeline for a {class} with {}",
                    fam.name
                ),
            ));
        }
    }
    let bytes: u64 = a.files.iter().map(|f| f.bytes).sum();
    if bytes > cap(a.kind) {
        return Err(refused("tooBig", &a.name));
    }
    if let Some(why) = m.addon_is_blocked(a) {
        return Err(blocked(&a.name, &why));
    }
    if m.addon(&a.id).is_some() {
        return Err(already_installed(&a.name, &a.id));
    }
    let recipe = installed_recipe(m, &fam.id).ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "ModelNotInstalled",
            format!(
                "Install {} first: its add-ons download and run with it.",
                fam.name
            ),
        )
    })?;
    if found.gated {
        // The account must read it (terms accepted) before anything is asked or installed, as for models.
        let allow: Vec<String> = a.files.iter().map(|f| f.path.clone()).collect();
        read(m, &found.repo, &allow).await?;
    }
    Ok(Plan {
        found,
        recipe,
        family: fam.id.clone(),
        file: req.file.clone(),
    })
}

fn blocked(name: &str, why: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "Blocked",
        format!("{name} is blocked by the verified list: {why}"),
    )
}

/// A verified entry: its files, SHA-256s and commit as the list pinned them.
async fn found_verified(m: &Models, a: Addon, show_adult: bool) -> ApiResult<Found> {
    let repo = a.repo.clone().ok_or_else(|| {
        ApiError::invalid(format!("{} names no repository to download from.", a.id))
    })?;
    if a.adult && !show_adult {
        return Err(adult_off());
    }
    let r = hub_repo(m, &repo).await.map_err(hub_error)?;
    if is_adult(&r.model) && !show_adult {
        return Err(adult_off());
    }
    if let Some(f) = a.files.iter().find(|f| !keepable(&f.path)) {
        return Err(unkeepable(&a.name, &f.path));
    }
    let revision = a.revision.clone().unwrap_or_default();
    let mut addon = a;
    addon.adult = addon.adult || is_adult(&r.model);
    addon.installed_at = None;
    addon.preview = None;
    addon.page = addon.page.or_else(|| Some(format!("{HF}/{repo}")));
    // Gated as Hugging Face says now, or as the verified entry says.
    let gated = r.model.gated || addon.gated;
    Ok(Found {
        addon,
        repo,
        revision,
        verified: true,
        gated,
    })
}

/// A Hugging Face repository OVS has not verified: a ControlNet when its `config.json` says so, else a LoRA; the files
/// [`choose_files`] takes; made for what its card says (none said: the family it is installed for).
async fn found_repo(
    m: &Models,
    repo: &str,
    file: Option<&str>,
    support: &super::addons::AddonSupport,
    show_adult: bool,
) -> ApiResult<Found> {
    let r = hub_repo(m, repo).await.map_err(hub_error)?;
    // Adult by the repository, by every weight's name, or by the name of the file asked for.
    let every_file_adult = without_adult_files(&r).1;
    let adult = is_adult(&r.model) || every_file_adult || file.is_some_and(adult_name);
    if adult && !show_adult {
        return Err(adult_off());
    }
    // While adult add-ons are hidden, a file with an adult name is never one to choose (as on the store's card).
    let offered = &offered(&r, show_adult);
    if !super::recipe::is_commit(&r.sha) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "NoRevision",
            format!("Hugging Face gave no commit to pin {repo} to. Try again later."),
        ));
    }
    let mut class = None;
    if r.files.iter().any(|(f, _)| f == "config.json") {
        class = config_class(m, &r).await?.filter(|c| controlnet_class(c));
    }
    let kind = if class.is_some() {
        AddonKind::Controlnet
    } else {
        AddonKind::Lora
    };
    let name = repo_name(&r.model.id).to_string();
    let files = match choose_files(kind, offered, file) {
        Ok(Choice::Files(f)) => f,
        Ok(Choice::Pick(choices)) => {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "NeedsFile",
                format!(
                    "{repo} has several LoRA files: name one as file ({}).",
                    choices.join(", ")
                ),
            )
            .with_fields(json!({ "choices": choices })));
        }
        Err(code) => return Err(refused(code, &name)),
    };
    if let Some(f) = files.iter().find(|f| !keepable(f)) {
        return Err(unkeepable(&name, f));
    }
    // An IP-Adapter is not a LoRA: recorded as one it would never fit a run. IP-Adapters come from the verified list.
    if kind == AddonKind::Lora && files.iter().any(|f| ipadapter_file(f)) {
        return Err(refused("ipadapterNotVerified", &name));
    }
    // The id the store's card shows for the same choice.
    let id = search_addon_id(kind, &r, &files);
    let size = |p: &str| r.files.iter().find(|(f, _)| f == p).map_or(0, |(_, s)| *s);
    let base = if r.model.base_model.is_empty() {
        support.base.clone()
    } else {
        r.model.base_model.clone()
    };
    let addon = Addon {
        id,
        name,
        kind,
        base,
        source: AddonSource::Huggingface,
        repo: Some(r.model.id.clone()),
        revision: Some(r.sha.clone()),
        page: Some(format!("{HF}/{}", r.model.id)),
        files: files
            .iter()
            .map(|p| AddonFile {
                path: p.clone(),
                sha256: String::new(),
                bytes: size(p),
            })
            .collect(),
        weight: (kind == AddonKind::Lora).then(|| files[0].clone()),
        encoder: None,
        class,
        modes: None,
        licence: r.model.license.clone().unwrap_or_else(|| "unknown".into()),
        licence_name: r.model.license_name.clone(),
        adult: adult || files.iter().any(|f| adult_name(f)),
        gated: r.model.gated,
        trigger: vec![],
        preview: None,
        installed_at: None,
    };
    Ok(Found {
        addon,
        repo: r.model.id.clone(),
        revision: r.sha.clone(),
        verified: false,
        gated: r.model.gated,
    })
}

fn ask_of(p: &Plan) -> AddonAsk {
    let a = &p.found.addon;
    AddonAsk {
        id: a.id.clone(),
        name: a.name.clone(),
        kind: a.kind,
        label: label(Some(&a.licence), a.licence_name.as_deref()),
        licence: a.licence.clone(),
        licence_name: a.licence_name.clone(),
        bytes: a.files.iter().map(|f| f.bytes).sum(),
        page: a
            .page
            .clone()
            .unwrap_or_else(|| format!("{HF}/{}", p.found.repo)),
        preview: Some(format!("/api/addons/hf/preview?repo={}", p.found.repo)),
        adult: a.adult,
        gated: p.found.gated,
        family: p.family.clone(),
        verified: p.found.verified.then(|| a.id.clone()),
        file: p.file.clone(),
        files: a.files.iter().map(|f| f.path.clone()).collect(),
    }
}

/// Starts installing an add-on (Decisions 7 to 10): refused for everyone when it may not be installed; for an agent,
/// anything but a verified entry that is neither gated nor adult goes to the user first (409 `NeedsApproval`).
pub async fn install_addon(
    m: Arc<Models>,
    svc: &ProjectService,
    req: AddonInstall,
    actor: &Actor,
) -> ApiResult<Job> {
    install_checked(m, svc, req, actor, None).await
}

/// [`install_addon`] the user allowed: the commit they were shown must still be the one Hugging Face has.
pub(crate) async fn approved(
    m: Arc<Models>,
    svc: &ProjectService,
    ask: &AddonAsk,
    repo: &str,
    revision: &str,
) -> ApiResult<Job> {
    let req = AddonInstall {
        repo: ask.verified.is_none().then(|| repo.to_string()),
        verified: ask.verified.clone(),
        file: ask.file.clone(),
        family: ask.family.clone(),
    };
    // What Hugging Face says now, not what was read when the agent asked.
    m.hub_cache
        .lock()
        .unwrap()
        .retain(|k, _| !k.eq_ignore_ascii_case(repo));
    let user = crate::service::default_actor();
    install_checked(m, svc, req, &user, Some((ask, revision))).await
}

async fn install_checked(
    m: Arc<Models>,
    svc: &ProjectService,
    req: AddonInstall,
    actor: &Actor,
    expect: Option<(&AddonAsk, &str)>,
) -> ApiResult<Job> {
    let plan = plan(&m, &req).await?;
    if let Some((asked, want)) = expect {
        // The yes is for what the user was shown: the same commit, files, sizes, kind, licence and flags.
        let now = ask_of(&plan);
        let same = |a: &AddonAsk| AddonAsk {
            preview: None,
            ..a.clone()
        };
        if want != plan.found.revision || same(asked) != same(&now) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "ModelChanged",
                format!(
                    "{} changed on Hugging Face since it was asked for (commit {} is now {}), so nothing was installed. Ask again to see the new version.",
                    plan.found.repo,
                    &want[..want.len().min(7)],
                    &plan.found.revision[..plan.found.revision.len().min(7)]
                ),
            ));
        }
    }
    let bytes: u64 = plan.found.addon.files.iter().map(|f| f.bytes).sum();
    let files_gb = bytes as f64 / 1_073_741_824.0;
    super::storage::room(&m, &plan.found.addon.name, files_gb, 0.0).await?;
    if actor.kind == ActorKind::Agent
        && (!plan.found.verified || plan.found.gated || plan.found.addon.adult)
    {
        return Err(store::request_addon_approval(
            &m,
            svc,
            ask_of(&plan),
            &plan.found.repo,
            &plan.found.revision,
            actor,
        ));
    }
    let label = format!("Install add-on {}", plan.found.addon.id);
    if let Some(j) = svc
        .jobs()
        .list()
        .into_iter()
        .find(|j| j.kind == "install-addon" && j.state.is_live() && j.label == label)
    {
        return Ok(j);
    }
    let subject = plan.found.addon.name.clone();
    Ok(svc.jobs().add(
        JobSpec::new("install-addon", label, false, move |ctx| run(m, plan, ctx))
            .about(subject)
            .in_lane(LANE_INSTALL),
    ))
}

/// A folder that goes when this is dropped, unless [`Scrap::keep`] was called: every way out of an install or
/// import (an error, a cancel, a panic) removes what it had written.
///
/// A folder can hold gigabytes: made with [`Scrap::on_runtime`] (code on the async runtime), a drop renames it to
/// `.partial/.scrap-<uuid>` at once (a retry of the same id never shares it) and hands the removal of that to a thread of
/// its own rather than block a runtime worker; the install job awaits [`Scrap::clear`] on its errors.
/// Made with [`Scrap::blocking`] (code already on a blocking thread), a drop removes it there and then.
struct Scrap {
    dir: Option<PathBuf>,
    inline: bool,
}

impl Scrap {
    fn on_runtime(dir: PathBuf) -> Scrap {
        Scrap {
            dir: Some(dir),
            inline: false,
        }
    }

    fn blocking(dir: PathBuf) -> Scrap {
        Scrap {
            dir: Some(dir),
            inline: true,
        }
    }

    fn keep(mut self) {
        self.dir = None;
    }

    /// Removes the folder now, on a blocking thread, and waits for it.
    async fn clear(mut self) {
        if let Some(p) = self.dir.take() {
            let _ = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(p)).await;
        }
    }
}

impl Drop for Scrap {
    fn drop(&mut self) {
        let Some(p) = self.dir.take() else { return };
        if self.inline {
            let _ = std::fs::remove_dir_all(&p);
            return;
        }
        // First out of the way, under a name of its own (one quick rename): a retry of the same id may start at once,
        // and its new folder must never be what this removal deletes. What a removal leaves goes at the next start.
        let aside = p
            .parent()
            .map(|d| d.join(format!(".scrap-{}", crate::jobs::random_uuid())));
        // Not flushed: it is being removed.
        let p = match aside {
            Some(a) if std::fs::rename(&p, &a).is_ok() => a,
            _ => p,
        };
        // A thread, not the runtime's blocking pool: it finishes while the process runs, even as the runtime ends.
        let spawned = std::thread::Builder::new()
            .name("ovs-addon-scrap".into())
            .spawn({
                let p = p.clone();
                move || {
                    let _ = std::fs::remove_dir_all(&p);
                }
            });
        if spawned.is_err() {
            let _ = std::fs::remove_dir_all(&p);
        }
    }
}

/// The install job: its partial folder goes on any failure, and is cleared at the next core start if the app ends
/// mid-way.
async fn run(m: Arc<Models>, plan: Plan, ctx: JobCtx) -> Result<Value, JobError> {
    let id = plan.found.addon.id.clone();
    let done = m.paths.addons().join(&id);
    if done.exists() {
        return Err(JobError::failed(format!(
            "{} is already installed.",
            plan.found.addon.name
        )));
    }
    let partial = m.paths.addons().join(PARTIAL).join(&id);
    // What an earlier try left (the app ended mid-download).
    let p = partial.clone();
    tokio::task::spawn_blocking(move || {
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join(FILES))
    })
    .await
    .map_err(JobError::failed)?
    .map_err(JobError::failed)?;
    // Dropped (a cancel, a panic): removed on a thread of its own; an error: removed before the job ends.
    let scrap = Scrap::on_runtime(partial.clone());
    match install_into(&m, &plan, &ctx, &partial, &done).await {
        Ok(name) => {
            scrap.keep();
            ctx.log(format!("{name} is installed."));
            Ok(json!({ "addon": id, "installed": true }))
        }
        Err(e) => {
            scrap.clear().await;
            Err(e)
        }
    }
}

/// Downloads, checks and records the add-on in `partial`, then moves it into place as `done`; its name.
async fn install_into(
    m: &Arc<Models>,
    plan: &Plan,
    ctx: &JobCtx,
    partial: &Path,
    done: &Path,
) -> Result<String, JobError> {
    if plan.found.addon.kind == AddonKind::Lora {
        install::add_peft(m, ctx, &plan.recipe).await?;
    }
    let bytes: u64 = plan.found.addon.files.iter().map(|f| f.bytes).sum();
    ctx.log(format!(
        "Downloading {} ({:.1} MB)…",
        plan.found.addon.name,
        bytes as f64 / 1e6
    ));
    let files = ModelFiles {
        repo: plan.found.repo.clone(),
        allow: plan
            .found
            .addon
            .files
            .iter()
            .map(|f| f.path.clone())
            .collect(),
        revision: Some(plan.found.revision.clone()),
        gated: plan.found.gated,
        sha256: Default::default(),
    };
    let python = install::python_for(m, &plan.recipe);
    install::fetch_into(m, ctx, &python, &files, &partial.join(FILES), (0.1, 0.9)).await?;

    ctx.log("Checking the files…".to_string());
    let (m2, expect, verified, dir) = (
        m.clone(),
        plan.found.addon.clone(),
        plan.found.verified,
        partial.join(FILES),
    );
    let checked = tokio::task::spawn_blocking(move || check_download(&m2, &expect, verified, &dir))
        .await
        .map_err(JobError::failed)?
        .map_err(JobError::failed)?;
    let mut addon = plan.found.addon.clone();
    addon.files = checked;
    // A verified entry's class (and modes) is what OVS read and chose: xinsir's union ControlNet names the plain
    // `ControlNetModel` in its config. Any other ControlNet's class comes from the config that was kept.
    if addon.kind == AddonKind::Controlnet && !(plan.found.verified && addon.class.is_some()) {
        // The class of what is kept, from its own config.
        let class = std::fs::read(partial.join(FILES).join("config.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v["_class_name"].as_str().map(str::to_string))
            .filter(|c| controlnet_class(c))
            .ok_or_else(|| {
                JobError::failed(format!(
                    "{} is not a diffusers ControlNet OVS runs (its config.json names no ControlNet class).",
                    addon.name
                ))
            })?;
        addon.class = Some(class);
    }
    if !plan.found.verified {
        addon.trigger = trigger_words(m, &plan.found.repo).await;
    }
    addon.preview = save_preview(m, &plan.found.repo, partial).await;
    addon.installed_at = Some(crate::jobs::now_ms());
    ctx.progress(0.95);

    // The record last, then into place with its files in one rename.
    publish(partial, done, &addon)
        .map_err(|e| JobError::failed(format!("Could not move {} into place: {e}", addon.name)))?;
    Ok(addon.name)
}

/// Moves the checked `partial` folder into place as `done`, with `a` as its record: the record is written into the
/// partial folder last (after its files were checked and hashed), then one rename publishes files and record together,
/// so a crash never leaves an add-on's files without its record.
fn publish(partial: &Path, done: &Path, a: &Addon) -> std::io::Result<()> {
    write_record(partial, a)?;
    ovs_disk::publish(partial, done)
}

/// Writes `addon.json` whole.
fn write_record(dir: &Path, a: &Addon) -> std::io::Result<()> {
    ovs_disk::write_whole(
        &dir.join("addon.json"),
        serde_json::to_vec_pretty(a).map_err(std::io::Error::other)?,
    )
}

/// Every file under `dir`, relative with `/`; a link anywhere is an error (nothing is followed out of the folder).
fn walk(dir: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let rd = std::fs::read_dir(&d).map_err(|e| format!("cannot read {d:?}: {e}"))?;
        for e in rd {
            let e = e.map_err(|e| e.to_string())?;
            let meta = std::fs::symlink_metadata(e.path()).map_err(|e| e.to_string())?;
            let rel = e
                .path()
                .strip_prefix(dir)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            if meta.file_type().is_symlink() {
                return Err(format!("{rel} is a link, which an add-on may not have"));
            }
            if meta.is_dir() {
                stack.push(e.path());
            } else {
                out.push(rel);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Checks a download in `dir` against what was asked (`expect.files`): exactly those files, each `.safetensors` a
/// well-formed one, each `.json` JSON, a verified entry's SHA-256s matched, none blocked, within the size cap. The
/// files' records, with their hashes and sizes.
fn check_download(
    m: &Models,
    expect: &Addon,
    verified: bool,
    dir: &Path,
) -> Result<Vec<AddonFile>, String> {
    // huggingface_hub's own bookkeeping for a `local_dir` download.
    let cache = dir.join(".cache");
    if std::fs::symlink_metadata(&cache).is_ok_and(|m| m.is_dir()) {
        std::fs::remove_dir_all(&cache).map_err(|e| e.to_string())?;
    }
    let found = walk(dir)?;
    let wanted: Vec<&str> = expect.files.iter().map(|f| f.path.as_str()).collect();
    if let Some(extra) = found.iter().find(|f| !wanted.contains(&f.as_str())) {
        return Err(format!(
            "The download of {} holds a file that was not asked for ({extra}), so nothing was kept.",
            expect.name
        ));
    }
    let blocked = m.blocked();
    let mut out = Vec::new();
    for f in &expect.files {
        if !keepable(&f.path) {
            return Err(format!("{} is not a file OVS keeps.", f.path));
        }
        let path = dir.join(&f.path);
        if !path.is_file() {
            return Err(format!("{} did not download.", f.path));
        }
        if f.path.to_lowercase().ends_with(".safetensors") {
            check_file(&path).map_err(|e| format!("{}: {e}", f.path))?;
        } else {
            let len = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
            let ok = len <= JSON_MAX
                && std::fs::read(&path)
                    .ok()
                    .is_some_and(|b| serde_json::from_slice::<Value>(&b).is_ok());
            if !ok {
                return Err(format!("{} is not a JSON file.", f.path));
            }
        }
        let sha = sha256_file(&path).map_err(|e| format!("{}: {e}", f.path))?;
        let bytes = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
        if verified && !sha.eq_ignore_ascii_case(&f.sha256) {
            return Err(format!(
                "{} does not match the SHA-256 the verified list pinned, so nothing was kept.",
                f.path
            ));
        }
        if let Some((_, why)) = blocked.iter().find(|(b, _)| *b == sha) {
            return Err(format!("{} is blocked by the verified list: {why}", f.path));
        }
        out.push(AddonFile {
            path: f.path.clone(),
            sha256: sha,
            bytes,
        });
    }
    let total: u64 = out.iter().map(|f| f.bytes).sum();
    if total > cap(expect.kind) {
        return Err(format!(
            "{} is bigger than OVS allows for this kind of add-on.",
            expect.name
        ));
    }
    Ok(out)
}

/// The words a LoRA's card says call it up (`cardData.instance_prompt`, one or a list); none when the card says none
/// or cannot be read.
async fn trigger_words(m: &Models, repo: &str) -> Vec<String> {
    let url = format!("{HF}/api/models/{repo}");
    let fetch = m.fetch.clone();
    let got = tokio::time::timeout(
        CARD_WAIT,
        tokio::task::spawn_blocking(move || fetch.get(&url)),
    )
    .await;
    let Ok(Ok(Ok(bytes))) = got else {
        return vec![];
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        return vec![];
    };
    let words = match &v["cardData"]["instance_prompt"] {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => vec![],
    };
    words
        .into_iter()
        .map(|w| w.trim().chars().take(200).collect::<String>())
        .filter(|w| !w.is_empty())
        .take(8)
        .collect()
}

/// Saves the repository's preview picture as `preview.<ext>` in `dir`; its file name, or none (no small picture, or
/// one that cannot be read now).
async fn save_preview(m: &Models, repo: &str, dir: &Path) -> Option<String> {
    let (bytes, ct) = super::addon_store::preview(m, repo).await.ok()?;
    let ext = match ct {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => return None,
    };
    let name = format!("preview.{ext}");
    // Flushed: with its folder, as it is published.
    std::fs::write(dir.join(&name), bytes).ok()?;
    Some(name)
}

/// A file name's stem as an id part: lowercase ASCII letters, digits, `-` and `_` (anything else a `-`), at most 48
/// characters; `lora` when nothing is left.
fn slug(stem: &str) -> String {
    let mut out = String::new();
    for c in stem.to_lowercase().chars() {
        let c = if c.is_ascii_alphanumeric() || c == '_' {
            c
        } else {
            '-'
        };
        if c == '-' && (out.is_empty() || out.ends_with('-')) {
            continue;
        }
        out.push(c);
    }
    let out: String = out.trim_end_matches('-').chars().take(48).collect();
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "lora".into() } else { out }
}

/// Adds a LoRA from the user's disk (Decision 11): a `.safetensors` file only, its header checked, within the size
/// cap, copied into the add-on's folder (the original stays where it is), made for the family's base model. Its
/// licence is what the user says, else `unknown`. ControlNets and IP-Adapters from a file are refused in 2c.
pub async fn import_addon(
    m: Arc<Models>,
    path: &Path,
    kind: AddonKind,
    family: &str,
    licence: Option<&str>,
) -> ApiResult<Addon> {
    if kind != AddonKind::Lora {
        return Err(ApiError::invalid("From a file, only LoRAs for now."));
    }
    let is_safetensors = path
        .extension()
        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("safetensors"));
    if !is_safetensors {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "OnlySafetensors",
            "Only .safetensors files can be added: other kinds of weights can run code when they are loaded.",
        ));
    }
    let fam = m
        .family(family)
        .ok_or_else(|| ApiError::not_found(format!("There is no model family {family}.")))?;
    let support = m.addon_support(&fam);
    if !support.takes(AddonKind::Lora) {
        return Err(refused("kindNotTaken", "this file"));
    }
    let licence = licence
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| l.chars().take(100).collect::<String>())
        .unwrap_or_else(|| "unknown".into());
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || import_blocking(&m, &path, support.base, licence))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
}

fn import_blocking(
    m: &Models,
    path: &Path,
    base: Vec<String>,
    licence: String,
) -> ApiResult<Addon> {
    let meta = std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .ok_or_else(|| ApiError::not_found(format!("There is no file at {}.", path.display())))?;
    let too_big = || refused("tooBig", "this file");
    if meta.len() > cap(AddonKind::Lora) {
        return Err(too_big());
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let file = format!("{}.safetensors", slug(&stem));
    let internal = |e: std::io::Error| ApiError::internal(e.to_string());
    let partial = m
        .paths
        .addons()
        .join(PARTIAL)
        .join(format!("import-{}", crate::jobs::random_uuid()));
    std::fs::create_dir_all(partial.join(FILES)).map_err(internal)?;
    // On a blocking thread already (import_addon): a drop removes it here and now.
    let scrap = Scrap::blocking(partial.clone());
    // The copy is what is checked and kept: the original may change after.
    let copy = partial.join(FILES).join(&file);
    std::fs::copy(path, &copy).map_err(internal)?;
    let bytes = check_file(&copy).map_err(ApiError::invalid)?;
    if bytes > cap(AddonKind::Lora) {
        return Err(too_big());
    }
    let sha = sha256_file(&copy).map_err(internal)?;
    let name: String = if stem.is_empty() {
        file.clone()
    } else {
        stem.chars().take(100).collect()
    };
    if let Some((_, why)) = m.blocked().iter().find(|(b, _)| *b == sha) {
        return Err(blocked(&name, why));
    }
    let id = format!("file--{}--{}", slug(&stem), &sha[..8]);
    let done = m.paths.addons().join(&id);
    if m.addon(&id).is_some() || done.exists() {
        return Err(already_installed(&name, &id));
    }
    let addon = Addon {
        id: id.clone(),
        name,
        kind: AddonKind::Lora,
        base,
        source: AddonSource::File,
        repo: None,
        revision: None,
        page: None,
        files: vec![AddonFile {
            path: file.clone(),
            sha256: sha,
            bytes,
        }],
        weight: Some(file),
        encoder: None,
        class: None,
        modes: None,
        licence,
        licence_name: None,
        adult: false,
        gated: false,
        trigger: vec![],
        preview: None,
        installed_at: Some(crate::jobs::now_ms()),
    };
    // The record last, then into place with its file in one rename.
    publish(&partial, &done, &addon).map_err(internal)?;
    scrap.keep();
    Ok(addon)
}

/// The folder of installed add-on `id` (an id, never a path; a folder, never a link to one): 400 for a bad id, 404
/// when there is none. The one check before a removal.
pub fn removable(m: &Models, id: &str) -> ApiResult<PathBuf> {
    if !plain_id(id) {
        return Err(ApiError::invalid(format!("{id:?} is not an add-on id")));
    }
    let dir = m.paths.addons().join(id);
    if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return Err(ApiError::not_found(format!("{id} is not installed")));
    }
    Ok(dir)
}

/// The preview picture saved with add-on `id` and its content type. `NotFound` when it is not installed or has none;
/// `Forbidden` for an adult one while Settings does not show them.
pub fn saved_preview(m: &Models, id: &str) -> ApiResult<(Vec<u8>, &'static str)> {
    let dir = removable(m, id)?;
    let a = m
        .addon(id)
        .ok_or_else(|| ApiError::not_found(format!("{id} is not installed")))?;
    if a.adult && !crate::settings::load_settings(&m.paths.home).show_adult_addons {
        return Err(ApiError::forbidden("Adult add-ons are off in Settings."));
    }
    let none = || ApiError::not_found(format!("{id} has no preview picture"));
    let name = a.preview.as_deref().ok_or_else(none)?;
    let ct = match name {
        "preview.png" => "image/png",
        "preview.jpg" => "image/jpeg",
        "preview.webp" => "image/webp",
        _ => return Err(none()),
    };
    // A plain file only: a link in its place (to anything on the PC) is never followed.
    let path = dir.join(name);
    if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file()) {
        return Err(none());
    }
    let bytes = std::fs::read(&path).map_err(|_| none())?;
    Ok((bytes, ct))
}

/// Removes everything under `<home>/addons/.partial`: downloads, imports and removals an app that ended mid-way left
/// (each is otherwise cleared only by the next install of the same id). Says what went. For the core's start, when no
/// add-on job can be running. Blocking.
pub fn clear_leftovers(m: &Models) {
    let root = m.paths.addons().join(PARTIAL);
    let Ok(meta) = std::fs::symlink_metadata(&root) else {
        return;
    };
    // `.partial` itself a link or a junction: only the link goes, never what it points to.
    if !meta.is_dir() || meta.file_type().is_symlink() {
        let gone = std::fs::remove_file(&root).or_else(|_| std::fs::remove_dir(&root));
        match gone {
            Ok(()) => eprintln!("note: removed {root:?}, which was not a folder of OVS's own"),
            Err(e) => eprintln!(
                "warning: {root:?} is not a folder of OVS's own and could not be removed: {e}"
            ),
        }
        return;
    }
    let Ok(rd) = std::fs::read_dir(&root) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        // A link is removed as itself, never followed.
        let gone = if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_file(&p).or_else(|_| std::fs::remove_dir(&p))
        };
        match gone {
            Ok(()) => eprintln!(
                "note: removed {p:?}, left by an add-on download, import or removal that did not end"
            ),
            Err(e) => eprintln!(
                "warning: could not remove {p:?}, left by an add-on job that did not end: {e}"
            ),
        }
    }
}

/// Removes add-on `id`: its folder is moved out of the list in one rename, then deleted. The caller stops the engine
/// first (it may hold a ControlNet's files open).
pub fn remove_addon(m: &Models, id: &str) -> ApiResult<()> {
    let dir = removable(m, id)?;
    let trash_root = m.paths.addons().join(PARTIAL);
    std::fs::create_dir_all(&trash_root).map_err(|e| ApiError::internal(e.to_string()))?;
    let trash = trash_root.join(format!(".removing-{}", crate::jobs::random_uuid()));
    // Not flushed: it is being removed.
    std::fs::rename(&dir, &trash).map_err(|e| {
        ApiError::new(
            StatusCode::CONFLICT,
            "Busy",
            format!(
                "{id} is in use and could not be removed ({e}); try again when the generation ends."
            ),
        )
    })?;
    if let Err(e) = std::fs::remove_dir_all(&trash) {
        eprintln!("warning: removed add-on {id} left files in {trash:?}: {e}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("Pixel Art XL"), "pixel-art-xl");
        assert_eq!(slug("수채화 스타일"), "lora");
        assert_eq!(slug("수채화_v2"), "_v2");
        assert_eq!(slug("--a..b--"), "a-b");
        assert_eq!(slug(&"x".repeat(80)).len(), 48);
    }

    #[test]
    fn keeps_only_plain_safetensors_and_json_paths() {
        for ok in [
            "a.safetensors",
            "sdxl_models/image_encoder/config.json",
            "B.SafeTensors",
        ] {
            assert!(keepable(ok), "{ok}");
        }
        for bad in [
            "a.ckpt",
            "a.bin",
            "a.pt",
            "a.pth",
            "a.pkl",
            "../a.safetensors",
            "/a.safetensors",
            "a\\b.safetensors",
            "c:a.safetensors",
            "a//b.json",
            "./a.json",
            "",
        ] {
            assert!(!keepable(bad), "{bad}");
        }
    }

    /// A folder under the system temp folder, removed when dropped.
    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir() -> TempDir {
        let d = std::env::temp_dir().join(format!(
            "ovs-publish-{}-{}",
            std::process::id(),
            crate::jobs::random_uuid()
        ));
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }

    fn sample(id: &str) -> Addon {
        serde_json::from_value(json!({
            "id": id, "name": "Sample", "kind": "lora", "base": ["a/b"], "source": "file",
            "files": [{"path": "a.safetensors", "sha256": "0".repeat(64), "bytes": 4}],
            "weight": "a.safetensors", "licence": "mit", "installedAt": 1
        }))
        .unwrap()
    }

    fn partial_with_files(root: &Path, id: &str) -> PathBuf {
        let partial = root.join(PARTIAL).join(id);
        std::fs::create_dir_all(partial.join(FILES)).unwrap();
        std::fs::write(partial.join(FILES).join("a.safetensors"), b"data").unwrap();
        partial
    }

    /// The record is written into the partial folder before the one move, so the move publishes the files and the
    /// record together: no crash can leave an add-on's files without its record.
    #[test]
    fn the_record_moves_in_with_the_files() {
        let root = temp_dir();
        let partial = partial_with_files(&root.0, "x");
        let done = root.0.join("x");
        publish(&partial, &done, &sample("x")).unwrap();
        assert!(!partial.exists());
        assert!(done.join(FILES).join("a.safetensors").is_file());
        let kept: Addon =
            serde_json::from_slice(&std::fs::read(done.join("addon.json")).unwrap()).unwrap();
        assert_eq!(kept, sample("x"));
        let mut left = std::fs::read_dir(&done).unwrap().flatten();
        assert!(!left.any(|e| e.path().extension().is_some_and(|x| x == "tmp")));

        // The move fails (a folder with files is in the way): the record was already beside the files.
        let partial = partial_with_files(&root.0, "y");
        let done = root.0.join("y");
        std::fs::create_dir_all(&done).unwrap();
        std::fs::write(done.join("in-the-way"), b"x").unwrap();
        assert!(publish(&partial, &done, &sample("y")).is_err());
        assert!(partial.join("addon.json").is_file());
    }

    /// A scrap dropped on the async runtime (a cancel) hands the removal to a thread of its own, which still removes
    /// the folder; [`Scrap::clear`] removes it before it returns; one on a blocking thread removes it at once.
    #[tokio::test(flavor = "current_thread")]
    async fn scrap_removes_its_folder_off_the_runtime() {
        let root = temp_dir();
        let a = partial_with_files(&root.0, "a");
        drop(Scrap::on_runtime(a.clone()));
        for _ in 0..500 {
            if !a.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!a.exists());
        let b = partial_with_files(&root.0, "b");
        Scrap::on_runtime(b.clone()).clear().await;
        assert!(!b.exists());
        let c = partial_with_files(&root.0, "c");
        drop(Scrap::blocking(c.clone()));
        assert!(!c.exists());
        let d = partial_with_files(&root.0, "d");
        Scrap::on_runtime(d.clone()).keep();
        assert!(d.join(FILES).join("a.safetensors").is_file());
    }

    /// M1: a scrap dropped on the runtime (a panic) moves its folder aside before the drop returns, so a retry of the
    /// same id that starts at once makes a new `.partial/<id>` the old removal never touches.
    #[tokio::test(flavor = "current_thread")]
    async fn a_dropped_scrap_moves_its_folder_aside_at_once() {
        let root = temp_dir();
        let a = partial_with_files(&root.0, "a");
        drop(Scrap::on_runtime(a.clone()));
        assert!(!a.exists(), "moved aside before the drop returned");
        let again = partial_with_files(&root.0, "a");
        let scraps = || {
            std::fs::read_dir(root.0.join(PARTIAL))
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(".scrap-"))
                .count()
        };
        for _ in 0..500 {
            if scraps() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(scraps(), 0);
        assert!(again.join(FILES).join("a.safetensors").is_file());
    }

    #[test]
    fn controlnet_classes() {
        assert!(controlnet_class("ControlNetModel"));
        assert!(controlnet_class("ControlNetUnionModel"));
        assert!(controlnet_class("FluxControlNetModel"));
        assert!(!controlnet_class("UNet2DConditionModel"));
    }
}
