//! One pipeline run (stage 3c, Decision 3): checked by [`prepare`], then one job in the GPU lane ([`start`], kind
//! `pipeline`) that sends the engine's `pipeline` op ([`crate::models::engine::Engines::pipeline`]).
//!
//! - **Declared models** must be installed (409 `ModelNotInstalled`). A family runs in the engine with the pick a
//!   run gets; any other is a one-shot model (a detector, a runner model), which the engine asks the core for: the
//!   core runs it inline in the same job, in its own process, offline ([`one_shot`]); no new lane slot is taken. One
//!   whose recipe says `keepLoaded` keeps its process for the run's next calls ([`super::kept`]).
//! - **Declared add-ons** must be installed (409 `AddonMissing`) and fit a declared family model (400
//!   `AddonDoesNotFit`); the engine gets each one's record and the kit adds how the code uses it.
//! - **Inputs**: `{"asset": id}` anywhere becomes that asset's absolute path; an id that is not an asset of this
//!   project (another project's, a path, a file name) is 400 `UnknownAsset`. `inputs.seed` is always set (a random
//!   u32 when missing).
//! - **Results**: every file the code saved becomes an asset, in one undoable step, each with `meta.made` (the
//!   strictest licence label of everything declared) and `meta.recipe` (a card with `pipeline`: the code, its sha256,
//!   the declared models and add-ons, the steps the engine reported).
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::http::StatusCode;
use ovs_project::Actor;
use serde_json::{Map, Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobCtx, JobError, JobSpec};
use crate::licence;
use crate::models::Models;
use crate::models::addons::{Addon, AddonKind, controlnet_pairs, fits};
use crate::models::checked::before_run;
use crate::models::engine::{AnswerAsk, PipelineRun};
use crate::models::generate::{Made, engine_job, import_files, model_version, names_in};
use crate::models::install::{Runs, add_peft, engine_spec_with, python_for, run_step};
use crate::models::recipe::Recipe;
use crate::models::recipe_card::{
    AgainMode, Approximate, CARD_VERSION, CardEngine, CardFrom, CardPipeline, PipelineAddon,
    PipelineStep, RecipeCard, addon_sha, variants_of,
};
use crate::pipelines::kept::Keeper;
use crate::service::ProjectService;

/// The longest code a pipeline may have, in bytes (UTF-8).
pub const MAX_CODE: usize = 64 * 1024;
/// The most models or add-ons a pipeline may declare.
pub const MAX_DECLARED: usize = 16;
/// The longest name.
pub const MAX_NAME: usize = 120;

/// A pipeline request (`POST /api/pipelines/run`, or a Make again / technique built from one).
#[derive(Debug, Clone)]
pub struct Ask {
    pub code: String,
    pub name: Option<String>,
    /// Model ids, at least one.
    pub models: Vec<String>,
    /// Add-on ids.
    pub addons: Vec<String>,
    pub inputs: Map<String, Value>,
    pub actor: Actor,
    pub run_id: Option<String>,
}

/// A checked pipeline run, ready for its job.
#[derive(Debug, Clone)]
pub struct Request {
    /// The project it was asked in: its results go there, whatever is open when it runs ([`crate::landing`]).
    pub project: PathBuf,
    pub code: String,
    pub name: Option<String>,
    /// The declared models, installed, in the order declared.
    pub models: Vec<Recipe>,
    /// The declared add-ons as the engine gets them: id → record.
    pub addons: Map<String, Value>,
    /// The inputs as the engine gets them (assets as paths, the seed set).
    pub inputs: Map<String, Value>,
    /// What each asset keeps: `made`.
    pub meta: Map<String, Value>,
    /// The card as far as the request says; the run adds what the engine reports.
    pub card: RecipeCard,
    /// Model → part → variant those parts run with (Make again, exact; a technique's pin). Each must be installed.
    pub force: BTreeMap<String, BTreeMap<String, String>>,
    /// Model → part → the pinned variant that was not installed (a technique's run): its step says `notExact`.
    pub not_exact: BTreeMap<String, BTreeMap<String, String>>,
    /// A Make again's extras.
    pub again: Option<Again>,
    /// A technique's pin the run writes as it lands, in the same undoable step as its assets.
    pub pin: Option<TechniquePinWrite>,
    pub actor: Actor,
    pub run_id: Option<String>,
}

