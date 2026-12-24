//! Agent-made models (Open-VFX-Studio-dev specs/2026-12-07-agent-made-models-design.md): a model OVS cannot run yet,
//! made to run on this PC by the user's agent. The agent hands over a recipe and `adapter.py` (`write_model`); OVS
//! checks them, keeps them under `<OVS home>/models/agent/<id>/`, asks the user, installs into the model's own Python
//! environment and tries it once.
//!
//! Each model's folder holds `next/` (the version being made: recipe.json, adapter.py, example.json, and
//! `last-error.txt` after a failed try) and `working/` (the version that worked, the one OVS lists and runs). A new
//! version replaces `working/` only once it has worked.
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::Paths;
use super::recipe::{self, Recipe};

/// What an agent hands over with `write_model`.
#[derive(Debug, Clone)]
pub struct Submitted {
    pub recipe: Value,
    pub adapter: String,
    /// Inputs for the one try run.
    pub example: Map<String, Value>,
}

/// Where an agent-made model stands on this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentState {
    /// A version worked and is the one in use (a newer one may be in the making).
    Working,
    /// Being made: no version has worked yet. `error`: the last try's, when it failed.
    NotWorkingYet { error: Option<String> },
    /// No such agent-made model.
    None,
}

/// `points`: a model for Follow object ([`super::points`]).
const KINDS: [&str; 5] = ["image", "video", "audio", "captions", super::points::OUTPUT];

/// The input types a recipe form (and so generate) accepts; see `recipe::check_form`.
const INPUT_TYPES: [&str; 5] = ["text", "asset", "choice", "integer", "number"];

/// `musicgen-small`: lowercase ASCII letters, digits and dashes, 2 to 63 long, starting with a letter or digit.
pub fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    (2..=63).contains(&b.len())
        && b[0].is_ascii_lowercase() | b[0].is_ascii_digit()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// `org/name` on Hugging Face.
fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |p: Option<&str>| {
        p.is_some_and(|s| {
            !s.is_empty()
                && s != "."
                && s != ".."
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// Checks what an agent handed over and makes it a recipe. `taken`: ids other models already have. What OVS fills
/// itself (licence, commercial use, size, revision; never reviewed) is not taken from the agent: licence and size are
/// set when the user is asked (from Hugging Face).
pub fn check(s: &Submitted, taken: &[String]) -> Result<Recipe, String> {
    let example = super::contract::example(&s.recipe, &s.example);
    let r = check_recipe(&s.recipe, &example, taken, &KINDS)?;
    super::contract::check(&r)?;
    // A family recipe would run in the shared engine environment, past write_family's checks.
    if r.family.is_some() {
        return Err(
            "recipe.family: a model from write_model runs its adapter in its own environment; wire a model family with write_family instead".into(),
        );
    }
    if !s.adapter.contains("def generate(") {
        return Err(
            "adapter: it must define generate(inputs, out, report) and return {\"kind\", \"files\"}".into(),
        );
    }
    Ok(r)
}

/// The recipe part of [`check`], shared with agent-made families: `kinds` are what it may make. What OVS fills
/// itself is set here (licence unknown, not commercial, not reviewed, no size, `source: "agent"`).
pub(crate) fn check_recipe(
    recipe: &Value,
    example: &Map<String, Value>,
    taken: &[String],
    kinds: &[&str],
) -> Result<Recipe, String> {
    let Some(obj) = recipe.as_object() else {
        return Err("recipe: an object is needed".into());
    };
    let id = obj.get("id").and_then(Value::as_str).unwrap_or_default();
    if !valid_id(id) {
        return Err(format!(
            "recipe.id {id:?}: use 2 to 63 lowercase letters, digits and dashes, e.g. \"musicgen-small\""
        ));
    }
    if taken.iter().any(|t| t == id) {
        return Err(format!(
            "recipe.id {id:?} is another model's: pick another id"
        ));
    }
    for k in ["kind", "output"] {
        let v = obj.get(k).and_then(Value::as_str).unwrap_or_default();
        if !kinds.contains(&v) {
            return Err(format!("recipe.{k} {v:?}: one of {}", kinds.join(", ")));
        }
    }
    let guide = obj
        .get("guide")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if guide.len() < 40 {
        return Err("recipe.guide: write how to use and prompt this model, from its official documentation (model card, \nrecommended settings, prompt style), with the link to it".into());
    }
    if !guide.contains("https://") && !guide.contains("http://") {
        return Err(
            "recipe.guide: add the link to the official documentation it comes from".into(),
        );
    }
    for f in obj
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let repo = f.get("repo").and_then(Value::as_str).unwrap_or_default();
        let allow: Vec<&str> = f
            .get("allow")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|p| p.as_str().unwrap_or_default())
            .collect();
        check_files("recipe.files", repo, &allow)?;
    }
    if obj.contains_key("releases") {
        return Err("recipe.releases: only a model of OVS's own list takes files from a GitHub release; name a Hugging Face repository in recipe.files".into());
    }
    for p in obj
        .get("python")
        .and_then(|p| p.get("packages"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        check_package("recipe.python.packages", p.as_str().unwrap_or_default())?;
    }
    let torch = obj.get("python").and_then(|p| p.get("torchVersion"));
    if let Some(t) = torch.and_then(Value::as_str)
        && !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
    {
        return Err(format!(
            "recipe.python.torchVersion {t:?}: give a version only (e.g. \"2.5.1\")"
        ));
    }
    let mut v = Value::Object(obj.clone());
    // OVS's to fill, whatever the agent wrote.
    v["license"] = json!("unknown");
    v["commercial"] = json!(false);
    v["reviewed"] = json!(false);
    v["diskGb"] = json!(0);
    v["source"] = json!("agent");
    for k in ["revision", "runner", "repo", "remoteCode"] {
        if let Some(o) = v.as_object_mut() {
            o.remove(k);
        }
    }
    let r: Recipe = serde_json::from_value(v).map_err(|e| format!("recipe: {e}"))?;
    if r.inputs.iter().any(|i| i.id == "addons") {
        return Err(
            "recipe.inputs \"addons\": that id is OVS's own (the add-ons of a run): name the input otherwise"
                .into(),
        );
    }
    for i in &r.inputs {
        if !INPUT_TYPES.contains(&i.kind.as_str()) {
            return Err(format!(
                "recipe.inputs {:?}: type {:?} is not one of {}; a file input (audio, picture or video) is \"asset\"",
                i.id,
                i.kind,
                INPUT_TYPES.join(", ")
            ));
        }
    }
    for i in r.inputs.iter().filter(|i| i.ask) {
        check_asked(i)?;
    }
    recipe::check_vram_on(&r).map_err(|e| format!("recipe.{e}"))?;
    recipe::check_inputs(&r, example).map_err(|e| format!("example: {e}"))?;
    Ok(r)
}

/// An input the agent asks the user about (`ask`): a choice, and its hint says what each option is, so the user
/// can be told exactly what they pick (what the fast one does, who made it, what gets worse).
fn check_asked(i: &recipe::Input) -> Result<(), String> {
    if i.kind != "choice" || i.options.len() < 2 {
        return Err(format!(
            "recipe.inputs {:?}: an input with ask is a choice of two or more options (e.g. \"full\" and \"turbo\")",
            i.id
        ));
    }
    let hint = i.hint.as_deref().unwrap_or_default();
    if hint.trim().is_empty() {
        return Err(format!(
            "recipe.inputs {:?}: an input with ask needs a hint saying what each option is: what it does, who made it \
             (the model's makers or another team), what gets worse, how much faster",
            i.id
        ));
    }
    if let Some(o) = i.options.iter().find(|o| !hint.contains(o.as_str())) {
        return Err(format!(
            "recipe.inputs {:?}: the hint says nothing about the option {o:?}; say what each option is",
            i.id
        ));
    }
    Ok(())
}

/// Files an agent names (`what`: where, for the message): a Hugging Face repository and plain patterns, so the user
/// sees exactly what downloads.
pub(crate) fn check_files(what: &str, repo: &str, allow: &[&str]) -> Result<(), String> {
    if !valid_repo(repo) {
        return Err(format!(
            "{what}: repo {repo:?} is not a Hugging Face repository (org/name)"
        ));
    }
    for p in allow {
        if p.is_empty() || p.contains(['?', '[', ']']) || p.ends_with('/') {
            return Err(format!(
                "{what}.allow {p:?}: use file names and * only (e.g. \"text_encoder/*\"), so the user sees exactly what downloads"
            ));
        }
    }
    Ok(())
}

/// A Python package an agent lists (`what`: where): from PyPI by name with a version ([`super::agent_family::from_pypi`]),
/// not a pip option, and never PyTorch (OVS installs the one built for this GPU).
pub(crate) fn check_package(what: &str, p: &str) -> Result<(), String> {
    let p = p.trim();
    let name: String = p
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
        .collect::<String>()
        .to_lowercase();
    if p.is_empty() || p.starts_with('-') {
        return Err(format!(
            "{what} {p:?}: list package names (with versions), not pip options"
        ));
    }
    if name == "torch" || name == "torchvision" {
        return Err(format!(
            "{what} {p:?}: PyTorch comes from python.torch / python.torchVersion (built for this GPU)"
        ));
    }
    super::agent_family::from_pypi(what, p)
}

/// A model with its own Python environment: an agent-made one with an adapter, or an entry of the collection with one
/// ([`super::builds::own_env`]). An agent-made family runs in the shared engine
/// environment instead.
pub fn own_env(r: &Recipe) -> bool {
    r.source.as_deref() == Some("agent") && r.family.is_none() || super::builds::own_env(r)
}

fn folder(paths: &Paths, id: &str) -> PathBuf {
    paths.agent_models().join(id)
}

/// Writes the version being made: `<id>/next/{recipe.json, adapter.py, example.json}` (a fresh `next/`).
pub fn save_next(
    paths: &Paths,
    r: &Recipe,
    adapter: &str,
    example: &Map<String, Value>,
) -> io::Result<PathBuf> {
    let next = folder(paths, &r.id).join("next");
    if next.exists() {
        std::fs::remove_dir_all(&next)?;
    }
    std::fs::create_dir_all(&next)?;
    ovs_disk::write_whole(
        &next.join("recipe.json"),
        serde_json::to_vec_pretty(r).map_err(io::Error::other)?,
    )?;
    ovs_disk::write_whole(&next.join("adapter.py"), adapter)?;
    ovs_disk::write_whole(
        &next.join("example.json"),
        serde_json::to_vec_pretty(example).map_err(io::Error::other)?,
    )?;
    Ok(next)
}

/// Sets `platforms[platform] = "works"` in the recipe of `version` (a model folder's `next/`), after it ran here.
fn mark_works_on(version: &Path, platform: &str) -> io::Result<()> {
    let path = version.join("recipe.json");
    let mut recipe: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    if !recipe["platforms"].is_object() {
        recipe["platforms"] = json!({});
    }
    recipe["platforms"][platform] = json!("works");
    ovs_disk::write_whole(&path, serde_json::to_vec_pretty(&recipe)?)
}

/// The version being made worked: it becomes `working/` (the old working version goes).
pub fn promote(paths: &Paths, id: &str) -> io::Result<()> {
    let f = folder(paths, id);
    let (next, working) = (f.join("next"), f.join("working"));
    if !next.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{id}: no version being made"),
        ));
    }
    if working.exists() {
        std::fs::remove_dir_all(&working)?;
    }
    let _ = std::fs::remove_file(next.join("last-error.txt"));
    ovs_disk::publish(&next, &working)?;
    // The new version's environment (installed beside the working one) becomes the model's.
    let (env, env_next) = (paths.model_env(id), next_env_of(paths, id, true));
    if env_next.is_dir() {
        if env.exists() {
            std::fs::remove_dir_all(&env)?;
        }
        // Not flushed: an environment (gigabytes of packages) can be installed again.
        std::fs::rename(&env_next, &env)?;
    }
    Ok(())
}

