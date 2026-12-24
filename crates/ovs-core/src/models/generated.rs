//! Generated families (Open-VFX-Studio-dev specs/2026-12-09-model-engine-design.md, "Bringing a Hugging Face model in";
//! stage 2b plan, Decisions 2–4): a standard diffusers repository becomes a family with no code written by hand. Its
//! parts come from `model_index.json`, the denoiser's smaller versions from the GGUF repositories made from it, and
//! its `family.py` is a shim over the engine's generic diffusers module (`ovs_engine.generic`). The three files are
//! kept in the OVS home ([`write`]): `models/families/<id>/` and `models/recipes/<id>/`.
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

use serde_json::{Value, json};

use super::family::{Family, Package, Part, Precision, Role, Variant};
use super::hub::{self, HfRepo};
use super::recipe::{Input, ModelFiles, PythonNeeds, Recipe};

/// What a generated family makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Task {
    Image,
    Video,
}

impl Task {
    /// `image` or `video`: the recipe's kind and output, the engine's task.
    pub fn as_str(self) -> &'static str {
        match self {
            Task::Image => "image",
            Task::Video => "video",
        }
    }
    /// The Hugging Face pipeline tag a repository of this task carries.
    pub fn tag(self) -> &'static str {
        match self {
            Task::Image => "text-to-image",
            Task::Video => "text-to-video",
        }
    }
}

/// How a repository connects (Decision 3): OVS makes its family itself, the agent has to wire it, or nothing can run
/// it here; with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standard {
    Yes { task: Task },
    Agent(Why),
    CantRun(Why),
}

/// Why a repository needs the agent or cannot run here: in English words (`text`, for agents and logs) and as a
/// `code` with its `params`, which the studio says in the user's language. Reads as its text.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Why {
    pub code: &'static str,
    pub params: BTreeMap<&'static str, String>,
    pub text: String,
}

impl Why {
    pub fn new(code: &'static str, text: impl Into<String>) -> Self {
        Why {
            code,
            params: BTreeMap::new(),
            text: text.into(),
        }
    }

    pub fn with(mut self, key: &'static str, value: impl Into<String>) -> Self {
        self.params.insert(key, value.into());
        self
    }
}

