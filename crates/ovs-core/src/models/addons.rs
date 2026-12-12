//! Add-ons (Open-VFX-Studio-dev plans/2026-12-10-model-engine-stage-2c-add-ons.md, Decisions 2, 3 and 5): small files
//! that change what a model makes: a LoRA (a style or subject), a ControlNet (a control picture) or an IP-Adapter (an
//! image prompt). Each is recorded in `<home>/addons/<id>/addon.json` with its files beside it; the verified list
//! (shipped in `addons/`, and online in `<home>/registry/addons`) names the ones OVS has read, and the signed
//! online list can also block files by SHA-256.
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::Models;
use super::family::Family;

/// What an add-on is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AddonKind {
    Lora,
    Controlnet,
    Ipadapter,
}

/// Every kind.
pub const KINDS: [AddonKind; 3] = [AddonKind::Lora, AddonKind::Controlnet, AddonKind::Ipadapter];

/// Where an add-on came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AddonSource {
    /// On the verified list.
    Verified,
    /// A Hugging Face repository the user (or their agent) picked.
    Huggingface,
    /// A file from the user's own disk.
    File,
}

/// One file of an add-on, relative to its folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddonFile {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}

/// An add-on: the record in `addon.json`, and (minus `installedAt`) a verified entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Addon {
    pub id: String,
    pub name: String,
    pub kind: AddonKind,
    /// The Hugging Face repositories of the models it was made for.
    pub base: Vec<String>,
    pub source: AddonSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Where to read about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    pub files: Vec<AddonFile>,
    /// The LoRA or IP-Adapter weight file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<String>,
    /// An IP-Adapter's image encoder folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoder: Option<String>,
    /// A ControlNet's diffusers class (`_class_name` of its `config.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// A union ControlNet's control modes, in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modes: Option<Vec<String>>,
    #[serde(default = "unknown")]
    pub licence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence_name: Option<String>,
    #[serde(default)]
    pub adult: bool,
    /// Its repository is gated (the user's account must have accepted its terms): a verified entry says so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gated: bool,
    /// Words that call the style up in a prompt.
    #[serde(default)]
    pub trigger: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    /// When it was installed (absent in a verified entry).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_at: Option<i64>,
}

impl Addon {
    /// A union ControlNet (one model, several control modes): the only add-on a run takes a `mode` for.
    pub fn is_union(&self) -> bool {
        self.kind == AddonKind::Controlnet
            && (self
                .class
                .as_deref()
                .is_some_and(|c| c.ends_with("UnionModel"))
                || self.modes.as_ref().is_some_and(|m| !m.is_empty()))
    }
}

fn unknown() -> String {
    "unknown".into()
}

/// Which kinds of add-on a family takes, and for which models they must have been made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonSupport {
    pub base: Vec<String>,
    #[serde(default)]
    pub lora: bool,
    #[serde(default)]
    pub controlnet: bool,
    #[serde(default)]
    pub ipadapter: bool,
}

impl AddonSupport {
    pub fn takes(&self, kind: AddonKind) -> bool {
        match kind {
            AddonKind::Lora => self.lora,
            AddonKind::Controlnet => self.controlnet,
            AddonKind::Ipadapter => self.ipadapter,
        }
    }
}

/// Whether `a` can be used with a family that takes `s`: made for one of its base models (repository ids compare
/// without case), and of a kind it takes. `Err` is `otherBase` or `kindNotTaken`.
pub fn fits(a: &Addon, s: &AddonSupport) -> Result<(), &'static str> {
    let same = |x: &String, y: &String| x.eq_ignore_ascii_case(y);
    if !a.base.iter().any(|b| s.base.iter().any(|c| same(b, c))) {
        return Err("otherBase");
    }
    if !s.takes(a.kind) {
        return Err("kindNotTaken");
    }
    Ok(())
}

/// The id of an add-on from Hugging Face: `hf--<org>--<name>`, with `--<file stem>` when one file of a repository
/// that has several was picked. Lowercase.
pub fn hf_addon_id(repo: &str, file: Option<&str>) -> String {
    let mut id = super::store::hf_id(repo);
    if let Some(f) = file {
        let name = f.rsplit(['/', '\\']).next().unwrap_or(f);
        let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
        let stem: String = stem
            .to_lowercase()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        // Windows drops a folder name's trailing dots and spaces: the id names the folder, so it never ends in one.
        let stem = stem.trim_end_matches(['.', '-', ' ']);
        if !stem.is_empty() {
            id.push_str("--");
            id.push_str(stem);
        }
    }
    id.trim_end_matches(['.', ' ']).to_string()
}