pub fn state(paths: &Paths, id: &str) -> AgentState {
    let f = folder(paths, id);
    if f.join("working").join("recipe.json").is_file() {
        AgentState::Working
    } else if f.join("next").join("recipe.json").is_file() {
        let error = std::fs::read_to_string(f.join("next").join("last-error.txt")).ok();
        AgentState::NotWorkingYet { error }
    } else {
        AgentState::None
    }
}

/// The working versions under `<agent models>/<id>/working/`, as recipes OVS lists and runs.
pub fn load_working(dir: &Path) -> Vec<Recipe> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut ids: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    ids.sort();
    let mut out = Vec::new();
    for d in ids {
        let id = d
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let working = d.join("working");
        let Ok(text) = std::fs::read_to_string(working.join("recipe.json")) else {
            continue;
        };
        let Ok(mut r) = serde_json::from_str::<Recipe>(&text) else {
            continue;
        };
        if r.id != id {
            continue;
        }
        r.source = Some("agent".into());
        r.dir = working;
        out.push(r);
    }
    out
}

// --- write_model: the user's yes, install, a judged try --------------------------------------------------------

use std::collections::BTreeMap;
use std::sync::Arc;

use ovs_project::Actor;
use serde::{Deserialize, Serialize};

use super::Models;
use super::store;
use crate::agent_install::InstallDeps;
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobError, JobSpec, Jobs, LANE_INSTALL};
use crate::service::ProjectService;

/// Everything a version downloads: what the user allows, and what a later version is compared with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    /// Repository → its file patterns (empty: every file).
    pub repos: BTreeMap<String, Vec<String>>,
    pub packages: Vec<String>,
    /// `none`, `default` or a version.
    pub torch: String,
    /// Repository → the commit allowed (a repository that moved on upstream downloads something else).
    #[serde(default)]
    pub revisions: BTreeMap<String, String>,
}

