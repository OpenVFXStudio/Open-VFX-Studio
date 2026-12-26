//! The model store (spec: Open-VFX-Studio-dev specs/2026-12-07-model-store-design.md): cards for OVS-verified models,
//! models installed here, and Hugging Face search results, each with its verdict for this PC; and installing a
//! Hugging Face model through a runner (a recipe is generated for it once it installed).
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use ovs_project::{Actor, ActorKind};
use serde::Serialize;
use serde_json::{Value, json};

use super::Models;
use super::download::{self, Download};
use super::generated::Task;
use super::hub::{self, HfRepo};
use super::install;
use super::recipe::{ModelFiles, PythonNeeds, Recipe};
use super::runners::{self, Runner};
use super::sysinfo::SystemInfo;
use super::verdict::{Candidate, Source, Status, Verdict, verdict};
use crate::agent_install::InstallDeps;
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobError, JobSpec, LANE_INSTALL};
use crate::service::ProjectService;

/// How long a Hugging Face repository's metadata is reused.
pub(crate) const HUB_TTL: Duration = Duration::from_secs(600);
/// Search results looked at (each needs its file list).
/// Hugging Face models per page of the library (the next page: `page=1`, ...).
const HF_LIMIT: usize = 20;

#[derive(Debug, Clone, Default)]
pub struct StoreQuery {
    /// `installed`, `verified`, `hf`; `None` = installed + verified, plus Hugging Face when `q` or `capability`.
    pub source: Option<String>,
    pub q: String,
    pub capability: Option<String>,
    pub runs_here: bool,
    pub commercial: bool,
    pub verified_only: bool,
    /// Only installed and verified models, without asking Hugging Face (shown at once while it is searched).
    pub no_hf: bool,
    /// Which page of Hugging Face results (0 first): a later page has only Hugging Face's next models.
    pub page: usize,
    /// The order of Hugging Face's results: most downloaded (default), newest, or trending.
    pub sort: super::hub::Sort,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub id: String,
    pub name: String,
    pub summary: String,
    /// `summary` in Korean, when the recipe has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary_ko: Option<String>,
    pub source: Source,
    pub kind: String,
    pub capabilities: Vec<String>,
    pub runner: Option<String>,
    pub repo: Option<String>,
    /// Of a model with no Hugging Face repository: the page of the GitHub release its files are in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_page: Option<String>,
    pub size_gb: f64,
    /// Not installed: what an install fetches on this PC, the packages that are not here among it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download: Option<Download>,
    pub vram_gb: f64,
    pub license: Option<String>,
    pub commercial: Option<bool>,
    /// What the licence allows, from OVS's one table ([`crate::licence`]): the studio shows this.
    pub label: crate::licence::Label,
    pub downloads: Option<u64>,
    /// When a Hugging Face model's repository was made: how new it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// A Hugging Face model's likes: how much people think of it (a new one has few downloads yet).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub likes: Option<u64>,
    pub remote_code: bool,
    /// It is in the models' folder, not checked yet: an install checks it ([`Models::unchecked`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unchecked: bool,
    pub verdict: Verdict,
    /// A family model: the variant of each part this PC would install (part -> variant id).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variants: Option<BTreeMap<String, String>>,
    /// The error of the one try OVS gave an unverified model right after installing it, when it failed.
    pub smoke_error: Option<String>,
    /// The error of the one small run OVS gave a family it made from a Hugging Face repository right after installing
    /// it, when it failed (the model stays installed).
    pub trial_error: Option<String>,
    /// An agent-made model: `working`, or `notWorkingYet` (no version has worked: Remove clears it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_state: Option<&'static str>,
    /// The last try's error of the version being made, if it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_error: Option<String>,
    /// An agent-made model whose adapter loads a decoder in half precision: what to change ([`super::agent::note_of`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// An agent-made family written by older model rules: what each newer version added ([`super::family_rules::behind`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules_behind: Vec<&'static str>,
    /// An entry of the model collection: this PC's build and its state, an update, a withdrawal ([`super::collection`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collection: Option<super::collection::Info>,
}

/// An agent's request to install a model OVS has not verified. Only the user answers it (in the studio).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    pub id: String,
    /// `hf` (a Hugging Face model OVS has a runner for or makes a family of), `agentModel` (one the user's agent made:
    /// `agent`), `agentFamily` (a family the user's agent wrote, whose code runs in the OVS engine: `agent`),
    /// `scenePackage` (an npm package for the project's scenes: `repo` is its name, `revision` the exact npm spec) or `addon`
    /// (a LoRA, ControlNet or IP-Adapter: `addon`), or `untried` (an entry of the collection nobody tried on this kind of
    /// PC: `repo` is its id).
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<super::agent::AgentRequest>,
    pub repo: String,
    pub name: String,
    /// All that a yes fetches on this PC.
    pub size_gb: f64,
    /// Python packages come along whose size is not known: they are not in `size_gb`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
    /// The model runs code from its download; approving it also allows that.
    pub remote_code: bool,
    /// The commit the request is for: approving installs this one only.
    pub revision: String,
    /// `hf` of a repository OVS makes a family of: the version of its denoiser the agent asked for (an inspection's
    /// version id), or of the entry of the collection, which approving installs; none: the one this PC would take.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The agent that asked (its actor name).
    pub client: String,
    /// Milliseconds since the epoch.
    pub at: i64,
    /// `scenePackage`: the project the agent asked for; the yes installs there.
    #[serde(skip)]
    pub project: Option<std::path::PathBuf>,
    /// `addon`: the add-on asked for (name, kind, licence label, size, page, preview picture, adult); `repo` and
    /// `revision` are its repository and the commit the yes installs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub addon: Option<super::addon_install::AddonAsk>,
    /// `scenePackage`: who published it and how many packages come along (`name` has the exact version).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<crate::scene_packages::PackageAsk>,
}

pub fn approvals(m: &Models) -> Vec<Approval> {
    m.approvals.lock().unwrap().clone()
}

pub(crate) fn announce_approvals(m: &Models, svc: &ProjectService) {
    svc.emit(&crate::events::CoreEvent::ModelApprovals {
        approvals: approvals(m),
    });
}

/// Records (once per repository) an agent's request and answers the agent that the user was asked.
fn request_approval(m: &Models, card: &Card, revision: &str, actor: &Actor) -> ApiError {
    let repo = card.repo.clone().unwrap_or_else(|| card.id.clone());
    let asked = Asked {
        repo,
        name: card.name.clone(),
        download: card.download.clone(),
        remote_code: card.remote_code,
        version: None,
    };
    ask_user(m, asked, revision, actor)
}

/// What an agent asked to install, as the user is asked about it.
struct Asked {
    repo: String,
    name: String,
    download: Option<Download>,
    remote_code: bool,
    version: Option<String>,
}

/// [`request_approval`] for what `asked` names: one request per repository; asking for another version or commit
/// replaces the earlier request.
fn ask_user(m: &Models, asked: Asked, revision: &str, actor: &Actor) -> ApiError {
    let Asked {
        repo,
        name,
        download,
        remote_code,
        version,
    } = asked;
    let (size_gb, more) = download.map_or((0.0, false), |d| (d.gb, d.more));
    let (id, new) = {
        let mut list = m.approvals.lock().unwrap();
        let hf = |a: &Approval| a.kind == "hf" && a.repo == repo;
        if let Some(a) = list
            .iter()
            .find(|a| hf(a) && a.version == version && a.revision == revision)
        {
            (a.id.clone(), false)
        } else {
            list.retain(|a| !hf(a));
            let id = crate::jobs::random_uuid();
            list.push(Approval {
                id: id.clone(),
                kind: "hf".into(),
                agent: None,
                repo: repo.clone(),
                name,
                size_gb,
                more,
                remote_code,
                revision: revision.to_string(),
                version,
                client: actor.name.clone(),
                at: crate::jobs::now_ms(),
                project: None,
                addon: None,
                package: None,
            });
            (id, true)
        }
    };
    super::allowed::asked(
        id,
        new,
        format!(
            "OVS has not verified {repo}, so it asked the user to allow the install in the studio. Tell the user, and check list_models later: it appears there once they said yes."
        ),
    )
}

