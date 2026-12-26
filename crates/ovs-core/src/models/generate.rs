//! One generation = one job in the GPU lane. A family recipe runs in the engine the core keeps ([`super::engine`]); any
//! other is one engine process (`python -m ovs_engine generate`, the recipe and
//! inputs on stdin). The engine writes files into `<project>/generated/<job>/` and ends with a result line:
//!
//! - `{"kind":"image","files":["image.png"]}`
//! - `{"kind":"video","frames":"frames/%05d.png","fps":16}` – OVS's own (LGPL) ffmpeg makes the MP4
//! - `{"kind":"captions","segments":[{"start":0.0,"end":1.2,"text":"…","words":[…]}]}`
//!
//! Images and videos become project media; captions become caption items on
//! the clips of the file they were heard in ([`super::captions`]).
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ovs_project::Actor;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::Models;
use super::addons::{AddonKind, fits};
use super::install::{engine_spec_with, gpu_step, python_for};
use super::recipe::{Recipe, check_inputs};
use super::recipe_card::{
    AgainMode, Approximate, CardAddon, CardEngine, CardFrom, RecipeCard, card_addon, seed_of,
    variants_of,
};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{JobCtx, JobError};
use crate::landing::{Edit, Landing, Media, What, or_wait, still_there, waits};
use crate::licence;
use crate::service::ProjectService;

/// What a generate request asks for, checked before the job starts.
#[derive(Debug, Clone)]
pub struct Request {
    /// The project it was asked in: its results go there, whatever is open when it runs ([`crate::landing`]).
    pub project: PathBuf,
    pub recipe: Recipe,
    pub inputs: Map<String, Value>,
    pub actor: Actor,
    /// The run its results join (when still open as they land).
    pub run_id: Option<String>,
    /// The add-ons, resolved for the engine (see [`prepare`]); empty for none.
    pub addons: Vec<Value>,
    /// What an asset made by this run keeps: `meta` with `made`.
    pub meta: Map<String, Value>,
    /// The recipe card as far as the request says (model, inputs with assets by id, add-ons); the run fills in what
    /// the engine reports, and each asset gets it as `meta.recipe`.
    pub card: RecipeCard,
    /// A Make again's extras (Decision 4); none for a plain generation.
    pub again: Option<Again>,
    /// A generation with a look's extras (stage 3b, Decisions 3 and 4); none without one.
    pub look: Option<LookRun>,
    /// Where what a speech model hears goes ([`super::captions::check`]).
    pub captions: super::captions::CaptionsAt,
}

impl Request {
    /// Joins `style` around the prompt the engine gets (Decision 2: `before prompt after`, each trimmed, one space
    /// between; the user's prompt keeps its own line breaks and spacing inside); the card keeps the user's own prompt
    /// in `inputs.prompt` and the style beside it. A model without a prompt input takes no style.
    pub fn join_style(&mut self, style: &crate::looks::LookStyle) {
        let empty = |t: &Option<String>| t.as_deref().is_none_or(|t| t.trim().is_empty());
        if (empty(&style.before) && empty(&style.after))
            || !self.recipe.inputs.iter().any(|i| i.id == "prompt")
        {
            return;
        }
        let prompt = self
            .inputs
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let joined = [
            style.before.as_deref(),
            Some(prompt),
            style.after.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
        self.inputs.insert("prompt".into(), json!(joined));
        self.card.style = Some(style.clone());
    }
}

/// What a generation with a look adds (Decision 4).
#[derive(Debug, Clone, Default)]
pub struct LookRun {
    pub id: String,
    /// part → pinned variant, installed: the run loads these.
    pub force: BTreeMap<String, String>,
    /// part → pinned variant that is not installed: the best one runs and the card says `notExact`.
    pub not_exact: BTreeMap<String, String>,
    /// The pin's family version is not the family's now: the card says `approximate: familyChanged`.
    pub family_changed: bool,
    /// The pin the run writes as it lands, in the same undoable step as its assets.
    pub pin: Option<PinWrite>,
}

/// A pin a run writes: `version`, `family_version` (else the finished card's) and the variants the run loaded — when
/// the project's pin is still `expect` as the run lands (none: the first use; a pin an Update left without variants).
#[derive(Debug, Clone)]
pub struct PinWrite {
    pub version: i64,
    pub family_version: Option<String>,
    pub expect: Option<ovs_project::LookPin>,
}

/// What a Make again adds to a generation ([`super::again`]).
#[derive(Debug, Clone)]
pub struct Again {
    pub from: CardFrom,
    /// part → variant those parts run with (exact: the card's, those installed).
    pub force: BTreeMap<String, String>,
    /// part → the card's variant that was not installed (exact, allowed to be not exact).
    pub not_exact: BTreeMap<String, String>,
    /// The card it runs, to say how close an exact run comes.
    pub source: RecipeCard,
}
/// One add-on a generate request asks for (Decision 13). Every field but `id` has a default; any other key is refused
/// (a misspelt `weight` for `strength` must not run at the default).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddonUse {
    pub id: String,
    /// LoRA 0 to 2 (1.0), ControlNet 0 to 2 (0.8), IP-Adapter 0 to 1 (0.6).
    #[serde(default)]
    pub strength: Option<f64>,
    /// An image asset of the project: the control map of a ControlNet, the reference of an IP-Adapter.
    #[serde(default)]
    pub image: Option<String>,
    /// A union ControlNet's control mode (one of its `modes`).
    #[serde(default)]
    pub mode: Option<String>,
    /// The part of the run a ControlNet acts on, 0 to 1.
    #[serde(default)]
    pub start: Option<f64>,
    #[serde(default)]
    pub end: Option<f64>,
}

