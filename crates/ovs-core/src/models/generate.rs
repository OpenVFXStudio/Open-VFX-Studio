//! One generation = one job in the GPU lane. A family recipe runs in the engine the core keeps ([`super::engine`]); any
//! other is one engine process (`python -m ovs_engine generate`, the recipe and
//! inputs on stdin). The engine writes files into `<project>/generated/<job>/` and ends with a result line:
//!
//! - `{"kind":"image","files":["image.png"]}`
//! - `{"kind":"video","frames":"frames/%05d.png","fps":16}` – OVS's own (LGPL) ffmpeg makes the MP4
//! - `{"kind":"captions","segments":[{"start":0.0,"end":1.2,"text":"…","words":[…]}]}`
//!
//! Images and videos become project media; captions become caption items lined up with the clip they came from.
use std::collections::BTreeMap;
use std::path::Path;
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
use crate::licence;
use crate::service::ProjectService;

/// What a generate request asks for, checked before the job starts.
#[derive(Debug, Clone)]
pub struct Request {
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
    if !m.installed(id) {
        return Err(ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "NotInstalled",
            format!(
                "{} is not installed yet. Install it first (about {:.0} GB).",
                recipe.name, recipe.disk_gb
            ),
        ));
    }
    let mut checked = check_inputs(&recipe, inputs).map_err(ApiError::invalid)?;
    // The card keeps the inputs as given: an asset by its id, never its path.
    let card_inputs = checked.clone();
    let (dir, state) = svc.require()?;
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
        again: None,
        look: None,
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
    if r.source.as_deref() == Some("agent") {
        let files: Map<String, Value> = r
            .files
            .iter()
            .map(|f| (f.repo.clone(), json!(f.revision)))
            .collect();
        job["offline"] = json!(true);
        job["modelFiles"] = Value::Object(files);
    }
    job
}

/// The job body. The job's folder (`generated/<job>`) stays only with files the model finished: after a cancel, a
/// failed run or a failed encode nothing of it is left, and captions leave no folder.
pub async fn run(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    req: Request,
    ctx: JobCtx,
) -> Result<Value, JobError> {
    let (dir, _) = svc.require().map_err(|e| JobError::failed(e.message))?;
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
        let job = engine_job(&req.recipe, &req.inputs, &out);
        gpu_step(
            &m,
            &ctx,
            engine_spec_with(&m, &python_for(&m, &req.recipe), "generate"),
            Some(job.to_string()),
            (0.0, 0.95),
        )
        .await?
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
            // Captions line up with clips of the project they were asked for: never another one.
            if !svc
                .dir()
                .is_some_and(|d| crate::recording::same_folder(&d, &dir))
            {
                return Err(JobError::failed(
                    "another project was opened before the captions were ready, so they were not placed",
                ));
            }
            place_captions(&svc, &req, &result["segments"])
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
fn pin_ops(svc: &ProjectService, req: &Request) -> Vec<Value> {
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
/// began in), who asked, and what each asset keeps (`meta`, and `card` as `meta.recipe`).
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
/// needed (a pipeline's results too). Its result: `{assets, files}`. Only into the project the job began in: when
/// another is open, the result waits in its folder (`landing.json`, see [`land_waiting`]) and the result is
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
    .await;
    match assets {
        Ok(assets) => Ok(
            json!({ "assets": assets.iter().map(|a| a.id.clone()).collect::<Vec<_>>(), "files": paths }),
        ),
        Err(e) if e.code == "ProjectChanged" => {
            let waiting = Landing {
                files: files.to_vec(),
                rel: rel.to_string(),
                actor: actor.clone(),
                meta: meta.clone(),
                card: card.clone(),
            };
            let body = serde_json::to_vec_pretty(&waiting).map_err(JobError::failed)?;
            std::fs::write(out.join(LANDING), body).map_err(JobError::failed)?;
            Ok(json!({
                "waitingFor": project.to_string_lossy(),
                "waitingForName": crate::recording::project_name(project),
                "files": paths,
            }))
        }
        Err(e) => Err(JobError::failed(e.message)),
    }
}

/// The file a result that could not land (another project was open) waits in, inside its job's folder.
const LANDING: &str = "landing.json";

/// A result waiting for its project: what [`import_files`] would have imported. The run it was made in is not kept
/// (it is over by the time the project opens again), nor a look's pin (the project's pins may have moved since).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Landing {
    files: Vec<String>,
    rel: String,
    actor: Actor,
    meta: Map<String, Value>,
    card: RecipeCard,
}