impl std::ops::Deref for Why {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl From<Why> for String {
    fn from(w: Why) -> String {
        w.text
    }
}

/// The diffusers pipelines OVS's generic module runs, and what each makes.
pub const PIPELINES: &[(&str, Task)] = &[
    ("FluxPipeline", Task::Image),
    ("StableDiffusionXLPipeline", Task::Image),
    ("StableDiffusion3Pipeline", Task::Image),
    ("QwenImagePipeline", Task::Image),
    ("ZImagePipeline", Task::Image),
    ("SanaPipeline", Task::Image),
    ("PixArtSigmaPipeline", Task::Image),
    ("WanPipeline", Task::Video),
    ("LTXPipeline", Task::Video),
    ("CogVideoXPipeline", Task::Video),
];

/// Which add-ons a diffusers pipeline takes (Decision 5): LoRA, ControlNet, IP-Adapter. The one table, used when a
/// family is generated and when a family has no `addons` of its own.
pub const ADDON_PIPELINES: &[(&str, bool, bool, bool)] = &[
    ("StableDiffusionXLPipeline", true, true, true),
    ("StableDiffusionPipeline", true, true, true),
    ("FluxPipeline", true, true, false),
    ("QwenImagePipeline", true, true, false),
    ("ZImagePipeline", true, false, false),
    ("WanPipeline", true, false, false),
];

/// What add-ons a family of pipeline `class` (no `diffusers:` prefix) takes, made for the model `repo`; a pipeline
/// not in [`ADDON_PIPELINES`] takes none.
pub fn addon_support_for(class: &str, repo: &str) -> super::addons::AddonSupport {
    let (lora, controlnet, ipadapter) = ADDON_PIPELINES
        .iter()
        .find(|(c, ..)| *c == class)
        .map_or((false, false, false), |(_, l, c, i)| (*l, *c, *i));
    super::addons::AddonSupport {
        base: if repo.is_empty() {
            vec![]
        } else {
            vec![repo.to_string()]
        },
        lora,
        controlnet,
        ipadapter,
    }
}

/// The most base models a generated family takes from its card: each is another add-on search when the store opens,
/// and merges list 5 to 15.
pub const CARD_BASES_MAX: usize = 3;

/// The models a generated family's add-ons may be made for: its own repository, then the first [`CARD_BASES_MAX`]
/// base models its card names (`base_model`, in the card's order; one level, not the base's own base), each once. A
/// fine-tuned SDXL takes SDXL's add-ons.
fn addon_bases(repo: &HfRepo) -> Vec<String> {
    let mut out = vec![repo.model.id.clone()];
    for b in &repo.model.base_model {
        if out.len() > CARD_BASES_MAX {
            break;
        }
        if super::store::plain_repo(b) && !out.iter().any(|o| o.eq_ignore_ascii_case(b)) {
            out.push(b.clone());
        }
    }
    out
}

/// Libraries a component of a standard repository may come from (the engine imports only these).
const LIBRARIES: [&str; 2] = ["diffusers", "transformers"];

/// Pipeline tags of models whose output OVS has a place for (image, video, audio, captions, masks); any other kind
/// cannot run here.
const KINDS_WITH_OUTPUT: &[&str] = &[
    "text-to-image",
    "image-to-image",
    "unconditional-image-generation",
    "text-to-video",
    "image-to-video",
    "video-to-video",
    "text-to-speech",
    "text-to-audio",
    "audio-to-audio",
    "automatic-speech-recognition",
    "image-segmentation",
    "mask-generation",
    "depth-estimation",
];

/// Whether a Hugging Face pipeline tag names something OVS makes: the kinds above, and any video one (with sound, or
/// from a picture and words: `image-text-to-video`, `text-to-audio-video`, ...).
fn makes_media(tag: &str) -> bool {
    KINDS_WITH_OUTPUT.contains(&tag) || tag.ends_with("-to-video") || tag.ends_with("-audio-video")
}

/// File endings of model weights.
const WEIGHTS: &[&str] = &[
    ".safetensors",
    ".bin",
    ".ckpt",
    ".pt",
    ".pth",
    ".gguf",
    ".onnx",
    ".sft",
    ".msgpack",
    ".h5",
];

/// Python packages a generated family needs (the shipped Z-Image Turbo family's set).
const PACKAGES: &[(&str, &str)] = &[
    ("diffusers>=0.43", "Apache-2.0"),
    ("transformers>=5", "Apache-2.0"),
    ("accelerate>=1.16", "Apache-2.0"),
    ("sentencepiece", "Apache-2.0"),
    ("pillow", "MIT-CMU"),
    ("gguf", "MIT"),
    // LoRAs load through it (Decision 12 of stage 2c).
    ("peft>=0.17", "Apache-2.0"),
];

/// File endings of the small files a component keeps beside its weights: configs, tokenizers, chat templates.
/// Anything else (ONNX graphs and their `.onnx_data`, OpenVINO `.xml`, images) is never downloaded.
const SMALL_FILES: &[&str] = &[".json", ".txt", ".model", ".jinja", ".tiktoken", ".vocab"];

/// A "small file" bigger than this is not one (a 60 MB `.json` is data, not a config).
const SMALL_FILE_MAX: u64 = 50_000_000;

/// A generated family: what [`write`] puts in the OVS home.
#[derive(Debug, Clone, PartialEq)]
pub struct Generated {
    pub family: Family,
    pub family_py: String,
    pub recipe: Recipe,
}

fn is_weight(f: &str) -> bool {
    let l = f.to_ascii_lowercase();
    WEIGHTS.iter().any(|w| l.ends_with(w))
}

/// Weights without a variant in their name (`model.safetensors`, `diffusion_pytorch_model-00001-of-00003.safetensors`,
/// not `model.fp16.safetensors`): what diffusers and transformers load by default.
fn plain_safetensors(name: &str) -> bool {
    name.strip_suffix(".safetensors")
        .is_some_and(|stem| !stem.is_empty() && !stem.contains('.'))
}

/// A component's small file to keep with it (`name` without its folder): a config or tokenizer file of a known kind
/// under [`SMALL_FILE_MAX`], and of shard indexes only the one of the plain safetensors loaded.
fn keep_config(name: &str, size: u64) -> bool {
    let l = name.to_ascii_lowercase();
    size <= SMALL_FILE_MAX
        && SMALL_FILES.iter().any(|e| l.ends_with(e))
        && (!l.contains(".index.") || plain_safetensors_index(&l))
}

/// `diffusion_pytorch_model.safetensors.index.json`, not `model.safetensors.index.fp16.json` or `model.bin.index.json`.
fn plain_safetensors_index(name: &str) -> bool {
    name.strip_suffix(".safetensors.index.json")
        .is_some_and(|stem| !stem.is_empty() && !stem.contains('.'))
}

/// A component or class name that is safe as a folder name, a pattern and Python text.
fn plain_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// One component of a standard repository: its library and class, and its files (direct children of its folder).
struct Component<'a> {
    name: &'a str,
    lib: &'a str,
    class: &'a str,
    /// Weights loaded (plain safetensors); empty for a tokenizer or scheduler.
    weights: Vec<(&'a str, u64)>,
    config: Vec<(&'a str, u64)>,
    /// Bytes of its fp16 copies (`*.fp16.safetensors`, `*.fp16-00001-of-00002.safetensors`), never downloaded: beside
    /// float32 weights they weigh half as much.
    fp16_copies: u64,
}

impl Component<'_> {
    fn role(&self) -> Role {
        let n = self.name;
        if n.starts_with("vae") {
            Role::Decoder
        } else if n.starts_with("transformer") || n.starts_with("unet") {
            Role::Denoiser
        } else if n.starts_with("text_encoder") || n.starts_with("image_encoder") {
            Role::Encoder
        } else {
            Role::Other
        }
    }
}

/// A standard repository, read.
struct Pipeline<'a> {
    class: &'a str,
    task: Task,
    components: Vec<Component<'a>>,
}

