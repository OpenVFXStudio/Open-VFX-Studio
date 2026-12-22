//! Make again / More like this / Change the prompt (stage 3a, Decision 4): an asset's recipe card (`meta.recipe`) run
//! through the normal generation ([`super::generate::prepare`] / `run` / `import`), so a result is an undoable import
//! with `meta.made` and its own card, whose `from` names the source.
//!
//! - `exact`: the card's model, inputs, seed, add-ons and guides, every part on the card's variant. A variant not
//!   installed is refused (409 `VariantMissing`) unless `allowNotExact`: then the best installed one runs and the card
//!   says `notExact`. Other family code, an add-on reinstalled at another version, a card without a seed or other
//!   package versions mark the result `approximate`.
//! - `more`: `count` (1 to 4) jobs, each with a new random seed; the variants are this PC's pick.
//! - `change`: the card's inputs overlaid by the given ones; a new seed unless one is given.
//!
//! Whatever is missing is refused by name before any job starts: `NoRecipe`, `ModelNotInstalled`, `AddonMissing`,
//! `GuideMissing`, `InputMissing` (409, each with a `whyCode`).
//!
//! A pipeline card (stage 3c, Decision 5) runs its code again as a pipeline ([`crate::pipelines::run`]) in the same
//! three modes, each step's variants forced for `exact` ([`plan_pipeline`]); a card whose `sha256` is not its code's is
//! 409 `CardInvalid`. A technique's card (stage 3c, Decision 6) runs the code of the technique version it names, from
//! the user's techniques; that version gone, the card's own code, with `technique.note: "versionGone"`.
use std::collections::BTreeMap;

use axum::http::StatusCode;
use ovs_project::Actor;
use serde_json::{Map, Value, json};

use super::Models;
use super::generate::{AddonUse, Again, Request};
use super::recipe::Recipe;
use super::recipe_card::{AgainMode, CARD_VERSION, CardFrom, RecipeCard};
use crate::errors::{ApiError, ApiResult};
use crate::service::ProjectService;

/// The most jobs one "More like this" starts.
pub const MAX_MORE: u32 = 4;

/// A Make-again request (`POST /api/recipes/again`).
#[derive(Debug, Clone)]
pub struct Ask {
    pub asset: String,
    pub mode: AgainMode,
    /// `more` only: how many (1 to [`MAX_MORE`], default 1).
    pub count: Option<u32>,
    /// `change` only: the inputs that replace the card's.
    pub inputs: Option<Map<String, Value>>,
    pub allow_not_exact: bool,
    pub actor: Actor,
    pub run_id: Option<String>,
}

/// The generations a Make again starts, checked; and the card's variants that were not installed (exact, allowed).
/// A pipeline card (stage 3c) makes pipeline runs instead, its variants not installed told per model.
pub struct Plan {
    pub requests: Vec<Request>,
    pub not_exact: BTreeMap<String, String>,
    pub pipelines: Vec<crate::pipelines::run::Request>,
    /// Model → part → the card's variant that was not installed (a pipeline card, exact, allowed).
    pub pipeline_not_exact: BTreeMap<String, BTreeMap<String, String>>,
    /// A technique's card: the technique and version the runs name (`note: "versionGone"` when that version is no
    /// longer kept and the card's own code runs).
    pub technique: Option<super::recipe_card::CardTechnique>,
}

/// 409 `code` with `whyCode` and `fields`, for the studio and agents to say in the user's language.
fn refused(code: &str, why_code: &str, message: impl Into<String>, fields: Value) -> ApiError {
    let mut f = fields;
    f["whyCode"] = json!(why_code);
    ApiError::new(StatusCode::CONFLICT, code, message).with_fields(f)
}

