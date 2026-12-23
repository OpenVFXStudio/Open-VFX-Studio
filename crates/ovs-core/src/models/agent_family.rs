//! Agent-made families (stage 2b plan, Decision 8; spec "Bringing a Hugging Face model in", step 4): for a model OVS
//! cannot wire by itself, the user's agent writes the family (`family.json`, `family.py`) and its recipe with
//! `write_family`. OVS checks them, pins every repository to its current commit, asks the user (the downloads, the
//! licence, and that the code runs inside the OVS engine), installs it into the shared engine environment, tries it
//! once, small, and keeps it only when the trial passes. The consent rules are `write_model`'s
//! ([`super::agent`]): while no version has worked, a fix within what the user allowed goes straight to a try; once one
//! works, any change asks again.
//!
//! The family lives under `<OVS home>/models/families/<id>/` ([`super::Paths::home_families`]): `next/` holds the
//! version being made (`family.json`, `family.py`, `recipe.json`, `example.json`, and `last-error.txt` after a failed
//! try), `allowed.json` what the user allowed. A version that passed its trial moves up: its family files into `<id>/`
//! (read like any family), its recipe into `<OVS home>/models/recipes/<id>/` (listed like any model).
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use ovs_project::Actor;
use serde_json::{Map, Value, json};

use super::agent::{self, AgentRequest, Download, FileSize, Submit};
use super::family::{self, Family};
use super::recipe::{ModelFiles, Recipe};
use super::trial::{self, TrialOutcome};
use super::{Models, Paths, install, store, variants};
use crate::agent_install::InstallDeps;
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobError, JobSpec, LANE_INSTALL};
use crate::service::ProjectService;

/// What an agent hands over with `write_family`.
#[derive(Debug, Clone)]
pub struct FamilySubmitted {
    /// The `family.json`.
    pub family: Value,
    /// The `family.py` source.
    pub family_py: String,
    /// The recipe (what the Generate tab and `list_models` show); its id is the family's.
    pub recipe: Value,
    /// Inputs for the one try run (on top of the trial's small size and steps).
    pub example: Map<String, Value>,
}

/// What a family makes.
const KINDS: [&str; 2] = ["image", "video"];

/// The family `id`'s folder in the OVS home.
pub fn folder(paths: &Paths, id: &str) -> PathBuf {
    paths.home_families().join(id)
}

fn next_dir(paths: &Paths, id: &str) -> PathBuf {
    folder(paths, id).join("next")
}

/// A version of family `id` passed its trial and is kept.
pub fn working(paths: &Paths, id: &str) -> bool {
    folder(paths, id).join("family.json").is_file()
}

/// Family `id` has a version being made and none has worked yet (nothing kept).
pub fn unfinished(paths: &Paths, id: &str) -> bool {
    agent::valid_id(id) && !working(paths, id) && next_dir(paths, id).join("recipe.json").is_file()
}

