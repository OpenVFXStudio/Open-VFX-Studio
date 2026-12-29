//! Inspecting a Hugging Face repository for this PC before anything is downloaded (spec: "Bringing a Hugging Face
//! model in"; stage 2b plan, Decision 5): how it connects (OVS makes its family itself, the agent has to wire it, or
//! nothing can run it here), the versions of its denoiser (its own files, FP8 made from them, the GGUFs of the one
//! repository quantized from it that holds its denoiser), each with the stage-1 verdict and its whole download, and
//! the version this PC would take. The store's cards, the agent's tool and the install all ask here.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use serde::Serialize;
use serde_json::Value;

use super::Models;
use super::family::{Family, Precision, Role};
use super::generated::{self, Generated, Standard, Task, Why};
use super::hub::{self, HfRepo};
use super::store::{self, RepoError};
use super::sysinfo::SystemInfo;
use super::variants::{Prefs, install_plan};
use super::verdict::{Verdict, verdict};

/// How a repository connects: the store's label (Ready to install / Needs the agent / Can't run here).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Connect {
    Ready,
    Agent,
    CantRun,
}

/// One version of the repository's denoiser, judged for this PC with the rest of the family as it would install.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    /// The variant id (`bf16`, `fp8`, `q8` ...), what an install is asked for.
    pub id: String,
    /// For people: `BF16`, `FP8`, `GGUF Q8`.
    pub label: String,
    pub precision: Precision,
    /// The whole download with this version: the shared files, the other parts and this denoiser, each file once.
    pub size_gb: f64,
    /// What an install of it fetches on this PC, the packages that are not here among it.
    pub download: super::download::Download,
    /// The smallest card the family runs on with this version without offloading (the verdict's need).
    pub vram_gb: f64,
    pub verdict: Verdict,
}

/// Weights of a model the agent wires itself: the repository's own, or what somebody made smaller from it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Weights {
    pub repo: String,
    /// The one file, where each file of the repository is a version of its own (GGUF).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub size_gb: f64,
    /// They cannot fit this PC, whatever the adapter does. Not said: they may, the model's other parts still to be counted.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub too_big: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    pub repo: String,
    pub connect: Connect,
    /// Why it needs the agent or cannot run here, in words for the user.
    pub why: Option<String>,
    /// `why` as a code with its values, for the studio to say in the user's language
    /// ([`generated::Why`]: `noModelIndex`, `unknownPipeline` {class}, `tooBig` {label, needGb, slowGb, haveGb, ramGb} …).
    pub why_code: Option<&'static str>,
    pub why_params: Option<BTreeMap<&'static str, String>>,
    pub task: Option<Task>,
    /// Best quality first; empty unless OVS makes the family itself.
    pub versions: Vec<Version>,
    /// For one the agent wires with `write_model`: its weights and the smaller ones made from it, the biggest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub weights: Vec<Weights>,
    /// The version this PC and the user's quality setting would install.
    pub best: Option<String>,
    pub license: Option<String>,
    pub commercial: Option<bool>,
    /// What the licence allows, from OVS's one table ([`crate::licence`]).
    pub label: crate::licence::Label,
    pub gated: bool,
}

impl Inspection {
    fn set_why(&mut self, why: Why) {
        self.why_code = Some(why.code);
        self.why_params = Some(why.params);
        self.why = Some(why.text);
    }
}

/// What Hugging Face says about a repository, as an inspection reads it: the repository, its `model_index.json` when
/// it has one, the repositories holding smaller versions of it (most downloaded first; for a standard one those in GGUF)
/// and, for a standard one, how its components' weights are stored (read from their safetensors headers).
#[derive(Debug, Clone)]
pub struct Metadata {
    pub repo: HfRepo,
    pub index: Option<Value>,
    pub quants: Vec<HfRepo>,
    /// Component -> bytes per weight as stored ([`generated::Stored`]); a component missing was not read.
    pub stored: generated::Stored,
}

impl Metadata {
    /// How it connects (Decision 3).
    pub fn standard(&self) -> Standard {
        generated::classify(&self.repo, self.index.as_ref())
    }