/// Decision 3: the repository's `model_index.json` names a pipeline OVS knows, of the kind the repository says it is,
/// whose components all come from diffusers or transformers, with no code of its own; the reason when not.
fn read<'a>(repo: &'a HfRepo, index: Option<&'a Value>) -> Result<Pipeline<'a>, Why> {
    let index = index.ok_or_else(no_model_index)?;
    let obj = index.as_object().ok_or_else(|| {
        Why::new(
            "indexUnreadable",
            "its model_index.json is not one OVS reads",
        )
    })?;
    let class = match obj.get("_class_name") {
        Some(Value::String(c)) => c.as_str(),
        // `[file, class]`: a pipeline in the repository's own Python file.
        Some(Value::Array(_)) => {
            return Err(Why::new(
                "customPipeline",
                "its pipeline is its own code (a custom pipeline)",
            ));
        }
        _ => {
            return Err(Why::new(
                "noPipeline",
                "its model_index.json names no pipeline",
            ));
        }
    };
    if repo
        .files
        .iter()
        .any(|(f, _)| !f.contains('/') && f.ends_with(".py"))
    {
        return Err(Why::new(
            "shipsPython",
            "the repository ships its own Python code",
        ));
    }
    if repo.model.tags.iter().any(|t| t == "custom_code") {
        return Err(Why::new(
            "customCode",
            "the repository runs its own code (tagged custom_code)",
        ));
    }
    let task = PIPELINES
        .iter()
        .find(|(c, _)| *c == class)
        .map(|(_, t)| *t)
        .ok_or_else(|| {
            Why::new(
                "unknownPipeline",
                format!("OVS does not know the pipeline {class}"),
            )
            .with("class", class)
        })?;
    let tag = repo.model.pipeline_tag.as_deref();
    if tag != Some(task.tag()) {
        return Err(Why::new(
            "tagMismatch",
            format!(
                "{class} makes {}, but the repository says it is {}",
                task.tag(),
                tag.unwrap_or("of no kind")
            ),
        )
        .with("class", class)
        .with("makes", task.tag())
        .with("says", tag.unwrap_or_default()));
    }
    let mut components = Vec::new();
    for (name, v) in obj {
        if name.starts_with('_') {
            continue;
        }
        // Components are `[library, class]`; `[null, null]` or `null` is one the pipeline goes without; anything else
        // is a setting (`requires_safety_checker`, `boundary_ratio`).
        let Value::Array(a) = v else { continue };
        if a.iter().all(Value::is_null) {
            continue;
        }
        let (Some(lib), Some(cls), 2) = (
            a.first().and_then(Value::as_str),
            a.get(1).and_then(Value::as_str),
            a.len(),
        ) else {
            return Err(Why::new(
                "componentForm",
                format!("its component {name} is not in a form OVS reads"),
            )
            .with("name", name.as_str()));
        };
        if !plain_name(name) {
            return Err(Why::new(
                "componentName",
                format!("its component {name:?} has a name OVS does not use as a folder"),
            )
            .with("name", name.as_str()));
        }
        if !LIBRARIES.contains(&lib) {
            return Err(Why::new(
                "componentLibrary",
                format!("its component {name} comes from {lib}, not diffusers or transformers"),
            )
            .with("name", name.as_str())
            .with("lib", lib));
        }
        if !plain_name(cls) {
            return Err(Why::new(
                "componentClass",
                format!("its component {name} names a class OVS does not read ({cls:?})"),
            )
            .with("name", name.as_str())
            .with("cls", cls));
        }
        let prefix = format!("{name}/");
        let files: Vec<(&str, u64)> = repo
            .files
            .iter()
            .filter_map(|(f, s)| f.strip_prefix(&prefix).map(|rest| (f.as_str(), rest, *s)))
            .filter(|(_, rest, _)| !rest.contains('/'))
            .map(|(f, _, s)| (f, s))
            .collect();
        if files.is_empty() {
            return Err(Why::new(
                "componentNoFiles",
                format!("its component {name} has no files in the repository"),
            )
            .with("name", name.as_str()));
        }
        let leaf = |f: &str| f.rsplit('/').next().unwrap_or(f).to_string();
        let weights: Vec<(&str, u64)> = files
            .iter()
            .filter(|(f, _)| plain_safetensors(&leaf(f)))
            .copied()
            .collect();
        if weights.is_empty() && files.iter().any(|(f, _)| is_weight(f)) {
            return Err(Why::new(
                "componentWeights",
                format!("its component {name} has no safetensors weights OVS loads as they are"),
            )
            .with("name", name.as_str()));
        }
        let config = files
            .iter()
            .filter(|(f, s)| keep_config(&leaf(f), *s))
            .copied()
            .collect();
        let fp16_copies = files
            .iter()
            .filter(|(f, _)| {
                let l = leaf(f).to_ascii_lowercase();
                l.ends_with(".safetensors") && (l.contains(".fp16.") || l.contains(".fp16-"))
            })
            .map(|(_, s)| *s)
            .sum();
        components.push(Component {
            name,
            lib,
            class: cls,
            weights,
            config,
            fp16_copies,
        });
    }
    if !components
        .iter()
        .any(|c| c.role() == Role::Denoiser && !c.weights.is_empty())
    {
        return Err(Why::new(
            "noDenoiser",
            "it has no transformer or unet weights",
        ));
    }
    Ok(Pipeline {
        class,
        task,
        components,
    })
}

