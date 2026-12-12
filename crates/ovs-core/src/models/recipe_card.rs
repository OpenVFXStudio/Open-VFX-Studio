//! The recipe card (stage 3a, Decision 1): what a generated asset keeps in `meta.recipe` so it can be made again —
//! the model and its family version, the variant of each part the engine loaded, the add-ons by id with their revision
//! and sha256, every recipe input (assets by id), the seed, the size, the engine's package versions and the GPU.
//!
//! A card never holds a secret or a path: assets are named by id, add-ons by id + revision/sha256, and of what the
//! engine reports only version-like strings are kept.
use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::addons::{Addon, AddonKind};
use super::family::Family;
use super::generate::AddonUse;
use super::variants::Quality;

/// The card format this build writes.
pub const CARD_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeCard {
    pub v: u32,
    pub model: String,
    pub model_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// [`family_version`] of the family's code; a runner model's pinned `revision`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family_version: Option<String>,
    /// The variant of each part the engine says it loaded (none for a runner model, or an engine from before cards).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variants: BTreeMap<String, String>,
    /// The quality setting the run picked its variants with.
    pub quality: Quality,
    #[serde(default)]
    pub addons: Vec<CardAddon>,
    /// Every recipe input as the request gave it (defaults filled in), an `asset` input by the asset's id.
    #[serde(default)]
    pub inputs: Map<String, Value>,
    /// The seed the run used: what the engine reports, else the one asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
    /// The size of this asset, as read from the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    pub engine: CardEngine,
    /// The GPU's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<String>,
    /// When the run ended (ms since the epoch).
    pub at: i64,
    /// Which output of the run this asset is, when a run makes several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    /// A Make again (exact) that may not match its source (Decision 4): its family's code, an add-on, the seed or the
    /// engine's package versions differ from the source card's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approximate: Option<Approximate>,
    /// A Make again (exact) allowed to run without some of the source card's variants: part → the variant the card
    /// asked for, which was not installed (`variants` says what ran instead).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_exact: Option<BTreeMap<String, String>>,
    /// A Make again's source: the asset whose card it ran, and how.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<CardFrom>,
    /// The look the run used (stage 3b, Decision 8), at the version it ran; a Make again keeps its source's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<CardLook>,
    /// The look's style, joined around `inputs.prompt` for the engine (Decision 2); a Make again joins it the same way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<crate::looks::LookStyle>,
    /// A pipeline's run (stage 3c, Decision 3): its code and what it declared and used. `model` is then the first
    /// declared model, `modelName` the pipeline's name (else that model's), and `variants` stay empty: each step keeps
    /// its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<CardPipeline>,
    /// The technique the pipeline came from, at the version that ran (stage 3c, Decision 6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub technique: Option<CardTechnique>,
}

/// What a pipeline card keeps: the code itself (agent code is not sandboxed, so anyone can read what ran), its
/// SHA-256, the models and add-ons it declared, and a step per model it used (in first-use order).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardPipeline {
    pub code: String,
    /// Hex SHA-256 of `code` (UTF-8).
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The declared models, by id, as the request listed them.
    pub models: Vec<String>,
    /// The declared add-ons, by id and version.
    #[serde(default)]
    pub addons: Vec<PipelineAddon>,
    #[serde(default)]
    pub steps: Vec<PipelineStep>,
}

/// A declared add-on of a pipeline: its id, kind and version (how the code used it is in the code).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineAddon {
    pub id: String,
    pub kind: AddonKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Of its weight file (else its largest file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// One model a pipeline used: a family's [`family_version`] and the variant of each part the engine loaded; a
/// one-shot model's pinned revision (as `familyVersion`, as 3a cards keep a runner model's) and no variants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineStep {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family_version: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variants: BTreeMap<String, String>,
    /// A Make again (exact) allowed to run without some of the step's variants: part → the variant the source card
    /// asked for, which was not installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_exact: Option<BTreeMap<String, String>>,
}

/// The technique of a pipeline run, at the version that ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardTechnique {
    pub id: String,
    pub version: u32,
    /// `pinnedVersionGone`: the project's pin names a version no longer kept, so the newest ran; `versionGone`: a
    /// Make again whose technique version is no longer kept, so the card's own code ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The technique's add-ons left out because they are not installed (`withoutMissing`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub without: Option<Vec<String>>,
}

/// The look of a run: its id and the version that ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardLook {
    pub id: String,
    pub version: u32,
    /// `pinnedVersionGone`: the project's pin names a version that is no longer kept, so the newest ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The look's add-ons left out because they are not installed or do not fit (`withoutMissing`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub without: Option<Vec<String>>,
}

/// Why a Make again (exact) may differ from its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Approximate {
    /// The engine's packages (python, torch, diffusers, transformers, cuda) are not the ones the card names.
    OlderEngine,
    /// The family's code (its [`family_version`]) changed since.
    FamilyChanged,
    /// An add-on was reinstalled under its id at another revision or with other weights (sha256).
    AddonChanged,
    /// The card has no seed while the model takes one: the engine picked a new one.
    NoSeed,
}

/// How a Make again ran a card: `exact` (the same seed and variants), `more` (new seeds), `change` (other inputs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgainMode {
    Exact,
    More,
    Change,
}

/// Where a Make-again result came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardFrom {
    pub asset: String,
    pub mode: AgainMode,
}