    /// Its generated family, refused with the reason when it is not standard.
    pub fn build(&self) -> Result<Generated, Why> {
        let Some(index) = &self.index else {
            return Err(generated::no_model_index());
        };
        generated::build_with(&self.repo, index, &self.quants, &self.stored)
    }
}

/// A search hit that holds GGUF files (Hugging Face tags such repositories `gguf`): only these are read for their
/// files, so a repository with many FP8 or 4-bit copies does not cost a read each.
fn holds_gguf(m: &hub::HfModel) -> bool {
    m.library.as_deref() == Some("gguf") || m.tags.iter().any(|t| t.eq_ignore_ascii_case("gguf"))
}

/// Neither an image nor a video model by its own word: the agent wires it with `write_model`, which has no versions of its
/// own, so an inspection says what weights there are.
fn by_write_model(r: &HfRepo, standard: &Standard) -> bool {
    matches!(standard, Standard::Agent(_)) && task_of_tag(r).is_none()
}

/// Weights for Apple's own MLX, which nothing here reads.
fn for_mlx(m: &hub::HfModel) -> bool {
    m.library.as_deref() == Some("mlx") || m.tags.iter().any(|t| t.eq_ignore_ascii_case("mlx"))
}

/// The metadata of `repo` (`org/name`), reused for [`store::HUB_TTL`] like the hub's own reads. A gated repository
/// is read with the user's account ([`store::read_repo`]); while none is connected it is refused, cached or not.
pub async fn metadata(m: &Models, repo: &str) -> Result<Metadata, RepoError> {
    let cached = m
        .inspect_cache
        .lock()
        .unwrap()
        .get(repo)
        .filter(|(at, _)| at.elapsed() < store::HUB_TTL)
        .map(|(_, meta)| meta.clone());
    if let Some(meta) = cached {
        if meta.repo.model.gated && !m.account_connected() {
            return Err(RepoError::NeedsAccount(repo.to_string()));
        }
        return Ok(meta);
    }
    const INDEX: &str = "model_index.json";
    let r = store::read_repo(m, repo, &[INDEX.to_string()]).await?;
    let index = if r.files.iter().any(|(f, _)| f == INDEX) {
        Some(if r.model.gated {
            store::read_gated_json(m, repo, &r.sha, INDEX).await?
        } else {
            hub::file_json(m.fetch.clone(), repo, &r.sha, INDEX)
                .await
                .map_err(RepoError::Hub)?
        })
    } else {
        None
    };
    // A search or a read of smaller versions that fails leaves them out of this answer, which is then not kept.
    let mut complete = true;
    let mut quants = Vec::new();
    let standard = generated::classify(&r, index.as_ref());
    if matches!(standard, Standard::Yes { .. }) || by_write_model(&r, &standard) {
        match hub::quantized_of(m.fetch.clone(), repo).await {
            Ok(hits) => {
                let hits: Vec<_> = match standard {
                    Standard::Yes { .. } => hits.into_iter().filter(holds_gguf).collect(),
                    _ => hits.into_iter().filter(|h| !for_mlx(h)).take(5).collect(),
                };
                let read =
                    futures::future::join_all(hits.iter().map(|h| store::hub_repo(m, &h.id))).await;
                for q in read {
                    match q {
                        Ok(q) => quants.push(q),
                        Err(_) => complete = false,
                    }
                }
            }
            Err(_) => complete = false,
        }
    }
    let stored = match index.as_ref() {
        Some(ix) if matches!(generated::classify(&r, Some(ix)), Standard::Yes { .. }) => {
            stored_types(m, &r, ix).await
        }
        _ => generated::Stored::new(),
    };
    let meta = Metadata {
        repo: r,
        index,
        quants,
        stored,
    };
    if complete {
        m.inspect_cache
            .lock()
            .unwrap()
            .insert(repo.to_string(), (Instant::now(), meta.clone()));
    }
    Ok(meta)
}