const MAX_LORAS: usize = 5;

/// A refused add-on: 400 `AddonRefused`, with `whyCode` (one of `addonUnknown`, `addonBlocked`, `addonOtherBase`,
/// `addonKindNotTaken`, `addonNeedsImage`, `addonMode`, `addonStrength`, `addonTooMany`, `addonTwice`,
/// `addonNotFamily`, `addonAgentFamily`, `addonAdultOff`, `addonUnpaired`) for the studio and agents to say in the
/// user's language.
fn refused(code: &str, id: Option<&str>, why: impl Into<String>) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::BAD_REQUEST,
        "AddonRefused",
        why.into(),
    )
    .with_fields(json!({ "whyCode": code, "addon": id }))
}

fn range_ok(v: f64, lo: f64, hi: f64) -> bool {
    v.is_finite() && (lo..=hi).contains(&v)
}

/// A Hugging Face page of repository `repo`.
fn hf_page(repo: &str) -> String {
    format!("https://huggingface.co/{repo}")
}

/// What the engine gets for each add-on of the request (`entries`: `{id, name, kind, dir, weight?, encoder?, class?,
/// modes?, strength, image?, mode?, start, end, bytes}`), and what an asset keeps of them (`made`: Decision 15).
struct Resolved {
    entries: Vec<Value>,
    made: Vec<Value>,
    /// What the recipe card keeps of each: by id, revision and sha256, with how it was used.
    card: Vec<CardAddon>,
    /// The control maps used as pictures (stage 2d, Decision 7): `{asset, kind, detector, name?, licence,
    /// licenceName?, label}`, each map's own licence snapshot.
    guides: Vec<Value>,
}