impl Download {
    pub fn of(r: &Recipe) -> Download {
        let torch = match super::install::torch_of(r) {
            super::install::Torch::None => "none".to_string(),
            super::install::Torch::Default => "default".to_string(),
            super::install::Torch::Version(v) => v,
        };
        Download {
            repos: r
                .files
                .iter()
                .map(|f| (f.repo.clone(), f.allow.clone()))
                .collect(),
            packages: r.python.packages.clone(),
            torch,
            revisions: r
                .files
                .iter()
                .filter_map(|f| Some((f.repo.clone(), f.revision.clone()?)))
                .collect(),
        }
    }

    /// Nothing here that `allowed` does not have: no other repository, file pattern, package or PyTorch.
    pub fn within(&self, allowed: &Download) -> bool {
        let all_files = |pats: &Vec<String>| pats.is_empty();
        self.repos.iter().all(|(repo, pats)| {
            allowed.repos.get(repo).is_some_and(|ok| {
                all_files(ok) || (!all_files(pats) && pats.iter().all(|p| ok.contains(p)))
            })
        }) && self
            .revisions
            .iter()
            .all(|(repo, rev)| allowed.revisions.get(repo) == Some(rev))
            && self.packages.iter().all(|p| allowed.packages.contains(p))
            && (self.torch == allowed.torch || self.torch == "none")
    }
}

/// One file the user is asked about.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSize {
    pub repo: String,
    pub path: String,
    pub gb: f64,
}

/// What the approval notice shows for an agent-made model.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRequest {
    pub model: String,
    pub name: String,
    pub files: Vec<FileSize>,
    /// The Python packages that are not here yet, PyTorch among them.
    pub env_gb: f64,
    /// Files plus packages.
    pub total_gb: f64,
    /// Packages come along whose size is not known: they are not in `total_gb`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
    #[serde(skip)]
    pub download_here: super::download::Download,
    /// The room it needs on the disk: the files, and the environment.
    #[serde(skip)]
    pub room: (f64, f64),
    pub packages: Vec<String>,
    pub torch: String,
    /// As Hugging Face states it (several repositories: joined with ", ").
    pub license: String,
    /// `None`: OVS cannot tell.
    pub commercial: Option<bool>,
    /// The code the user is shown: `adapter.py`, or an agent-made family's `family.py` (`code`).
    pub adapter: String,
    pub download: Download,
    /// The code runs inside the OVS engine (an agent-made family), not in an environment of its own.
    pub code: bool,
    /// An agent-made family: what the user was shown (a digest of its `next/` files); a yes to a version that changed
    /// since is refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// `*` matches any run of characters (slashes included), as in the recipes' `allow` patterns.
pub fn glob_match(pat: &str, path: &str) -> bool {
    fn go(p: &[u8], s: &[u8]) -> bool {
        match p.split_first() {
            None => s.is_empty(),
            Some((b'*', rest)) => (0..=s.len()).any(|i| go(rest, &s[i..])),
            Some((c, rest)) => s.first() == Some(c) && go(rest, &s[1..]),
        }
    }
    go(pat.as_bytes(), path.as_bytes())
}

fn read_allowed(paths: &Paths, id: &str) -> Option<Download> {
    read_allowed_in(&folder(paths, id))
}

/// What the user allowed for the model or family kept in folder `dir` (its `allowed.json`).
pub(crate) fn read_allowed_in(dir: &Path) -> Option<Download> {
    serde_json::from_slice(&std::fs::read(dir.join("allowed.json")).ok()?).ok()
}

/// The user allowed this download for model `id`.
pub fn write_allowed(paths: &Paths, id: &str, d: &Download) -> io::Result<()> {
    write_allowed_in(&folder(paths, id), d)
}

/// [`write_allowed`] for the model or family kept in folder `dir`.
pub(crate) fn write_allowed_in(dir: &Path, d: &Download) -> io::Result<()> {
    ovs_disk::write_whole(
        &dir.join("allowed.json"),
        serde_json::to_vec_pretty(d).map_err(io::Error::other)?,
    )
}

/// What Hugging Face says about the files something downloads ([`pin_files`]).
pub(crate) struct OnTheHub {
    /// Every file the patterns take, with its size.
    pub files: Vec<FileSize>,
    /// As Hugging Face states it (several repositories: joined with ", "; none: `unknown`).
    pub license: String,
    /// `None`: OVS cannot tell.
    pub commercial: Option<bool>,
}