/// Asks the user about an entry of the collection that nobody tried on this kind of PC (one request per model) and
/// answers the agent.
pub(crate) fn request_untried(m: &Models, r: &Recipe, actor: &Actor) -> ApiError {
    let kind = super::collection::UNTRIED;
    let download = download::now(m, r);
    let version = r.entry.build.as_ref().and_then(|b| b.version.clone());
    let (id, new) = {
        let mut list = m.approvals.lock().unwrap();
        // Another version of it asked for now is what the user answers.
        list.retain(|a| a.kind != kind || a.repo != r.id || a.version == version);
        let there = list.iter().find(|a| a.kind == kind && a.repo == r.id);
        if let Some(a) = there {
            (a.id.clone(), false)
        } else {
            let id = crate::jobs::random_uuid();
            list.push(Approval {
                id: id.clone(),
                kind: kind.into(),
                agent: None,
                repo: r.id.clone(),
                name: r.name.clone(),
                size_gb: download.gb,
                more: download.more,
                remote_code: false,
                revision: String::new(),
                version,
                client: actor.name.clone(),
                at: crate::jobs::now_ms(),
                project: None,
                addon: None,
                package: None,
            });
            (id, true)
        }
    };
    super::allowed::asked(
        id,
        new,
        format!(
            "Nobody has tried {} on this kind of PC yet, so OVS asked the user to allow the install in the studio. Tell the user that it may not run here, and check list_models later: it appears there once they said yes.",
            r.name
        ),
    )
}

/// Asks the user about an agent-made model (one request per model: a newer one replaces it) and answers the agent.
pub(crate) fn request_agent_approval(
    m: &Models,
    req: super::agent::AgentRequest,
    actor: &Actor,
) -> ApiError {
    let (model, name) = (req.model.clone(), req.name.clone());
    let (total, more, text) = (
        req.download_here.gb,
        req.download_here.more,
        req.download_here.text.clone(),
    );
    let id = crate::jobs::random_uuid();
    {
        let mut list = m.approvals.lock().unwrap();
        list.retain(|a| a.agent.as_ref().is_none_or(|r| r.model != model));
        list.push(Approval {
            id: id.clone(),
            kind: if req.code {
                "agentFamily"
            } else {
                "agentModel"
            }
            .into(),
            repo: req
                .download
                .repos
                .keys()
                .next()
                .cloned()
                .unwrap_or_default(),
            name: name.clone(),
            size_gb: total,
            more,
            remote_code: false,
            revision: String::new(),
            version: None,
            client: actor.name.clone(),
            at: crate::jobs::now_ms(),
            project: None,
            addon: None,
            package: None,
            agent: Some(req),
        });
    }
    super::allowed::asked(
        id,
        true,
        format!(
            "OVS asked the user to allow {name} ({text} to download, and running the code you wrote) in the studio. Tell the user, then wait: once they say yes, OVS installs it and tries it once; the install job appears in get_status, and get_job tells whether it works."
        ),
    )
}

/// Asks the user about an add-on an agent wants (one request per add-on: asking for another commit replaces it) and
/// answers the agent.
pub(crate) fn request_addon_approval(
    m: &Models,
    ask: super::addon_install::AddonAsk,
    repo: &str,
    revision: &str,
    actor: &Actor,
) -> ApiError {
    let name = ask.name.clone();
    let (id, new) = {
        let mut list = m.approvals.lock().unwrap();
        let same = |a: &Approval| a.addon.as_ref().is_some_and(|x| x.id == ask.id);
        if let Some(a) = list
            .iter()
            .find(|a| same(a) && a.revision == revision && a.addon.as_ref() == Some(&ask))
        {
            (a.id.clone(), false)
        } else {
            list.retain(|a| !same(a));
            let id = crate::jobs::random_uuid();
            list.push(Approval {
                id: id.clone(),
                kind: "addon".into(),
                agent: None,
                repo: repo.to_string(),
                name: ask.name.clone(),
                size_gb: ask.bytes as f64 / 1e9,
                more: false,
                remote_code: false,
                revision: revision.to_string(),
                version: None,
                client: actor.name.clone(),
                at: crate::jobs::now_ms(),
                project: None,
                addon: Some(ask),
                package: None,
            });
            (id, true)
        }
    };
    super::allowed::asked(
        id,
        new,
        format!(
            "OVS asked the user to allow the add-on {name} ({repo}) in the studio. Tell the user, and check list_addons later: it appears there once they said yes."
        ),
    )
}