/// Store cards for agent-made families that have not worked yet, with the last try's error (Remove clears them).
pub(crate) fn not_working_cards(
    m: &Models,
    sys: &super::sysinfo::SystemInfo,
    prefs: variants::Prefs,
) -> Vec<store::Card> {
    let Ok(rd) = std::fs::read_dir(m.paths.home_families()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let id = e.file_name().to_string_lossy().to_string();
        if !unfinished(&m.paths, &id) {
            continue;
        }
        let next = next_dir(&m.paths, &id);
        let Some((f, r, _)) = version_in(&next) else {
            continue;
        };
        let mut card = store::recipe_card_with(m, &r, Some(f), sys, prefs);
        card.agent_state = Some("notWorkingYet");
        card.agent_error = std::fs::read_to_string(next.join("last-error.txt")).ok();
        out.push(card);
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Removes an agent-made family that never worked: its folder (the version being made, what the user allowed), its
/// install marker and the files it downloaded that no installed model uses. Packages it added to the engine stay
/// (other families may use them). False when it is not one.
pub fn remove_unfinished(m: &Models, id: &str) -> bool {
    if !unfinished(&m.paths, id) {
        return false;
    }
    if let Some((f, r, _)) = version_in(&next_dir(&m.paths, id)) {
        install::drop_unused_files_with(m, &r, Some(&f));
    }
    let _ = std::fs::remove_file(m.paths.marker(id));
    let dir = folder(&m.paths, id);
    super::inside(&m.paths.home_families(), &dir) && std::fs::remove_dir_all(&dir).is_ok()
}

/// `r` is the recipe of a family an agent made (kept in the OVS home, run in the shared engine environment).
pub(crate) fn made_by_agent(r: &Recipe) -> bool {
    r.source.as_deref() == Some("agent")
        && r.family.as_deref() == Some(r.id.as_str())
        && !agent::own_env(r)
}

/// The rest of removing agent-made family `id` that worked, once its install marker is gone and the files it used
/// dropped: what a version being made downloaded that nothing installed uses, its folder (`<id>/`: the family, what
/// the user allowed, a version being made) and its recipe folder. Each only inside its own folder of the OVS home.
pub(crate) fn remove_working(m: &Models, id: &str) {
    if !agent::valid_id(id) {
        return;
    }
    if let Some((f, r, _)) = version_in(&next_dir(&m.paths, id)) {
        install::drop_unused_files_with(m, &r, Some(&f));
    }
    let dir = folder(&m.paths, id);
    if super::inside(&m.paths.home_families(), &dir) {
        let _ = std::fs::remove_dir_all(&dir);
    }
    let rec = m.paths.generated_recipes().join(id);
    if super::inside(&m.paths.generated_recipes(), &rec) {
        let _ = std::fs::remove_dir_all(&rec);
    }
}

/// Checks what an agent handed over and makes it a family and its recipe. `taken`: ids other models already have.
/// Revisions, licence, commercial use and sizes are OVS's to fill (from Hugging Face, in [`submit`]).
pub fn check(s: &FamilySubmitted, taken: &[String]) -> Result<(Family, Recipe), String> {
    let Some(fobj) = s.family.as_object() else {
        return Err("family: an object is needed (the family.json)".into());
    };
    let id = fobj.get("id").and_then(Value::as_str).unwrap_or_default();
    if !agent::valid_id(id) {
        return Err(format!(
            "family.id {id:?}: use 2 to 63 lowercase letters, digits and dashes, e.g. \"qwen-image-fp8\""
        ));
    }
    if id.starts_with("hf--") {
        return Err(format!(
            "family.id {id:?}: ids starting with hf-- are for the families OVS generates; pick another id"
        ));
    }
    let Some(robj) = s.recipe.as_object() else {
        return Err("recipe: an object is needed".into());
    };
    let rid = robj.get("id").and_then(Value::as_str).unwrap_or_default();
    if rid != id {
        return Err(format!("recipe.id {rid:?}: use the family's id ({id:?})"));
    }
    if let Some(fam) = robj.get("family").filter(|v| !v.is_null())
        && fam.as_str() != Some(id)
    {
        return Err(format!("recipe.family {fam}: use the family's id ({id:?})"));
    }
    // A family runs in the shared engine environment with OVS's PyTorch: what the recipe says about Python is only
    // its extra packages.
    let mut rv = Value::Object(robj.clone());
    rv["family"] = json!(id);
    rv["platforms"] = json!(store::runner_platforms());
    if rv.get("vramGb").is_none_or(Value::is_null) {
        rv["vramGb"] = json!(0);
    }
    let packages = rv
        .get("python")
        .and_then(|p| p.get("packages"))
        .cloned()
        .unwrap_or_else(|| json!([]));
    rv["python"] = json!({ "packages": packages, "torch": true });
    let r = agent::check_recipe(&rv, &s.example, taken, &KINDS)?;

    let mut f: Family =
        serde_json::from_value(s.family.clone()).map_err(|e| format!("family: {e}"))?;
    f.generated = false;
    for (part, p) in &f.parts {
        // A part's name becomes a key of the run's files, beside `shared`, and may name a folder.
        if part == "shared" || part == "." || part.contains(['/', '\\']) || outside(part) {
            return Err(format!(
                "family.parts {part:?}: a part's name is a plain name as the pipeline calls it (not \"shared\" or \".\", no slashes or ..)"
            ));
        }
        for v in &p.variants {
            let allow: Vec<&str> = v.files.allow.iter().map(String::as_str).collect();
            agent::check_files(
                &format!("family.parts.{part}.variants.{}.files", v.id),
                &v.files.repo,
                &allow,
            )?;
            if let Some(file) = v.file.as_deref().filter(|f| outside(f)) {
                return Err(format!(
                    "family.parts.{part}.variants.{}.file {file:?}: name a file inside the repository (no .., no absolute path or drive)",
                    v.id
                ));
            }
        }
    }
    for p in &f.packages {
        engine_pin("family.packages", &p.name)?;
        agent::check_package("family.packages", &p.name)?;
        if p.licence.trim().is_empty() {
            return Err(format!(
                "family.packages {:?}: give its licence (permissive licences only)",
                p.name
            ));
        }
        if gpl(&p.licence) {
            return Err(format!(
                "family.packages {:?}: its licence {} is GPL; OVS takes permissive licences only (MIT, BSD, Apache-2.0, LGPL)",
                p.name, p.licence
            ));
        }
    }
    for p in &r.python.packages {
        engine_pin("recipe.python.packages", p)?;
    }
    // The family check, before anything is read from Hugging Face: OVS pins the commits itself.
    let mut probe = f.clone();
    for v in probe.parts.values_mut().flat_map(|p| p.variants.iter_mut()) {
        v.files.revision = Some("0".repeat(40));
    }
    family::check(&probe, id).map_err(|e| format!("family: {e}"))?;
    for name in ["build", "run"] {
        if !defines(&s.family_py, name) {
            return Err(format!(
                "familyPy: it must define {name}: build(parts, files) and run(pipe, inputs, out, report), or take both from OVS's generic module (build, run = generic.family(\"diffusers:<Pipeline>\", \"image\"))"
            ));
        }
    }
    Ok((f, r))
}

/// A path that could reach outside the folder it is read in: empty, absolute, a drive (`C:`), or with a `..` step.
fn outside(p: &str) -> bool {
    p.is_empty()
        || p.starts_with(['/', '\\'])
        || p.contains(':')
        || p.split(['/', '\\']).any(|s| s == "..")
}

/// Any term of SPDX-like licence text is a GPL (or AGPL) one: "LGPL-2.1 AND GPL-3.0" is.
fn gpl(licence: &str) -> bool {
    licence
        .split(|c: char| c.is_whitespace() || "(),/;+".contains(c))
        .map(str::to_uppercase)
        .any(|t| t.starts_with("GPL") || t.starts_with("AGPL"))
}

/// The packages the engine itself runs on (its environment is shared by every family): a family asks for them only by
/// name or with a lower bound.
pub(crate) const ENGINE_PACKAGES: [&str; 9] = [
    "diffusers",
    "transformers",
    "accelerate",
    "huggingface-hub",
    "safetensors",
    "gguf",
    "torch",
    "torchvision",
    "numpy",
];

/// File endings of archives and wheels: a "name" with one is a file to pip and uv.
const ARCHIVES: [&str; 12] = [
    ".whl", ".zip", ".tar", ".gz", ".bz2", ".xz", ".zst", ".tgz", ".tbz", ".txz", ".tlz", ".egg",
];

/// A package as PyPI names it: its name as written and its version specifier; `None` for anything else (a URL, git
/// source, path, file, pip option, marker or comment).
pub(super) fn pypi_parts(p: &str) -> Option<(String, &str)> {
    let p = p.trim();
    let raw: String = p
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
        .collect();
    let name_ok = raw.starts_with(|c: char| c.is_ascii_alphanumeric())
        && raw.ends_with(|c: char| c.is_ascii_alphanumeric())
        && !ARCHIVES.iter().any(|x| raw.to_lowercase().ends_with(x));
    let mut rest = p[raw.len()..].trim();
    let mut extras_ok = true;
    if rest.starts_with('[') {
        match rest.find(']') {
            Some(end)
                if rest[1..end]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_., ".contains(c)) =>
            {
                rest = rest[end + 1..].trim();
            }
            _ => extras_ok = false,
        }
    }
    let spec_ok = rest
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || ".*+!<>=~, ".contains(c))
        && (rest.is_empty() || rest.starts_with(['<', '>', '=', '!', '~']));
    (name_ok && extras_ok && spec_ok).then_some((raw, rest))
}

/// An agent's package comes from PyPI by name (`what`: where it is listed): what the user is shown is what installs.
/// An address, git source or file is code nobody has looked at.
pub(crate) fn from_pypi(what: &str, p: &str) -> Result<(), String> {
    match pypi_parts(p) {
        Some(_) => Ok(()),
        None => Err(format!(
            "{what} {:?}: name a package from PyPI by name: its name, optional [extras] and a version specifier only (no URL, git source, path, file, marker or comment). Code that is not on PyPI goes into adapter.py itself, only the part the model needs and only if its licence allows it",
            p.trim()
        )),
    }
}

/// A family's package is one from PyPI ([`from_pypi`]), and it may ask for one of the engine's own packages only by name
/// or with a lower bound (`diffusers>=0.43`): pinning, capping or replacing it would change the engine every family runs
/// in.
fn engine_pin(what: &str, p: &str) -> Result<(), String> {
    let p = p.trim();
    let name: String = p
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
        .collect();
    let name = pep503(&name);
    let engine = ENGINE_PACKAGES.contains(&name.as_str());
    let engine_error = || {
        format!(
            "{what} {p:?}: the family must use the engine's versions of {name}; name it alone or with a lower bound only (\"{name}>=<version>\")"
        )
    };
    if !engine {
        return from_pypi(what, p);
    }
    let Some((_, rest)) = pypi_parts(p) else {
        return Err(engine_error());
    };
    let lower_bound = rest
        .strip_prefix(">=")
        .map(str::trim)
        .is_some_and(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '.'));
    if rest.is_empty() || lower_bound {
        return Ok(());
    }
    Err(engine_error())
}