/// Checks `uses` against the model and the project and resolves each: installed, not blocked, made for the model's
/// base, a kind its family takes, within the limits (five LoRAs, one ControlNet, one IP-Adapter), strengths in range,
/// pictures that are image assets of the project, a mode for a union ControlNet.
fn resolve_addons(
    m: &Models,
    svc: &ProjectService,
    recipe: &Recipe,
    uses: &[AddonUse],
    later: &[String],
) -> ApiResult<Resolved> {
    let mut out = Resolved {
        entries: vec![],
        made: vec![],
        card: vec![],
        guides: vec![],
    };
    if uses.is_empty() {
        return Ok(out);
    }
    let family = recipe.family.as_deref().and_then(|f| m.family(f));
    let Some(family) = family else {
        return Err(refused(
            "addonNotFamily",
            None,
            format!(
                "{} takes no add-ons: only models that run in OVS's own engine do.",
                recipe.name
            ),
        ));
    };
    if m.family_made_by_agent(&family) {
        return Err(refused(
            "addonAgentFamily",
            None,
            format!(
                "{} was made by your agent, and a model an agent made takes no add-ons: its own code does not apply them.",
                recipe.name
            ),
        ));
    }
    let support = m.addon_support(&family);
    let (dir, state) = svc.require()?;
    let show_adult = crate::settings::load_settings(&m.paths.home).show_adult_addons;
    let mut count = [0usize; 3];
    for (n, u) in uses.iter().enumerate() {
        let id = u.id.as_str();
        if uses[..n].iter().any(|x| x.id == u.id) {
            return Err(refused(
                "addonTwice",
                Some(id),
                format!("{id} is asked for twice: use each add-on once in a run."),
            ));
        }
        let a = m.addon(id).ok_or_else(|| {
            refused(
                "addonUnknown",
                Some(id),
                format!("the add-on {id} is not installed."),
            )
        })?;
        if a.adult && !show_adult {
            return Err(refused(
                "addonAdultOff",
                Some(id),
                "Adult add-ons are off in Settings.",
            ));
        }
        if let Some(why) = m.addon_is_blocked(&a) {
            return Err(refused(
                "addonBlocked",
                Some(id),
                format!("{} is blocked by the verified list ({why}).", a.name),
            ));
        }
        fits(&a, &support).map_err(|code| {
            let why = if code == "otherBase" {
                format!(
                    "{} was made for another model than {}.",
                    a.name, recipe.name
                )
            } else {
                format!("{} does not take this kind of add-on.", recipe.name)
            };
            refused(
                if code == "otherBase" {
                    "addonOtherBase"
                } else {
                    "addonKindNotTaken"
                },
                Some(id),
                why,
            )
        })?;
        let (slot, max, default, top) = match a.kind {
            AddonKind::Lora => (0, MAX_LORAS, 1.0, 2.0),
            AddonKind::Controlnet => (1, 1, 0.8, 2.0),
            AddonKind::Ipadapter => (2, 1, 0.6, 1.0),
        };
        count[slot] += 1;
        if count[slot] > max {
            return Err(refused(
                "addonTooMany",
                Some(id),
                match a.kind {
                    AddonKind::Lora => format!("a run takes up to {MAX_LORAS} LoRAs."),
                    AddonKind::Controlnet => "a run takes one ControlNet.".to_string(),
                    AddonKind::Ipadapter => "a run takes one IP-Adapter.".to_string(),
                },
            ));
        }
        let strength = u.strength.unwrap_or(default);
        if !range_ok(strength, 0.0, top) {
            return Err(refused(
                "addonStrength",
                Some(id),
                format!("the strength of {} is 0 to {top}.", a.name),
            ));
        }
        let (start, end) = (u.start.unwrap_or(0.0), u.end.unwrap_or(1.0));
        if (u.start.is_some() || u.end.is_some())
            && (a.kind != AddonKind::Controlnet
                || !(range_ok(start, 0.0, 1.0) && range_ok(end, 0.0, 1.0) && start < end))
        {
            return Err(refused(
                "addonStrength",
                Some(id),
                "start and end are for a ControlNet, with 0 <= start < end <= 1.",
            ));
        }
        let mut entry = json!({
            "id": a.id, "name": a.name, "kind": a.kind,
            "dir": super::addon_install::files_dir(m, &a.id).to_string_lossy(),
            "strength": strength, "start": start, "end": end,
            "bytes": a.files.iter().map(|f| f.bytes).sum::<u64>(),
        });
        for (key, v) in [
            ("weight", &a.weight),
            ("encoder", &a.encoder),
            ("class", &a.class),
        ] {
            if let Some(v) = v {
                entry[key] = json!(v);
            }
        }
        if a.kind == AddonKind::Controlnet
            && !super::addons::controlnet_pairs(
                family.pipeline.as_deref(),
                a.class.as_deref().unwrap_or(""),
            )
        {
            return Err(refused(
                "addonUnpaired",
                Some(id),
                format!(
                    "{} cannot run with {}: OVS has no ControlNet pipeline for a {} with it.",
                    a.name,
                    recipe.name,
                    a.class.as_deref().unwrap_or("ControlNet of unknown class")
                ),
            ));
        }
        if a.is_union() {
            let modes = a.modes.clone().unwrap_or_default();
            match u.mode.as_deref() {
                Some(mode) if modes.iter().any(|x| x == mode) => {
                    entry["modes"] = json!(modes);
                    entry["mode"] = json!(mode);
                }
                _ => {
                    return Err(refused(
                        "addonMode",
                        Some(id),
                        if modes.is_empty() {
                            format!(
                                "{} is a union ControlNet that names no modes, so OVS cannot use it.",
                                a.name
                            )
                        } else {
                            format!("{} needs a mode, one of: {}.", a.name, modes.join(", "))
                        },
                    ));
                }
            }
        }
        if a.kind != AddonKind::Lora && !(u.image.is_none() && later.contains(&u.id)) {
            let aid = u.image.as_deref().ok_or_else(|| {
                refused(
                    "addonNeedsImage",
                    Some(id),
                    format!("{} needs an image (an image asset of the project).", a.name),
                )
            })?;
            let asset = state
                .project
                .assets
                .get(aid)
                .filter(|x| x.kind == ovs_project::AssetKind::Image)
                .ok_or_else(|| {
                    refused(
                        "addonNeedsImage",
                        Some(id),
                        format!("{aid} is not an image asset of this project."),
                    )
                })?;
            entry["image"] = json!(crate::import::resolve(&dir, &asset.path).to_string_lossy());
            if let Some(c) = control_of(asset) {
                // The engine fits a map by its kind (a normal map is padded with the neutral colour).
                if a.kind == AddonKind::Controlnet {
                    entry["controlKind"] = c["kind"].clone();
                }
                out.guides.push(guide_of(aid, c));
            }
        }
        let label =
            serde_json::to_value(licence::label(Some(&a.licence), a.licence_name.as_deref()))
                .unwrap_or(Value::Null);
        let mut made = json!({
            "id": a.id, "name": a.name, "kind": a.kind, "strength": strength,
            "licence": a.licence, "label": label,
        });
        if let Some(p) = &a.page {
            made["page"] = json!(p);
        }
        if let Some(n) = &a.licence_name {
            made["licenceName"] = json!(n);
        }
        out.entries.push(entry);
        out.made.push(made);
        out.card.push(card_addon(&a, u, strength));
    }
    Ok(out)
}