/// The user's answer to an agent's request: `Some(job)` when approved, `None` when declined.
pub async fn decide_approval(
    m: Arc<Models>,
    svc: &ProjectService,
    id: &str,
    approve: bool,
) -> ApiResult<Option<Job>> {
    let Some(a) = m
        .approvals
        .lock()
        .unwrap()
        .iter()
        .find(|a| a.id == id)
        .cloned()
    else {
        return Err(ApiError::not_found(format!("approval {id} not found")));
    };
    // Answered either way: the request goes, even when the install below is refused.
    m.approvals.lock().unwrap().retain(|x| x.id != id);
    announce_approvals(&m, svc);
    if !approve {
        return Ok(None);
    }
    if a.kind == super::collection::UNTRIED {
        return super::collection::approved(m.clone(), svc, &a.repo, a.version.as_deref())
            .await
            .map(Some);
    }
    if let Some(ask) = &a.addon {
        return super::addon_install::approved(m.clone(), svc, ask, &a.repo, &a.revision)
            .await
            .map(Some);
    }
    if let Some(req) = &a.agent {
        super::storage::room(&m, &req.name, req.room.0, req.room.1).await?;
    }
    if let Some(req) = a.agent.as_ref().filter(|r| r.code) {
        return super::agent_family::approved(m.clone(), svc, req).map(Some);
    }
    if let Some(req) = &a.agent {
        super::agent::write_allowed(&m.paths, &req.model, &req.download)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        return Ok(Some(super::agent::install_and_try(
            m.clone(),
            svc,
            &req.model,
        )));
    }
    let user = crate::service::default_actor();
    let job = hf_install(
        m.clone(),
        svc,
        &a.repo,
        a.remote_code,
        &user,
        Some(&a.revision),
        a.version.as_deref(),
    )
    .await?;
    Ok(Some(job))
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

/// Refuses an install the PC cannot take, with the verdict's reason (the same rule for agents and people).
fn refuse_by_verdict(card: &Card) -> ApiResult<()> {
    refuse_verdict(&card.name, card.repo.as_deref(), &card.verdict)
}

/// [`refuse_by_verdict`] for model `name` (from Hugging Face repository `repo`) judged `v`.
fn refuse_verdict(name: &str, repo: Option<&str>, v: &Verdict) -> ApiResult<()> {
    let r = &v.reasons;
    let (code, msg) = match v.status {
        Status::Ready | Status::Installable | Status::Slow => return Ok(()),
        Status::TooBig => (
            "TooBig",
            format!(
                "{name} needs {:.0} GB of graphics memory; this PC has {:.0} GB ({}).",
                r.gpu.need_gb, r.gpu.have_gb, r.gpu.name
            ),
        ),
        Status::NotEnoughDisk => {
            return Err(super::storage::no_room(
                name,
                r.disk.need_gb,
                r.disk.free_gb,
                false,
            ));
        }
        Status::UnsupportedHere => (
            "UnsupportedHere",
            if r.gpu.fit == "none" && r.platform == "mac" {
                format!(
                    "{name} needs a Mac with an Apple chip (M1 or newer): PyTorch, which runs the models, has no version for Intel Macs."
                )
            } else if r.gpu.fit == "none" {
                format!("{name} needs a graphics card OVS can use, and this PC has none.")
            } else {
                format!("{name} does not run on this kind of PC ({}).", r.platform)
            },
        ),
        Status::UnsupportedModel => (
            "UnsupportedModel",
            format!("OVS cannot run {name} yet: no runner for this kind of model."),
        ),
        Status::NeedsAccount => {
            return Err(RepoError::NeedsAccount(repo.unwrap_or(name).to_string())
                .into_api("HubUnavailable"));
        }
    };
    Err(ApiError::new(StatusCode::CONFLICT, code, msg))
}

/// The Python part of an install goes to the home, which may be on another drive than the models.
async fn room_for(m: &Models, name: &str, v: &Verdict) -> ApiResult<()> {
    if v.status == Status::Ready {
        return Ok(());
    }
    let d = &v.reasons.disk;
    super::storage::room(m, name, d.need_gb - d.env_gb, d.env_gb).await
}

/// The install rules for a model in the list: the verdict decides for everyone; an agent may install only what
/// OVS verified, and its request for anything else goes to the user.
pub async fn check_install(m: &Models, r: &Recipe, actor: &Actor) -> ApiResult<()> {
    let (sys, prefs) = (m.system().await, m.prefs().await);
    let card = recipe_card(m, r, &sys, prefs);
    refuse_by_verdict(&card)?;
    room_for(m, &card.name, &card.verdict).await?;
    // Files in a gated repository: the account must read it (terms accepted) before anything is asked or installed.
    let family = r.family.as_deref().and_then(|id| m.family(id));
    for (repo, allow) in gated_repos(r, family.as_ref(), &sys, prefs) {
        read_gated(m, &repo, &allow)
            .await
            .map_err(|e| e.into_api("HubUnavailable"))?;
    }
    if actor.kind == ActorKind::Agent && card.source == Source::Agent {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "MadeByAgent",
            format!(
                "{} is a model an agent made: change it with {}.",
                card.name,
                if r.family.is_some() {
                    "write_family"
                } else {
                    "write_model"
                }
            ),
        ));
    }
    if actor.kind == ActorKind::Agent && card.source != Source::Verified {
        if m.installed(&r.id) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "AlreadyInstalled",
                format!(
                    "{} is already installed and ready (id {}).",
                    card.name, card.id
                ),
            ));
        }
        let rev = r.revision.clone().unwrap_or_default();
        return Err(request_approval(m, &card, &rev, actor));
    }
    Ok(())
}

/// The error a try after the install recorded in the install marker (`smoke` for a runner's, `trial` for a family's),
/// if it failed.
fn failed_try(m: &Models, id: &str, key: &str) -> Option<String> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(m.paths.marker(id)).ok()?).ok()?;
    v[key]
        .as_str()?
        .strip_prefix("failed: ")
        .map(str::to_string)
}

pub(crate) fn set_marker_field(m: &Models, id: &str, key: &str, value: Value) {
    let path = m.paths.marker(id);
    let Some(mut v) = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    else {
        return;
    };
    v[key] = value;
    let _ = ovs_disk::write_whole(&path, serde_json::to_vec_pretty(&v).unwrap_or_default());
}

/// A plain Hugging Face repo id: `org/name`, each part letters, digits and `-_.` (not `.`/`..`). The id becomes a
/// folder name, so nothing else is taken.
pub fn plain_repo(id: &str) -> bool {
    let parts: Vec<&str> = id.split('/').collect();
    parts.len() == 2
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 96
                && *p != "."
                && *p != ".."
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        })
}

/// The id OVS gives a Hugging Face model: `hf--org--name`, lowercase.
pub fn hf_id(repo: &str) -> String {
    format!("hf--{}", repo.replace('/', "--").to_lowercase())
}

/// One decimal; below 1 GB to the megabyte (a small model is not "0 GB").
fn gb(bytes: u64) -> f64 {
    let gb = bytes as f64 / 1e9;
    let to = if gb < 1.0 { 1000.0 } else { 10.0 };
    (gb * to).round() / to
}

/// What installing `r` fetches on this PC.
pub(crate) fn download_of(
    m: &Models,
    r: &Recipe,
    sys: &SystemInfo,
    prefs: super::variants::Prefs,
) -> Download {
    let family = r.family.as_deref().and_then(|id| m.family(id));
    let family = family.as_ref();
    let disk_gb = super::verdict::needs(r, family, sys, prefs).1;
    let files_gb = disk_gb - there_gb(m, r, family);
    download::of(m, r, family, sys.gpu.backend(), files_gb)
}

/// The live install of `what` (a job named `Install <what> (<size>)`): the size may have become smaller meanwhile.
pub(crate) fn installing(svc: &ProjectService, what: &str) -> Option<Job> {
    let start = format!("Install {what} (");
    let jobs = svc.jobs().list().into_iter();
    jobs.into_iter()
        .find(|j| j.kind == "install-model" && j.state.is_live() && j.label.starts_with(&start))
}

/// Disk the shared PyTorch environment still needs for a model that uses it.
fn env_gb(m: &Models, torch: bool) -> f64 {
    if torch && !super::install::env_ready(m) {
        super::install::ENV_GB
    } else {
        0.0
    }
}

/// Disk recipe `r`'s Python still needs: the shared environment's, or that of its own (an update's lies beside the old
/// version's until it is in its place).
fn env_gb_of(m: &Models, r: &Recipe, download: &Download) -> f64 {
    // What `uv` kept from another model is linked into the new environment, not written again.
    if download.packages_gb == 0.0 && !download.more {
        0.0
    } else if !super::agent::own_env(r) {
        env_gb(m, r.python.torch)
    } else if r.python.torch && !super::install::python_for(m, r).is_file() {
        super::install::ENV_GB
    } else {
        0.0
    }
}

