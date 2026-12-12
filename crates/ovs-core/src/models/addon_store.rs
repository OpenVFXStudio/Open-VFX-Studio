//! Finding add-ons on Hugging Face (Open-VFX-Studio-dev plans/2026-12-10-model-engine-stage-2c-add-ons.md, Decisions 6 to
//! 10): cards for a family's LoRAs and ControlNets with the licence label, the size of the files that would be
//! installed and an adult flag; which files of a repository an add-on takes; the preview picture.
//!
//! Nothing here installs; an install (Task 5) uses [`choose_files`] and the same refusals.
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use futures::StreamExt;
use serde::Serialize;
use serde_json::{Value, json};

use super::Models;
use super::addons::{Addon, AddonKind, AddonSource, fits, hf_addon_id};
use super::hub::{self, HF, HfModel, HfRepo};
use super::store::{HUB_TTL, hub_repo, plain_repo};
use crate::errors::ApiError;
use crate::licence::{Label, label};

/// Search results asked for, per kind and base model.
const SEARCH_LIMIT: usize = 20;
/// The most base models of a family searched for add-ons: its own and [`super::generated::CARD_BASES_MAX`] more.
const BASES_SEARCHED: usize = 1 + super::generated::CARD_BASES_MAX;
/// Repositories read at once to size the cards.
const READ_AT_ONCE: usize = 8;
/// A preview picture's largest size (2 MB), and how long one is kept.
const PREVIEW_MAX: u64 = 2_000_000;
const PREVIEW_TTL: Duration = Duration::from_secs(600);
const PREVIEW_WAIT: Duration = Duration::from_secs(30);
/// How long a failed search is not asked again.
const FAILED_TTL: Duration = Duration::from_secs(60);
/// Words in a repository's name that make it adult even without Hugging Face's tag.
const ADULT_WORDS: [&str; 8] = [
    "nsfw", "xxx", "porn", "hentai", "nude", "naked", "lewd", "erotic",
];
/// Files that run code when loaded: never downloaded.
const PICKLE: [&str; 5] = [".ckpt", ".pt", ".pth", ".bin", ".pkl"];

/// The most an add-on's files may add up to (Decision 8).
pub fn cap(kind: AddonKind) -> u64 {
    match kind {
        AddonKind::Lora => 2_000_000_000,
        AddonKind::Controlnet => 8_000_000_000,
        AddonKind::Ipadapter => 6_000_000_000,
    }
}

/// A preview picture kept for a while: when it was read, its bytes and its content type.
pub(crate) type Preview = (Instant, (Vec<u8>, &'static str));

/// One add-on as the store shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonCard {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub name: String,
    pub kind: AddonKind,
    pub label: Label,
    pub licence: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub licence_name: Option<String>,
    /// What an install would download (empty when a pick is needed, or the repository is refused).
    pub files: Vec<String>,
    /// The `.safetensors` files to pick one from.
    pub choices: Vec<String>,
    /// The size of `files`.
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downloads: Option<u64>,
    pub adult: bool,
    pub gated: bool,
    pub verified: bool,
    pub installed: bool,
    pub page: String,
    /// Why it cannot be installed: `onlyPickle`, `notDiffusersControlnet`, `noSafetensors`, `tooBig` or `blocked`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Words that call the style up in a prompt (a verified entry's; none known for a search result).
    pub trigger: Vec<String>,
}

/// The store's add-on cards for a family, and whether reading Hugging Face failed (`hfFailed`: the verified cards are
/// there all the same; the Hugging Face part is missing or short).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonCards {
    pub cards: Vec<AddonCard>,
    pub hf_failed: bool,
}

/// Which files of a repository an add-on takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// These, in full.
    Files(Vec<String>),
    /// Several could be meant: one of these must be named.
    Pick(Vec<String>),
}

/// Adult by Hugging Face's tag or by what the name says (Decision 6).
pub fn is_adult(model: &HfModel) -> bool {
    // The repository's name only: an organisation's name says nothing about one add-on.
    let id = model
        .id
        .rsplit('/')
        .next()
        .unwrap_or(&model.id)
        .to_lowercase();
    model.tags.iter().any(|t| t == "not-for-all-audiences")
        || ADULT_WORDS.iter().any(|w| id.contains(w))
}

/// A file whose name (or folder) holds a word that makes a repository adult: a collection that is not flagged adult
/// can still hold explicit files.
pub fn adult_name(path: &str) -> bool {
    let p = path.to_lowercase();
    ADULT_WORDS.iter().any(|w| p.contains(w))
}