/// The repository has no `model_index.json`.
pub fn no_model_index() -> Why {
    Why::new(
        "noModelIndex",
        "it has no model_index.json, so it is not a standard diffusers repository",
    )
}

/// How `repo` connects (Decision 3), from its metadata and `model_index.json` (`None`: the repository has none).
pub fn classify(repo: &HfRepo, index: Option<&Value>) -> Standard {
    if let Some(tag) = repo.model.pipeline_tag.as_deref()
        && !makes_media(tag)
    {
        return Standard::CantRun(
            Why::new(
                "kind",
                format!("it is a {tag} model, and OVS makes images, video, audio and captions"),
            )
            .with("tag", tag),
        );
    }
    if !repo.files.iter().any(|(f, _)| is_weight(f)) {
        return Standard::CantRun(Why::new("noWeights", "the repository has no model weights"));
    }
    match read(repo, index) {
        Ok(p) => Standard::Yes { task: p.task },
        Err(why) => Standard::Agent(why),
    }
}

fn gb(bytes: f64) -> f64 {
    (bytes / 1e9 * 100.0).round() / 100.0
}

fn bytes(files: &[(&str, u64)]) -> u64 {
    files.iter().map(|(_, s)| *s).sum()
}

fn precision_id(p: Precision) -> String {
    serde_json::to_value(p)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// The one file of `q` to offer as precision `p`: the preferred quantisation name ([`hub::GGUF_QUANTS`], read by
/// [`hub::gguf_quant`]) that names exactly one file (two files with the same name, e.g. two models in one repository,
/// cannot be told apart).
fn gguf_file(q: &HfRepo, p: Precision) -> Option<(String, u64)> {
    for (name, _) in hub::GGUF_QUANTS.iter().filter(|(_, prec)| *prec == p) {
        let hits: Vec<&(String, u64)> = q
            .files
            .iter()
            .filter(|(f, _)| hub::gguf_quant(f).is_some_and(|(n, _)| n == *name))
            .collect();
        if let [one] = hits[..] {
            return Some(one.clone());
        }
    }
    None
}

/// Letters and digits of `s`, lower case: how names are compared (`FLUX.1-dev` and `flux1-dev` are one name).
fn plain(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// A GGUF file's size relative to the denoiser in bf16, per precision (bits per weight / 16, llama.cpp's formats).
fn gguf_share(p: Precision) -> f64 {
    match p {
        Precision::Q8 => 0.53,
        Precision::Q6 => 0.41,
        Precision::Q5 => 0.345,
        _ => 0.28,
    }
}

/// Whether a GGUF file of `size` bytes can be this denoiser at precision `p`, the repository's own denoiser weighing
/// `base` bytes (stored in bf16, or in fp32 at twice that): not a VAE or text encoder alone, not a whole checkpoint.
fn fits_denoiser(size: u64, base: u64, p: Precision) -> bool {
    let want = base as f64 * gguf_share(p);
    let size = size as f64;
    size >= want / 2.0 * 0.7 && size <= want * 1.3
}

/// Why quantized repository `q` is not `base`'s denoiser in GGUF, or `None` when it is. Seen on Hugging Face's
/// `base_model:quantized:` search (2026-12-09, SDXL and FLUX.1-dev): stable-diffusion.cpp files are whole checkpoints in
/// its own layout (UNet, text encoders and VAE in one), inpainting models, collections of finetunes, and finetunes or
/// other models under their own name. So: not made for stable-diffusion.cpp, not inpainting, its version files name
/// one model only, and that name or the repository's contains the model's own name.
pub fn quant_refusal(base: &HfRepo, q: &HfRepo) -> Option<&'static str> {
    let tag = |t: &str| q.model.tags.iter().any(|x| x.eq_ignore_ascii_case(t));
    if q.model.library.as_deref() == Some("stable-diffusion-cpp")
        || [
            "stable-diffusion.cpp",
            "sd.cpp",
            "sd-cpp",
            "stable-diffusion-cpp",
        ]
        .iter()
        .any(|t| tag(t))
    {
        return Some("made for stable-diffusion.cpp (a whole checkpoint in its own layout)");
    }
    let own = plain(base.model.id.rsplit('/').next().unwrap_or(&base.model.id));
    let own = own.strip_suffix("diffusers").unwrap_or(&own).to_string();
    let name = plain(q.model.id.rsplit('/').next().unwrap_or(&q.model.id));
    if (tag("inpainting") || tag("inpaint") || name.contains("inpaint")) && !own.contains("inpaint")
    {
        return Some("an inpainting model");
    }
    // Each version file without its quantisation name: one model's files all read the same.
    let stems: BTreeSet<String> = q
        .files
        .iter()
        .filter_map(|(f, _)| {
            let (quant, _) = hub::gguf_quant(f)?;
            Some(plain(
                &f.to_ascii_lowercase()
                    .replacen(quant, "", 1)
                    .replace(".gguf", ""),
            ))
        })
        .collect();
    if stems.len() > 1 {
        return Some("its files are several models");
    }
    let Some(stem) = stems.first() else {
        return Some("it has no GGUF version OVS offers");
    };
    if own.is_empty() || !(name.contains(&own) || stem.contains(&own)) {
        return Some("another model (its name is not this one's)");
    }
    None
}

/// One GGUF version file: its precision, name and size.
type GgufFile = (Precision, String, u64);

/// The GGUF versions of the denoiser (`base_bytes` in the repository itself): all from one repository, the first of
/// `quants` (most downloaded first) that is this model's denoiser ([`quant_refusal`]) and has a version file of a
/// size such a file has ([`fits_denoiser`]).
fn quant_versions<'a>(
    repo: &HfRepo,
    quants: &'a [HfRepo],
    base_bytes: u64,
) -> Option<(&'a HfRepo, Vec<GgufFile>)> {
    let id = repo.model.id.as_str();
    quants
        .iter()
        .filter(|q| !q.model.id.eq_ignore_ascii_case(id))
        .filter(|q| {
            q.model
                .base_model
                .iter()
                .any(|b| b.eq_ignore_ascii_case(id))
        })
        .filter(|q| quant_refusal(repo, q).is_none())
        .find_map(|q| {
            let files: Vec<GgufFile> = [Precision::Q8, Precision::Q6, Precision::Q5, Precision::Q4]
                .into_iter()
                .filter_map(|p| gguf_file(q, p).map(|(f, s)| (p, f, s)))
                .filter(|(p, _, s)| fits_denoiser(*s, base_bytes, *p))
                .collect();
            (!files.is_empty()).then_some((q, files))
        })
}