/// How the weights of standard repository `r`'s components are stored, read from the header of each one's first
/// weights file ([`generated::dtype_reads`]; a gated repository's with the user's account), all at once. A header that
/// cannot be read leaves its component out: it is then counted as it weighs, as before OVS read headers (more GPU
/// memory than it takes, never less), and the answer is still kept for [`store::HUB_TTL`].
async fn stored_types(m: &Models, r: &HfRepo, index: &Value) -> generated::Stored {
    let secrets = if r.model.gated { m.secrets() } else { None };
    if r.model.gated && secrets.is_none() {
        return generated::Stored::new();
    }
    let reads = generated::dtype_reads(r, index);
    let got = futures::future::join_all(reads.iter().map(|(_, file)| {
        hub::stored_bytes_per_weight(m.fetch.clone(), secrets.clone(), &r.model.id, &r.sha, file)
    }))
    .await;
    reads
        .into_iter()
        .zip(got)
        .filter_map(|((part, _), b)| b.ok().map(|b| (part, b)))
        .collect()
}

/// Inspects `repo` (`org/name`) for this PC and the user's quality setting.
pub async fn inspect(m: Arc<Models>, repo: &str) -> Result<Inspection, RepoError> {
    if !store::plain_repo(repo) {
        return Err(RepoError::Invalid(format!(
            "{repo:?} is not a Hugging Face model id (org/name)"
        )));
    }
    let meta = metadata(&m, repo).await?;
    let (sys, prefs) = (m.system().await, m.prefs().await);
    Ok(judge(&m, &meta, &sys, prefs))
}

/// The task a repository says it is, when it is one a generated family makes.
fn task_of_tag(r: &HfRepo) -> Option<Task> {
    [Task::Image, Task::Video]
        .into_iter()
        .find(|t| r.model.pipeline_tag.as_deref() == Some(t.tag()))
}

/// The weights of `r`: each GGUF file by itself, else all it holds together (a second copy as `pytorch_model*.bin` not counted).
fn weights_of(r: &HfRepo) -> Vec<(Option<String>, u64)> {
    let ends = |f: &str, all: &[&str]| all.iter().any(|e| f.to_ascii_lowercase().ends_with(e));
    let (mut out, mut whole) = (vec![], 0);
    let safe = r.files.iter().any(|(f, _)| ends(f, &[".safetensors"]));
    for (f, size) in &r.files {
        if ends(f, &[".gguf"]) {
            out.push((Some(f.clone()), *size));
        } else if !(safe && f.contains("pytorch_model"))
            && ends(f, &[".safetensors", ".bin", ".pt", ".pth", ".ckpt"])
        {
            whole += size;
        }
    }
    if whole > 0 {
        out.push((None, whole));
    }
    out
}

/// The weights of `meta`'s model and of the smaller ones made from it, the biggest first.
fn weights(meta: &Metadata, sys: &SystemInfo) -> Vec<Weights> {
    // What a model computes in comes on top of its weights: at the least a tenth and a gigabyte.
    let room = match sys.gpu.backend() {
        "cpu" => sys.ram_gb,
        _ => sys.gpu.vram_gb,
    };
    let mut all: Vec<Weights> = std::iter::once(&meta.repo)
        .chain(&meta.quants)
        .flat_map(|r| {
            weights_of(r)
                .into_iter()
                .map(|(file, size)| (r.model.id.clone(), file, size))
        })
        .map(|(repo, file, size)| Weights {
            repo,
            file,
            size_gb: round2(size as f64 / 1e9),
            too_big: size as f64 / (1u64 << 30) as f64 * 1.1 + 1.0 > room,
        })
        .collect();
    all.sort_by(|a, b| b.size_gb.total_cmp(&a.size_gb));
    all.truncate(20);
    all
}