/// A control map's `meta.control` (stage 2d, Decision 3): an asset with role `control` that says its kind.
fn control_of(asset: &ovs_project::Asset) -> Option<&Value> {
    if asset.role.as_deref() != Some("control") {
        return None;
    }
    asset.meta.get("control").filter(|c| c["kind"].is_string())
}

/// What a generated asset keeps of a control map it was guided by (Decision 7).
fn guide_of(asset: &str, c: &Value) -> Value {
    let mut g = json!({
        "asset": asset, "kind": c["kind"], "detector": c.get("detector").cloned().unwrap_or(Value::Null),
        "licence": c.get("licence").cloned().unwrap_or(Value::Null),
        "label": c.get("label").cloned().unwrap_or(Value::Null),
    });
    if let Some(n) = c.get("detectorName").filter(|v| v.is_string()) {
        g["name"] = n.clone();
    }
    if let Some(n) = c.get("licenceName").filter(|v| v.is_string()) {
        g["licenceName"] = n.clone();
    }
    g
}

/// A snapshot's label (`label`, else read from its licence).
fn label_in(v: &Value) -> licence::Label {
    v.get("label")
        .and_then(|l| serde_json::from_value(l.clone()).ok())
        .unwrap_or_else(|| {
            licence::label(
                v.get("licence").and_then(Value::as_str),
                v.get("licenceName").and_then(Value::as_str),
            )
        })
}

/// What made a generated asset (Decision 15), as a snapshot: removing an add-on later keeps its licence here. `status`
/// is the strictest label of the model, its add-ons and its guides (stage 2d, Decision 7).
fn made_of(r: &Recipe, addons: &[Value], guides: &[Value]) -> Map<String, Value> {
    let label = licence::recipe_label(r);
    let status = licence::strictest(
        std::iter::once(label)
            .chain(addons.iter().map(label_in))
            .chain(guides.iter().map(label_in)),
    );
    let mut made = json!({
        "model": r.id, "modelName": r.name, "licence": r.license,
        "label": serde_json::to_value(label).unwrap_or(Value::Null),
        "addons": addons,
        "guides": guides,
        "status": serde_json::to_value(status).unwrap_or(Value::Null),
    });
    if let Some(n) = &r.license_name {
        made["licenceName"] = json!(n);
    }
    if let Some(repo) = r.repo.as_ref().or_else(|| r.files.first().map(|f| &f.repo)) {
        made["page"] = json!(hf_page(repo));
    } else if let Some(page) = super::release::page_of(r) {
        made["page"] = json!(page);
    }
    let mut meta = Map::new();
    meta.insert("made".into(), made);
    meta
}

/// Checks the request: the model is installed, the inputs fit its form, an `asset` input names a project asset of a
/// kind it accepts (the engine gets that asset's file path instead of its id), and each of `addons` may be used with
/// the model (a refusal is 400 `AddonRefused` with its `whyCode`).
pub fn prepare(
    m: &Models,
    svc: &ProjectService,
    id: &str,
    inputs: &Map<String, Value>,
    addons: &[AddonUse],
    actor: Actor,
    run_id: Option<String>,
) -> ApiResult<Request> {
    prepare_with(m, svc, id, inputs, addons, actor, run_id, &[])
}

/// Every check [`prepare`] makes, the pictures of the add-ons `later` names left out (a look imports them only once
/// the rest is known to pass); nothing is changed.
pub fn check(
    m: &Models,
    svc: &ProjectService,
    id: &str,
    inputs: &Map<String, Value>,
    addons: &[AddonUse],
    later: &[String],
) -> ApiResult<()> {
    let actor = crate::service::default_actor();
    prepare_with(m, svc, id, inputs, addons, actor, None, later).map(|_| ())
}