/// The card of asset `id`: 404 when the project has no such asset; 409 `NoRecipe` when it has no card it can read
/// (`whyCode`: `noCard`, `madeBeforeCards` for an asset generated before cards, `cardNewer`, `cardUnreadable`).
pub fn card_of(svc: &ProjectService, id: &str) -> ApiResult<RecipeCard> {
    let (_, state) = svc.require()?;
    let asset = state
        .project
        .assets
        .get(id)
        .ok_or_else(|| ApiError::not_found(format!("asset {id} not found")))?;
    let no = |why: &str, msg: String| refused("NoRecipe", why, msg, json!({ "asset": id }));
    let Some(card) = asset.meta.get("recipe").filter(|v| !v.is_null()) else {
        return Err(if asset.meta.get("made").is_some_and(Value::is_object) {
            no(
                "madeBeforeCards",
                format!(
                    "{id} was generated before OVS kept recipe cards, so it cannot be made again."
                ),
            )
        } else {
            no(
                "noCard",
                format!(
                    "{id} has no recipe card: only a picture or video OVS generated can be made again."
                ),
            )
        });
    };
    if card["v"]
        .as_u64()
        .is_some_and(|v| v > u64::from(CARD_VERSION))
    {
        return Err(no(
            "cardNewer",
            format!("{id}'s recipe card is from a newer OVS: update OVS to make it again."),
        ));
    }
    serde_json::from_value(card.clone()).map_err(|e| {
        no(
            "cardUnreadable",
            format!("{id}'s recipe card cannot be read ({e})."),
        )
    })
}

/// A random seed within the recipe's `seed` input (0 to 2^31 - 1 when it says no bounds), none of `taken`.
fn new_seed(r: &Recipe, taken: &[i64]) -> ApiResult<i64> {
    let i = r.inputs.iter().find(|i| i.id == "seed");
    let lo = i.and_then(|i| i.min).unwrap_or(0.0).max(0.0) as i64;
    let hi = i
        .and_then(|i| i.max)
        .unwrap_or(2_147_483_647.0)
        .min(2_147_483_647.0) as i64;
    let span = (hi - lo + 1).max(1) as u64;
    loop {
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).map_err(|e| ApiError::internal(e.to_string()))?;
        let s = lo + (u64::from_le_bytes(b) % span) as i64;
        if !taken.contains(&s) || span <= taken.len() as u64 {
            return Ok(s);
        }
    }
}

/// The inputs of `count` takes of one generation (`generate` with `takes`): the first keeps the seed it was given, every
/// other gets a new random one.
pub fn takes(
    m: &Models,
    id: &str,
    inputs: &Map<String, Value>,
    count: u32,
) -> ApiResult<Vec<Map<String, Value>>> {
    if !(1..=MAX_MORE).contains(&count) {
        return Err(ApiError::invalid(format!("takes: 1 to {MAX_MORE}")));
    }
    let recipe = m
        .recipe(id)
        .ok_or_else(|| ApiError::not_found(format!("model {id} not found")))?;
    if !recipe.inputs.iter().any(|i| i.id == "seed") {
        return Err(ApiError::invalid(format!(
            "takes: {} takes no seed, which is what tells takes apart: generate once for each",
            recipe.name
        )));
    }
    let given = inputs.get("seed").filter(|s| !s.is_null());
    let mut seeds: Vec<i64> = given.and_then(Value::as_i64).into_iter().collect();
    (0..count)
        .map(|n| {
            let mut one = inputs.clone();
            if n > 0 || given.is_none() {
                let s = new_seed(&recipe, &seeds)?;
                seeds.push(s);
                one.insert("seed".into(), json!(s));
            }
            Ok(one)
        })
        .collect()
}