/// `repo` without its files with adult names ([`adult_name`]), and whether every `.safetensors` file had one (then
/// the repository is adult as a whole).
pub fn without_adult_files(repo: &HfRepo) -> (HfRepo, bool) {
    let mut weights = repo
        .files
        .iter()
        .filter(|(f, _)| is_safetensors(f))
        .peekable();
    let every = weights.peek().is_some() && weights.all(|(f, _)| adult_name(f));
    let mut clean = repo.clone();
    clean.files.retain(|(f, _)| !adult_name(f));
    (clean, every)
}

/// What a repository offers to choose from: every file while adult add-ons show, else the files without adult names
/// ([`without_adult_files`]). The store's card and the install both choose from this.
pub fn offered(repo: &HfRepo, show_adult: bool) -> HfRepo {
    if show_adult {
        repo.clone()
    } else {
        without_adult_files(repo).0
    }
}

/// The id of a Hugging Face add-on of `kind` that takes `files` of `repo` (ALL its files, never what [`offered`]
/// left): a LoRA from a repository that has several weights is told apart by its file. Unfiltered, so one file has one
/// id whatever the adult setting, and the store's card and the install name it alike.
pub fn search_addon_id(kind: AddonKind, repo: &HfRepo, files: &[String]) -> String {
    let several = repo.files.iter().filter(|(f, _)| is_safetensors(f)).count() > 1;
    let file = (kind == AddonKind::Lora && several)
        .then(|| files.first().map(String::as_str))
        .flatten();
    hf_addon_id(&repo.model.id, file)
}

fn lower_ends(name: &str, ends: &[&str]) -> bool {
    let n = name.to_lowercase();
    ends.iter().any(|e| n.ends_with(e))
}

fn is_safetensors(name: &str) -> bool {
    lower_ends(name, &[".safetensors"])
}

/// The files of `repo` an add-on of `kind` takes (Decisions 7 and 8): a LoRA or IP-Adapter weight is `file`, else
/// the only top-level `.safetensors`, else one to pick from; a ControlNet is `config.json` and its fp16 (else plain)
/// `diffusion_pytorch_model` file. Pickled weights are never taken. `Err` is `onlyPickle`, `noSafetensors`,
/// `notDiffusersControlnet` or `tooBig`.
pub fn choose_files(
    kind: AddonKind,
    repo: &HfRepo,
    file: Option<&str>,
) -> Result<Choice, &'static str> {
    let cap = cap(kind);
    let has = |n: &str| repo.files.iter().find(|(f, _)| f == n).map(|(_, s)| *s);
    let safe: Vec<&(String, u64)> = repo
        .files
        .iter()
        .filter(|(f, _)| is_safetensors(f))
        .collect();
    let nothing = || {
        if repo.files.iter().any(|(f, _)| lower_ends(f, &PICKLE)) {
            "onlyPickle"
        } else {
            "noSafetensors"
        }
    };
    if kind == AddonKind::Controlnet {
        if safe.is_empty() {
            return Err(nothing());
        }
        let config = has("config.json").ok_or("notDiffusersControlnet")?;
        let weight = [
            "diffusion_pytorch_model.fp16.safetensors",
            "diffusion_pytorch_model.safetensors",
        ]
        .into_iter()
        .find_map(|n| has(n).map(|s| (n, s)))
        .ok_or("noSafetensors")?;
        if config + weight.1 > cap {
            return Err("tooBig");
        }
        return Ok(Choice::Files(vec!["config.json".into(), weight.0.into()]));
    }
    if let Some(f) = file {
        let size = has(f).ok_or("noSafetensors")?;
        if lower_ends(f, &PICKLE) {
            return Err("onlyPickle");
        }
        if !is_safetensors(f) {
            return Err("noSafetensors");
        }
        return if size > cap {
            Err("tooBig")
        } else {
            Ok(Choice::Files(vec![f.to_string()]))
        };
    }
    if safe.is_empty() {
        return Err(nothing());
    }
    let top: Vec<&&(String, u64)> = safe.iter().filter(|(f, _)| !f.contains('/')).collect();
    if let [one] = top.as_slice() {
        return if one.1 > cap {
            Err("tooBig")
        } else {
            Ok(Choice::Files(vec![one.0.clone()]))
        };
    }
    let mut fit: Vec<String> = safe
        .iter()
        .filter(|(_, s)| *s <= cap)
        .map(|(f, _)| f.clone())
        .collect();
    if fit.is_empty() {
        return Err("tooBig");
    }
    fit.sort();
    Ok(Choice::Pick(fit))
}