#[allow(clippy::too_many_arguments)]
fn prepare_with(
    m: &Models,
    svc: &ProjectService,
    id: &str,
    inputs: &Map<String, Value>,
    addons: &[AddonUse],
    actor: Actor,
    run_id: Option<String>,
    later: &[String],
) -> ApiResult<Request> {
    let recipe = m
        .recipe(id)
        .ok_or_else(|| ApiError::not_found(format!("model {id} not found")))?;
    if crate::controls::is_detector(id) {
        return Err(ApiError::new(
            axum::http::StatusCode::BAD_REQUEST,
            "ControlDetector",
            format!(
                "{} makes control maps (guides for a ControlNet), not pictures or videos: make one with make_control_map \
                 (POST /api/controls/make), then generate with an image model and a ControlNet add-on whose image is the map.",
                recipe.name
            ),
        ));
    }
    if super::contract::does(&recipe, super::points::TRACK_POINTS) {
        return Err(ApiError::invalid(format!(
            "{} makes no media: it follows points for Follow object (track_object).",
            recipe.name
        )));
    }
    if super::contract::does(&recipe, super::between::BETWEEN) {
        return Err(ApiError::invalid(format!(
            "{} makes nothing by itself: it draws the frames in between for a slowed clip (set_speed with smooth).",
            recipe.name
        )));
    }
    if let Some(job) = super::pictures::job_of(&recipe) {
        return Err(ApiError::invalid(format!(
            "{} does a VFX tool's work ({job}) on a clip: use remove_object, make_mask with cutout, or upscale_clip.",
            recipe.name
        )));
    }
    if !m.installed(id) {
        return Err(ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "NotInstalled",
            format!(
                "{} is not installed yet. Install it first ({}).",
                recipe.name,
                super::download::now(m, &recipe).text
            ),
        ));
    }
    let mut checked = check_inputs(&recipe, inputs).map_err(ApiError::invalid)?;
    // The card keeps the inputs as given: an asset by its id, never its path.
    let card_inputs = checked.clone();
    let (dir, state) = svc.require()?;
    // Captions go on the timeline that is open now, whatever is open when they are ready.
    let speech = recipe.kind == "captions";
    let sequence = speech.then(|| svc.open_sequence()).transpose()?;
    for i in recipe.inputs.iter().filter(|i| i.kind == "asset") {
        let Some(aid) = checked
            .get(&i.id)
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            continue;
        };
        let a = state.project.assets.get(&aid).ok_or_else(|| {
            ApiError::invalid(format!("{id}: {} is not an asset of this project", aid))
        })?;
        let kind = serde_json::to_value(a.kind)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        if !i.accepts.is_empty() && !i.accepts.contains(&kind) {
            return Err(ApiError::invalid(format!(
                "{id}: {} takes {}, not {kind}",
                i.id,
                i.accepts.join(" or ")
            )));
        }
        let path = crate::import::resolve(&dir, &a.path);
        checked.insert(
            i.id.clone(),
            json!({ "asset": aid, "path": path.to_string_lossy() }),
        );
    }
    let resolved = resolve_addons(m, svc, &recipe, addons, later)?;
    let card = RecipeCard {
        v: super::recipe_card::CARD_VERSION,
        model: recipe.id.clone(),
        model_name: recipe.name.clone(),
        family: recipe.family.clone(),
        family_version: None,
        variants: Default::default(),
        quality: Default::default(),
        addons: resolved.card,
        seed: card_inputs.get("seed").and_then(Value::as_i64),
        inputs: card_inputs,
        size: None,
        engine: CardEngine::default(),
        gpu: None,
        at: 0,
        index: None,
        approximate: None,
        not_exact: None,
        from: None,
        look: None,
        style: None,
        pipeline: None,
        technique: None,
    };
    Ok(Request {
        project: dir,
        again: None,
        look: None,
        captions: super::captions::CaptionsAt {
            sequence,
            ..Default::default()
        },
        card,
        meta: made_of(&recipe, &resolved.made, &resolved.guides),
        addons: resolved.entries,
        recipe,
        inputs: checked,
        actor,
        run_id,
    })
}

/// What the engine gets on stdin for one run of `r`. An agent-made model runs offline (`offline`), told the
/// repositories it may use at their pinned commits (`modelFiles`): it gets only what the user allowed.
pub fn engine_job(
    r: &super::recipe::Recipe,
    inputs: &Map<String, Value>,
    out: &std::path::Path,
) -> Value {
    let mut job = json!({
        "recipe": r.dir.to_string_lossy(),
        "model": r.id,
        "inputs": inputs,
        "runner": r.runner,
        "repo": r.repo,
        "revision": r.revision,
        "remoteCode": r.remote_code,
        "out": out.to_string_lossy(),
    });
    if r.source.as_deref() == Some("agent") || super::builds::own_env(r) {
        let files: Map<String, Value> = r
            .files
            .iter()
            .map(|f| (f.repo.clone(), json!(f.revision)))
            .collect();
        job["offline"] = json!(true);
        job["modelFiles"] = Value::Object(files);
    }
    // `util.model_file` finds them beside the cache.
    if !r.releases.is_empty() {
        let files = r
            .releases
            .iter()
            .map(|f| (f.name().into(), json!(f.sha256)));
        job["releaseFiles"] = Value::Object(files.collect());
    }
    // This PC's build of a collection entry: its adapter file, and what it hands to it.
    if let Some(b) = &r.entry.build {
        job["adapter"] = json!(super::builds::adapter_file(r));
        job["settings"] = json!(b.settings);
    }
    job
}

/// The error `e` of a run of `r` that had no room on the card, with what to do about it when `r` comes in several sizes.
async fn what_helps(m: &Models, r: &super::recipe::Recipe, e: String) -> String {
    let u = crate::usage::gpu_usage_with(m.spawner.clone()).await;
    let free = u.map(|u| (u.vram_total_gb - u.vram_used_gb).max(0.0));
    match super::builds::smaller(r, free) {
        Some(help) => format!("{help} ({e})"),
        None => e,
    }
}