pub(crate) fn runner_platforms() -> BTreeMap<String, String> {
    [
        ("windows-nvidia", "works"),
        ("linux-nvidia", "works"),
        ("windows-amd", "unsupported"),
        ("linux-amd", "untested"),
        ("mac", "untested"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

/// The platforms of a Hugging Face model OVS runs with `runner`: [`runner_platforms`], and on Windows without a GPU
/// OVS can use, `untested` for runners whose verified models ran on the CPU (all but image and video generation): it
/// can be installed there, slower, and says it was not tried on the CPU.
pub fn platforms_of_runner(runner: Option<&super::runners::Runner>) -> BTreeMap<String, String> {
    let mut p = runner_platforms();
    if runner.is_some_and(|r| r.kind != "image" && r.kind != "video") {
        p.insert("windows-none".into(), "untested".into());
    }
    p
}

fn source_of(r: &Recipe) -> Source {
    match r.source.as_deref() {
        Some("huggingface") => Source::HuggingFace,
        Some("agent") => Source::Agent,
        _ => Source::Verified,
    }
}

/// How much of `r` is there without being checked.
fn there_gb(m: &Models, r: &Recipe, family: Option<&super::family::Family>) -> f64 {
    if !m.unchecked(&r.id) {
        return 0.0;
    }
    gb(super::checked::bytes_there(m, r, family))
}

/// What the verdict knows about recipe `r` on this PC, its family (if it has one) given: the GPU memory and download
/// of the variants this PC would install, the gate of their repositories, and whether it is installed. The store's
/// card and the inspection of a repository's versions (each with a family whose denoiser has that one variant) judge
/// through here.
pub(crate) fn recipe_candidate(
    m: &Models,
    r: &Recipe,
    family: Option<&super::family::Family>,
    sys: &SystemInfo,
    prefs: super::variants::Prefs,
) -> Candidate {
    let (vram_gb, disk_gb) = super::verdict::needs(r, family, sys, prefs);
    let gated = !gated_repos(r, family, sys, prefs).is_empty();
    let download = download::of(m, r, family, sys.gpu.backend(), disk_gb);
    Candidate {
        id: r.id.clone(),
        source: source_of(r),
        runner: r.runner.clone(),
        vram_gb,
        disk_gb,
        platforms: r.platforms.clone(),
        gated,
        account: gated && m.account_connected(),
        license: Some(r.license.clone()),
        commercial: Some(r.commercial),
        installed: m.installed(&r.id) && super::collection::installed_as(m, r),
        there_gb: there_gb(m, r, family),
        supported: true,
        remote_code: r.remote_code,
        env_gb: env_gb_of(m, r, &download),
        all_on_card: super::builds::own_env(r),
    }
}

pub(crate) fn recipe_card(
    m: &Models,
    r: &Recipe,
    sys: &SystemInfo,
    prefs: super::variants::Prefs,
) -> Card {
    let family = r.family.as_deref().and_then(|id| m.family(id));
    recipe_card_with(m, r, family, sys, prefs)
}

/// [`recipe_card`] with `r`'s family given (a family not kept yet is read from where it is being made).
pub(crate) fn recipe_card_with(
    m: &Models,
    r: &Recipe,
    family: Option<super::family::Family>,
    sys: &SystemInfo,
    prefs: super::variants::Prefs,
) -> Card {
    let c = recipe_candidate(m, r, family.as_ref(), sys, prefs);
    let (source, vram_gb, disk_gb) = (c.source, c.vram_gb, c.disk_gb);
    Card {
        id: r.id.clone(),
        name: r.name.clone(),
        summary: r.summary.clone(),
        summary_ko: r.summary_ko.clone(),
        source,
        kind: r.kind.clone(),
        capabilities: r.capabilities.clone(),
        runner: r.runner.clone(),
        repo: r
            .repo
            .clone()
            .or_else(|| r.files.first().map(|f| f.repo.clone())),
        release_page: super::release::page_of(r).filter(|_| r.repo.is_none() && r.files.is_empty()),
        size_gb: disk_gb,
        download: (!c.installed).then(|| {
            let files_gb = c.disk_gb - c.there_gb;
            download::of(m, r, family.as_ref(), sys.gpu.backend(), files_gb)
        }),
        vram_gb,
        license: Some(r.license.clone()),
        commercial: Some(r.commercial),
        label: crate::licence::recipe_label(r),
        downloads: None,
        created_at: None,
        likes: None,
        remote_code: r.remote_code,
        unchecked: m.unchecked(&r.id),
        verdict: verdict(&c, sys),
        variants: family.map(|f| super::variants::install_plan(&f, sys, prefs).picks),
        smoke_error: failed_try(m, &r.id, "smoke"),
        trial_error: failed_try(m, &r.id, "trial"),
        agent_state: (source == Source::Agent).then_some("working"),
        agent_error: (source == Source::Agent)
            .then(|| match super::agent::state(&m.paths, &r.id) {
                super::agent::AgentState::NotWorkingYet { error } => error,
                _ => super::agent::next_error(&m.paths, &r.id),
            })
            .flatten(),
        note: super::agent::note_of(r),
        rules_behind: m.rules_behind(r),
        collection: super::collection::info(m, r),
    }
}

/// What installing a Hugging Face model through a runner would take.
pub struct HfPlan {
    pub repo: HfRepo,
    pub runner: Option<&'static Runner>,
    pub files: Vec<String>,
    pub size_bytes: u64,
    pub vram_gb: f64,
    pub remote_code: bool,
}

pub fn plan_hf(repo: HfRepo) -> HfPlan {
    let names: Vec<String> = repo.files.iter().map(|(f, _)| f.clone()).collect();
    let tag = repo.model.pipeline_tag.clone().unwrap_or_default();
    let runner = runners::runner_for(&tag, repo.model.library.as_deref(), &names);
    let files = runner
        .and_then(|r| runners::select_files(r, &names))
        .unwrap_or_default();
    let size = |pred: &dyn Fn(&str) -> bool| {
        repo.files
            .iter()
            .filter(|(f, _)| files.contains(f) && pred(f))
            .map(|(_, s)| *s)
            .sum::<u64>()
    };
    let size_bytes = size(&|_| true);
    let weights = size(&|f| f.ends_with(".safetensors"));
    let vram_gb = runner
        .map(|r| runners::vram_estimate(r, weights))
        .unwrap_or(0.0);
    let remote_code = runner.is_some() && runners::needs_remote_code(&names);
    HfPlan {
        repo,
        runner,
        files,
        size_bytes,
        vram_gb,
        remote_code,
    }
}

fn hf_card(m: &Models, p: &HfPlan, sys: &SystemInfo) -> Card {
    let id = hf_id(&p.repo.model.id);
    let commercial = hub::commercial(p.repo.model.license.as_deref());
    let c = Candidate {
        id: id.clone(),
        source: Source::HuggingFace,
        runner: p.runner.map(|r| r.id.to_string()),
        vram_gb: p.vram_gb,
        disk_gb: gb(p.size_bytes),
        platforms: platforms_of_runner(p.runner),
        gated: p.repo.model.gated,
        account: p.repo.model.gated && m.account_connected(),
        license: p.repo.model.license.clone(),
        commercial,
        installed: m.installed(&id),
        there_gb: match p.runner {
            Some(r) if m.unchecked(&id) => there_gb(m, &hf_recipe(m, p, r), None),
            _ => 0.0,
        },
        supported: p.runner.is_some(),
        remote_code: p.remote_code,
        env_gb: env_gb(m, true),
        all_on_card: false,
    };
    Card {
        name: p
            .repo
            .model
            .id
            .rsplit('/')
            .next()
            .unwrap_or(&p.repo.model.id)
            .to_string(),
        summary: String::new(),
        summary_ko: None,
        source: Source::HuggingFace,
        kind: p
            .runner
            .map(|r| r.kind.to_string())
            .unwrap_or_else(|| p.repo.model.pipeline_tag.clone().unwrap_or_default()),
        capabilities: p
            .runner
            .map(|r| r.capabilities.iter().map(|c| c.to_string()).collect())
            .unwrap_or_default(),
        runner: c.runner.clone(),
        repo: Some(p.repo.model.id.clone()),
        release_page: None,
        size_gb: gb(p.size_bytes),
        download: p.runner.filter(|_| !c.installed).map(|r| {
            let files_gb = c.disk_gb - c.there_gb;
            download::of(m, &hf_recipe(m, p, r), None, sys.gpu.backend(), files_gb)
        }),
        vram_gb: p.vram_gb,
        license: p.repo.model.license.clone(),
        commercial,
        label: crate::licence::label(
            p.repo.model.license.as_deref(),
            p.repo.model.license_name.as_deref(),
        ),
        downloads: Some(p.repo.model.downloads),
        created_at: p.repo.model.created_at.clone(),
        likes: Some(p.repo.model.likes),
        remote_code: p.remote_code,
        unchecked: m.unchecked(&id),
        verdict: verdict(&c, sys),
        variants: None,
        smoke_error: None,
        trial_error: None,
        agent_state: None,
        agent_error: None,
        note: None,
        rules_behind: Vec::new(),
        collection: None,
        id,
    }
}

/// Why a repository could not be read for an install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoError {
    /// Gated, and no Hugging Face account is connected.
    NeedsAccount(String),
    /// Gated, and Hugging Face refused the connected account: the model's terms are not accepted.
    AcceptTerms(String),
    /// Hugging Face does not know the stored token (revoked or expired): connect again.
    Reconnect(String),
    /// Gated, and Hugging Face refused a token that was found unable to read gated repositories: a new token (or a
    /// new sign-in) is needed, not the terms.
    NoGatedAccess(String),
    /// Hugging Face could not be read (the message says why).
    Hub(String),
    /// What was asked for is not a Hugging Face model id (`org/name`): nothing was asked of Hugging Face.
    Invalid(String),
    /// A due renewal of the sign-in could not be done (`RenewFailed`, 502; `Keychain`, 500).
    Renew { code: &'static str, message: String },
}

impl RepoError {
    /// The answer for the studio and for agents (409 for the account's, 502 with `hub_code` for the network's).
    pub fn into_api(self, hub_code: &str) -> ApiError {
        match self {
            RepoError::NeedsAccount(repo) => ApiError::new(
                StatusCode::CONFLICT,
                "NeedsAccount",
                format!(
                    "{repo} needs your Hugging Face account. Connect it in Settings › Accounts, accept the model's terms on its page, then try again."
                ),
            )
            .with_link(Some(format!("{}/{repo}", hub::HF)), Some("accounts")),
            RepoError::AcceptTerms(repo) => ApiError::new(
                StatusCode::CONFLICT,
                "AcceptTerms",
                format!(
                    "Accept {repo}'s terms on its Hugging Face page with your account, then try again."
                ),
            )
            .with_link(Some(format!("{}/{repo}", hub::HF)), None),
            // Connecting again is done in Settings: there is no page to open for it.
            RepoError::Reconnect(_) => ApiError::new(
                StatusCode::CONFLICT,
                "NeedsAccount",
                "Your Hugging Face connection no longer works. Connect it again in Settings › Accounts.",
            )
            .with_link(None, Some("accounts")),
            RepoError::NoGatedAccess(_) => ApiError::new(
                StatusCode::CONFLICT,
                "NoGatedAccess",
                "Your Hugging Face token cannot download gated models. Sign in again, or create a token with 'Read access to public gated repositories'.",
            )
            .with_link(None, Some("accounts")),
            RepoError::Hub(e) => ApiError::new(StatusCode::BAD_GATEWAY, hub_code, e),
            RepoError::Invalid(m) => ApiError::invalid(m),
            RepoError::Renew { code, message } => ApiError::new(
                if code == "Keychain" {
                    StatusCode::INTERNAL_SERVER_ERROR
                } else {
                    StatusCode::BAD_GATEWAY
                },
                code,
                message,
            ),
        }
    }
}

/// Reads a repository for an install, with the user's account when it is gated: anonymous first (the same read as
/// the store's); a gated one is then read again with the token. The one place that turns what Hugging Face answers
/// into [`RepoError`]: the store, agent-made models and installs all read through here.
/// `allow`: the file patterns the install takes (empty: any); one such file is probed to tell whether the terms
/// were accepted.
pub async fn read_repo(m: &Models, id: &str, allow: &[String]) -> Result<HfRepo, RepoError> {
    let repo = hub_repo(m, id).await.map_err(RepoError::Hub)?;
    if !repo.model.gated {
        return Ok(repo);
    }
    read_gated(m, id, allow).await
}

/// A repository known to be gated, read with the user's token (no token: [`RepoError::NeedsAccount`]; refused by
/// Hugging Face: [`RepoError::AcceptTerms`]).
pub async fn read_gated(m: &Models, id: &str, allow: &[String]) -> Result<HfRepo, RepoError> {
    let Some(secrets) = m.secrets() else {
        return Err(RepoError::NeedsAccount(id.to_string()));
    };
    hub::repo_with_account(m.fetch.clone(), secrets, id, allow)
        .await
        .map_err(|e| repo_error(id, e))
}

/// A JSON file of a repository known to be gated (`model_index.json`), read with the user's token, refused as
/// [`read_gated`] is.
pub async fn read_gated_json(
    m: &Models,
    id: &str,
    sha: &str,
    path: &str,
) -> Result<Value, RepoError> {
    let Some(secrets) = m.secrets() else {
        return Err(RepoError::NeedsAccount(id.to_string()));
    };
    hub::file_json_with_account(m.fetch.clone(), secrets, id, sha, path)
        .await
        .map_err(|e| repo_error(id, e))
}

fn repo_error(id: &str, e: hub::AccountRead) -> RepoError {
    match e {
        hub::AccountRead::NoToken => RepoError::NeedsAccount(id.to_string()),
        hub::AccountRead::Invalid => RepoError::Reconnect(id.to_string()),
        hub::AccountRead::Refused => RepoError::AcceptTerms(id.to_string()),
        hub::AccountRead::NoGatedAccess => RepoError::NoGatedAccess(id.to_string()),
        hub::AccountRead::Failed(e) => RepoError::Hub(e),
        hub::AccountRead::Renew { code, message } => RepoError::Renew { code, message },
    }
}

/// The repositories of this recipe's files (a family's picked variants included) that are marked gated, each with
/// the file patterns the install takes from it.
fn gated_repos(
    r: &Recipe,
    family: Option<&super::family::Family>,
    sys: &SystemInfo,
    prefs: super::variants::Prefs,
) -> Vec<(String, Vec<String>)> {
    let picked = family
        .map(|f| super::variants::install_plan(f, sys, prefs).files)
        .unwrap_or_default();
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for f in r.files.iter().chain(&picked).filter(|f| f.gated) {
        match out.iter_mut().find(|(repo, _)| *repo == f.repo) {
            None => out.push((f.repo.clone(), f.allow.clone())),
            // Everything of it, or the patterns of both.
            Some((_, allow)) if allow.is_empty() => {}
            Some((_, allow)) if f.allow.is_empty() => allow.clear(),
            Some((_, allow)) => allow.extend(f.allow.iter().cloned()),
        }
    }
    out
}

/// One repository's metadata and files, reused for a few minutes.
pub async fn hub_repo(m: &Models, id: &str) -> Result<HfRepo, String> {
    if let Some((at, r)) = m.hub_cache.lock().unwrap().get(id)
        && at.elapsed() < HUB_TTL
    {
        return Ok(r.clone());
    }
    let r = hub::repo(m.fetch.clone(), id).await?;
    m.hub_cache
        .lock()
        .unwrap()
        .insert(id.to_string(), (Instant::now(), r.clone()));
    Ok(r)
}

/// The Hugging Face task of a store category no runner covers, to search a typed query in; `None` (frame
/// interpolation has no Hugging Face task) searches the words alone.
fn hf_task_without_runner(capability: &str) -> Option<&'static str> {
    match capability {
        // Video models come in as families (inspect_model, install_hf_model): listed by their task too.
        "text-to-video" => Some("text-to-video"),
        "text-to-speech" => Some("text-to-speech"),
        "text-to-audio" | "sound" => Some("text-to-audio"),
        "speech-to-text" => Some("automatic-speech-recognition"),
        "music" => Some("text-to-audio"),
        "upscale" => Some("image-to-image"),
        _ => None,
    }
}

/// Hugging Face results for `q` / `capability` as cards (unsupported kinds included, so people see why), page
/// `page` of them, and whether Hugging Face has more.
async fn hf_cards(
    m: &Models,
    q: &str,
    capability: Option<&str>,
    sys: &SystemInfo,
    page: usize,
    sort: hub::Sort,
) -> Result<(Vec<Card>, usize, bool), String> {
    // Hugging Face's search has no offset: ask for every page up to this one and keep this one's models.
    let limit = HF_LIMIT * (page + 1);
    let mut found = Vec::new();
    let mut more = false;
    if let Some(cap) = capability {
        // A category no runner covers: nothing on Hugging Face runs here without the agent (it can make one work), but
        // the category's own Hugging Face task lists them, most downloaded first, with or without words typed; the
        // cards say why they need the agent. Frame interpolation has no task: only typed words are searched.
        // A runner with no search (one only OVS's own recipes use, e.g. pose) has nothing on Hugging Face either.
        match runners::for_capability(cap) {
            Some(r) if !r.search.is_empty() => {
                found = hub::search_by(m.fetch.clone(), q, Some(r.search), limit, sort).await?;
                more = found.len() >= limit;
            }
            None if !q.trim().is_empty() || hf_task_without_runner(cap).is_some() => {
                found =
                    hub::search_by(m.fetch.clone(), q, hf_task_without_runner(cap), limit, sort)
                        .await?;
                more = found.len() >= limit;
            }
            _ => return Ok((Vec::new(), 0, false)),
        }
    } else {
        // Words for what a model does ("background") also find that kind of model by its tag, first.
        if let Some(r) = runners::for_words(q).filter(|r| !r.search.is_empty()) {
            found = hub::search_by(m.fetch.clone(), "", Some(r.search), limit, sort).await?;
            more = found.len() >= limit;
        }
        let words = hub::search_by(m.fetch.clone(), q, None, limit, sort).await?;
        more |= words.len() >= limit;
        for f in words {
            if !found.iter().any(|x: &hub::HfModel| x.id == f.id) {
                found.push(f);
            }
        }
    }
    found.retain(|f| plain_repo(&f.id));
    // This page's models: the ones after the earlier pages' (two searches joined may give more than a page).
    let found: Vec<hub::HfModel> = found
        .into_iter()
        .skip(HF_LIMIT * page)
        .take(HF_LIMIT * 2)
        .collect();
    let repos = futures::future::join_all(found.iter().map(|f| hub_repo(m, &f.id))).await;
    let failed = repos.iter().filter(|r| r.is_err()).count();
    let cards = repos
        .into_iter()
        .flatten()
        .map(|r| hf_card(m, &plan_hf(r), sys))
        .collect();
    // Results whose details could not be read (a rate limit, a timeout) are counted, not dropped quietly.
    Ok((cards, failed, more))
}

/// Every name for what a model does that a search here can find something by.
fn capabilities(recipes: &[Recipe]) -> std::collections::BTreeSet<&str> {
    let of_runners = runners::RUNNERS.iter().flat_map(|r| r.capabilities);
    let jobs = super::builds::JOBS.iter().map(|(job, _)| *job);
    let of_recipes = recipes.iter().flat_map(|r| &r.capabilities);
    of_recipes
        .map(String::as_str)
        .chain(of_runners.copied())
        .chain(jobs)
        .collect()
}

pub async fn store(m: &Models, q: &StoreQuery) -> Value {
    let sys = m.system().await;
    let prefs = m.prefs().await;
    let recipes = m.recipes();
    let mut cards: Vec<Card> = Vec::new();
    let src = q.source.as_deref();
    // A later page brings only Hugging Face's next models: the installed and verified ones came with the first.
    if q.page == 0 && matches!(src, None | Some("installed") | Some("verified")) {
        for r in &recipes {
            let card = recipe_card(m, r, &sys, prefs);
            let keep = match src {
                Some("installed") => card.verdict.status == Status::Ready,
                Some("verified") => card.source == Source::Verified,
                _ => card.source == Source::Verified || card.verdict.status == Status::Ready,
            };
            if keep {
                cards.push(card);
            }
        }
        // Agent-made models that have not worked yet: listed with their error, so the user can remove them.
        if src != Some("verified") {
            for card in super::agent::not_working_cards(m, &sys, prefs)
                .into_iter()
                .chain(super::agent_family::not_working_cards(m, &sys, prefs))
            {
                if !cards.iter().any(|c| c.id == card.id) {
                    cards.push(card);
                }
            }
        }
    }
    let mut hf_error = None;
    let mut hf_missing = 0;
    let mut hf_more = false;
    // Hugging Face already matched these to the words; models from here must match them themselves.
    let mut searched: Vec<String> = Vec::new();
    let want_hf =
        src == Some("hf") || (src.is_none() && (!q.q.trim().is_empty() || q.capability.is_some()));
    if want_hf && !q.verified_only && !q.no_hf {
        match hf_cards(m, &q.q, q.capability.as_deref(), &sys, q.page, q.sort).await {
            Ok((found, missing, more)) => {
                hf_missing = missing;
                hf_more = more;
                for c in found {
                    if !cards.iter().any(|x| x.id == c.id) {
                        searched.push(c.id.clone());
                        cards.push(c);
                    }
                }
            }
            Err(e) => hf_error = Some(e),
        }
    }
    let text = q.q.trim().to_lowercase();
    let runner_for_text = runners::for_words(&text).map(|r| r.id);
    cards.retain(|c| {
        (!q.runs_here
            || matches!(
                c.verdict.status,
                Status::Ready | Status::Installable | Status::Slow
            ))
            && (!q.commercial || c.commercial == Some(true))
            && (!q.verified_only || c.source == Source::Verified)
            // Hugging Face found these by the category's own task (a category without a runner: its cards name none).
            && q.capability.as_ref().is_none_or(|cap| {
                let other = super::pictures::other_name(cap).or(match cap.as_str() {
                    // What models that make a video smoother were listed under before Smooth had a job of its own.
                    super::between::BETWEEN => Some("interpolate"),
                    // The library has one row for larger pictures and larger video.
                    "upscale" => Some(super::pictures::UPSCALE),
                    _ => None,
                });
                let does = |x: &String| x == cap || Some(x.as_str()) == other;
                c.capabilities.iter().any(does) || &c.kind == cap || searched.contains(&c.id)
            })
            && (text.is_empty()
                || searched.contains(&c.id)
                || (runner_for_text.is_some() && c.runner.as_deref() == runner_for_text)
                || [&c.name, &c.summary, &c.kind, &c.id]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&text))
                || c.summary_ko.as_deref().is_some_and(|s| s.contains(&text))
                || c.capabilities.iter().any(|x| x.contains(&text)))
    });
    let nothing_for = q.capability.is_some() && cards.is_empty();
    let mut out = json!({ "system": sys, "cards": cards });
    if nothing_for {
        out["capabilities"] = json!(capabilities(&recipes));
    }
    if let Some(e) = hf_error {
        out["hfError"] = json!(e);
    }
    if hf_missing > 0 {
        out["hfMissing"] = json!(hf_missing);
    }
    if hf_more {
        out["hfMore"] = json!(true);
    }
    out
}