/// What OVS read of how a component's weights are stored: component name -> bytes per weight (4: float32; 2: bf16 or
/// fp16; 1: fp8), from its safetensors header ([`hub::stored_bytes_per_weight`]).
pub type Stored = BTreeMap<String, f64>;

/// Bytes per weight of component `c` as stored: what was read ([`Stored`]), else its fp16 copies say it (half the size
/// of its weights: float32; the same size: 16-bit), else taken as 16-bit (counted as it weighs).
fn stored_as(c: &Component, stored: &Stored) -> f64 {
    if let Some(b) = stored.get(c.name).copied().filter(|b| *b > 0.0) {
        return b;
    }
    let (w, copies) = (bytes(&c.weights) as f64, c.fp16_copies as f64);
    if w > 0.0 && copies > 0.0 {
        let share = copies / w;
        if (0.4..=0.6).contains(&share) {
            return 4.0;
        }
    }
    2.0
}

/// The components of a standard repository whose stored type is worth reading from a header (each with the first of
/// its weights files): those with weights whose fp16 copies do not already say it. Empty when it is not standard.
pub fn dtype_reads(repo: &HfRepo, index: &Value) -> Vec<(String, String)> {
    let Ok(p) = read(repo, Some(index)) else {
        return Vec::new();
    };
    p.components
        .iter()
        .filter(|c| !c.weights.is_empty() && stored_as(c, &Stored::new()) == 2.0)
        .filter_map(|c| {
            let first = c.weights.iter().map(|(f, _)| *f).min()?;
            Some((c.name.to_string(), first.to_string()))
        })
        .collect()
}