/// Entries a cache keeps: the oldest goes when it is full.
const CACHE_MAX: usize = 64;

fn keep<V>(
    cache: &mut std::collections::HashMap<String, (Instant, V)>,
    key: String,
    value: (Instant, V),
) {
    while cache.len() >= CACHE_MAX && !cache.contains_key(&key) {
        let Some(oldest) = cache
            .iter()
            .min_by_key(|(_, v)| v.0)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        cache.remove(&oldest);
    }
    cache.insert(key, value);
}

fn hub_error(e: String) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, "HubUnavailable", e)
}

fn page_of(repo: &str) -> String {
    format!("{HF}/{repo}")
}

fn repo_name(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

/// Models matching the search, kept for [`HUB_TTL`]. A search that failed (a rate limit, no connection) is not asked
/// again for [`FAILED_TTL`]: a rate-limited store would otherwise ask again each time it opens.
async fn search(m: &Models, q: &str, filters: &[String]) -> Result<Vec<HfModel>, ApiError> {
    let key = format!("{}|{}", filters.join("&"), q.trim());
    if let Some((at, found)) = m.addon_search_cache.lock().unwrap().get(&key)
        && at.elapsed() < HUB_TTL
    {
        return Ok(found.clone());
    }
    if let Some((at, why)) = m.addon_search_failed.lock().unwrap().get(&key)
        && at.elapsed() < FAILED_TTL
    {
        return Err(hub_error(why.clone()));
    }
    let fs: Vec<&str> = filters.iter().map(String::as_str).collect();
    let found = match hub::search_filtered(m.fetch.clone(), q, &fs, SEARCH_LIMIT).await {
        Ok(found) => found,
        Err(why) => {
            keep(
                &mut m.addon_search_failed.lock().unwrap(),
                key,
                (Instant::now(), why.clone()),
            );
            return Err(hub_error(why));
        }
    };
    m.addon_search_failed.lock().unwrap().remove(&key);
    keep(
        &mut m.addon_search_cache.lock().unwrap(),
        key,
        (Instant::now(), found.clone()),
    );
    Ok(found)
}

fn card_of_verified(a: &Addon, installed: bool, blocked: bool) -> AddonCard {
    AddonCard {
        id: a.id.clone(),
        repo: a.repo.clone(),
        name: a.name.clone(),
        kind: a.kind,
        label: label(Some(&a.licence), a.licence_name.as_deref()),
        licence: a.licence.clone(),
        licence_name: a.licence_name.clone(),
        files: a.files.iter().map(|f| f.path.clone()).collect(),
        choices: vec![],
        bytes: a.files.iter().map(|f| f.bytes).sum(),
        downloads: None,
        adult: a.adult,
        gated: a.gated,
        verified: true,
        installed,
        page: a
            .page
            .clone()
            .or_else(|| a.repo.as_deref().map(page_of))
            .unwrap_or_default(),
        why: blocked.then(|| "blocked".to_string()),
        trigger: a.trigger.clone(),
    }
}

/// The card of search result `model` (`repo`: what it [`offered`]; `all`: every file of it, for the id). `installed`
/// says whether an add-on id is installed.
fn card_of_search(
    model: &HfModel,
    kind: AddonKind,
    repo: &HfRepo,
    all: &HfRepo,
    adult: bool,
    installed: &dyn Fn(&str) -> bool,
) -> AddonCard {
    let licence = model.license.clone().unwrap_or_else(|| "unknown".into());
    let (mut files, mut choices, mut bytes, mut why) = (vec![], vec![], 0, None);
    let mut id = hf_addon_id(&model.id, None);
    match choose_files(kind, repo, None) {
        Ok(Choice::Files(f)) => {
            bytes = f
                .iter()
                .map(|n| {
                    repo.files
                        .iter()
                        .find(|(x, _)| x == n)
                        .map_or(0, |(_, s)| *s)
                })
                .sum();
            id = search_addon_id(kind, all, &f);
            files = f;
        }
        Ok(Choice::Pick(c)) => choices = c,
        Err(code) => why = Some(code.to_string()),
    }
    AddonCard {
        installed: installed(&id),
        id,
        repo: Some(model.id.clone()),
        name: repo_name(&model.id).to_string(),
        kind,
        label: label(model.license.as_deref(), model.license_name.as_deref()),
        licence,
        licence_name: model.license_name.clone(),
        files,
        choices,
        bytes,
        downloads: Some(model.downloads),
        adult,
        gated: model.gated,
        verified: false,
        page: page_of(&model.id),
        why,
        trigger: vec![],
    }
}

/// The cards for what `family` takes: its verified add-ons first, then Hugging Face results (LoRAs by the adapter
/// filter, ControlNets by base model and the `controlnet` tag; IP-Adapters are not searched). `kind` narrows it; `q`
/// searches the Hub and filters verified names. Adult ones are left out unless Settings shows them, and so are files
/// with adult names in a repository that is not adult as a whole. When Hugging Face cannot be read, the verified
/// cards still come, with `hf_failed`.
pub async fn addon_cards(
    m: &Models,
    family: &str,
    kind: Option<AddonKind>,
    q: &str,
) -> Result<AddonCards, ApiError> {
    let fam = m
        .family(family)
        .ok_or_else(|| ApiError::not_found(format!("There is no model family {family}.")))?;
    let support = m.addon_support(&fam);
    let show_adult = m.settings().await.show_adult_addons;
    let wanted: Vec<AddonKind> = super::addons::KINDS
        .into_iter()
        .filter(|k| support.takes(*k) && kind.is_none_or(|w| w == *k))
        .collect();
    let installed = m.installed_addons();
    // By the add-on's id: another file of the same repository is another add-on.
    let is_installed = |id: &str| installed.iter().any(|a| a.id == id);
    let needle = q.trim().to_lowercase();
    let mut cards = Vec::new();
    for a in m.verified_addons() {
        let text = format!(
            "{} {} {} {}",
            a.id,
            a.name,
            a.repo.as_deref().unwrap_or(""),
            a.trigger.join(" ")
        )
        .to_lowercase();
        if !wanted.contains(&a.kind)
            || fits(&a, &support).is_err()
            || (a.adult && !show_adult)
            || !(needle.is_empty() || text.contains(&needle))
        {
            continue;
        }
        let blocked = m.addon_is_blocked(&a).is_some();
        cards.push(card_of_verified(&a, is_installed(&a.id), blocked));
    }
    let mut hf_failed = false;
    // Every verified repository, shown or not: it never shows again as an unverified search card.
    let verified_repos: Vec<String> = m
        .verified_addons()
        .iter()
        .filter_map(|a| a.repo.as_deref().map(str::to_lowercase))
        .collect();
    let mut found: Vec<(AddonKind, HfModel)> = Vec::new();
    for k in wanted
        .iter()
        .copied()
        .filter(|k| *k != AddonKind::Ipadapter)
    {
        // A family made for many bases: the first few are searched, and their results together stop at the limit of
        // one search (each repository once), so opening the store costs a bounded number of reads.
        let of_kind =
            |found: &Vec<(AddonKind, HfModel)>| found.iter().filter(|(fk, _)| *fk == k).count();
        for base in support.base.iter().take(BASES_SEARCHED) {
            if of_kind(&found) >= SEARCH_LIMIT {
                break;
            }
            let filters = match k {
                AddonKind::Lora => vec![format!("base_model:adapter:{base}")],
                _ => vec![format!("base_model:{base}"), "controlnet".to_string()],
            };
            let Ok(models) = search(m, q, &filters).await else {
                // A rate limit or no connection: the verified cards still show.
                hf_failed = true;
                continue;
            };
            for model in models {
                let lower = model.id.to_lowercase();
                let twice = found
                    .iter()
                    .any(|(_, f)| f.id.eq_ignore_ascii_case(&model.id));
                // The adapter filter also lists ControlNets.
                let strayed = k == AddonKind::Lora && model.tags.iter().any(|t| t == "controlnet");
                if twice
                    || strayed
                    || verified_repos.contains(&lower)
                    || (is_adult(&model) && !show_adult)
                {
                    continue;
                }
                if of_kind(&found) >= SEARCH_LIMIT {
                    break;
                }
                found.push((k, model));
            }
        }
    }
    let names: Vec<String> = found.iter().map(|(_, mo)| mo.id.clone()).collect();
    let repos: Vec<_> = futures::stream::iter(names)
        .map(|id| async move { hub_repo(m, &id).await })
        .buffered(READ_AT_ONCE)
        .collect()
        .await;
    if !repos.is_empty() && repos.iter().all(|r| r.is_err()) {
        // Every read failed (a rate limit, no connection): say so rather than show an empty list.
        hf_failed = true;
    }
    for ((k, model), repo) in found.iter().zip(repos) {
        // A repository that cannot be read now is left out rather than shown without its size.
        let Ok(repo) = repo else { continue };
        let every_file_adult = without_adult_files(&repo).1;
        let adult = is_adult(model) || every_file_adult;
        if adult && !show_adult {
            continue;
        }
        let offered = offered(&repo, show_adult);
        cards.push(card_of_search(
            model,
            *k,
            &offered,
            &repo,
            adult,
            &is_installed,
        ));
    }
    Ok(AddonCards { cards, hf_failed })
}

/// The installed add-ons and the verified ones not installed, each `{...record, label, installed, verified, blocked?}`.
pub fn list(m: &Models) -> Vec<Value> {
    let one = |a: &Addon, installed: bool| {
        let mut v = serde_json::to_value(a).unwrap_or_else(|_| json!({}));
        v["label"] = json!(label(Some(&a.licence), a.licence_name.as_deref()));
        v["installed"] = json!(installed);
        v["verified"] = json!(a.source == AddonSource::Verified || !installed);
        if let Some(why) = m.addon_is_blocked(a) {
            v["blocked"] = json!(why);
        }
        v
    };
    let show_adult = crate::settings::load_settings(&m.paths.home).show_adult_addons;
    let have = m.installed_addons();
    let mut out: Vec<Value> = have
        .iter()
        .map(|a| {
            if a.adult && !show_adult {
                // Adult and not shown: only that it is there, how big, and whether it is blocked.
                let mut v = json!({"id": a.id, "kind": a.kind, "adult": true, "hidden": true,
                    "bytes": a.files.iter().map(|f| f.bytes).sum::<u64>(), "installed": true});
                if let Some(why) = m.addon_is_blocked(a) {
                    v["blocked"] = json!(why);
                }
                v
            } else {
                one(a, true)
            }
        })
        .collect();
    for a in m.verified_addons() {
        if !have.iter().any(|h| h.id == a.id) && (show_adult || !a.adult) {
            out.push(one(&a, false));
        }
    }
    out
}

fn image_type(name: &str) -> Option<&'static str> {
    let n = name.to_lowercase();
    [
        (".png", "image/png"),
        (".jpg", "image/jpeg"),
        (".jpeg", "image/jpeg"),
        (".webp", "image/webp"),
    ]
    .into_iter()
    .find(|(e, _)| n.ends_with(e))
    .map(|(_, t)| t)
}