/// Lands the results waiting in `project` (just opened): each `generated/<job>/landing.json` is imported as its job
/// would have, one undoable step each, and removed. A folder is taken first (the file renamed), so a second open
/// at the same time lands nothing twice; one that fails keeps its file for the next open.
pub async fn land_waiting(svc: &Arc<ProjectService>, project: &Path) {
    let Ok(dirs) = std::fs::read_dir(project.join("generated")) else {
        return;
    };
    for d in dirs.flatten() {
        let out = d.path();
        let taking = out.join("landing.taking");
        if std::fs::rename(out.join(LANDING), &taking).is_err() {
            continue;
        }
        let back = || {
            let _ = std::fs::rename(&taking, out.join(LANDING));
        };
        let Some(w) = std::fs::read(&taking)
            .ok()
            .and_then(|b| serde_json::from_slice::<Landing>(&b).ok())
        else {
            eprintln!("warning: cannot read {}", taking.display());
            back();
            continue;
        };
        let landed = import_files(
            svc,
            Made {
                project,
                out: &out,
                rel: &w.rel,
                files: &w.files,
                actor: &w.actor,
                run_id: None,
                meta: &w.meta,
                card: &w.card,
            },
            Vec::new,
        )
        .await;
        match landed {
            // Landed; or another project opened meanwhile and import_files wrote landing.json again.
            Ok(_) => {
                let _ = std::fs::remove_file(&taking);
            }
            Err(e) => {
                eprintln!(
                    "warning: {} did not land: {}",
                    out.display(),
                    e.message().unwrap_or("cancelled")
                );
                back();
            }
        }
    }
}

/// Numbered PNG frames → MP4 with OVS's ffmpeg: the H.264 encoder the renderer uses (NVENC, QSV, AMF or
/// OpenH264), else MPEG-4, which every build has.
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
            "-pix_fmt",
            "yuva420p",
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
    if !alpha {
        args.extend(["-pix_fmt", "yuv420p", "-movflags", "+faststart"].map(Into::into));
    }
    crate::vfx::ffmpeg(&args, dest).await.map_err(|e| {
        JobError::failed(format!(
            "encoding failed: {}",
            e.message().unwrap_or_default()
        ))
    })
}

/// The caption items to add for a model's segments (seconds, `offset_sec` later on the timeline): start, duration
/// (frames) and text, in order, none over another. A model may give them out of order, starting together or without
/// a length (whisper hears long audio in windows): every line is kept, and a line another cuts short stays long enough
/// to read, the next one starting that much later. Only what was said before the timeline begins has no place on it.
fn caption_lines(segments: &Value, offset_sec: f64, fps: f64) -> Vec<(i64, i64, String)> {
    let frames = |sec: f64| (sec * fps).round() as i64;
    // Start and end, in frames.
    let mut said: Vec<(i64, i64, &str)> = Vec::new();
    for s in segments.as_array().into_iter().flatten() {
        let text = s["text"].as_str().unwrap_or("").trim();
        let (Some(a), Some(b)) = (s["start"].as_f64(), s["end"].as_f64()) else {
            continue;
        };
        let (start, end) = (frames(a + offset_sec), frames(b.max(a) + offset_sec));
        if text.is_empty() || end < 0 || (end == 0 && start < 0) {
            continue;
        }
        said.push((start.max(0), end, text));
    }
    said.sort_by_key(|(start, end, _)| (*start, *end));
    let mut placed: Vec<(i64, i64, &str)> = Vec::new();
    // How long the last placed line has to stay.
    let mut stay = 0;
    for (mut start, end, text) in said {
        if let Some(last) = placed.last_mut()
            && start < last.1
        {
            start = start.max(last.0 + stay);
            last.1 = start;
        }
        // Twenty letters a second, at least half a second; but most of a shorter line's own time is enough.
        let read = frames((text.chars().count() as f64 / 20.0).clamp(0.5, 2.0));
        stay = match end - start {
            own if own > 0 => read.min(own * 3 / 4),
            _ => read,
        }
        .max(1);
        placed.push((start, end.max(start + stay), text));
    }
    placed
        .into_iter()
        .map(|(start, end, text)| (start, end - start, text.to_string()))
        .collect()
}