/// [`build_with`] knowing nothing read of how the weights are stored.
pub fn build(repo: &HfRepo, index: &Value, quants: &[HfRepo]) -> Result<Generated, Why> {
    build_with(repo, index, quants, &Stored::new())
}

/// The family, its `family.py` and its recipe for a standard repository (Decisions 2 and 4). `quants`: the repositories
/// found as quantized versions of `repo`, most downloaded first; the GGUF versions all come from one of them
/// ([`quant_versions`]). `stored`: how the components' weights are stored, as read ([`dtype_reads`]): the engine loads
/// them in bf16 (the decoder in float32), so GPU memory is counted as loaded while the download is the files as they
/// are. Refused with the reason when the repository is not standard ([`classify`]).
pub fn build_with(
    repo: &HfRepo,
    index: &Value,
    quants: &[HfRepo],
    stored: &Stored,
) -> Result<Generated, Why> {
    match classify(repo, Some(index)) {
        Standard::Yes { .. } => {}
        Standard::Agent(why) | Standard::CantRun(why) => return Err(why),
    }
    let p = read(repo, Some(index))?;
    let id_repo = repo.model.id.as_str();
    let id = super::store::hf_id(id_repo);
    let sha = repo.sha.clone();
    let base = |allow: Vec<String>| ModelFiles {
        repo: id_repo.to_string(),
        allow,
        revision: Some(sha.clone()),
        gated: repo.model.gated,
        sha256: BTreeMap::new(),
    };

    let denoisers = p
        .components
        .iter()
        .filter(|c| c.role() == Role::Denoiser && !c.weights.is_empty())
        .count();
    let main = ["transformer", "unet"].into_iter().find(|n| {
        p.components
            .iter()
            .any(|c| c.name == *n && !c.weights.is_empty())
    });

    let mut parts = BTreeMap::new();
    let mut classes = BTreeMap::new();
    for c in p.components.iter().filter(|c| !c.weights.is_empty()) {
        let mut files: Vec<(&str, u64)> = c.config.iter().chain(&c.weights).copied().collect();
        files.sort();
        let size = bytes(&files) as f64;
        let allow: Vec<String> = files.iter().map(|(f, _)| f.to_string()).collect();
        let role = c.role();
        // GPU memory as the engine loads it: bf16 (2 bytes a weight), a decoder in float32 (4), FP8 1; the files'
        // bytes a weight as stored.
        let per = stored_as(c, stored);
        let loaded = |bytes_per_weight: f64| size * bytes_per_weight / per;
        let bf16 = Variant {
            id: "bf16".into(),
            precision: Precision::Bf16,
            format: "safetensors".into(),
            files: base(allow),
            file: None,
            vram_gb: gb(loaded(if role == Role::Decoder { 4.0 } else { 2.0 })),
            disk_gb: gb(size),
        };
        let mut variants = vec![bf16.clone()];
        if Some(c.name) == main {
            variants.push(Variant {
                id: "fp8".into(),
                precision: Precision::Fp8,
                vram_gb: gb(loaded(1.0)),
                ..bf16
            });
            // GGUFs for the one denoiser only: with two (Wan 2.2's high- and low-noise experts) a file cannot be
            // told to belong to one of them.
            if denoisers == 1
                && let Some((q, found)) = quant_versions(repo, quants, bytes(&c.weights))
            {
                for (prec, file, size) in found {
                    variants.push(Variant {
                        id: precision_id(prec),
                        precision: prec,
                        format: "gguf".into(),
                        files: ModelFiles {
                            repo: q.model.id.clone(),
                            allow: vec![file.clone()],
                            revision: Some(q.sha.clone()),
                            gated: q.model.gated,
                            sha256: BTreeMap::new(),
                        },
                        file: Some(file),
                        vram_gb: gb(size as f64 * 1.1),
                        disk_gb: gb(size as f64),
                    });
                }
            }
        }
        parts.insert(
            c.name.to_string(),
            Part {
                role,
                precision: (role == Role::Decoder).then(|| "fp32".to_string()),
                variants,
            },
        );
        classes.insert(c.name, format!("{}:{}", c.lib, c.class));
    }

    // The files every variant shares: model_index.json and every component's small files (scheduler, tokenizers,
    // and the parts' configs a GGUF part is built with).
    let mut shared: Vec<(&str, u64)> = repo
        .files
        .iter()
        .filter(|(f, _)| f == "model_index.json")
        .map(|(f, s)| (f.as_str(), *s))
        .collect();
    for c in &p.components {
        shared.extend(c.config.iter().copied());
    }
    shared.sort();
    shared.dedup();

    let pipeline = format!("diffusers:{}", p.class);
    let task = p.task.as_str();
    let name = id_repo.rsplit('/').next().unwrap_or(id_repo).to_string();
    let family = Family {
        id: id.clone(),
        name: name.clone(),
        parts,
        packages: PACKAGES
            .iter()
            .map(|(n, l)| Package {
                name: n.to_string(),
                licence: l.to_string(),
            })
            .collect(),
        pipeline: Some(pipeline.clone()),
        task: Some(task.to_string()),
        addons: Some(super::addons::AddonSupport {
            base: addon_bases(repo),
            ..addon_support_for(p.class, id_repo)
        }),
        generated: true,
        rules: None,
        dir: Default::default(),
    };

    let q = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let entries: Vec<String> = classes
        .iter()
        .map(|(k, v)| format!("{}: {}", q(k), q(v)))
        .collect();
    let family_py = format!(
        "from ovs_engine import generic  # generated by OVS\nCLASSES = {{{}}}\nbuild, run = generic.family({}, {})\n",
        entries.join(", "),
        q(&pipeline),
        q(task)
    );

    // The whole download at the best precision: the shared files and every part's own files, each once.
    let mut everything: BTreeSet<(&str, u64)> = shared.iter().copied().collect();
    for c in p.components.iter().filter(|c| !c.weights.is_empty()) {
        everything.extend(c.config.iter().chain(&c.weights).copied());
    }
    let disk: Vec<(&str, u64)> = everything.into_iter().collect();
    let vram: f64 = family
        .parts
        .values()
        .map(|part| part.variants[0].vram_gb)
        .sum();
    let license = repo.model.license.clone();
    let recipe = Recipe {
        id: id.clone(),
        name,
        kind: task.to_string(),
        capabilities: vec![p.task.tag().to_string()],
        summary: format!("Generated from {id_repo} ({})", p.class),
        summary_ko: Some(format!(
            "{id_repo}에서 자동으로 만든 모델이에요 ({}).",
            p.class
        )),
        guide: Some(format!(
            "Generated by OVS from the diffusers pipeline {}. Read its model card before choosing inputs: how to prompt it and its recommended settings (steps, shape). https://huggingface.co/{id_repo}",
            p.class
        )),
        commercial: hub::commercial(license.as_deref()).unwrap_or(false),
        license: license.unwrap_or_else(|| "unknown".into()),
        license_name: repo.model.license_name.clone(),
        reviewed: false,
        vram_gb: (vram * 100.0).round() / 100.0,
        vram_gb_on: Default::default(),
        disk_gb: gb(bytes(&disk) as f64),
        platforms: super::store::runner_platforms(),
        python: PythonNeeds {
            packages: PACKAGES
                .iter()
                .filter(|(n, _)| *n != "gguf")
                .map(|(n, _)| n.to_string())
                .collect(),
            torch: true,
            torch_version: None,
            lock: None,
            lock_bytes: Default::default(),
        },
        files: vec![base(shared.iter().map(|(f, _)| f.to_string()).collect())],
        releases: Vec::new(),
        inputs: inputs(p.task),
        output: task.to_string(),
        family: Some(id.clone()),
        runner: None,
        repo: Some(id_repo.to_string()),
        revision: Some(sha.clone()),
        remote_code: false,
        keep_loaded: false,
        source: Some("huggingface".into()),
        entry: Default::default(),
        dir: Default::default(),
    };
    Ok(Generated {
        family,
        family_py,
        recipe,
    })
}