/// Reads each repository of `entries` on Hugging Face: pins it to its current commit (whatever the agent wrote), marks
/// it gated or not, and finds the licence and the files the patterns take. A repository that needs an account is read
/// with it, or refused with what to do.
pub(crate) async fn pin_files(
    m: &Models,
    entries: Vec<&mut super::recipe::ModelFiles>,
) -> ApiResult<OnTheHub> {
    let mut files = Vec::new();
    let mut licenses: Vec<String> = Vec::new();
    let mut commercial = Some(true);
    let none = entries.is_empty();
    for f in entries {
        // A gated repository is read with the user's account, like any install's.
        let repo = store::read_repo(m, &f.repo, &f.allow)
            .await
            .map_err(|e| e.into_api("HubError"))?;
        f.gated = repo.model.gated;
        f.revision = Some(repo.sha.clone());
        let lic = repo
            .model
            .license
            .clone()
            .unwrap_or_else(|| "unknown".into());
        if !licenses.contains(&lic) {
            licenses.push(lic.clone());
        }
        commercial = match (
            commercial,
            super::hub::commercial(repo.model.license.as_deref()),
        ) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        };
        for (path, bytes) in &repo.files {
            if f.allow.is_empty() || f.allow.iter().any(|p| glob_match(p, path)) {
                files.push(FileSize {
                    repo: f.repo.clone(),
                    path: path.clone(),
                    gb: *bytes as f64 / 1e9,
                });
            }
        }
    }
    if none {
        // Nothing from Hugging Face: OVS cannot tell the licence.
        licenses.push("unknown".into());
        commercial = None;
    }
    Ok(OnTheHub {
        files,
        license: licenses.join(", "),
        commercial,
    })
}

/// [`pin_files`] of an agent-made model's recipe: its licence, commercial use and size are set from what it read.
async fn on_the_hub(m: &Models, r: &mut Recipe) -> ApiResult<(Vec<FileSize>, Option<bool>)> {
    let hub = pin_files(m, r.files.iter_mut().collect()).await?;
    r.license = hub.license;
    r.commercial = hub.commercial == Some(true);
    r.disk_gb = hub.files.iter().map(|f| f.gb).sum();
    Ok((hub.files, hub.commercial))
}

/// The note an adapter earns when it loads a decoder in half precision (a plain line scan, no Python parsing): a
/// `from_pretrained` line naming vae, vocoder or decoder that has a half dtype on it, or passes a name (`dt`) that an
/// earlier line binds to one. In half precision such a decoder adds noise (an agent-made music model hissed).
pub fn decoder_note(adapter: &str) -> Option<String> {
    let lines: Vec<&str> = adapter.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let l = line.trim();
        if l.starts_with('#') {
            continue;
        }
        let low = l.to_ascii_lowercase();
        if !low.contains("from_pretrained")
            || !["vae", "vocoder", "decoder"]
                .iter()
                .any(|w| low.contains(w))
        {
            continue;
        }
        if has_half(l)
            || passed_names(l)
                .iter()
                .any(|n| lines[..i].iter().any(|e| binds_half(e, n)))
        {
            return Some(DECODER_NOTE.to_string());
        }
    }
    None
}

/// [`decoder_note`] of an agent-made model's `adapter.py` (beside its recipe); `None` for any other model.
pub fn note_of(r: &Recipe) -> Option<String> {
    if r.source.as_deref() != Some("agent") {
        return None;
    }
    decoder_note(&std::fs::read_to_string(r.dir.join("adapter.py")).ok()?)
}

const DECODER_NOTE: &str = "Load the decoder (VAE/vocoder) in float32: in half precision it adds noise (hiss in audio, banding in pictures).";