/// A package name as pip and uv compare names (PEP 503): lowercase, each run of `-`, `_` and `.` one dash (and none
/// at the ends).
pub(crate) fn pep503(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if "-_.".contains(c) {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    out.trim_matches('-').to_string()
}

/// Whether Python source `py` defines `name` at the top level: `def name(` or an assignment to it (`build, run = ...`).
/// A plain line scan, no Python parsing.
fn defines(py: &str, name: &str) -> bool {
    py.lines().any(|l| {
        if l.starts_with(|c: char| c.is_whitespace()) {
            return false;
        }
        if l.strip_prefix("def ")
            .and_then(|rest| rest.strip_prefix(name))
            .is_some_and(|rest| rest.trim_start().starts_with('('))
        {
            return true;
        }
        let Some((lhs, rhs)) = l.split_once('=') else {
            return false;
        };
        !rhs.starts_with('=')
            && !lhs.ends_with(['!', '<', '>', '='])
            && lhs.split(',').any(|n| n.trim() == name)
    })
}

/// The files of `all` that `set` downloads (each once).
fn files_in(all: &[FileSize], set: &[ModelFiles]) -> Vec<FileSize> {
    let mut out: Vec<FileSize> = Vec::new();
    for f in all {
        let taken = set.iter().any(|s| {
            s.repo == f.repo
                && (s.allow.is_empty() || s.allow.iter().any(|p| agent::glob_match(p, &f.path)))
        });
        if taken && !out.iter().any(|o| o.repo == f.repo && o.path == f.path) {
            out.push(f.clone());
        }
    }
    out
}

fn gb_of(files: &[FileSize]) -> f64 {
    (files.iter().map(|f| f.gb).sum::<f64>() * 100.0).round() / 100.0
}

/// Everything a version downloads: `files` (the shared files and the variants this PC takes) and the packages of the
/// recipe and the family.
fn download_of(r: &Recipe, f: &Family, files: &[ModelFiles]) -> Download {
    let mut d = r.clone();
    d.files = files.to_vec();
    for p in &f.packages {
        if !d.python.packages.contains(&p.name) {
            d.python.packages.push(p.name.clone());
        }
    }
    Download::of(&d)
}

/// Writes the version being made: `<id>/next/` with the family, its code, its recipe and the example (a fresh one).
pub fn save_next(
    paths: &Paths,
    f: &Family,
    family_py: &str,
    r: &Recipe,
    example: &Map<String, Value>,
) -> io::Result<PathBuf> {
    let next = next_dir(paths, &f.id);
    if next.exists() {
        std::fs::remove_dir_all(&next)?;
    }
    std::fs::create_dir_all(&next)?;
    let f = Family {
        rules: Some(super::family_rules::FAMILY_RULES),
        ..f.clone()
    };
    ovs_disk::write_whole(&next.join("family.json"), pretty(&f)?)?;
    ovs_disk::write_whole(&next.join("family.py"), family_py)?;
    ovs_disk::write_whole(&next.join("recipe.json"), pretty(r)?)?;
    ovs_disk::write_whole(&next.join("example.json"), pretty(example)?)?;
    Ok(next)
}

fn pretty<T: serde::Serialize>(v: &T) -> io::Result<Vec<u8>> {
    serde_json::to_vec_pretty(v).map_err(io::Error::other)
}

/// A fresh copy of the version's files in `from` (`next/`) at `to`.
fn copy_version(from: &std::path::Path, to: &std::path::Path) -> io::Result<()> {
    if to.exists() {
        std::fs::remove_dir_all(to)?;
    }
    std::fs::create_dir_all(to)?;
    for name in ["family.json", "family.py", "recipe.json", "example.json"] {
        std::fs::copy(from.join(name), to.join(name))?;
    }
    Ok(())
}

/// The version in folder `next` (a copy of `next/`): its family (read from there), recipe and example.
fn version_in(next: &std::path::Path) -> Option<(Family, Recipe, Map<String, Value>)> {
    let read = |name: &str| std::fs::read(next.join(name)).ok();
    let mut f: Family = serde_json::from_slice(&read("family.json")?).ok()?;
    f.dir = next.to_path_buf();
    let mut r: Recipe = serde_json::from_slice(&read("recipe.json")?).ok()?;
    r.dir = next.to_path_buf();
    r.source = Some("agent".into());
    let example = serde_json::from_slice(&read("example.json")?).ok()?;
    Some((f, r, example))
}

/// The version being made passed its trial: it replaces the kept family (`<id>/`: its family files and what the user
/// allowed; `next/` goes) and its recipe (`models/recipes/<id>/`), taken from `next` (the copy the trial ran). Both
/// are written beside the kept ones first and then swapped in, the recipe last; a failure puts back what was there, so
/// the family and recipe never mismatch.
pub fn promote(paths: &Paths, id: &str, next: &std::path::Path) -> io::Result<()> {
    let dir = folder(paths, id);
    if !next.join("family.json").is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{id}: no version being made"),
        ));
    }
    let rec = paths.generated_recipes().join(id);
    let tag = crate::jobs::random_uuid();
    let beside = |d: &std::path::Path, what: &str| d.with_file_name(format!(".{id}.{what}-{tag}"));
    let (new_fam, new_rec) = (beside(&dir, "new"), beside(&rec, "new"));
    let made = (|| {
        std::fs::create_dir_all(&new_fam)?;
        for name in ["family.json", "family.py", "example.json"] {
            std::fs::copy(next.join(name), new_fam.join(name))?;
        }
        if dir.join("allowed.json").is_file() {
            std::fs::copy(dir.join("allowed.json"), new_fam.join("allowed.json"))?;
        }
        std::fs::create_dir_all(&new_rec)?;
        std::fs::copy(next.join("recipe.json"), new_rec.join("recipe.json"))?;
        Ok(())
    })();
    if let Err(e) = made {
        let _ = std::fs::remove_dir_all(&new_fam);
        let _ = std::fs::remove_dir_all(&new_rec);
        return Err(e);
    }
    let (old_fam, old_rec) = (beside(&dir, "old"), beside(&rec, "old"));
    swap_in(&dir, &new_fam, &old_fam).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&new_fam);
        let _ = std::fs::remove_dir_all(&new_rec);
    })?;
    if let Err(e) = swap_in(&rec, &new_rec, &old_rec) {
        // Back to the family that goes with the kept recipe.
        let _ = std::fs::remove_dir_all(&dir);
        if old_fam.exists() {
            // Not flushed: it was when it was kept.
            let _ = std::fs::rename(&old_fam, &dir);
        }
        let _ = std::fs::remove_dir_all(&new_rec);
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(&old_fam);
    let _ = std::fs::remove_dir_all(&old_rec);
    Ok(())
}