/// What a Make again of a pipeline card adds.
#[derive(Debug, Clone)]
pub struct Again {
    pub from: CardFrom,
    /// Model → part → the card's variant that was not installed (exact, allowed to be not exact).
    pub not_exact: BTreeMap<String, BTreeMap<String, String>>,
    /// The card it runs, to say how close an exact run comes.
    pub source: RecipeCard,
}

/// A technique's pin a run writes (`setTechniquePin`): `version`, and per model the family version and variants the
/// run used — when the project's pin is still `expect` as the run lands (none: the first use).
#[derive(Debug, Clone)]
pub struct TechniquePinWrite {
    pub id: String,
    pub version: i64,
    pub expect: Option<ovs_project::TechniquePin>,
}

/// Hex SHA-256 of `code`.
pub fn code_sha(code: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(code.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A random seed (a u32), none of `taken`.
pub fn random_seed(taken: &[i64]) -> ApiResult<i64> {
    loop {
        let mut b = [0u8; 4];
        getrandom::fill(&mut b).map_err(|e| ApiError::internal(e.to_string()))?;
        let s = i64::from(u32::from_le_bytes(b));
        if !taken.contains(&s) {
            return Ok(s);
        }
    }
}

fn model_missing(m: &Models, id: &str, r: Option<&Recipe>) -> ApiError {
    match r {
        Some(r) => ApiError::new(
            StatusCode::CONFLICT,
            "ModelNotInstalled",
            format!(
                "The pipeline declares {}, which is not installed. Install it first (install_model {}, download: {}).",
                r.name,
                r.id,
                crate::models::download::now(m, r).text
            ),
        )
        .with_fields(json!({"model": r.id, "modelName": r.name, "whyCode": "modelNotInstalled"})),
        None => ApiError::new(
            StatusCode::CONFLICT,
            "ModelNotInstalled",
            format!(
                "The pipeline declares the model {id}, which OVS does not know: find one with find_models or \
                 list_models."
            ),
        )
        .with_fields(json!({"model": id, "whyCode": "modelUnavailable"})),
    }
}

fn addon_refused(code: &str, why: &str, id: &str, message: String) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, code, message)
        .with_fields(json!({"addon": id, "whyCode": why}))
}

/// Whether add-on `a` fits family model `r`: made for its base, a kind its family takes (a ControlNet: with a pipeline
/// OVS has for it), and the family not one an agent made (its code does not apply add-ons).
fn fits_model(m: &Models, a: &Addon, r: &Recipe) -> bool {
    let Some(f) = r.family.as_deref().and_then(|f| m.family(f)) else {
        return false;
    };
    if m.family_made_by_agent(&f) || fits(a, &m.addon_support(&f)).is_err() {
        return false;
    }
    a.kind != AddonKind::Controlnet
        || controlnet_pairs(f.pipeline.as_deref(), a.class.as_deref().unwrap_or(""))
}

/// What the engine gets for add-on `a`: its record, without anything about a run (the kit adds strength and pictures).
fn addon_record(m: &Models, a: &Addon) -> Value {
    let mut v = json!({
        "id": a.id, "name": a.name, "kind": a.kind,
        "dir": crate::models::addon_install::files_dir(m, &a.id).to_string_lossy(),
        "bytes": a.files.iter().map(|f| f.bytes).sum::<u64>(),
    });
    for (key, x) in [
        ("weight", &a.weight),
        ("encoder", &a.encoder),
        ("class", &a.class),
    ] {
        if let Some(x) = x {
            v[key] = json!(x);
        }
    }
    if let Some(modes) = &a.modes {
        v["modes"] = json!(modes);
    }
    v
}

/// `v` with every `{"asset": id}` (an object with that one key) replaced by the asset's absolute path; an id that is
/// not an asset of this project is 400 `UnknownAsset`.
fn with_paths(v: &Value, assets: &dyn Fn(&str) -> Option<PathBuf>) -> ApiResult<Value> {
    Ok(match v {
        Value::Object(o) if o.len() == 1 && o.contains_key("asset") => {
            let id = &o["asset"];
            let path = id.as_str().and_then(assets).ok_or_else(|| {
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "UnknownAsset",
                    format!("{id} is not an asset of this project: name an asset by its id, as list_assets gives it."),
                )
                .with_fields(json!({"asset": id}))
            })?;
            json!(path.to_string_lossy())
        }
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| Ok((k.clone(), with_paths(x, assets)?)))
                .collect::<ApiResult<_>>()?,
        ),
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|x| with_paths(x, assets))
                .collect::<ApiResult<_>>()?,
        ),
        other => other.clone(),
    })
}