/// The recipe a Hugging Face model gets once installed through its runner.
pub fn hf_recipe(m: &Models, p: &HfPlan, r: &Runner) -> Recipe {
    let id = hf_id(&p.repo.model.id);
    Recipe {
        id: id.clone(),
        name: p
            .repo
            .model
            .id
            .rsplit('/')
            .next()
            .unwrap_or(&p.repo.model.id)
            .to_string(),
        kind: r.kind.to_string(),
        capabilities: r.capabilities.iter().map(|c| c.to_string()).collect(),
        guide: Some(format!(
            "Read its model card before choosing inputs: how to use it and its recommended settings. https://huggingface.co/{}",
            p.repo.model.id
        )),
        summary: format!("From Hugging Face: {}", p.repo.model.id),
        summary_ko: Some(format!("Hugging Face에서: {}", p.repo.model.id)),
        license: p
            .repo
            .model
            .license
            .clone()
            .unwrap_or_else(|| "unknown".into()),
        license_name: p.repo.model.license_name.clone(),
        commercial: hub::commercial(p.repo.model.license.as_deref()).unwrap_or(false),
        reviewed: false,
        vram_gb: p.vram_gb,
        vram_gb_on: Default::default(),
        disk_gb: gb(p.size_bytes),
        platforms: platforms_of_runner(Some(r)),
        python: PythonNeeds {
            packages: r.packages.iter().map(|s| s.to_string()).collect(),
            torch: true,
            torch_version: None,
            lock: None,
            lock_bytes: Default::default(),
        },
        files: vec![ModelFiles {
            repo: p.repo.model.id.clone(),
            allow: p.files.clone(),
            revision: Some(p.repo.sha.clone()),
            // As Hugging Face says: the download step is then handed the account's token without asking again.
            gated: p.repo.model.gated,
            sha256: BTreeMap::new(),
        }],
        releases: Vec::new(),
        inputs: r.inputs(),
        output: r.output.to_string(),
        runner: Some(r.id.to_string()),
        family: None,
        repo: Some(p.repo.model.id.clone()),
        revision: Some(p.repo.sha.clone()),
        remote_code: p.remote_code,
        keep_loaded: false,
        source: Some("huggingface".into()),
        entry: Default::default(),
        dir: m.paths.generated_recipes().join(&id),
    }
}