/// The inspection of `meta` on `sys` (the PC and the user's choices are read afresh each time; only Hugging Face's
/// answers are cached).
pub fn judge(m: &Models, meta: &Metadata, sys: &SystemInfo, prefs: Prefs) -> Inspection {
    let model = &meta.repo.model;
    let mut out = Inspection {
        repo: model.id.clone(),
        connect: Connect::Agent,
        why: None,
        why_code: None,
        why_params: None,
        task: task_of_tag(&meta.repo),
        versions: vec![],
        weights: vec![],
        best: None,
        license: model.license.clone(),
        commercial: hub::commercial(model.license.as_deref()),
        label: crate::licence::label(model.license.as_deref(), model.license_name.as_deref()),
        gated: model.gated,
    };
    match meta.standard() {
        Standard::CantRun(why) => {
            out.connect = Connect::CantRun;
            out.set_why(why);
        }
        Standard::Agent(why) => {
            out.set_why(why);
            if out.task.is_none() {
                out.weights = weights(meta, sys);
            }
        }
        Standard::Yes { task } => {
            out.task = Some(task);
            match meta.build() {
                Err(why) => out.set_why(why),
                Ok(g) => {
                    (out.versions, out.best) = versions(m, meta, &g, sys, prefs);
                    // Wired by OVS, but no version runs on this PC at all: that is the answer, with what it needs.
                    match none_runs(&out.versions, sys) {
                        Some(why) => {
                            out.connect = Connect::CantRun;
                            out.set_why(why);
                        }
                        None => out.connect = Connect::Ready,
                    }
                }
            }
        }
    }
    // Images and video need a GPU: on a PC with none OVS can use they never run on the CPU, whatever the agent would
    // write, so nothing is asked of it.
    let on_cpu = sys.gpu.backend() == "cpu" && sys.os != "macos";
    if on_cpu && matches!(out.task, Some(Task::Image | Task::Video)) {
        out.connect = Connect::CantRun;
        out.set_why(no_gpu());
    }
    out
}

/// The reason a model that needs a GPU does not run on this PC (none OVS can use).
fn no_gpu() -> Why {
    Why::new("noGpu", "it needs a GPU, and this PC has none OVS can use")
}

/// Why nothing runs here when no version does (each too big, or no GPU OVS can use): the smallest version's need and
/// what this PC has, or the GPU. `None` when one version runs, however slowly, or waits only on the disk or the account.
fn none_runs(versions: &[Version], sys: &SystemInfo) -> Option<Why> {
    use super::verdict::Status;
    let stuck = |v: &Version| {
        matches!(
            v.verdict.status,
            Status::TooBig | Status::UnsupportedHere | Status::UnsupportedModel
        )
    };
    if versions.is_empty() || !versions.iter().all(stuck) {
        return None;
    }
    // A version the card would do for says more than one it would not: only RAM is missing.
    if let Some(ram) = versions
        .iter()
        .filter_map(|v| v.verdict.reasons.short_of_ram)
        .min_by(|a, b| a.need_gb.total_cmp(&b.need_gb))
    {
        let (need, may) = (format!("{:.1}", ram.need_gb), format!("{:.1}", ram.may_gb));
        let more = if ram.enough_with_more {
            "; with \"RAM for waiting models\" set to More in Settings it runs"
        } else {
            ""
        };
        return Some(
            Why::new(
                "noRam",
                format!("the parts of its smallest version that wait in RAM need {need} GB, and models may use {may} GB of this PC's{more}"),
            )
            .with("needGb", need)
            .with("mayGb", may)
            .with("more", if ram.enough_with_more { "yes" } else { "" }),
        );
    }
    if let Some(v) = versions
        .iter()
        .filter(|v| v.verdict.status == Status::TooBig)
        .min_by(|a, b| a.vram_gb.total_cmp(&b.vram_gb))
    {
        let need = v.vram_gb;
        let (need_s, slow_s) = (format!("{need:.1}"), format!("{:.1}", need * 0.5));
        let (have_s, ram_s) = (
            format!("{:.1}", sys.gpu.vram_gb),
            format!("{:.1}", sys.ram_gb),
        );
        return Some(
            Why::new(
                "tooBig",
                format!(
                    "even the smallest version ({}) needs {need_s} GB of GPU memory, or {slow_s} GB with {need_s} GB of RAM to run slowly; this PC has {have_s} GB of GPU memory and {ram_s} GB of RAM",
                    v.label
                ),
            )
            .with("label", v.label.clone())
            .with("needGb", need_s)
            .with("slowGb", slow_s)
            .with("haveGb", have_s)
            .with("ramGb", ram_s),
        );
    }
    let r = &versions[0].verdict.reasons;
    Some(if r.gpu.fit == "none" {
        no_gpu()
    } else {
        Why::new(
            "platform",
            format!("OVS does not run it on this PC's GPU yet ({})", r.platform),
        )
        .with("platform", r.platform.clone())
    })
}

fn round2(gb: f64) -> f64 {
    (gb * 100.0).round() / 100.0
}