/// The first picture of a repository that is 2 MB or less (`png`, `jpg`, `jpeg`, `webp`), read by the core and kept
/// for ten minutes. Never for an adult repository unless Settings shows adult add-ons (Decision 10).
pub async fn preview(m: &Models, repo: &str) -> Result<(Vec<u8>, &'static str), ApiError> {
    // As strict as an install's.
    if !plain_repo(repo) {
        return Err(ApiError::invalid("repo: Expected org/name"));
    }
    let r = hub_repo(m, repo).await.map_err(hub_error)?;
    if is_adult(&r.model) && !m.settings().await.show_adult_addons {
        return Err(ApiError::forbidden("Adult add-ons are off in Settings."));
    }
    let key = repo.to_lowercase();
    if let Some((at, (bytes, ct))) = m.preview_cache.lock().unwrap().get(&key)
        && at.elapsed() < PREVIEW_TTL
    {
        return Ok((bytes.clone(), ct));
    }
    let (path, ct) = r
        .files
        .iter()
        .find_map(|(f, s)| {
            (*s > 0 && *s <= PREVIEW_MAX)
                .then(|| image_type(f).map(|t| (f.clone(), t)))
                .flatten()
        })
        .ok_or_else(|| ApiError::not_found("This repository has no small picture."))?;
    let sha = if r.sha.is_empty() {
        "main"
    } else {
        r.sha.as_str()
    };
    let url = hub::file_url(repo, sha, &path);
    let fetch = m.fetch.clone();
    let bytes = tokio::time::timeout(
        PREVIEW_WAIT,
        tokio::task::spawn_blocking(move || fetch.get_capped(&url, PREVIEW_MAX)),
    )
    .await
    .map_err(|_| hub_error("Hugging Face did not answer in time.".into()))?
    .map_err(|e| hub_error(e.to_string()))?
    .map_err(|e| hub_error(format!("Hugging Face did not answer: {e}")))?;
    keep(
        &mut m.preview_cache.lock().unwrap(),
        key,
        (Instant::now(), (bytes.clone(), ct)),
    );
    Ok((bytes, ct))
}