/// The asset ids `inputs` name (`{"asset": id}` anywhere), each with the top-level input it is under.
pub fn asset_refs(inputs: &Map<String, Value>) -> Vec<(String, String)> {
    fn walk(v: &Value, input: &str, out: &mut Vec<(String, String)>) {
        match v {
            Value::Object(o) if o.len() == 1 && o.contains_key("asset") => {
                let id = match &o["asset"] {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                out.push((input.to_string(), id));
            }
            Value::Object(o) => o.values().for_each(|x| walk(x, input, out)),
            Value::Array(a) => a.iter().for_each(|x| walk(x, input, out)),
            _ => {}
        }
    }
    let mut out = vec![];
    for (k, v) in inputs {
        walk(v, k, &mut out);
    }
    out
}

/// One item of `meta.made`: a model's or add-on's licence snapshot.
fn made_item(
    id: &str,
    name: &str,
    licence_id: &str,
    licence_name: Option<&str>,
    label: licence::Label,
    page: Option<String>,
) -> Value {
    let mut v = json!({"id": id, "name": name, "licence": licence_id, "label": label});
    if let Some(n) = licence_name {
        v["licenceName"] = json!(n);
    }
    if let Some(p) = page {
        v["page"] = json!(p);
    }
    v
}

/// `meta.made` of a pipeline's results: each declared model and add-on with its own licence, and the strictest label
/// of them all (`status`, `label`, with the `licence` of the first item that holds it). The render's licence notes
/// read the items (`models`, `addons`), never the top as one.
fn made_of(card: &RecipeCard, models: &[Recipe], addons: &[Addon]) -> Map<String, Value> {
    let mut items: Vec<(licence::Label, Value)> = models
        .iter()
        .map(|r| {
            let label = licence::recipe_label(r);
            let page = r
                .repo
                .as_ref()
                .or_else(|| r.files.first().map(|f| &f.repo))
                .map(|repo| format!("https://huggingface.co/{repo}"))
                .or_else(|| crate::models::release::page_of(r));
            (
                label,
                made_item(
                    &r.id,
                    &r.name,
                    &r.license,
                    r.license_name.as_deref(),
                    label,
                    page,
                ),
            )
        })
        .collect();
    let model_count = items.len();
    for a in addons {
        let label = licence::label(Some(&a.licence), a.licence_name.as_deref());
        let mut v = made_item(
            &a.id,
            &a.name,
            &a.licence,
            a.licence_name.as_deref(),
            label,
            a.page.clone(),
        );
        v["kind"] = json!(a.kind);
        items.push((label, v));
    }
    let status = licence::strictest(items.iter().map(|(l, _)| *l));
    let strictest = items
        .iter()
        .find(|(l, _)| l.use_ == status.use_)
        .map(|(_, v)| v);
    let mut made = json!({
        "pipeline": true,
        "model": card.model,
        "modelName": card.model_name,
        "licence": strictest.and_then(|v| v.get("licence")).cloned().unwrap_or(Value::Null),
        "label": status,
        "models": items[..model_count].iter().map(|(_, v)| v.clone()).collect::<Vec<_>>(),
        "addons": items[model_count..].iter().map(|(_, v)| v.clone()).collect::<Vec<_>>(),
        "guides": [],
        "status": status,
    });
    if let Some(n) = strictest.and_then(|v| v.get("licenceName")) {
        made["licenceName"] = n.clone();
    }
    let mut meta = Map::new();
    meta.insert("made".into(), made);
    meta
}

/// Checks a pipeline request against the models, add-ons and project, and prepares its run. Nothing is started.
pub fn prepare(m: &Models, svc: &ProjectService, ask: Ask) -> ApiResult<Request> {
    if ask.code.len() > MAX_CODE {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "PipelineTooLong",
            format!(
                "the pipeline's code is {} bytes; it may be at most {MAX_CODE} (64 KiB).",
                ask.code.len()
            ),
        )
        .with_fields(json!({"max": MAX_CODE})));
    }
    if ask.code.trim().is_empty() {
        return Err(ApiError::invalid(
            "code: the pipeline's Python code, with a function pipeline(kit, inputs)",
        ));
    }
    let name = match ask.name.as_deref().map(str::trim) {
        Some(n) if n.chars().count() > MAX_NAME => {
            return Err(ApiError::invalid(format!(
                "name: at most {MAX_NAME} characters"
            )));
        }
        Some("") | None => None,
        Some(n) => Some(n.to_string()),
    };
    if ask.models.is_empty() {
        return Err(ApiError::invalid(
            "models: declare every model the pipeline runs (at least one)",
        ));
    }
    for (what, list) in [("models", &ask.models), ("addons", &ask.addons)] {
        if list.len() > MAX_DECLARED {
            return Err(ApiError::invalid(format!("{what}: at most {MAX_DECLARED}")));
        }
        if let Some((_, id)) = list
            .iter()
            .enumerate()
            .find(|(i, id)| list[..*i].contains(id))
        {
            return Err(ApiError::invalid(format!("{what}: {id} is declared twice")));
        }
    }
    let mut models = Vec::new();
    for id in &ask.models {
        let r = m.recipe(id);
        match r {
            Some(r) if m.installed(id) => models.push(r),
            r => return Err(model_missing(m, id, r.as_ref())),
        }
    }
    let show_adult = crate::settings::load_settings(&m.paths.home).show_adult_addons;
    let mut addons = Vec::new();
    let mut records = Map::new();
    for id in &ask.addons {
        let a = m.addon(id).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "AddonMissing",
                format!("the add-on {id} is not installed: install it first (install_addon)."),
            )
            .with_fields(json!({"addon": id, "whyCode": "addonMissing"}))
        })?;
        if a.adult && !show_adult {
            return Err(addon_refused(
                "AddonRefused",
                "addonAdultOff",
                id,
                "Adult add-ons are off in Settings.".into(),
            ));
        }
        if let Some(why) = m.addon_is_blocked(&a) {
            return Err(addon_refused(
                "AddonRefused",
                "addonBlocked",
                id,
                format!("{} is blocked by the verified list ({why}).", a.name),
            ));
        }
        if !models.iter().any(|r| fits_model(m, &a, r)) {
            return Err(addon_refused(
                "AddonDoesNotFit",
                "addonDoesNotFit",
                id,
                format!(
                    "{} fits none of the declared models ({}): an add-on must be made for one of them, of a kind its \
                     family takes (one-shot models take none).",
                    a.name,
                    ask.models.join(", ")
                ),
            ));
        }
        records.insert(a.id.clone(), addon_record(m, &a));
        addons.push(a);
    }
    let mut card_inputs = ask.inputs.clone();
    let seed = match card_inputs.get("seed") {
        None | Some(Value::Null) => random_seed(&[])?,
        Some(v) => v
            .as_u64()
            .filter(|s| *s <= u64::from(u32::MAX))
            .map(|s| s as i64)
            .ok_or_else(|| ApiError::invalid("seed: a whole number, 0 to 4294967295"))?,
    };
    card_inputs.insert("seed".into(), json!(seed));
    let (dir, state) = svc.require()?;
    let assets = |id: &str| {
        state
            .project
            .assets
            .get(id)
            .map(|a| crate::import::resolve(&dir, &a.path))
    };
    let inputs = match with_paths(&Value::Object(card_inputs.clone()), &assets)? {
        Value::Object(o) => o,
        _ => Map::new(),
    };
    let card = RecipeCard {
        v: CARD_VERSION,
        model: models[0].id.clone(),
        model_name: name.clone().unwrap_or_else(|| models[0].name.clone()),
        family: None,
        family_version: None,
        variants: Default::default(),
        quality: Default::default(),
        addons: vec![],
        inputs: card_inputs,
        seed: Some(seed),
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
        pipeline: Some(CardPipeline {
            sha256: code_sha(&ask.code),
            code: ask.code.clone(),
            name: name.clone(),
            models: ask.models.clone(),
            addons: addons
                .iter()
                .map(|a| PipelineAddon {
                    id: a.id.clone(),
                    kind: a.kind,
                    revision: a.revision.clone(),
                    sha256: addon_sha(a),
                })
                .collect(),
            steps: vec![],
        }),
        technique: None,
    };
    Ok(Request {
        project: dir,
        meta: made_of(&card, &models, &addons),
        code: ask.code,
        name,
        models,
        addons: records,
        inputs,
        card,
        force: BTreeMap::new(),
        not_exact: BTreeMap::new(),
        again: None,
        pin: None,
        actor: ask.actor,
        run_id: ask.run_id,
    })
}