/// The job body, in the project it was asked in. The job's folder (`generated/<job>`) stays only with files the model
/// finished: after a cancel, a failed run or a failed encode nothing of it is left, and captions leave no folder.
pub async fn run(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    req: Request,
    ctx: JobCtx,
) -> Result<Value, JobError> {
    let dir = req.project.clone();
    still_there(&dir)?;
    let rel = format!("generated/{}", ctx.id());
    let out = dir.join(&rel);
    let mut work = ovs_media::TempDir::at(out.clone()).map_err(JobError::failed)?;
    ctx.log(format!("Starting {}…", req.recipe.name));
    let result = if req.recipe.family.is_some() {
        // A LoRA needs peft in the family's environment. A LoRA installed from Hugging Face brought it, but one added
        // from a file to a family installed before add-ons did not: the first run that uses one installs it (once,
        // recorded in the install marker).
        if req.addons.iter().any(|a| a["kind"] == "lora") {
            super::install::add_peft(&m, &ctx, &req.recipe).await?;
        }
        // A family runs in the engine the core keeps, its parts staying loaded between runs.
        let how = super::engine::RunWith {
            addons: &req.addons,
            force: req
                .again
                .as_ref()
                .map(|a| &a.force)
                .or(req.look.as_ref().map(|l| &l.force))
                .filter(|f| !f.is_empty()),
            ..Default::default()
        };
        m.engines
            .run_with(&m, &ctx, &req.recipe, &req.inputs, &out, how)
            .await?
    } else {
        let inputs = super::reads::with_read(&req.inputs).await?;
        let mut job = engine_job(&req.recipe, &inputs, &out);
        // Whisper alone is asked with a prompt; another model writes what it writes.
        let with_ums = req.captions.words_of.as_deref() == Some(super::said::WITH_UMS);
        if with_ums && req.recipe.runner.as_deref() == Some("asr") {
            let home = m.paths.home.clone();
            let read = move || crate::fillers::for_model(&crate::settings::load_settings(&home));
            job["inputs"]["ums"] = tokio::task::spawn_blocking(read)
                .await
                .map_err(|e| JobError::failed(e.to_string()))?;
        }
        let ran = gpu_step(
            &m,
            &ctx,
            &req.recipe,
            |runs| engine_spec_with(&m, &python_for(&m, &req.recipe), "generate", runs),
            Some(job.to_string()),
            (0.0, 0.95),
        )
        .await;
        match ran {
            Err(JobError::Failed(e)) if e.to_lowercase().contains("out of memory") => {
                return Err(JobError::Failed(what_helps(&m, &req.recipe, e).await));
            }
            ran => ran?,
        }
        .ok_or_else(|| JobError::failed("the model finished without a result"))?
    };
    if let Some(timing) = result.get("timing") {
        super::speed::record(
            &m.paths.models(),
            &req.recipe.id,
            timing,
            &req.inputs,
            variants_of(&result),
        );
    }
    let card = finish_card(&m, &req, &result).await;
    let req = Request { card, ..req };
    match result["kind"].as_str() {
        // Finished files: pictures, sound (music, voice), or a video an adapter encoded itself.
        Some("image" | "audio") => {
            work.keep();
            let files = names_in(&out, list(&result["files"]));
            import(&svc, &dir, &out, &rel, &files, &req).await
        }
        Some("video") if result["files"].is_array() => {
            work.keep();
            let files = names_in(&out, list(&result["files"]));
            import(&svc, &dir, &out, &rel, &files, &req).await
        }
        Some("video") => {
            let frames = result["frames"]
                .as_str()
                .ok_or_else(|| JobError::failed("no frames"))?;
            let fps = result["fps"].as_f64().unwrap_or(16.0);
            // Transparent frames (a background removed) keep their alpha: VP9 in WebM, which the preview plays.
            let alpha = result["alpha"].as_bool() == Some(true);
            let name = if alpha { "video.webm" } else { "video.mp4" };
            ctx.log("Encoding the video…".to_string());
            crate::vfx::unless_cancelled(&ctx, encode(&out, frames, fps, &out.join(name), alpha))
                .await?;
            work.keep();
            crate::vfx::clear_frames(&out, frames);
            import(&svc, &dir, &out, &rel, &[name.to_string()], &req).await
        }
        Some("captions") => {
            let (segments, run_id) = (&result["segments"], req.run_id.as_deref());
            // What the file says is kept for the search, whatever becomes of the captions.
            let (to, inputs, name) = (dir.clone(), req.inputs.clone(), req.recipe.name.clone());
            let lines = super::captions::for_search(segments);
            let ums = req.captions.words_of.as_deref() == Some(super::said::WITH_UMS);
            let keep = move || super::said::keep(&to, &inputs, lines, &name, ums);
            let _ = tokio::task::spawn_blocking(keep).await;
            if super::said::only_listens(req.captions.words_of.as_deref()) {
                return Ok(json!({
                    "captions": 0,
                    "lines": super::captions::lines_of(segments),
                    "note": "The file's words can be searched now; nothing went on the timeline. lines is what it says, in seconds from its start.",
                }));
            }
            let what = if req.captions.words_of.is_some() {
                "Word times"
            } else {
                "Captions"
            };
            let label = format!("{what} from {}", req.recipe.name);
            let heard = super::captions::Heard {
                inputs: &req.inputs,
                segments,
                label: &label,
                at: &req.captions,
            };
            let pins = pin_ops(&svc, &req);
            let placed = super::captions::place(&svc, &dir, heard, &req.actor, run_id, pins);
            let mut said = or_wait(placed, &dir, &out, &[], || {
                Landing::Edit(Box::new(Edit {
                    actor: req.actor.clone(),
                    run_id: req.run_id.clone(),
                    edit: What::Captions {
                        inputs: req.inputs.clone(),
                        segments: segments.clone(),
                        label: label.clone(),
                        at: req.captions.clone(),
                    },
                }))
            })
            .await?;
            if waits(&said) {
                work.keep();
                // What the file says is an answer by itself (an agent listens to a voice take this way).
                said["lines"] = super::captions::lines_of(segments);
            }
            Ok(said)
        }
        other => Err(JobError::failed(format!(
            "the model returned {other:?}, which OVS does not know"
        ))),
    }
}