/// The runner standard diffusers repositories were installed through before OVS made families of them: installs it
/// made keep running, and no new install takes it.
const OLD_RUNNER: &str = "diffusers-text-to-image";

fn already_installed(name: &str, id: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "AlreadyInstalled",
        format!("{name} is already installed and ready (id {id})."),
    )
}

/// 409 `NeedsAgent`, with the reason also as `whyCode` and `whyParams` (the studio says it in the user's language).
fn needs_agent(repo_id: &str, why: &super::generated::Why) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "NeedsAgent",
        format!(
            "OVS cannot wire {repo_id} by itself: {}. Ask the agent to bring it in for this PC.",
            why.text
        ),
    )
    .with_fields(json!({ "whyCode": why.code, "whyParams": why.params }))
}

/// Starts installing a Hugging Face model: a standard diffusers repository as a family OVS makes of it (`version`: the
/// denoiser's version to take; none: the one this PC would pick), tried once after; any other through its runner.
/// Refused (409) when it is gated, nothing runs it, or it ships code the person at the keyboard has not allowed (an
/// agent can never allow it).
pub async fn hf_install(
    m: Arc<Models>,
    svc: &ProjectService,
    repo_id: &str,
    allow_code: bool,
    actor: &Actor,
    expect_revision: Option<&str>,
    version: Option<&str>,
) -> ApiResult<Job> {
    if !plain_repo(repo_id) {
        return Err(ApiError::invalid(format!(
            "{repo_id:?} is not a Hugging Face model id (org/name)"
        )));
    }
    // Installed through the old runner: it stays as it is (never replaced by a family behind the user's back).
    let id = hf_id(repo_id);
    if m.paths.marker(&id).is_file()
        && !m.unchecked(&id)
        && let Some(r) = m
            .recipe(&id)
            .filter(|r| r.runner.as_deref() == Some(OLD_RUNNER))
    {
        return Err(already_installed(&r.name, &r.id));
    }
    let repo = hub_repo(&m, repo_id)
        .await
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, "HubUnavailable", e))?;
    // Why OVS cannot make a family of it, when it is a diffusers repository of a kind families make.
    let mut not_standard = None;
    let family_kind = [Task::Image, Task::Video]
        .iter()
        .any(|t| repo.model.pipeline_tag.as_deref() == Some(t.tag()));
    if family_kind && repo.files.iter().any(|(f, _)| f == "model_index.json") {
        let meta = super::inspect::metadata(&m, repo_id)
            .await
            .map_err(|e| e.into_api("HubUnavailable"))?;
        match meta.standard() {
            super::generated::Standard::Yes { .. } => {
                return family_install(m, svc, meta, actor, expect_revision, version).await;
            }
            super::generated::Standard::Agent(why) | super::generated::Standard::CantRun(why) => {
                not_standard = Some(why);
            }
        }
    }
    if let Some(v) = version {
        return Err(ApiError::invalid(format!(
            "{repo_id} has no versions to choose from (asked for {v:?})"
        )));
    }
    let plan = plan_hf(repo);
    let Some(runner) = plan.runner else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "UnsupportedModel",
            format!("OVS cannot run {repo_id} yet: no runner for this kind of model."),
        ));
    };
    if runner.id == OLD_RUNNER {
        let why = not_standard.unwrap_or_else(|| {
            super::generated::Why::new("notStandard", "it is not a standard diffusers repository")
        });
        return Err(needs_agent(repo_id, &why));
    }
    // A gated one is read with the user's account (what they must still do is in the answer).
    let plan = if plan.repo.model.gated {
        let repo = read_gated(&m, repo_id, &plan.files)
            .await
            .map_err(|e| e.into_api("HubUnavailable"))?;
        plan_hf(repo)
    } else {
        plan
    };
    let sha = plan.repo.sha.clone();
    if let Some(want) = expect_revision.filter(|w| *w != sha) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "ModelChanged",
            format!(
                "{repo_id} changed on Hugging Face since it was asked for (commit {} is now {}), so nothing was installed. Ask again to see the new version.",
                short(want),
                short(&sha)
            ),
        ));
    }
    if plan.remote_code && !super::recipe::is_commit(&sha) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "NoRevision",
            format!(
                "{repo_id} runs its own code, and Hugging Face gave no commit to pin it to. Try again later."
            ),
        ));
    }
    if plan.remote_code && !allow_code && actor.kind == ActorKind::Human {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "NeedsCodeAllowance",
            format!(
                "{repo_id} runs code from its download on this computer. Only the user can allow that, in the model library."
            ),
        ));
    }
    let card = hf_card(&m, &plan, &m.system().await);
    refuse_by_verdict(&card)?;
    room_for(&m, &card.name, &card.verdict).await?;
    if actor.kind == ActorKind::Agent {
        let installed_at = m
            .installed(&card.id)
            .then(|| m.recipe(&card.id).and_then(|r| r.revision))
            .flatten();
        // An agent never reinstalls: the same commit is already here, and a new one is new code or weights.
        if installed_at.as_deref() == Some(sha.as_str()) {
            return Err(already_installed(&card.name, &card.id));
        }
        return Err(request_approval(&m, &card, &sha, actor));
    }
    let recipe = hf_recipe(&m, &plan, runner);
    let label = format!(
        "Install {} ({})",
        recipe.name,
        download::now(&m, &recipe).text
    );
    let subject = recipe.name.clone();
    if let Some(j) = installing(svc, &recipe.name) {
        return Ok(j);
    }
    let deps = Arc::new(InstallDeps {
        spawner: m.spawner.clone(),
        fetch: m.fetch.clone(),
        node_dist: None,
    });
    Ok(svc.jobs().add(
        JobSpec::new("install-model", label, false, move |ctx| async move {
            let id = recipe.id.clone();
            let dir = recipe.dir.clone();
            let (runner_id, repo, revision, remote_code) = (
                recipe.runner.clone(),
                recipe.repo.clone(),
                recipe.revision.clone(),
                recipe.remote_code,
            );
            let body = serde_json::to_vec_pretty(&recipe).unwrap_or_default();
            let installed = recipe.clone();
            let out = install::install(m.clone(), deps, None, recipe, ctx.clone()).await?;
            // The recipe appears only once the install worked: a failed one leaves nothing behind.
            let written = ovs_disk::write_whole(&dir.join("recipe.json"), body);
            if let Err(e) = written {
                let _ = std::fs::remove_file(m.paths.marker(&id));
                return Err(JobError::failed(format!(
                    "could not save the model's recipe: {e}"
                )));
            }
            // Not checked by OVS: try it once on a tiny input, and keep what happened.
            ctx.log("Trying the model once…".to_string());
            let probe = std::env::temp_dir().join(format!("ovs-smoke-{}", crate::jobs::random_uuid()));
            let _ = std::fs::create_dir_all(&probe);
            let job = json!({ "runner": runner_id, "repo": repo, "revision": revision, "remoteCode": remote_code, "out": probe.to_string_lossy() });
            let spec = |runs| install::engine_spec(&m, "smoke", runs);
            let smoke = install::gpu_step(&m, &ctx, &installed, spec, Some(job.to_string()), (0.99, 1.0));
            let smoke = match smoke.await {
                Ok(_) => "ok".to_string(),
                // The model is installed; only its trial was stopped.
                Err(JobError::Cancelled) => "skipped".to_string(),
                Err(e) => format!("failed: {}", e.message().unwrap_or_default()),
            };
            let _ = std::fs::remove_dir_all(&probe);
            set_marker_field(&m, &id, "smoke", json!(smoke));
            if smoke == "skipped" {
                ctx.log("The trial was stopped; the model is installed.".to_string());
            } else if smoke != "ok" {
                ctx.log(format!("It did not run here: {}", smoke.trim_start_matches("failed: ")));
            }
            Ok(out)
        })
        .about(subject)
        .in_lane(LANE_INSTALL),
    ))
}