/// Checks `ask` against the asset's card, the models and add-ons installed and the project, and prepares each
/// generation as `/api/generate` would (its checks apply too). No job is started.
pub fn plan(m: &Models, svc: &ProjectService, ask: &Ask) -> ApiResult<Plan> {
    let count = match (ask.mode, ask.count) {
        (AgainMode::More, None) => 1,
        (AgainMode::More, Some(n)) if (1..=MAX_MORE).contains(&n) => n,
        (AgainMode::More, Some(_)) => {
            return Err(ApiError::invalid(format!("count: 1 to {MAX_MORE}")));
        }
        (_, Some(_)) => return Err(ApiError::invalid("count is for mode more")),
        (_, None) => 1,
    };
    if ask.inputs.is_some() && ask.mode != AgainMode::Change {
        return Err(ApiError::invalid("inputs are for mode change"));
    }
    let card = card_of(svc, &ask.asset)?;
    if card.pipeline.is_some() {
        return plan_pipeline(m, svc, ask, &card, count);
    }
    let recipe = m
        .recipe(&card.model)
        .filter(|_| m.installed(&card.model))
        .ok_or_else(|| {
            refused(
                "ModelNotInstalled",
                "modelNotInstalled",
                format!(
                    "{} is not installed: install it to make this again.",
                    card.model_name
                ),
                json!({ "model": card.model, "modelName": card.model_name }),
            )
        })?;
    let (_, state) = svc.require()?;
    let has = |aid: &str| state.project.assets.contains_key(aid);
    let mut addons = Vec::new();
    for a in &card.addons {
        if m.addon(&a.id).is_none() {
            return Err(refused(
                "AddonMissing",
                "addonMissing",
                format!(
                    "the add-on {} is not installed: install it to make this again.",
                    a.id
                ),
                json!({ "addon": a.id }),
            ));
        }
        if let Some(img) = a.image.as_deref().filter(|i| !has(i)) {
            return Err(refused(
                "GuideMissing",
                "guideMissing",
                format!(
                    "the picture {img} that guided the add-on {} is no longer in the project.",
                    a.id
                ),
                json!({ "asset": img, "addon": a.id }),
            ));
        }
        addons.push(AddonUse {
            id: a.id.clone(),
            strength: Some(a.strength),
            image: a.image.clone(),
            mode: a.mode.clone(),
            start: a.start,
            end: a.end,
        });
    }
    let mut inputs = card.inputs.clone();
    if let Some(given) = &ask.inputs {
        for (k, v) in given {
            inputs.insert(k.clone(), v.clone());
        }
    }
    for i in recipe.inputs.iter().filter(|i| i.kind == "asset") {
        if let Some(aid) = inputs
            .get(&i.id)
            .and_then(Value::as_str)
            .filter(|a| !has(a))
        {
            return Err(refused(
                "InputMissing",
                "inputMissing",
                format!(
                    "{aid}, the {} of this recipe, is no longer in the project.",
                    i.label
                ),
                json!({ "input": i.id, "asset": aid }),
            ));
        }
    }
    // Exact: every part on the card's variant (a part the family no longer has is left to the pick; the family
    // version tells the change).
    let mut force = BTreeMap::new();
    let mut not_exact = BTreeMap::new();
    if ask.mode == AgainMode::Exact && !card.variants.is_empty() {
        let family = recipe.family.as_deref().and_then(|f| m.family(f));
        let installed = m.installed_variants(&card.model);
        for (part, v) in &card.variants {
            if family.as_ref().is_some_and(|f| !f.parts.contains_key(part)) {
                continue;
            }
            if installed.get(part).is_some_and(|ids| ids.contains(v)) {
                force.insert(part.clone(), v.clone());
            } else {
                not_exact.insert(part.clone(), v.clone());
            }
        }
        if let Some((part, variant)) = not_exact.iter().next()
            && !ask.allow_not_exact
        {
            let missing: Vec<Value> = not_exact
                .iter()
                .map(|(p, v)| json!({ "part": p, "variant": v }))
                .collect();
            return Err(refused(
                "VariantMissing",
                "variantMissing",
                format!(
                    "{} was made with the {part} variant {variant}, which is not installed: install it, or make it \
                     again with what is installed (not exact).",
                    card.model_name
                ),
                json!({
                    "part": part, "variant": variant, "missing": missing,
                    "model": card.model, "modelName": card.model_name,
                }),
            ));
        }
    }
    let seeded = recipe.inputs.iter().any(|i| i.id == "seed");
    let mut seeds: Vec<i64> = card.seed.into_iter().collect();
    let mut requests = Vec::new();
    for _ in 0..count {
        let mut inputs = inputs.clone();
        if seeded {
            match ask.mode {
                AgainMode::Exact => {
                    if let Some(s) = card.seed {
                        inputs.insert("seed".into(), json!(s));
                    }
                }
                AgainMode::Change
                    if ask
                        .inputs
                        .as_ref()
                        .is_some_and(|i| i.get("seed").is_some_and(|v| !v.is_null())) => {}
                AgainMode::More | AgainMode::Change => {
                    let s = new_seed(&recipe, &seeds)?;
                    seeds.push(s);
                    inputs.insert("seed".into(), json!(s));
                }
            }
        }
        let mut req = super::generate::prepare(
            m,
            svc,
            &card.model,
            &inputs,
            &addons,
            ask.actor.clone(),
            ask.run_id.clone(),
        )?;
        // A look result runs as its card says: the look's version it ran, its style joined the same way (stage 3b).
        if let Some(style) = &card.style {
            req.join_style(style);
        }
        req.card.look = card.look.clone();
        req.again = Some(Again {
            from: CardFrom {
                asset: ask.asset.clone(),
                mode: ask.mode,
            },
            force: force.clone(),
            not_exact: not_exact.clone(),
            source: card.clone(),
        });
        requests.push(req);
    }
    Ok(Plan {
        requests,
        not_exact,
        pipelines: vec![],
        pipeline_not_exact: BTreeMap::new(),
        technique: None,
    })
}