/// Caption items for the segments, on the first caption track that is free there (not a locked or a hidden one), lined
/// up with the first clip of the source asset on the main sequence.
///
/// A person who asks gets captions whatever is there: from 0 when the asset is not on the sequence, on a new track when
/// none is free. An agent asks mostly to hear what a file says (every voice take it makes), so then nothing goes on the
/// timeline and the lines are the answer; otherwise each take adds a caption track at 0 (projects had 91 of them).
fn place_captions(
    svc: &Arc<ProjectService>,
    req: &Request,
    segments: &Value,
) -> Result<Value, JobError> {
    let (_, state) = svc.require().map_err(|e| JobError::failed(e.message))?;
    let fps = state.project.fps;
    let seq_id = state.project.main_sequence.clone();
    let seq = svc
        .sequence(&seq_id, None, None)
        .map_err(|e| JobError::failed(e.message))?;
    let source = req
        .inputs
        .values()
        .find_map(|v| v.get("asset").and_then(Value::as_str).map(str::to_string));
    let tracks = seq["tracks"].as_array().cloned().unwrap_or_default();
    let placed_sec = source
        .as_deref()
        .and_then(|aid| {
            tracks
                .iter()
                .flat_map(|t| t["items"].as_array().cloned().unwrap_or_default())
                .find(|i| i["asset"] == aid)
        })
        .map(|i| (i["start"].as_f64().unwrap_or(0.0) - i["in"].as_f64().unwrap_or(0.0)) / fps);
    let offset_sec = placed_sec.unwrap_or(0.0);
    let only_lines = |why: &str| {
        let ms = |s: f64| (s * 1000.0).round() / 1000.0;
        let lines: Vec<Value> = segments
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| {
                let (start, end) = (s["start"].as_f64()?, s["end"].as_f64()?);
                let text = s["text"]
                    .as_str()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())?;
                Some(json!({ "startSec": ms(start), "endSec": ms(end), "text": text }))
            })
            .collect();
        let note = format!(
            "Nothing went on the timeline: {why} lines is what the file says, in seconds from its start."
        );
        Ok(json!({ "captions": 0, "lines": lines, "note": note }))
    };
    let by_agent = req.actor.kind == ovs_project::ActorKind::Agent;
    if by_agent && placed_sec.is_none() {
        return only_lines(
            "the file is not on the main sequence. To caption it, put its clip there first and generate again.",
        );
    }
    let wanted = caption_lines(segments, offset_sec, fps);
    // The first caption track in use where every line fits between what is already there, else a new one.
    let free = |t: &Value| {
        let items = t["items"].as_array().cloned().unwrap_or_default();
        wanted.iter().all(|(s, d, _)| {
            items.iter().all(|i| {
                let is = i["start"].as_i64().unwrap_or(0);
                let ie = is
                    + i["duration"].as_i64().unwrap_or_else(|| {
                        i["out"].as_i64().unwrap_or(0) - i["in"].as_i64().unwrap_or(0)
                    });
                s + d <= is || *s >= ie
            })
        })
    };
    let usable = |t: &&Value| t["kind"] == "caption" && t["locked"] != true && t["muted"] != true;
    let found = tracks.iter().filter(usable).find(|t| free(t));
    if by_agent && found.is_none() && tracks.iter().any(|t| usable(&t)) {
        return only_lines(
            "there are captions at that time already. Change those, or delete them and generate again.",
        );
    }
    let mut ops = Vec::new();
    let track = match found.and_then(|t| t["id"].as_str()) {
        Some(t) => t.to_string(),
        None => {
            let id = ovs_project::new_id("t");
            let n = tracks.iter().filter(|t| t["kind"] == "caption").count();
            let name = if n == 0 {
                "Captions".to_string()
            } else {
                format!("Captions {}", n + 1)
            };
            ops.push(json!({ "op": "addTrack", "sequence": seq_id, "kind": "caption", "name": name, "id": id }));
            id
        }
    };
    for (start, duration, text) in &wanted {
        ops.push(json!({ "op": "addItem", "sequence": seq_id, "track": track,
            "item": { "type": "caption", "start": start, "duration": duration, "text": text, "style": "default" } }));
    }
    let n = ops.iter().filter(|o| o["op"] == "addItem").count();
    if n == 0 {
        return Ok(json!({ "captions": 0 }));
    }
    ops.extend(pin_ops(svc, req));
    let run = svc.open_run(req.run_id.as_deref());
    svc.apply(
        &ops,
        &req.actor,
        run.as_deref(),
        Some(&format!("Captions from {}", req.recipe.name)),
        None,
    )
    .map_err(|e| JobError::failed(e.message))?;
    Ok(json!({ "captions": n, "track": track }))
}