/// One add-on of the run, by id and version, with how it was used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardAddon {
    pub id: String,
    pub kind: AddonKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Of its weight file (a ControlNet without one named: its largest file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub strength: f64,
    /// The picture asset it was given (a ControlNet's map, a guide; an IP-Adapter's reference), by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// The versions a run ran on: OVS's own, and the engine's packages it reported (absent ones left out).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CardEngine {
    pub ovs: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub python: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diffusers: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transformers: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cuda: Option<String>,
}

/// A short version-like word (`2.7.0+cu128`, `bf16`, `q4_k_m`): anything else an engine says is not kept, so no
/// path or secret can reach a card through it.
fn word(v: &Value) -> Option<String> {
    let s = v.as_str()?;
    let ok = !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-' | '_'))
        && !s.starts_with("hf_");
    ok.then(|| s.to_string())
}

impl CardEngine {
    /// OVS's version and what the engine's result says in `engine` (Decision 3).
    pub fn from_result(result: &Value) -> CardEngine {
        let e = &result["engine"];
        CardEngine {
            ovs: crate::VERSION.to_string(),
            python: word(&e["python"]),
            torch: word(&e["torch"]),
            diffusers: word(&e["diffusers"]),
            transformers: word(&e["transformers"]),
            cuda: word(&e["cuda"]),
        }
    }

    /// Whether a package `source` names is at another version here (or missing). What `source` does not name is
    /// not compared: a card from an engine that reported nothing says nothing.
    pub fn differs_from(&self, source: &CardEngine) -> bool {
        [
            (&source.python, &self.python),
            (&source.torch, &self.torch),
            (&source.diffusers, &self.diffusers),
            (&source.transformers, &self.transformers),
            (&source.cuda, &self.cuda),
        ]
        .iter()
        .any(|(was, now)| was.is_some() && was != now)
    }
}

/// The variants a result says the engine loaded (`variants: {part: variant}`).
pub fn variants_of(result: &Value) -> BTreeMap<String, String> {
    result["variants"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(part, v)| Some((word(&json!(part))?, word(v)?)))
        .collect()
}

/// The seed a run used: the engine's, else the one asked for.
pub fn seed_of(result: &Value, inputs: &Map<String, Value>) -> Option<i64> {
    result["seed"]
        .as_i64()
        .or_else(|| inputs.get("seed").and_then(Value::as_i64))
}

/// The sha256 of `a`'s weight file, else of its largest file.
pub fn addon_sha(a: &Addon) -> Option<String> {
    a.weight
        .as_deref()
        .and_then(|w| a.files.iter().find(|f| f.path == w))
        .or_else(|| a.files.iter().max_by_key(|f| f.bytes))
        .map(|f| f.sha256.clone())
}

/// What a card keeps of add-on `a` used as `u` with `strength` (its default when `u` gave none). A ControlNet keeps
/// the part of the run it acted on; only a union ControlNet keeps its mode (the run checked it; any other add-on
/// ignores one, so its text never reaches the card).
pub fn card_addon(a: &Addon, u: &AddonUse, strength: f64) -> CardAddon {
    let controlnet = a.kind == AddonKind::Controlnet;
    CardAddon {
        id: a.id.clone(),
        kind: a.kind,
        revision: a.revision.clone(),
        sha256: addon_sha(a),
        strength,
        image: u.image.clone(),
        mode: if a.is_union() { u.mode.clone() } else { None },
        start: controlnet.then(|| u.start.unwrap_or(0.0)),
        end: controlnet.then(|| u.end.unwrap_or(1.0)),
    }
}

/// The version of a family's code (Decision 2): the first 12 hex of SHA-256 over `family.json` and `family.py`, plus
/// the engine's generic module (`<engine_src>/ovs_engine/generic.py`) for a family that runs it (a generated family,
/// or one whose `family.py` takes it). A missing file counts as missing, so the version still changes when it comes.
pub fn family_version(family: &Family, engine_src: &Path) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    let mut add = |name: &str, bytes: Option<Vec<u8>>| {
        h.update(name.as_bytes());
        match bytes {
            Some(b) => {
                h.update((b.len() as u64).to_le_bytes());
                h.update(&b);
            }
            None => h.update(u64::MAX.to_le_bytes()),
        }
    };
    let py = std::fs::read(family.dir.join("family.py")).ok();
    let generic = family.generated
        || py.as_deref().is_some_and(|b| {
            let t = String::from_utf8_lossy(b);
            t.contains("ovs_engine import generic") || t.contains("ovs_engine.generic")
        });
    add(
        "family.json",
        std::fs::read(family.dir.join("family.json")).ok(),
    );
    add("family.py", py);
    if generic {
        add(
            "generic.py",
            std::fs::read(engine_src.join("ovs_engine").join("generic.py")).ok(),
        );
    }
    h.finalize()
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl RecipeCard {
    /// The card of one asset: this card with the asset's size and, when the run made `count` assets, its `index`.
    pub fn for_asset(
        &self,
        index: usize,
        count: usize,
        width: Option<f64>,
        height: Option<f64>,
    ) -> Value {
        let mut c = self.clone();
        c.index = (count > 1).then_some(index as u32);
        c.size = match (width, height) {
            (Some(w), Some(h)) if w >= 1.0 && h >= 1.0 => Some(Size {
                width: w as u32,
                height: h as u32,
            }),
            _ => None,
        };
        serde_json::to_value(c).unwrap_or(Value::Null)
    }
}