/// [`plan`] for a pipeline card (stage 3c, Decision 5): the card's code, models, add-ons and inputs run again as a
/// pipeline ([`crate::pipelines::run::prepare`], whose checks apply too). `exact`: the card's seed, and each step's
/// variants forced (a variant not installed: 409 `VariantMissing {model, part, variant, missing}` unless
/// `allowNotExact`); `more`: new seeds; `change`: the inputs overlaid, a new seed unless one is given. An input asset
/// no longer in the project is 409 `InputMissing`.
fn plan_pipeline(
    m: &Models,
    svc: &ProjectService,
    ask: &Ask,
    card: &RecipeCard,
    count: u32,
) -> ApiResult<Plan> {
    use crate::pipelines::run;
    let Some(p) = card.pipeline.as_ref() else {
        return Err(ApiError::internal("not a pipeline card"));
    };
    // The sha names the code: a card whose code is not the one it names (meta written by hand) is not run.
    if crate::pipelines::run::code_sha(&p.code) != p.sha256 {
        return Err(refused(
            "CardInvalid",
            "cardInvalid",
            format!(
                "{}'s recipe card names code it does not hold (its sha256 is not its code's): it cannot be made \
                 again.",
                ask.asset
            ),
            json!({ "asset": ask.asset }),
        ));
    }
    // A technique's card runs the code of the technique's version it names, read from the user's techniques (the
    // card's text is what it shows). That version gone (deleted), or other code here (a project from another PC whose
    // technique of that id is another one), the card's own code runs and the runs say so (`versionGone`).
    let mut code = p.code.clone();
    // The technique's version kept here, when it is the one that made the card: its form checks changed inputs.
    let mut form = None;
    let technique = match &card.technique {
        None => None,
        Some(t) => {
            let home = &m.paths.home;
            let record = crate::techniques::store::get_version(home, &t.id, t.version);
            let kept = record
                .as_ref()
                .and_then(|r| crate::techniques::store::code(home, r));
            let mut t = t.clone();
            t.note = None;
            match kept {
                Some(c) if run::code_sha(&c) == p.sha256 => {
                    code = c;
                    form = record;
                }
                _ => t.note = Some(crate::techniques::r#use::VERSION_GONE.to_string()),
            }
            Some(t)
        }
    };
    let mut inputs = card.inputs.clone();
    if let Some(given) = &ask.inputs {
        for (k, v) in given {
            inputs.insert(k.clone(), v.clone());
        }
    }
    {
        let (_, state) = svc.require()?;
        // Changed inputs of a technique's result go through its form, as a run of it does (a plain asset id becomes
        // `{"asset": id}`; unknown inputs, types and ranges refused).
        if let (Some(t), Some(_)) = (&form, &ask.inputs) {
            inputs = crate::techniques::r#use::check_inputs(t, &inputs, &state)?;
        }
        if let Some((input, aid)) = run::asset_refs(&inputs)
            .into_iter()
            .find(|(_, a)| !state.project.assets.contains_key(a))
        {
            return Err(refused(
                "InputMissing",
                "inputMissing",
                format!("{aid}, the {input} of this pipeline, is no longer in the project."),
                json!({ "input": input, "asset": aid }),
            ));
        }
    }
    let mut force: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut not_exact: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    if ask.mode == AgainMode::Exact {
        for s in p.steps.iter().filter(|s| !s.variants.is_empty()) {
            let Some(family) = m
                .recipe(&s.model)
                .and_then(|r| r.family)
                .and_then(|f| m.family(&f))
            else {
                continue;
            };
            let installed = m.installed_variants(&s.model);
            for (part, v) in &s.variants {
                if !family.parts.contains_key(part) {
                    continue;
                }
                let into = if installed.get(part).is_some_and(|ids| ids.contains(v)) {
                    &mut force
                } else {
                    &mut not_exact
                };
                into.entry(s.model.clone())
                    .or_default()
                    .insert(part.clone(), v.clone());
            }
        }
        if !ask.allow_not_exact
            && let Some((model, parts)) = not_exact.iter().next()
            && let Some((part, variant)) = parts.iter().next()
        {
            let missing: Vec<Value> = not_exact
                .iter()
                .flat_map(|(m, ps)| {
                    ps.iter()
                        .map(move |(p, v)| json!({ "model": m, "part": p, "variant": v }))
                })
                .collect();
            let name = m.recipe(model).map(|r| r.name).unwrap_or(model.clone());
            return Err(refused(
                "VariantMissing",
                "variantMissing",
                format!(
                    "{} was made with {name}'s {part} variant {variant}, which is not installed: install it, or make \
                     it again with what is installed (not exact).",
                    card.model_name
                ),
                json!({
                    "model": model, "modelName": name, "part": part, "variant": variant, "missing": missing,
                }),
            ));
        }
    }
    let given_seed = ask
        .inputs
        .as_ref()
        .is_some_and(|i| i.get("seed").is_some_and(|v| !v.is_null()));
    let mut seeds: Vec<i64> = card.seed.into_iter().collect();
    let mut pipelines = Vec::new();
    for _ in 0..count {
        let mut inputs = inputs.clone();
        match ask.mode {
            AgainMode::Exact => {
                if let Some(s) = card.seed {
                    inputs.insert("seed".into(), json!(s));
                }
            }
            AgainMode::Change if given_seed => {}
            AgainMode::More | AgainMode::Change => {
                let s = run::random_seed(&seeds)?;
                seeds.push(s);
                inputs.insert("seed".into(), json!(s));
            }
        }
        let mut req = run::prepare(
            m,
            svc,
            run::Ask {
                code: code.clone(),
                name: p.name.clone(),
                models: p.models.clone(),
                addons: p.addons.iter().map(|a| a.id.clone()).collect(),
                inputs,
                actor: ask.actor.clone(),
                run_id: ask.run_id.clone(),
            },
        )?;
        req.card.technique = technique.clone();
        req.force = force.clone();
        req.again = Some(run::Again {
            from: CardFrom {
                asset: ask.asset.clone(),
                mode: ask.mode,
            },
            not_exact: not_exact.clone(),
            source: card.clone(),
        });
        pipelines.push(req);
    }
    Ok(Plan {
        requests: vec![],
        not_exact: BTreeMap::new(),
        pipelines,
        pipeline_not_exact: not_exact,
        technique,
    })
}