/// Which ControlNet pipeline the engine builds for a family's pipeline and a ControlNet's class: the engine's
/// `CONTROLNET_PIPELINES` (engine/ovs_engine/addons.py), mirrored so a pair the engine cannot build is refused before
/// anything downloads or loads (a test keeps the two the same).
pub const CONTROLNET_PIPELINES: &[(&str, &str, &str)] = &[
    (
        "StableDiffusionXLPipeline",
        "ControlNetModel",
        "StableDiffusionXLControlNetPipeline",
    ),
    (
        "StableDiffusionXLPipeline",
        "ControlNetUnionModel",
        "StableDiffusionXLControlNetUnionPipeline",
    ),
    (
        "StableDiffusionPipeline",
        "ControlNetModel",
        "StableDiffusionControlNetPipeline",
    ),
    (
        "FluxPipeline",
        "FluxControlNetModel",
        "FluxControlNetPipeline",
    ),
    (
        "QwenImagePipeline",
        "QwenImageControlNetModel",
        "QwenImageControlNetPipeline",
    ),
];

/// Whether a ControlNet of `class` can run with a family whose pipeline is `pipeline` (`diffusers:<Class>`, or the
/// class alone). A family that names no pipeline (one written by hand) is left to its own code.
pub fn controlnet_pairs(pipeline: Option<&str>, class: &str) -> bool {
    let Some(p) = pipeline else {
        return true;
    };
    let p = p.strip_prefix("diffusers:").unwrap_or(p);
    CONTROLNET_PIPELINES
        .iter()
        .any(|(fp, c, _)| *fp == p && *c == class)
}

/// The file that holds an online list's blocked hashes, inside `<home>/registry/addons`.
pub const BLOCKED_FILE: &str = "blocked.json";

/// One id or folder name: no separators, no `..`.
pub fn plain_id(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('.') && !s.contains(['/', '\\', ':'])
}