#[cfg(test)]
mod tests {
    use super::caption_lines;
    use serde_json::{Value, json};

    /// The lines of `(start, end, text)` segments at 30 fps, checked: in order, each at least a frame, none over
    /// another.
    fn lines(offset: f64, segments: &[(f64, f64, &str)]) -> Vec<(i64, i64, String)> {
        let v: Vec<Value> = segments
            .iter()
            .map(|(a, b, t)| json!({"start": a, "end": b, "text": t}))
            .collect();
        let got = caption_lines(&json!(v), offset, 30.0);
        assert!(got.iter().all(|(s, d, _)| *s >= 0 && *d >= 1), "{got:?}");
        assert!(got.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0), "{got:?}");
        got
    }

    fn texts(l: &[(i64, i64, String)]) -> Vec<&str> {
        l.iter().map(|(_, _, t)| t.as_str()).collect()
    }

    #[test]
    fn lines_that_touch_after_rounding_end_where_the_next_starts() {
        let l = lines(0.0, &[(0.0, 1.0, "One"), (0.97, 2.0, "Two")]);
        assert_eq!(l, [(0, 29, "One".to_string()), (29, 31, "Two".to_string())]);
    }

    /// Whisper hears long audio in 30 s windows: a window's lines may come back out of order.
    #[test]
    fn lines_out_of_order_are_put_in_order() {
        let l = lines(
            0.0,
            &[
                (25.0, 29.0, "Late"),
                (20.0, 24.0, "Early"),
                (30.0, 31.0, "Last"),
            ],
        );
        assert_eq!(texts(&l), ["Early", "Late", "Last"]);
        assert_eq!((l[1].0, l[1].1), (750, 120));
    }

    #[test]
    fn lines_that_start_together_are_shown_one_after_the_other_long_enough_to_read() {
        let l = lines(
            0.0,
            &[
                (10.0, 13.0, "First of them"),
                (10.0, 14.0, "Second"),
                (10.1, 14.0, "Third"),
            ],
        );
        assert_eq!(texts(&l), ["First of them", "Second", "Third"]);
        assert!(
            l.iter().all(|(_, d, _)| *d >= 15),
            "half a second each: {l:?}"
        );
        assert_eq!(l[0].0, 300);
        assert_eq!(l[2].0 + l[2].1, 420, "the last ends when it was said");
    }

    #[test]
    fn a_line_with_no_length_is_kept() {
        let l = lines(0.0, &[(1.0, 1.0, "Hi"), (3.0, 4.0, "There")]);
        assert_eq!(texts(&l), ["Hi", "There"]);
        assert!(l[0].1 >= 15, "{l:?}");
    }

    /// A clip that starts at 0 with its first 10 s cut off: what was said there has no place on the timeline.
    #[test]
    fn lines_before_the_timeline_are_left_out_not_piled_up_at_its_start() {
        let l = lines(
            -10.0,
            &[
                (1.0, 2.0, "Cut"),
                (3.0, 4.0, "Cut too"),
                (9.0, 11.0, "Half"),
                (12.0, 13.0, "Whole"),
            ],
        );
        assert_eq!(
            l,
            [(0, 30, "Half".to_string()), (60, 30, "Whole".to_string())]
        );
    }
}