fn input(id: &str, kind: &str, label: &str) -> Input {
    Input {
        id: id.into(),
        kind: kind.into(),
        label: label.into(),
        required: false,
        options: vec![],
        default: None,
        min: None,
        max: None,
        accepts: vec![],
        hint: None,
        ask: false,
    }
}

/// A generated family's form: prompt, shape, steps (blank: the pipeline's own) and seed; video adds frames.
fn inputs(task: Task) -> Vec<Input> {
    let mut out = vec![
        Input {
            required: true,
            hint: Some(match task {
                Task::Image => "What the picture shows, in a sentence or two.".into(),
                Task::Video => "What the video shows, in a sentence or two.".into(),
            }),
            ..input("prompt", "text", "Prompt")
        },
        Input {
            options: vec!["1:1".into(), "16:9".into(), "9:16".into()],
            default: Some(json!("1:1")),
            ..input("aspect", "choice", "Shape")
        },
        // No default: left blank, the pipeline takes its own (what the model was made for).
        Input {
            min: Some(1.0),
            max: Some(100.0),
            hint: Some(
                "More steps: finer detail, slower. Blank: the model's own default; the model card says what it was made for."
                    .into(),
            ),
            ..input("steps", "integer", "Steps")
        },
        Input {
            min: Some(0.0),
            max: Some(2147483647.0),
            hint: Some("Same seed and prompt, same result.".into()),
            ..input("seed", "integer", "Seed")
        },
    ];
    if task == Task::Video {
        out.push(Input {
            default: Some(json!(49)),
            min: Some(9.0),
            max: Some(241.0),
            ..input("frames", "integer", "Frames")
        });
    }
    out
}