fn hex_of(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A verified entry says it is one, and is pinned: a full commit, every file with its SHA-256 and a size, a base to fit.
fn well_formed(a: &Addon) -> Result<(), String> {
    if a.source != AddonSource::Verified {
        return Err("its source is not \"verified\"".into());
    }
    if !a.revision.as_deref().is_some_and(|r| hex_of(r, 40)) {
        return Err("its revision is not a full commit".into());
    }
    if a.base.is_empty() || a.files.is_empty() {
        return Err("it has no base model or no files".into());
    }
    if let Some(f) = a.files.iter().find(|f| !hex_of(&f.sha256, 64)) {
        return Err(format!("{} has no valid sha256", f.path));
    }
    if let Some(f) = a.files.iter().find(|f| f.bytes == 0) {
        return Err(format!("{} has no size", f.path));
    }
    Ok(())
}

/// The verified entries in `dir` (`<id>.json` each; an entry that does not read is left out).
fn load_verified(dir: &Path) -> Vec<Addon> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut out: Vec<Addon> = rd
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.ends_with(".json") && n != BLOCKED_FILE && !n.starts_with('.')
        })
        .filter_map(|e| {
            let a: Addon = serde_json::from_slice(&std::fs::read(e.path()).ok()?)
                .map_err(|err| {
                    eprintln!(
                        "warning: verified add-on {:?} does not read: {err}",
                        e.path()
                    )
                })
                .ok()?;
            let stem = e
                .file_name()
                .to_string_lossy()
                .trim_end_matches(".json")
                .to_string();
            if a.id != stem || !plain_id(&a.id) {
                return None;
            }
            if let Err(why) = well_formed(&a) {
                eprintln!("warning: verified add-on {} left out: {why}", a.id);
                return None;
            }
            Some(a)
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

impl Models {
    /// The add-ons installed here (`<home>/addons/<id>/addon.json`), by id. A folder that is still being filled
    /// (its name starts with `.`), has no record, has one that does not read, or whose record names another id is
    /// left out.
    pub fn installed_addons(&self) -> Vec<Addon> {
        let Ok(rd) = std::fs::read_dir(self.paths.addons()) else {
            return vec![];
        };
        let mut out: Vec<Addon> = rd
            .flatten()
            .filter(|e| e.path().is_dir() && !e.file_name().to_string_lossy().starts_with('.'))
            .filter_map(|e| {
                let a: Addon =
                    serde_json::from_slice(&std::fs::read(e.path().join("addon.json")).ok()?)
                        .ok()?;
                (a.id == e.file_name().to_string_lossy()).then_some(a)
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// The installed add-on `id`.
    pub fn addon(&self, id: &str) -> Option<Addon> {
        if !plain_id(id) {
            return None;
        }
        self.installed_addons().into_iter().find(|a| a.id == id)
    }

    /// The verified list: what the signed online list brought, then what the app shipped; the first of an id wins.
    pub fn verified_addons(&self) -> Vec<Addon> {
        let mut out: Vec<Addon> = Vec::new();
        for dir in [self.paths.registry_addons(), self.addons_dir.clone()] {
            for a in load_verified(&dir) {
                if !out.iter().any(|o| o.id == a.id) {
                    out.push(a);
                }
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// The files the online list blocks: `(sha256 lowercase, why)`. Nothing is blocked until a list says so.
    pub fn blocked(&self) -> Vec<(String, String)> {
        #[derive(Deserialize)]
        struct B {
            sha256: String,
            #[serde(default)]
            why: String,
        }
        let f = self.paths.registry_addons().join(BLOCKED_FILE);
        let Ok(bytes) = std::fs::read(&f) else {
            return vec![];
        };
        serde_json::from_slice::<Vec<B>>(&bytes)
            .map_err(|e| eprintln!("error: the blocked list {f:?} does not read: {e}"))
            .unwrap_or_default()
            .into_iter()
            .map(|b| (b.sha256.to_lowercase(), b.why))
            .collect()
    }

    /// Why `a` may not be used: one of its files is on the blocked list.
    pub fn addon_is_blocked(&self, a: &Addon) -> Option<String> {
        let blocked = self.blocked();
        a.files.iter().find_map(|f| {
            let h = f.sha256.to_lowercase();
            blocked
                .iter()
                .find(|(s, _)| *s == h)
                .map(|(_, why)| why.clone())
        })
    }

    /// What `family` takes: its own `addons`, else derived from its pipeline and its recipe's repository
    /// ([`super::generated::addon_support_for`]); a family with neither takes nothing. A generated family's kinds are
    /// always the pipeline table's as it is now (what it wrote when it was made may be stale); its stored `base` is
    /// kept.
    pub fn addon_support(&self, family: &Family) -> AddonSupport {
        let recipe = self
            .recipes()
            .into_iter()
            .find(|r| r.family.as_deref() == Some(family.id.as_str()));
        // An agent-made family runs its own code, which OVS has not taught to apply add-ons: it takes none, whatever
        // its family.json says.
        if recipe
            .as_ref()
            .is_some_and(super::agent_family::made_by_agent)
        {
            return AddonSupport {
                base: vec![],
                lora: false,
                controlnet: false,
                ipadapter: false,
            };
        }
        let class = family
            .pipeline
            .as_deref()
            .and_then(|p| p.strip_prefix("diffusers:"))
            .unwrap_or("");
        if let Some(s) = &family.addons {
            if !family.generated {
                return s.clone();
            }
            return AddonSupport {
                base: s.base.clone(),
                ..super::generated::addon_support_for(class, "")
            };
        }
        let repo = recipe.and_then(|r| r.repo).or_else(|| {
            family
                .parts
                .values()
                .find(|p| p.role == super::family::Role::Denoiser)
                .and_then(|p| p.variants.first())
                .map(|v| v.files.repo.clone())
        });
        super::generated::addon_support_for(class, repo.as_deref().unwrap_or(""))
    }

    /// Whether `family` is one the user's agent made (whose code takes no add-ons).
    pub fn family_made_by_agent(&self, family: &Family) -> bool {
        self.recipes().into_iter().any(|r| {
            r.family.as_deref() == Some(family.id.as_str())
                && super::agent_family::made_by_agent(&r)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_never_end_in_a_dot_or_space() {
        // Windows strips a folder name's trailing dots and spaces, so an id that ended in one would not match its folder.
        assert_eq!(
            hf_addon_id("acme/many", Some("style v1..safetensors")),
            "hf--acme--many--style-v1"
        );
        assert_eq!(
            hf_addon_id("acme/many", Some("sub/odd. .safetensors")),
            "hf--acme--many--odd"
        );
        assert_eq!(
            hf_addon_id("acme/many", Some("...safetensors")),
            "hf--acme--many"
        );
        assert_eq!(
            hf_addon_id("acme/many", Some("pixel_v2.safetensors")),
            "hf--acme--many--pixel_v2"
        );
        assert_eq!(hf_addon_id("acme/name.", None), "hf--acme--name");
    }

    /// The engine's table (engine/ovs_engine/addons.py `CONTROLNET_PIPELINES`) and this one list the same pairs.
    #[test]
    fn controlnet_table_is_the_engines() {
        let py = include_str!("../../../../engine/ovs_engine/addons.py");
        let start = py
            .find("CONTROLNET_PIPELINES: dict")
            .expect("the engine's table");
        let body = &py[start..];
        let body = &body[..body.find("\n}").expect("the table's end")];
        let quoted = |s: &str| -> Vec<String> {
            s.split('"')
                .skip(1)
                .step_by(2)
                .map(str::to_string)
                .collect()
        };
        let mut engine: Vec<(String, String, String)> = body
            .lines()
            .filter(|l| l.trim_start().starts_with("(\""))
            .map(|l| {
                let q = quoted(l);
                assert_eq!(q.len(), 3, "{l}");
                (q[0].clone(), q[1].clone(), q[2].clone())
            })
            .collect();
        let mut ours: Vec<(String, String, String)> = CONTROLNET_PIPELINES
            .iter()
            .map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
            .collect();
        engine.sort();
        ours.sort();
        assert!(!engine.is_empty());
        assert_eq!(ours, engine);
    }

    #[test]
    fn controlnet_pairs_by_the_table() {
        assert!(controlnet_pairs(
            Some("diffusers:StableDiffusionXLPipeline"),
            "ControlNetUnionModel"
        ));
        assert!(!controlnet_pairs(
            Some("diffusers:StableDiffusionXLPipeline"),
            "FluxControlNetModel"
        ));
        assert!(!controlnet_pairs(
            Some("StableDiffusionXLPipeline"),
            "SD3ControlNetModel"
        ));
        // A hand-written family names no pipeline: its own code decides.
        assert!(controlnet_pairs(None, "ControlNetModel"));
    }
}