fn label(p: Precision) -> &'static str {
    match p {
        Precision::Bf16 => "BF16",
        Precision::Fp16 => "FP16",
        Precision::Fp8 => "FP8",
        Precision::Q8 => "GGUF Q8",
        Precision::Q6 => "GGUF Q6",
        Precision::Q5 => "GGUF Q5",
        Precision::Q4 => "GGUF Q4",
    }
}

/// Bytes `family` with its picks downloads: the recipe's shared files and each picked variant's files, each file
/// once (a generated family names files exactly, and their sizes are in the repositories read).
fn whole_download(
    meta: &Metadata,
    g: &Generated,
    family: &Family,
    picks: &BTreeMap<String, String>,
) -> u64 {
    let mut files: BTreeSet<(&str, &str)> = BTreeSet::new();
    for f in &g.recipe.files {
        files.extend(f.allow.iter().map(|a| (f.repo.as_str(), a.as_str())));
    }
    for (part, id) in picks {
        if let Some(v) = family
            .parts
            .get(part)
            .and_then(|p| p.variants.iter().find(|v| &v.id == id))
        {
            files.extend(
                v.files
                    .allow
                    .iter()
                    .map(|a| (v.files.repo.as_str(), a.as_str())),
            );
        }
    }
    let size = |repo: &str, path: &str| -> u64 {
        std::iter::once(&meta.repo)
            .chain(&meta.quants)
            .find(|r| r.model.id == repo)
            .and_then(|r| r.files.iter().find(|(f, _)| f == path))
            .map(|(_, s)| *s)
            .unwrap_or(0)
    };
    files.into_iter().map(|(r, p)| size(r, p)).sum()
}

/// The part whose variants are the versions: `transformer`, else `unet` (the one a generated family gives smaller
/// versions; with two, as Wan 2.2's experts, the other keeps its own), else the first denoiser.
pub fn main_denoiser(family: &Family) -> Option<String> {
    let denoisers: Vec<&String> = family
        .parts
        .iter()
        .filter(|(_, p)| p.role == Role::Denoiser)
        .map(|(k, _)| k)
        .collect();
    ["transformer", "unet"]
        .iter()
        .find_map(|n| denoisers.iter().find(|k| k.as_str() == *n))
        .or(denoisers.first())
        .map(|k| k.to_string())
}

/// The denoiser's versions, each judged as the stage-1 verdict of the family with only that variant for it, and the
/// one `pick_install` takes for this PC.
fn versions(
    m: &Models,
    meta: &Metadata,
    g: &Generated,
    sys: &SystemInfo,
    prefs: Prefs,
) -> (Vec<Version>, Option<String>) {
    let Some((main, part)) =
        main_denoiser(&g.family).and_then(|n| g.family.parts.get_key_value(n.as_str()))
    else {
        return (vec![], None);
    };
    let best = install_plan(&g.family, sys, prefs).picks.get(main).cloned();
    let installed = m
        .installed(&g.recipe.id)
        .then(|| m.installed_variants(&g.recipe.id).remove(main))
        .flatten()
        .unwrap_or_default();
    let list = part
        .variants
        .iter()
        .map(|v| {
            let mut forced = g.family.clone();
            if let Some(p) = forced.parts.get_mut(main) {
                p.variants = vec![v.clone()];
            }
            let mut c = store::recipe_candidate(m, &g.recipe, Some(&forced), sys, prefs);
            let picks = install_plan(&forced, sys, prefs).picks;
            c.disk_gb = round2(whole_download(meta, g, &forced, &picks) as f64 / 1e9);
            c.vram_gb = round2(c.vram_gb);
            c.installed = c.installed && installed.contains(&v.id);
            // What Hugging Face says, not the recipe's cautious `false` for a licence OVS cannot read.
            c.license = meta.repo.model.license.clone();
            c.commercial = hub::commercial(c.license.as_deref());
            Version {
                id: v.id.clone(),
                label: label(v.precision).to_string(),
                precision: v.precision,
                size_gb: c.disk_gb,
                download: super::download::of(
                    m,
                    &g.recipe,
                    Some(&forced),
                    sys.gpu.backend(),
                    c.disk_gb - c.there_gb,
                ),
                vram_gb: c.vram_gb,
                verdict: verdict(&c, sys),
            }
        })
        .collect();
    (list, best)
}