/// The request's card completed with what the run reports (Decision 3): the variants the engine loaded, the seed,
/// its package versions; and the family version, the quality setting, the GPU's name and the time.
async fn finish_card(m: &Models, req: &Request, result: &Value) -> RecipeCard {
    let mut card = req.card.clone();
    card.family_version = model_version(m, &req.recipe);
    card.variants = variants_of(result);
    card.quality = m.settings().await.model_quality;
    card.seed = seed_of(result, &req.inputs);
    card.engine = CardEngine::from_result(result);
    let gpu = m.system().await.gpu;
    card.gpu =
        (gpu.vendor != "none" && !gpu.name.trim().is_empty()).then(|| gpu.name.trim().to_string());
    card.at = crate::jobs::now_ms();
    if let Some(a) = &req.again {
        card.from = Some(a.from.clone());
        card.not_exact = (!a.not_exact.is_empty()).then(|| a.not_exact.clone());
        // Only an exact run promises the same picture; how close it comes: the family's code, then an add-on's
        // version, then a seed it could not be given, then the engine's packages.
        if a.from.mode == AgainMode::Exact {
            let addon_changed = a.source.addons.iter().any(|was| {
                card.addons
                    .iter()
                    .find(|now| now.id == was.id)
                    .is_some_and(|now| {
                        (was.revision.is_some() && was.revision != now.revision)
                            || (was.sha256.is_some() && was.sha256 != now.sha256)
                    })
            });
            let no_seed =
                a.source.seed.is_none() && req.recipe.inputs.iter().any(|i| i.id == "seed");
            card.approximate = if a.source.family_version.is_some()
                && a.source.family_version != card.family_version
            {
                Some(Approximate::FamilyChanged)
            } else if addon_changed {
                Some(Approximate::AddonChanged)
            } else if no_seed {
                Some(Approximate::NoSeed)
            } else if card.engine.differs_from(&a.source.engine) {
                Some(Approximate::OlderEngine)
            } else {
                None
            };
        }
    }
    if let Some(l) = &req.look {
        if !l.not_exact.is_empty() {
            card.not_exact = Some(l.not_exact.clone());
        }
        if l.family_changed {
            card.approximate = Some(Approximate::FamilyChanged);
        }
    }
    card
}

/// The version a card keeps of `r`'s code: its family's [`super::recipe_card::family_version`], a runner model's
/// pinned revision.
pub fn model_version(m: &Models, r: &Recipe) -> Option<String> {
    match r.family.as_deref() {
        Some(fid) => m
            .family(fid)
            .map(|f| super::recipe_card::family_version(&f, &m.engine_src)),
        None => r.revision.clone(),
    }
}

/// The `setLookPin` a run of a look writes as it lands (see [`PinWrite`]), when the project's pin is still the one
/// the request saw: a run that lands after another pinned the look leaves that pin alone.
pub(super) fn pin_ops(svc: &ProjectService, req: &Request) -> Vec<Value> {
    let Some((l, w)) = req.look.as_ref().and_then(|l| Some((l, l.pin.as_ref()?))) else {
        return vec![];
    };
    let Ok((_, state)) = svc.require() else {
        return vec![];
    };
    if state.project.look_pins.get(&l.id) != w.expect.as_ref() {
        return vec![];
    }
    let mut pin = json!({ "version": w.version });
    if let Some(fv) = w
        .family_version
        .as_ref()
        .or(req.card.family_version.as_ref())
    {
        pin["familyVersion"] = json!(fv);
    }
    if !req.card.variants.is_empty() {
        pin["variants"] = json!(req.card.variants);
    }
    vec![json!({ "op": "setLookPin", "look": l.id, "pin": pin })]
}

/// File names as `import` takes them (relative to `out`): an adapter may return absolute paths inside `out`.
pub(crate) fn names_in(out: &Path, files: Vec<String>) -> Vec<String> {
    files
        .into_iter()
        .map(|f| match Path::new(&f).strip_prefix(out) {
            Ok(rel) if Path::new(&f).is_absolute() => rel.to_string_lossy().to_string(),
            _ => f,
        })
        .collect()
}