/// `torch.bfloat16`, `torch.float16` or `torch.half` as a whole word.
fn has_half(s: &str) -> bool {
    ["torch.bfloat16", "torch.float16", "torch.half"]
        .iter()
        .any(|h| {
            s.match_indices(h).any(|(at, _)| {
                !s[at + h.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
            })
        })
}

/// The names passed as `dtype=` / `torch_dtype=` on a line.
fn passed_names(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (at, _) in line.match_indices("dtype=") {
        let name: String = line[at + 6..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() && !name.starts_with("torch") {
            out.push(name);
        }
    }
    out
}

/// Does this line bind `name` to a half dtype (`dt = torch.bfloat16`)?
fn binds_half(line: &str, name: &str) -> bool {
    let Some(rest) = line.trim().strip_prefix(name) else {
        return false;
    };
    rest.trim_start()
        .strip_prefix('=')
        .is_some_and(|v| !v.starts_with('=') && has_half(v))
}

/// `write_model`: checks the model, keeps it as the version being made, and either starts its install and try (the
/// download is one the user already allowed) or asks the user (409 `NeedsApproval`).
pub async fn submit(
    m: Arc<Models>,
    svc: &ProjectService,
    s: Submitted,
    actor: &Actor,
) -> ApiResult<Submit> {
    svc.check_stopped(actor)?;
    let id = s.recipe["id"].as_str().unwrap_or_default().to_string();
    // Busy with this model: the running job answers (one install-and-try at a time); the new version is not taken.
    if let Some(job) = running(&m, svc.jobs(), &id) {
        return Ok(Submit {
            job,
            note: Some("OVS is still trying the previous version of this model; this one was not saved. Wait for that job (get_job), then call write_model again.".into()),
        });
    }
    let taken: Vec<String> = m
        .recipes()
        .into_iter()
        .filter(|r| !(r.id == id && r.source.as_deref() == Some("agent") && own_env(r)))
        .map(|r| r.id)
        .collect();
    let mut r = check(&s, &taken).map_err(ApiError::invalid)?;
    let (files, commercial) = on_the_hub(&m, &mut r).await?;
    let working = state(&m.paths, &r.id) == AgentState::Working;
    save_next(&m.paths, &r, &s.adapter, &s.example)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let download = Download::of(&r);
    // While it is being made, a fix within what the user allowed goes straight on; once it works, any change asks.
    if !working && read_allowed(&m.paths, &r.id).is_some_and(|a| download.within(&a)) {
        return Ok(Submit {
            job: install_and_try(m, svc, &r.id),
            note: decoder_note(&s.adapter),
        });
    }
    let files_gb: f64 = files.iter().map(|f| f.gb).sum();
    let next_env = next_env_of(&m.paths, &r.id, working);
    let env_gb = if download.torch != "none"
        && !Paths::python_in(&next_env).is_file()
        && !Paths::python_in(&m.paths.model_env(&r.id)).is_file()
    {
        super::install::ENV_GB
    } else {
        0.0
    };
    super::storage::room(&m, &r.name, files_gb, env_gb).await?;
    let backend = m.gpu().await.backend();
    let packages = super::download::packages(&m.paths, &next_env, &r, None, m.place(), backend);
    let here = super::download::Download::new(files_gb, packages);
    let request = AgentRequest {
        model: r.id.clone(),
        name: r.name.clone(),
        total_gb: here.gb,
        env_gb: here.packages_gb,
        more: here.more,
        download_here: here,
        room: (files_gb, env_gb),
        files,
        packages: r.python.packages.clone(),
        torch: download.torch.clone(),
        license: r.license.clone(),
        commercial,
        adapter: s.adapter.clone(),
        download,
        code: false,
        digest: None,
    };
    let mut err = store::request_agent_approval(&m, request, actor);
    if let Some(n) = decoder_note(&s.adapter) {
        err.message = format!("{} Note: {n}", err.message);
        if let Some(f) = err.fields.as_deref_mut() {
            f.insert("note".into(), json!(n));
        }
    }
    Err(err)
}

/// What `write_model` answers: the install-and-try job, and a note when it is a running one (the new version was not
/// taken).
pub struct Submit {
    pub job: Job,
    pub note: Option<String>,
}

fn label_of(r: &Recipe) -> String {
    format!("Make {} work", r.name)
}

/// The live install-and-try job of model `id` (by id: two models may share a name).
pub(crate) fn running(m: &Models, jobs: &Jobs, id: &str) -> Option<Job> {
    let jid = m.agent_jobs.lock().unwrap().get(id).cloned()?;
    jobs.get(&jid).filter(|j| j.state.is_live())
}

/// Where the version being made installs: beside the working version's environment while one works (so a failed
/// version never changes it), else the model's own.
pub fn next_env_of(paths: &Paths, id: &str, working: bool) -> PathBuf {
    if working {
        paths.envs().join(format!("{id}.next"))
    } else {
        paths.model_env(id)
    }
}

/// The version being made, as a recipe.
pub(crate) fn next_recipe(paths: &Paths, id: &str) -> Option<(Recipe, Map<String, Value>)> {
    let next = folder(paths, id).join("next");
    let mut r: Recipe =
        serde_json::from_slice(&std::fs::read(next.join("recipe.json")).ok()?).ok()?;
    r.dir = next.clone();
    r.source = Some("agent".into());
    let example = serde_json::from_slice(&std::fs::read(next.join("example.json")).ok()?).ok()?;
    Some((r, example))
}

/// Installs the version being made into the model's own environment, runs its example once outside any project and
/// judges what it made. Done either way: `{works: true, model, output}` (then it is the working version) or
/// `{works: false, model, error, logTail}`.
pub fn install_and_try(m: Arc<Models>, svc: &ProjectService, id: &str) -> Job {
    let Some((r, example)) = next_recipe(&m.paths, id) else {
        let spec = JobSpec::new("agent-model", format!("Make {id} work"), false, {
            let id = id.to_string();
            move |_ctx| async move { Err(JobError::failed(format!("{id}: no version being made"))) }
        });
        return svc.jobs().add(spec.in_lane(LANE_INSTALL));
    };
    if let Some(j) = running(&m, svc.jobs(), &r.id) {
        return j;
    }
    let jobs = svc.jobs().clone();
    let deps = Arc::new(InstallDeps {
        spawner: m.spawner.clone(),
        fetch: m.fetch.clone(),
        node_dist: None,
    });
    let label = label_of(&r);
    let (model_id, jobs_of) = (r.id.clone(), m.clone());
    let model_name = r.name.clone();
    let job = svc.jobs().add(
        JobSpec::new("agent-model", label, false, move |ctx| async move {
            let id = r.id.clone();
            let tried = async {
                super::install::install(m.clone(), deps, None, r.clone(), ctx.clone()).await?;
                ctx.log("Trying it once…".to_string());
                let out = r.dir.join("try");
                let _ = std::fs::remove_dir_all(&out);
                std::fs::create_dir_all(&out).map_err(JobError::failed)?;
                // A model for one of OVS's own tools is tried on what OVS gives it, and held to what the tool needs.
                if super::contract::is_ours(&r) {
                    return super::contract::try_out(&m, &ctx, &r, &out).await;
                }
                let job = super::generate::engine_job(&r, &example, &out);
                let python = super::install::python_for(&m, &r);
                let result = super::install::gpu_step(
                    &m,
                    &ctx,
                    &r,
                    |runs| super::install::engine_spec_with(&m, &python, "generate", runs),
                    Some(job.to_string()),
                    (0.99, 1.0),
                )
                .await?
                .ok_or_else(|| JobError::failed("the try finished without a result"))?;
                let kind = result["kind"].as_str().unwrap_or_default().to_string();
                if kind != r.output {
                    return Err(JobError::failed(format!(
                        "the adapter returned {kind:?}, but the recipe says it makes {:?}",
                        r.output
                    )));
                }
                if kind == "captions" {
                    let n = result["segments"].as_array().map_or(0, Vec::len);
                    if n == 0 {
                        return Err(JobError::failed("the try made no captions"));
                    }
                    return Ok(json!({ "kind": "captions", "segments": n }));
                }
                let mut files: Vec<PathBuf> = Vec::new();
                for f in result["files"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    let p = out.join(f);
                    if !p.is_file() || !super::inside(&out, &p) {
                        return Err(JobError::failed(format!(
                            "{f}: the adapter must write its files into out and return their names"
                        )));
                    }
                    files.push(p);
                }
                judge(&kind, &files).await.map_err(JobError::failed)
            }
            .await;
            match tried {
                Ok(mut output) => {
                    // It ran here: it works on this PC's platform (other platforms keep what the recipe says).
                    let here = super::gpu::platform_key(m.place().os, &m.gpu().await);
                    mark_works_on(&folder(&m.paths, &id).join("next"), &here)
                        .map_err(JobError::failed)?;
                    promote(&m.paths, &id).map_err(JobError::failed)?;
                    // The files moved with the version: name them where they are now.
                    let (next, working) = (
                        folder(&m.paths, &id).join("next"),
                        folder(&m.paths, &id).join("working"),
                    );
                    for f in output["files"].as_array_mut().into_iter().flatten() {
                        if let Some(p) = f["file"]
                            .as_str()
                            .and_then(|p| Path::new(p).strip_prefix(&next).ok())
                        {
                            f["file"] = json!(working.join(p).to_string_lossy());
                        }
                    }
                    ctx.log("It works.".to_string());
                    Ok(json!({ "works": true, "model": id, "output": output }))
                }
                Err(JobError::Cancelled) => Err(JobError::Cancelled),
                Err(err) => {
                    let e = err.message().unwrap_or_default().to_string();
                    let next = folder(&m.paths, &id).join("next");
                    // Not flushed: a note for the agent's next try, which the job's log has too.
                    let _ = std::fs::write(next.join("last-error.txt"), &e);
                    let log = jobs.get(ctx.id()).map(|j| j.log).unwrap_or_default();
                    let tail: Vec<String> = log.iter().rev().take(40).rev().cloned().collect();
                    ctx.log(format!("It does not work yet: {e}"));
                    Ok(json!({ "works": false, "model": id, "error": e, "logTail": tail }))
                }
            }
        })
        .about(model_name)
        .in_lane(LANE_INSTALL),
    );
    jobs_of
        .agent_jobs
        .lock()
        .unwrap()
        .insert(model_id, job.id.clone());
    job
}

/// Whether a try made real output of `kind`: files that exist, are not empty, that ffprobe reads as that kind, and
/// (audio) are not silent. The value describes it for the agent.
pub async fn judge(kind: &str, files: &[PathBuf]) -> Result<Value, String> {
    if files.is_empty() {
        return Err(format!(
            "the try returned no files (a {kind} model should return its files)"
        ));
    }
    let mut out = Vec::new();
    for f in files {
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let len = std::fs::metadata(f)
            .map(|m| m.len())
            .map_err(|_| format!("{name}: the file is missing"))?;
        if len == 0 {
            return Err(format!("{name}: the file is empty"));
        }
        let p = ovs_media::probe(f)
            .await
            .map_err(|e| format!("{name}: not a media file ffprobe reads ({e})"))?;
        let got = serde_json::to_value(p.kind)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let ok = match kind {
            "image" => got == "image",
            "video" => got == "video",
            "audio" => got == "audio" || (got == "video" && p.has_audio),
            _ => false,
        };
        if !ok {
            let article = if kind == "image" || kind == "audio" {
                "an"
            } else {
                "a"
            };
            return Err(format!("{name}: it is {got}, not {article} {kind} file"));
        }
        let mut v = json!({ "file": f.to_string_lossy(), "bytes": len });
        if p.duration_sec > 0.0 {
            v["seconds"] = json!((p.duration_sec * 100.0).round() / 100.0);
        }
        if let (Some(w), Some(h)) = (p.width, p.height) {
            v["width"] = json!(w);
            v["height"] = json!(h);
        }
        if kind == "audio" {
            let peak = max_volume(f).await?;
            if peak <= -60.0 {
                return Err(format!("{name}: it is silent (peak {peak:.0} dB)"));
            }
            v["maxVolumeDb"] = json!(peak);
        }
        out.push(v);
    }
    let first = out[0].clone();
    Ok(json!({
        "kind": kind,
        "files": out,
        "seconds": first.get("seconds"),
        "width": first.get("width"),
        "height": first.get("height"),
        "maxVolumeDb": first.get("maxVolumeDb"),
    }))
}

/// The loudest sample of `f` in dB (ffmpeg `volumedetect`); -91 for digital silence.
async fn max_volume(f: &Path) -> Result<f64, String> {
    let ffmpeg = ovs_media::ffmpeg_path().map_err(|e| e.to_string())?;
    let mut args: Vec<std::ffi::OsString> =
        vec!["-hide_banner".into(), "-i".into(), f.as_os_str().to_owned()];
    args.extend(["-af", "volumedetect", "-f", "null", "-"].map(Into::into));
    let out = ovs_media::run(&ffmpeg, &args, ovs_media::RunOpts::default())
        .await
        .map_err(|e| format!("ffmpeg: {e}"))?;
    Ok(out
        .stderr
        .lines()
        .find_map(|l| l.split("max_volume:").nth(1))
        .and_then(|v| v.trim().trim_end_matches("dB").trim().parse::<f64>().ok())
        .unwrap_or(-91.0))
}

/// The last try's error of the version being made, when there is one (a working model or agent-made family with a
/// newer version too).
pub fn next_error(paths: &Paths, id: &str) -> Option<String> {
    [folder(paths, id), super::agent_family::folder(paths, id)]
        .iter()
        .find_map(|d| std::fs::read_to_string(d.join("next").join("last-error.txt")).ok())
}

/// Store cards for agent-made models that have not worked yet (no working version).
pub(crate) fn not_working_cards(
    m: &Models,
    sys: &super::sysinfo::SystemInfo,
    prefs: super::variants::Prefs,
) -> Vec<store::Card> {
    let Ok(rd) = std::fs::read_dir(m.paths.agent_models()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let id = e.file_name().to_string_lossy().to_string();
        let AgentState::NotWorkingYet { error } = state(&m.paths, &id) else {
            continue;
        };
        let Some((r, _)) = next_recipe(&m.paths, &id) else {
            continue;
        };
        let mut card = store::recipe_card(m, &r, sys, prefs);
        card.agent_state = Some("notWorkingYet");
        card.agent_error = error;
        out.push(card);
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Removes an agent-made model that never worked: its environments, its folder and the files it downloaded that no
/// other installed model uses.
pub fn remove_unfinished(m: &Models, id: &str) -> bool {
    let paths = &m.paths;
    if !valid_id(id) || !folder(paths, id).is_dir() {
        return false;
    }
    if let Some((r, _)) = next_recipe(paths, id) {
        super::install::drop_unused_files(m, &r);
    }
    for env in [paths.model_env(id), next_env_of(paths, id, true)] {
        if super::inside(&paths.envs(), &env) {
            let _ = std::fs::remove_dir_all(&env);
        }
    }
    let _ = std::fs::remove_file(paths.marker(id));
    let dir = folder(paths, id);
    super::inside(&paths.agent_models(), &dir) && std::fs::remove_dir_all(&dir).is_ok()
}