/// Queues the run in the GPU lane (kind `pipeline`).
pub fn start(m: Arc<Models>, svc: Arc<ProjectService>, req: Request) -> Job {
    let subject = req.name.clone().unwrap_or_else(|| {
        req.models
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    });
    let label = match &req.card.technique {
        Some(_) => format!("Technique: {subject}"),
        None => format!("Pipeline: {subject}"),
    };
    let work = match (svc.require(), &req.card.pipeline) {
        (Ok((_, s)), Some(p)) => Some(crate::models::work::of_pipeline(
            &p.sha256,
            &p.models,
            &p.addons.iter().map(|a| a.id.clone()).collect::<Vec<_>>(),
            &req.card.inputs,
            &s.project,
        )),
        _ => None,
    };
    let svc2 = svc.clone();
    let spec = JobSpec::new("pipeline", label, true, move |ctx| run(m, svc2, req, ctx))
        .about(subject)
        .bar_of_a_step();
    svc.jobs().add(match work {
        Some(w) => spec.work(w),
        None => spec,
    })
}

/// The job body, in the project it was asked in: the engine runs the code (one-shot models run here when it asks), then the files it saved are
/// imported in one undoable step.
pub async fn run(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    req: Request,
    ctx: JobCtx,
) -> Result<Value, JobError> {
    let dir = req.project.clone();
    crate::landing::still_there(&dir)?;
    let rel = format!("generated/{}", ctx.id());
    let out = dir.join(&rel);
    // Cancelled: nothing of it stays. The files a failed run had finished do (hours of work, perhaps).
    let mut work = ovs_media::TempDir::at(out.clone()).map_err(JobError::failed)?;
    let r = run_in(m, svc, req, &ctx, &dir, &out, &rel).await;
    if !matches!(r, Err(JobError::Cancelled)) && std::fs::remove_dir(&out).is_err() {
        work.keep();
    }
    r
}