/// Keeps `g` in the OVS home `home`: the family in `models/families/<id>/` (`family.json`, `family.py`), then its
/// recipe in `models/recipes/<id>/recipe.json` (written last: a recipe never points to a family not yet there).
pub fn write(home: &Path, g: &Generated) -> io::Result<()> {
    let paths = super::Paths {
        home: home.to_path_buf(),
    };
    let fam = paths.home_families().join(&g.family.id);
    ovs_disk::write_whole(&fam.join("family.json"), to_json(&g.family)?)?;
    ovs_disk::write_whole(&fam.join("family.py"), &g.family_py)?;
    let rec = paths.generated_recipes().join(&g.recipe.id);
    ovs_disk::write_whole(&rec.join("recipe.json"), to_json(&g.recipe)?)
}

fn to_json<T: serde::Serialize>(v: &T) -> io::Result<String> {
    serde_json::to_string_pretty(v).map_err(io::Error::other)
}

#[cfg(test)]
mod kind_tests {
    use super::*;

    /// MiniMax-H3 is tagged image-text-to-video and was called "not something OVS makes" (2026-12-14). Video with sound
    /// and video from a picture and words are video too.
    #[test]
    fn video_tags_with_sound_or_several_inputs_count_as_video() {
        for tag in [
            "text-to-video",
            "image-to-video",
            "image-text-to-video",
            "text-to-audio-video",
            "image-to-audio-video",
        ] {
            assert!(makes_media(tag), "{tag}");
        }
        for tag in ["text-generation", "fill-mask", "image-classification"] {
            assert!(!makes_media(tag), "{tag}");
        }
    }
}