fn list(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str().map(str::to_string))
        .collect()
}

/// Imports files the engine wrote (names inside `out`) as project assets, as the asking actor.
async fn import(
    svc: &Arc<ProjectService>,
    project: &Path,
    out: &Path,
    rel: &str,
    files: &[String],
    req: &Request,
) -> Result<Value, JobError> {
    // A look's pin lands with the assets: one undo takes both (stage 3b, Review Focus 4).
    let landed = import_files(
        svc,
        Made {
            project,
            out,
            rel,
            files,
            actor: &req.actor,
            run_id: req.run_id.as_deref(),
            meta: &req.meta,
            card: &req.card,
        },
        || pin_ops(svc, req),
    )
    .await;
    if landed.is_err() {
        // Files that did not land stay (they took a model run to make); a folder with none goes.
        let _ = std::fs::remove_dir(out);
    }
    landed
}

/// What [`import_files`] imports: the files (names inside `out`, `rel` its path in `project`, the project the job
/// was asked in), who asked, and what each asset keeps (`meta`, and `card` as `meta.recipe`).
pub(crate) struct Made<'a> {
    pub project: &'a Path,
    pub out: &'a Path,
    pub rel: &'a str,
    pub files: &'a [String],
    pub actor: &'a Actor,
    pub run_id: Option<&'a str>,
    pub meta: &'a Map<String, Value>,
    pub card: &'a RecipeCard,
}

/// Imports files a model wrote as project assets in one undoable step, with the ops `extra` makes (a pin); no recipe
/// needed (a pipeline's results too). Its result: `{assets, files}`. Only into the project the job was asked
/// in: when another is open, the result waits in its folder ([`crate::landing`]) and the result is
/// `{waitingFor, waitingForName, files}`.
pub(crate) async fn import_files(
    svc: &Arc<ProjectService>,
    made: Made<'_>,
    extra: impl FnOnce() -> Vec<Value>,
) -> Result<Value, JobError> {
    let Made {
        project,
        out,
        rel,
        files,
        actor,
        run_id,
        meta,
        card,
    } = made;
    let mut paths = Vec::new();
    for f in files {
        let p = out.join(f);
        if !super::inside(out, &p) || !p.is_file() {
            return Err(JobError::failed(format!(
                "the model wrote {f}, which is not a file in its folder"
            )));
        }
        // On the disk before anything names it: the project, or landing.json.
        crate::import::on_disk(&p).await.map_err(JobError::failed)?;
        paths.push(format!("{rel}/{f}"));
    }
    let count = paths.len();
    let assets = crate::import::import_media_batch(
        svc,
        Some(project),
        &paths,
        actor,
        run_id,
        |i, a| {
            let mut meta = meta.clone();
            meta.insert("recipe".into(), card.for_asset(i, count, a.width, a.height));
            meta
        },
        extra,
    )
    .await
    .map(|assets| {
        json!({ "assets": assets.iter().map(|a| a.id.clone()).collect::<Vec<_>>(), "files": paths })
    });
    or_wait(assets, project, out, &paths, || {
        Landing::Media(Box::new(Media {
            files: files.to_vec(),
            rel: rel.to_string(),
            actor: actor.clone(),
            meta: meta.clone(),
            card: card.clone(),
        }))
    })
    .await
}

/// Numbered PNG frames → MP4 with OVS's ffmpeg: the H.264 encoder the renderer uses (the card's or
/// Windows' own), else MPEG-4, which every build has.
async fn encode(
    out: &Path,
    frames: &str,
    fps: f64,
    dest: &Path,
    alpha: bool,
) -> Result<(), JobError> {
    let h264 = ovs_media::detect_encoders()
        .await
        .map(|e| e.h264)
        .unwrap_or_default();
    let codec: Vec<&str> = if alpha {
        vec![
            "-c:v",
            "libvpx-vp9",
            "-b:v",
            "0",
            "-crf",
            "24",
            "-auto-alt-ref",
            "0",
        ]
    } else if h264.is_empty() {
        vec!["-c:v", "mpeg4", "-q:v", "2"]
    } else {
        vec!["-c:v", h264.as_str(), "-b:v", "12M"]
    };
    let mut args: Vec<std::ffi::OsString> = vec![
        "-framerate".into(),
        format!("{fps}").into(),
        "-i".into(),
        ovs_media::frame_pattern(out, frames),
    ];
    args.extend(codec.iter().map(Into::into));
    let format = if alpha { "yuva420p" } else { "yuv420p" };
    args.extend(
        ovs_media::rgb_to_709(codec[1], format)
            .into_iter()
            .map(Into::into),
    );
    if !alpha {
        args.extend(["-movflags", "+faststart"].map(Into::into));
    }
    crate::vfx::ffmpeg(&args, dest).await.map_err(|e| {
        JobError::failed(format!(
            "encoding failed: {}",
            e.message().unwrap_or_default()
        ))
    })
}