/// [`run`] in the job's folder `out` (`rel` in the project `dir`).
async fn run_in(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    req: Request,
    ctx: &JobCtx,
    dir: &Path,
    out: &Path,
    rel: &str,
) -> Result<Value, JobError> {
    ctx.log(format!("Starting the pipeline {}…", req.card.model_name));
    // A LoRA needs peft in the family's environment (see generate.rs).
    if req.addons.values().any(|a| a["kind"] == "lora") {
        for r in req.models.iter().filter(|r| r.family.is_some()) {
            add_peft(&m, ctx, r).await?;
        }
    }
    let answer = asker(
        m.clone(),
        ctx.clone(),
        req.models.clone(),
        out.to_path_buf(),
    );
    let result = m
        .engines
        .pipeline(
            &m,
            ctx,
            PipelineRun {
                code: &req.code,
                name: req.name.as_deref(),
                models: &req.models,
                force: &req.force,
                addons: &req.addons,
                inputs: &req.inputs,
                out,
            },
            answer,
        )
        .await?;
    let mut files = Vec::new();
    for o in result["outputs"].as_array().into_iter().flatten() {
        match (o["kind"].as_str(), o["file"].as_str()) {
            (Some("image" | "video" | "audio"), Some(f)) => files.push(f.to_string()),
            (kind, _) => {
                return Err(JobError::failed(format!(
                    "the pipeline returned an output of kind {kind:?}, which OVS does not import"
                )));
            }
        }
    }
    if files.is_empty() {
        return Err(JobError::failed(
            "the pipeline saved nothing: save what it makes with kit.save_image, kit.save_video or kit.save_audio",
        ));
    }
    // The same file named twice (by its path and by its name, or a list the code returned twice) is one asset.
    let mut seen: Vec<PathBuf> = Vec::new();
    let files: Vec<String> = names_in(out, files)
        .into_iter()
        .filter(|f| {
            let p = out.join(f);
            let key = p.canonicalize().unwrap_or(p);
            let new = !seen.contains(&key);
            seen.push(key);
            new
        })
        .collect();
    let card = finish_card(&m, &req, &result).await;
    import_files(
        &svc,
        Made {
            project: dir,
            out,
            rel,
            files: &files,
            actor: &req.actor,
            run_id: req.run_id.as_deref(),
            meta: &req.meta,
            card: &card,
        },
        || pin_ops(&m, &svc, &req, &card),
    )
    .await
}