/// `new` becomes `dir`; what `dir` held moves to `old` (put back if the swap fails).
fn swap_in(dir: &std::path::Path, new: &std::path::Path, old: &std::path::Path) -> io::Result<()> {
    let had = dir.exists();
    if had {
        // Not flushed: what is moved aside was flushed when it was kept.
        std::fs::rename(dir, old)?;
    }
    ovs_disk::publish(new, dir).inspect_err(|_| {
        if had {
            // Not flushed: as above.
            let _ = std::fs::rename(old, dir);
        }
    })
}

/// A digest of the version being made (its `next/` files): what the user is shown is what a yes installs and runs.
pub fn digest(paths: &Paths, id: &str) -> Option<String> {
    digest_in(&next_dir(paths, id))
}

/// [`digest`] of the version in folder `next` (`next/` or its copy).
fn digest_in(next: &std::path::Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for name in ["family.json", "family.py", "recipe.json", "example.json"] {
        let bytes = std::fs::read(next.join(name)).ok()?;
        h.update(name.as_bytes());
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(&bytes);
    }
    Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// `write_family`: checks the family, keeps it as the version being made, and either starts its install and trial (a
/// download the user already allowed, while no version has worked) or asks the user (409 `NeedsApproval`).
pub async fn submit(
    m: Arc<Models>,
    svc: &ProjectService,
    s: FamilySubmitted,
    actor: &Actor,
) -> ApiResult<Submit> {
    svc.check_stopped(actor)?;
    let id = s.family["id"].as_str().unwrap_or_default().to_string();
    // Busy with this family: the running job answers (one install-and-try at a time); the new version is not taken.
    if let Some(job) = agent::running(&m, svc.jobs(), &id) {
        return Ok(Submit {
            job,
            note: Some(BUSY.into()),
        });
    }
    // Not the agent's to replace: a family OVS ships, or one it generated from a Hugging Face repository.
    if family::load_families(&m.families_dir).0.contains_key(&id) {
        return Err(ApiError::invalid(format!(
            "family.id {id:?} is a family OVS ships: pick another id"
        )));
    }
    if family::load_families(&m.paths.home_families())
        .0
        .get(&id)
        .is_some_and(|f| f.generated)
    {
        return Err(ApiError::invalid(format!(
            "family.id {id:?} is a family OVS generated from a Hugging Face repository: pick another id for yours"
        )));
    }
    let taken: Vec<String> = m
        .recipes()
        .into_iter()
        .filter(|r| {
            !(r.id == id
                && r.source.as_deref() == Some("agent")
                && r.family.as_deref() == Some(id.as_str()))
        })
        .map(|r| r.id)
        .collect();
    let (mut f, mut r) = check(&s, &taken).map_err(ApiError::invalid)?;
    // Every repository pinned to the commit read now; gated ones read with the user's account.
    let entries: Vec<&mut ModelFiles> = r
        .files
        .iter_mut()
        .chain(
            f.parts
                .values_mut()
                .flat_map(|p| p.variants.iter_mut().map(|v| &mut v.files)),
        )
        .collect();
    let hub = agent::pin_files(&m, entries).await?;
    family::check(&f, &id).map_err(|e| ApiError::invalid(format!("family: {e}")))?;
    // Download sizes are OVS's (what Hugging Face lists), each variant's and the whole.
    for v in f.parts.values_mut().flat_map(|p| p.variants.iter_mut()) {
        let gb = gb_of(&files_in(&hub.files, std::slice::from_ref(&v.files)));
        if gb > 0.0 {
            v.disk_gb = gb;
        }
    }
    r.license = hub.license.clone();
    r.commercial = hub.commercial == Some(true);
    // What this PC downloads: the shared files and the variants it would install.
    let plan = variants::install_plan(&f, &m.system().await, m.prefs().await);
    let download_files = variants::merge_files(r.files.iter().cloned().chain(plan.files));
    let files = files_in(&hub.files, &download_files);
    r.disk_gb = gb_of(&files);
    let download = download_of(&r, &f, &download_files);
    let note = agent::decoder_note(&s.family_py);
    let env_gb = if install::env_ready(&m) {
        0.0
    } else {
        install::ENV_GB
    };
    super::storage::room(&m, &r.name, r.disk_gb, env_gb).await?;
    let backend = m.gpu().await.backend();
    let here = super::download::of(&m, &r, Some(&f), backend, r.disk_gb);
    // From here to the job or the question, one version at a time: a job that started meanwhile (the user's yes to
    // an earlier version) keeps its `next/`, and what the user is asked about is what is on disk.
    let _one = m.family_lock.lock().unwrap();
    if let Some(job) = agent::running(&m, svc.jobs(), &id) {
        return Ok(Submit {
            job,
            note: Some(BUSY.into()),
        });
    }
    let working = working(&m.paths, &id);
    save_next(&m.paths, &f, &s.family_py, &r, &s.example)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    // While it is being made, a fix within what the user allowed goes straight on; once it works, any change asks.
    if !working
        && agent::read_allowed_in(&folder(&m.paths, &id)).is_some_and(|a| download.within(&a))
    {
        return Ok(Submit {
            job: start(&m, svc, &id, None)?,
            note,
        });
    }
    let request = AgentRequest {
        digest: digest(&m.paths, &id),
        model: id,
        name: r.name.clone(),
        total_gb: here.gb,
        env_gb: here.packages_gb,
        more: here.more,
        download_here: here,
        room: (r.disk_gb, env_gb),
        files,
        packages: download.packages.clone(),
        torch: download.torch.clone(),
        license: r.license.clone(),
        commercial: hub.commercial,
        adapter: s.family_py.clone(),
        download,
        code: true,
    };
    let mut err = store::request_agent_approval(&m, request, actor);
    if let Some(n) = note {
        err.message = format!("{} Note: {n}", err.message);
        if let Some(f) = err.fields.as_deref_mut() {
            f.insert("note".into(), json!(n));
        }
    }
    Err(err)
}

/// `f` with only the variants whose files the user allowed (the install never downloads anything else, whatever this
/// PC would pick now).
fn allowed_only(f: &Family, allowed: &Download) -> Result<Family, JobError> {
    let mut f = f.clone();
    for (name, p) in f.parts.iter_mut() {
        p.variants.retain(|v| {
            let one = &v.files;
            Download {
                repos: [(one.repo.clone(), one.allow.clone())].into(),
                packages: Vec::new(),
                torch: "none".into(),
                revisions: one
                    .revision
                    .clone()
                    .map(|rev| [(one.repo.clone(), rev)].into())
                    .unwrap_or_default(),
            }
            .within(allowed)
        });
        if p.variants.is_empty() {
            return Err(JobError::failed(format!(
                "the user allowed no download of its {name}: call write_family again to ask"
            )));
        }
    }
    Ok(f)
}

/// The user said yes to `req`: allowed and started, unless the version being made is no longer the one the user was
/// shown (409 `FamilyChanged`: nothing is allowed or installed; the agent asks again with the new one).
pub fn approved(m: Arc<Models>, svc: &ProjectService, req: &AgentRequest) -> ApiResult<Job> {
    let _one = m.family_lock.lock().unwrap();
    start(&m, svc, &req.model, Some(req))
}

/// What `write_family` answers while a version of the family is being tried.
const BUSY: &str = "OVS is still trying the previous version of this family; this one was not saved. Wait for that job (get_job), then call write_family again.";

/// Installs the version being made into the shared engine environment (the variants the user allowed, read again by
/// the job), tries it once in a fresh engine (its code is new) and keeps it when the trial passes. Done either way:
/// `{works: true, model, trial: "ok"}`, or `{works: false, model, error, logTail, trial?}` (the version stays in `next/`
/// with `last-error.txt`). A trial stopped by the user cancels the job. Called with `family_lock` held, by [`submit`]
/// once the download is within what the user allowed or by [`approved`]: the running job if there is one, else a new
/// one for what `next/` holds now. The job works on a copy of it (`<id>/trying/`), so the trial runs and the family
/// kept is exactly that, whatever happens to `next/` meanwhile. `yes`: the user's answer to this request; the copy must
/// be what they were shown (else 409 `FamilyChanged`, nothing allowed or installed), then what they allowed is kept.
fn start(
    m: &Arc<Models>,
    svc: &ProjectService,
    id: &str,
    yes: Option<&AgentRequest>,
) -> ApiResult<Job> {
    if let Some(j) = agent::running(m, svc.jobs(), id) {
        return Ok(j);
    }
    if !next_dir(&m.paths, id).join("family.json").is_file() {
        return Err(ApiError::not_found(format!("{id}: no version being made")));
    }
    let trying = folder(&m.paths, id).join("trying");
    copy_version(&next_dir(&m.paths, id), &trying).map_err(|e| {
        ApiError::internal(format!("{id}: could not copy the version being made: {e}"))
    })?;
    if let Some(req) = yes {
        if req.digest.is_none() || digest_in(&trying) != req.digest {
            let _ = std::fs::remove_dir_all(&trying);
            return Err(ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "FamilyChanged",
                format!(
                    "The agent changed {} after you were asked, so nothing was allowed or installed. It asks again with the new version.",
                    req.name
                ),
            ));
        }
        agent::write_allowed_in(&folder(&m.paths, id), &req.download)
            .map_err(|e| ApiError::internal(e.to_string()))?;
    }
    let Some((f, r, example)) = version_in(&trying) else {
        return Err(ApiError::not_found(format!("{id}: no version being made")));
    };
    let m = m.clone();
    let jobs = svc.jobs().clone();
    let deps = Arc::new(InstallDeps {
        spawner: m.spawner.clone(),
        fetch: m.fetch.clone(),
        node_dist: None,
    });
    let (label, name, model_id) = (
        format!("Make {} work", r.name),
        r.name.clone(),
        r.id.clone(),
    );
    let jobs_of = m.clone();
    let job = svc.jobs().add(
        JobSpec::new("agent-model", label, false, move |ctx| async move {
            let id = r.id.clone();
            let tried = async {
                let allowed = agent::read_allowed_in(&folder(&m.paths, &id))
                    .ok_or_else(|| JobError::failed("the user has not allowed its downloads"))?;
                let take = allowed_only(&f, &allowed)?;
                install::install_with(
                    m.clone(),
                    deps,
                    None,
                    r.clone(),
                    Some(take),
                    None,
                    ctx.clone(),
                )
                .await?;
                ctx.log("Trying it once…".to_string());
                // The example's inputs, but the trial's small size, steps and frames.
                let mut inputs = trial::inputs(&r.output);
                for (k, v) in &example {
                    if !["width", "height", "steps", "frames"].contains(&k.as_str()) {
                        inputs.insert(k.clone(), v.clone());
                    }
                }
                let how = super::engine::RunWith {
                    family: Some(&f),
                    only: None,
                    force: None,
                    fresh: true,
                    addons: &[],
                };
                Ok(trial::trial_with(&m, &ctx, &r, &inputs, how).await)
            }
            .await;
            let why = match tried {
                Ok(TrialOutcome::Ok) => {
                    promote(&m.paths, &id, &f.dir).map_err(JobError::failed)?;
                    store::set_marker_field(&m, &id, "trial", json!(TrialOutcome::Ok.marker()));
                    // The engine may hold the code kept before under `<id>/`: the next run reads the new one.
                    let waiting = || ctx.log("Waiting for the engine to be free…".to_string());
                    let _stopped = m
                        .engines
                        .stop_for(&ctx.cancel_token(), waiting, || {})
                        .await;
                    ctx.log("It works.".to_string());
                    return Ok(json!({ "works": true, "model": id, "trial": "ok" }));
                }
                Ok(TrialOutcome::Skipped) | Err(JobError::Cancelled) => {
                    let _ = std::fs::remove_dir_all(&f.dir);
                    return Err(JobError::Cancelled);
                }
                Ok(TrialOutcome::Failed(why)) => (why, true),
                Err(e) => (
                    e.message().unwrap_or("it did not install").to_string(),
                    false,
                ),
            };
            let (e, trial_ran) = why;
            let _ = std::fs::remove_dir_all(&f.dir);
            // Not flushed: a note for the agent's next try, which the job's log has too.
            let _ = std::fs::write(next_dir(&m.paths, &id).join("last-error.txt"), &e);
            let log = jobs.get(ctx.id()).map(|j| j.log).unwrap_or_default();
            let tail: Vec<String> = log.iter().rev().take(40).rev().cloned().collect();
            ctx.log(format!("It does not work yet: {e}"));
            let mut out = json!({ "works": false, "model": id, "error": e, "logTail": tail });
            if trial_ran {
                out["trial"] = json!(TrialOutcome::Failed(e).marker());
            }
            Ok(out)
        })
        .about(name)
        .in_lane(LANE_INSTALL),
    );
    jobs_of
        .agent_jobs
        .lock()
        .unwrap()
        .insert(model_id, job.id.clone());
    Ok(job)
}