/// [`hf_install`] of a standard diffusers repository read as `meta`: the family OVS makes of it is installed with
/// `version` of its denoiser (none: the version this PC and the user's quality would take), written to the OVS home
/// once the install worked, then tried once, small, with that version ([`super::trial`]). A failed or stopped trial
/// keeps the install. Installed already: only a version not installed yet is taken (it joins the others).
async fn family_install(
    m: Arc<Models>,
    svc: &ProjectService,
    meta: super::inspect::Metadata,
    actor: &Actor,
    expect_revision: Option<&str>,
    version: Option<&str>,
) -> ApiResult<Job> {
    let repo_id = meta.repo.model.id.clone();
    let sha = meta.repo.sha.clone();
    if let Some(want) = expect_revision.filter(|w| *w != sha) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "ModelChanged",
            format!(
                "{repo_id} changed on Hugging Face since it was asked for (commit {} is now {}), so nothing was installed. Ask again to see the new version.",
                short(want),
                short(&sha)
            ),
        ));
    }
    let g = meta.build().map_err(|why| needs_agent(&repo_id, &why))?;
    let (sys, prefs) = (m.system().await, m.prefs().await);
    let inspection = super::inspect::judge(&m, &meta, &sys, prefs);
    let cant_run = || {
        ApiError::new(
            StatusCode::CONFLICT,
            "UnsupportedHere",
            format!(
                "OVS cannot run {repo_id} on this PC: {}.",
                inspection
                    .why
                    .as_deref()
                    .unwrap_or("it has no version to install")
            ),
        )
    };
    let chosen = match version {
        Some(v) if !inspection.versions.iter().any(|x| x.id == v) => {
            let ids: Vec<&str> = inspection.versions.iter().map(|x| x.id.as_str()).collect();
            return Err(ApiError::invalid(format!(
                "{repo_id} has no version {v:?}; its versions: {}",
                ids.join(", ")
            )));
        }
        Some(v) => v.to_string(),
        None => inspection.best.clone().ok_or_else(cant_run)?,
    };
    let (Some(main), Some(v)) = (
        super::inspect::main_denoiser(&g.family),
        inspection.versions.iter().find(|x| x.id == chosen),
    ) else {
        return Err(cant_run());
    };
    let id = g.recipe.id.clone();
    // Installed already: only a version not here yet is installed (beside the others), for people and agents alike;
    // none asked for, or one installed, changes nothing.
    if m.installed(&id) {
        let have = m.installed_variants(&id).remove(&main).unwrap_or_default();
        if version.is_none() || have.contains(&chosen) {
            return Err(already_installed(&g.recipe.name, &id));
        }
        // The family would be written again at the repository's current commit, while the versions installed were
        // fetched at the one it was installed from (their files are read from that commit's snapshot).
        if let Some(was) = m
            .recipe(&id)
            .and_then(|r| r.revision)
            .filter(|was| *was != sha)
        {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "RepoMoved",
                format!(
                    "{repo_id} changed on Hugging Face since {} was installed (commit {} is now {}), so another version cannot join it. To update it, remove it and install it again.",
                    g.recipe.name,
                    short(&was),
                    short(&sha)
                ),
            ));
        }
    }
    refuse_verdict(&g.recipe.name, Some(&repo_id), &v.verdict)?;
    room_for(&m, &g.recipe.name, &v.verdict).await?;
    if actor.kind == ActorKind::Agent {
        let asked = Asked {
            repo: repo_id,
            name: g.recipe.name.clone(),
            download: Some(v.download.clone()),
            remote_code: false,
            version: version.map(str::to_string),
        };
        return Err(ask_user(&m, asked, &sha, actor));
    }
    let what = format!("{} {}", g.recipe.name, v.label);
    let label = format!("Install {what} ({})", v.download.text);
    let subject = g.recipe.name.clone();
    if let Some(j) = installing(svc, &what) {
        return Ok(j);
    }
    let deps = Arc::new(InstallDeps {
        spawner: m.spawner.clone(),
        fetch: m.fetch.clone(),
        node_dist: None,
    });
    let force = (main, chosen);
    Ok(svc.jobs().add(
        JobSpec::new("install-model", label, false, move |ctx| async move {
            // A reinstall (another version) of a family that works: what is installed stays, whatever happens.
            let was_installed = m.installed(&id);
            let mut out = install::install_with(
                m.clone(),
                deps,
                None,
                g.recipe.clone(),
                Some(g.family.clone()),
                Some(force.clone()),
                ctx.clone(),
            )
            .await?;
            // The family and its recipe appear only once the install worked: a failed first install leaves nothing
            // behind.
            if let Err(e) = super::generated::write(&m.paths.home, &g) {
                if !was_installed {
                    let _ = std::fs::remove_file(m.paths.marker(&id));
                }
                return Err(JobError::failed(format!(
                    "could not save the model's family: {e}"
                )));
            }
            // Made by OVS, not checked by a person: run it once, small, and keep what happened.
            ctx.log("Trying the model once…".to_string());
            let recipe = m.recipe(&id).unwrap_or_else(|| g.recipe.clone());
            let trial = super::trial::trial_of(&m, &ctx, &recipe, Some(&force)).await;
            set_marker_field(&m, &id, "trial", json!(trial.marker()));
            ctx.log(match &trial {
                super::trial::TrialOutcome::Ok => "It works.".to_string(),
                super::trial::TrialOutcome::Skipped => {
                    "The trial was stopped; the model is installed.".to_string()
                }
                super::trial::TrialOutcome::Failed(why) => format!("It did not run here: {why}"),
            });
            out["trial"] = json!(trial.marker());
            Ok(out)
        })
        .about(subject)
        .in_lane(LANE_INSTALL),
    ))
}