/// The callback: each ask runs a one-shot model in this job, or ends the one kept loaded.
fn asker(m: Arc<Models>, ctx: JobCtx, declared: Vec<Recipe>, out: PathBuf) -> AnswerAsk {
    let declared = Arc::new(declared);
    let keeper = Arc::new(tokio::sync::Mutex::new(Keeper::default()));
    Box::new(move |ask| {
        let (m, ctx, declared, out) = (m.clone(), ctx.clone(), declared.clone(), out.clone());
        let keeper = keeper.clone();
        Box::pin(async move {
            let mut keeper = keeper.lock().await;
            if ask.get("release") == Some(&Value::Bool(true)) {
                keeper.end(&ctx).await;
                return Ok(json!({}));
            }
            one_shot(&m, &ctx, &declared, &out, &mut keeper, ask).await
        })
    })
}

/// Runs the one-shot model an ask names (`{model, inputs, out}`), as a detector runs for a control map: its own
/// process, offline (only its pinned files), writing into the ask's folder. The engine already parked its parts, and
/// this job already holds the GPU lane: no room is made and no job is added. Refused (the words reach the code): a
/// model the pipeline did not declare, a family model (the engine runs those itself), one no longer installed, a
/// folder outside the run's.
async fn one_shot(
    m: &Models,
    ctx: &JobCtx,
    declared: &[Recipe],
    out: &Path,
    keeper: &mut Keeper,
    ask: Map<String, Value>,
) -> Result<Value, JobError> {
    let model = ask.get("model").and_then(Value::as_str).unwrap_or_default();
    let Some(r) = declared.iter().find(|r| r.id == model) else {
        return Err(JobError::failed(format!(
            "the pipeline did not declare the model '{model}' (it declares: {})",
            declared
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )));
    };
    if r.family.is_some() {
        return Err(JobError::failed(format!(
            "{} is not a one-shot model: the engine runs it with kit.run itself",
            r.name
        )));
    }
    if !m.installed(&r.id) {
        return Err(JobError::failed(format!(
            "{} is not installed any more",
            r.name
        )));
    }
    // A folder inside the run's and not the run's own, however written (`out/x/..`): compared once resolved.
    let dest = ask
        .get("out")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|d| {
            d.is_absolute()
                && d.is_dir()
                && crate::models::inside(out, d)
                && d.canonicalize().ok() != out.canonicalize().ok()
        })
        .ok_or_else(|| JobError::failed("the ask's folder is not inside the pipeline's folder"))?;
    let inputs = ask
        .get("inputs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    ctx.log(format!("Running {} for the pipeline…", r.name));
    let inputs = crate::models::reads::with_read(&inputs).await?;
    let mut job = engine_job(r, &inputs, &dest);
    job["offline"] = json!(true);
    job["modelFiles"] = Value::Object(
        r.files
            .iter()
            .map(|f| (f.repo.clone(), json!(f.revision)))
            .collect(),
    );
    let python = python_for(m, r);
    let runs = Runs::Model(before_run(m, r, None).await?);
    if r.kept_loaded() {
        let spec = engine_spec_with(m, &python, "keep", runs).env("HF_HUB_OFFLINE", "1");
        return keeper.run(m, ctx, r, spec, &job, &dest).await;
    }
    // This model needs the GPU: another one kept loaded goes first.
    keeper.end(ctx).await;
    let spec = engine_spec_with(m, &python, "generate", runs).env("HF_HUB_OFFLINE", "1");
    // The bar stays where the pipeline is: the engine reports the run's progress, the model only its own.
    let at = ctx.progress_now();
    run_step(m, ctx, spec, Some(job.to_string()), (at, at))
        .await?
        .ok_or_else(|| JobError::failed(format!("{} finished without a result", r.name)))
}

/// The request's card completed with what the run reports: a step per declared model the engine says it used (its
/// version, the variants it loaded), the engine's package versions, the quality setting, the GPU and the time; a
/// Make again's source and how close an exact one comes.
async fn finish_card(m: &Models, req: &Request, result: &Value) -> RecipeCard {
    let mut card = req.card.clone();
    let mut steps: Vec<PipelineStep> = Vec::new();
    for s in result["steps"].as_array().into_iter().flatten() {
        let Some(r) = s["model"]
            .as_str()
            .and_then(|id| req.models.iter().find(|r| r.id == id))
        else {
            continue;
        };
        if steps.iter().any(|x| x.model == r.id) {
            continue;
        }
        steps.push(PipelineStep {
            model: r.id.clone(),
            family_version: model_version(m, r),
            variants: if r.family.is_some() {
                variants_of(s)
            } else {
                BTreeMap::new()
            },
            not_exact: req
                .again
                .as_ref()
                .map_or(&req.not_exact, |a| &a.not_exact)
                .get(&r.id)
                .filter(|n| !n.is_empty())
                .cloned(),
        });
    }
    card.quality = m.settings().await.model_quality;
    card.engine = CardEngine::from_result(result);
    let gpu = m.system().await.gpu;
    card.gpu =
        (gpu.vendor != "none" && !gpu.name.trim().is_empty()).then(|| gpu.name.trim().to_string());
    card.at = crate::jobs::now_ms();
    if let Some(a) = &req.again {
        card.from = Some(a.from.clone());
        if a.from.mode == AgainMode::Exact {
            card.approximate = approximate(m, req, &card, &a.source);
        }
    }
    if let Some(p) = card.pipeline.as_mut() {
        p.steps = steps;
    }
    card
}

/// How an exact Make again of `source` may differ (the same order as 3a): a model's code (a family's version, a
/// one-shot model's revision), then an add-on's version, then the engine's packages.
fn approximate(
    m: &Models,
    req: &Request,
    now: &RecipeCard,
    source: &RecipeCard,
) -> Option<Approximate> {
    let was = source.pipeline.as_ref()?;
    let family_changed = was.steps.iter().any(|s| {
        s.family_version.is_some()
            && req
                .models
                .iter()
                .find(|r| r.id == s.model)
                .is_some_and(|r| model_version(m, r) != s.family_version)
    });
    let addon_changed = now.pipeline.as_ref().is_some_and(|p| {
        was.addons.iter().any(|a| {
            p.addons.iter().find(|x| x.id == a.id).is_some_and(|x| {
                (a.revision.is_some() && a.revision != x.revision)
                    || (a.sha256.is_some() && a.sha256 != x.sha256)
            })
        })
    });
    if family_changed {
        Some(Approximate::FamilyChanged)
    } else if addon_changed {
        Some(Approximate::AddonChanged)
    } else if now.engine.differs_from(&source.engine) {
        Some(Approximate::OlderEngine)
    } else {
        None
    }
}

/// The `setTechniquePin` a technique's run writes as it lands (see [`TechniquePinWrite`]), when the project's pin is
/// still the one the request saw.
fn pin_ops(m: &Models, svc: &ProjectService, req: &Request, card: &RecipeCard) -> Vec<Value> {
    let Some(w) = &req.pin else {
        return vec![];
    };
    let Ok((_, state)) = svc.require() else {
        return vec![];
    };
    if state.project.technique_pins.get(&w.id) != w.expect.as_ref() {
        return vec![];
    }
    let mut models: Map<String, Value> = card
        .pipeline
        .iter()
        .flat_map(|p| &p.steps)
        .map(|s| {
            let mut pin = json!({});
            if let Some(fv) = &s.family_version {
                pin["familyVersion"] = json!(fv);
            }
            if !s.variants.is_empty() {
                pin["variants"] = json!(s.variants);
            }
            (s.model.clone(), pin)
        })
        .collect();
    // A declared model the code did not run this time (a branch it skipped) is pinned at its version now, with no
    // variants, so a change of its code is still seen and a later run of it is compared with this one.
    for r in &req.models {
        if !models.contains_key(&r.id) {
            let mut pin = json!({});
            if let Some(fv) = model_version(m, r) {
                pin["familyVersion"] = json!(fv);
            }
            models.insert(r.id.clone(), pin);
        }
    }
    vec![
        json!({"op": "setTechniquePin", "technique": w.id, "pin": {"version": w.version, "models": models}}),
    ]
}
