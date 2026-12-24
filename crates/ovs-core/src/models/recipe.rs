//! Recipes: one model = `recipes/<id>/recipe.json` (what it is, what it needs, its form) + `adapter.py`
//! (Open-VFX-Studio-dev specs/2026-12-07-generator-design.md). The same `inputs` drive the studio form and the MCP
//! tool's arguments; [`check_inputs`] is the one place they are checked.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recipe {
    pub id: String,
    pub name: String,
    /// What it makes: `image`, `video`, `audio` or `captions`.
    pub kind: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// One line on what it is good at, for people and agents choosing.
    #[serde(default)]
    pub summary: String,
    /// The same line in Korean, for the Korean UI (the studio picks by language).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_ko: Option<String>,
    /// How to use and prompt it, from its official documentation (with the link): what an agent reads before writing
    /// its inputs. Required for an agent-made model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide: Option<String>,
    pub license: String,
    /// The Hub card's `license_name` (what `license: other` stands for), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license_name: Option<String>,
    pub commercial: bool,
    /// Checked by the OVS team: the agent may install it without asking (spec §5.9).
    #[serde(default)]
    pub reviewed: bool,
    /// GPU memory it needs to run at full speed.
    pub vram_gb: f64,
    /// Where a kind of PC needs another amount: the keys of `platforms` (`"mac": 6`). Read with [`Recipe::vram_on`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vram_gb_on: BTreeMap<String, f64>,
    /// Download size (model files and packages), shown before installing.
    pub disk_gb: f64,
    /// `windows-nvidia`, `linux-nvidia`, `windows-amd`, `linux-amd`, `mac` → works | slower | unsupported | untested.
    #[serde(default)]
    pub platforms: BTreeMap<String, String>,
    pub python: PythonNeeds,
    #[serde(default)]
    pub files: Vec<ModelFiles>,
    /// Files from a GitHub release: of the signed list's entries and OVS's own recipes only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub releases: Vec<super::release::ReleaseFile>,
    pub inputs: Vec<Input>,
    /// `image`, `video`, `audio` or `captions`.
    pub output: String,
    /// The model family (`families/<id>`) whose parts and variants this recipe runs; its `files` then hold only the
    /// files every variant shares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// Run by a generic runner (`runners::RUNNERS`) instead of the folder's `adapter.py`, which may still bring the
    /// model's network for it (`own_network` in the engine's runners).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    /// The Hugging Face repository a runner loads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// The commit it was installed and allowed at; the model always loads at this revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Its download includes Python code that runs on this PC (allowed by the user for this revision).
    #[serde(default)]
    pub remote_code: bool,
    /// Its `adapter.py` may stay loaded between a pipeline's calls: each `generate` gives what it gives in a new
    /// process ([`Recipe::kept_loaded`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_loaded: bool,
    /// `huggingface` for a model installed from a Hugging Face search, `agent` for one the user's agent made; absent
    /// for OVS's own (verified) recipes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// What an entry of the model collection says on top: its job, and its builds per kind of PC ([`super::builds`]).
    #[serde(flatten)]
    pub entry: super::builds::Entry,
    /// The folder the recipe was read from (not in the file).
    #[serde(skip)]
    pub dir: PathBuf,
}

impl Recipe {
    /// The GPU memory it needs on `platform` ([`super::gpu::platform_key`]).
    pub fn vram_on(&self, platform: &str) -> f64 {
        self.vram_gb_on
            .get(platform)
            .copied()
            .unwrap_or(self.vram_gb)
    }

    /// The recipe as it is on `platform`: `vram_gb` is what it needs there.
    pub fn on(mut self, platform: &str) -> Recipe {
        self.vram_gb = self.vram_on(platform);
        self.vram_gb_on.clear();
        self
    }

    /// Whether a pipeline keeps this model's process between its calls: only its own `adapter.py` can say so.
    pub fn kept_loaded(&self) -> bool {
        self.keep_loaded && self.runner.is_none() && self.family.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PythonNeeds {
    #[serde(default)]
    pub packages: Vec<String>,
    /// Needs PyTorch (installed once, matched to the GPU).
    #[serde(default)]
    pub torch: bool,
    /// An agent-made model that needs this PyTorch (built for this GPU); otherwise OVS's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torch_version: Option<String>,
    /// A collection entry with its own environment: the file beside it with every package and its SHA-256.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock: Option<String>,
    /// What the packages of that file weigh on each system (`windows`): in the list only, where the file is not there yet.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub lock_bytes: BTreeMap<String, u64>,
}

/// Files from one Hugging Face repository (`allow`: glob patterns; empty = all).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelFiles {
    pub repo: String,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// The repository is gated: reading and downloading it needs the user's Hugging Face account (and the terms
    /// accepted on the model's page). The gate itself is read from Hugging Face when the model is installed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gated: bool,
    /// File path → SHA-256: checked once downloaded (a collection entry has one for each file).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sha256: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Input {
    pub id: String,
    /// `text`, `choice`, `integer`, `number`, `asset` (an asset id of the project).
    #[serde(rename = "type")]
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// For `asset`: the kinds of asset it takes (`audio`, `video`, `image`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// A choice that trades quality for speed (a Turbo LoRA, fewer steps): the agent asks the user before the first
    /// run, telling them what each option is from `hint`; its default is the model card's quality.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask: bool,
}

/// A full commit id (40 hex digits): what a model's own code is pinned to.
pub fn is_commit(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What a recipe must fit to be used at all.
pub(super) fn check(r: &Recipe) -> Result<(), String> {
    check_vram_on(r)?;
    if r.remote_code && !r.revision.as_deref().is_some_and(is_commit) {
        return Err("runs its own code but has no pinned commit (revision)".into());
    }
    super::release::check(&r.releases)
}

/// `vramGbOn` names kinds of PC OVS knows, each with an amount above 0.
pub(super) fn check_vram_on(r: &Recipe) -> Result<(), String> {
    for (platform, gb) in &r.vram_gb_on {
        if !super::gpu::PLATFORMS.contains(&platform.as_str()) {
            return Err(format!(
                "vramGbOn {platform:?}: use one of {}",
                super::gpu::PLATFORMS.join(", ")
            ));
        }
        if !(gb.is_finite() && *gb > 0.0) {
            return Err(format!(
                "vramGbOn {platform:?}: {gb} GB is not an amount above 0"
            ));
        }
    }
    Ok(())
}

/// The recipe in the folder `dir`, which is named after it.
pub(super) fn load(dir: &Path) -> Result<Recipe, String> {
    let text = std::fs::read_to_string(dir.join("recipe.json")).map_err(|e| e.to_string())?;
    let mut r: Recipe = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if dir.file_name().is_none_or(|n| n.to_string_lossy() != r.id) {
        return Err(format!("id {} does not match its folder", r.id));
    }
    check(&r)?;
    r.dir = dir.to_path_buf();
    Ok(r)
}

/// Every `recipes/<id>/recipe.json` under `dir`, by id; a recipe that does not read is reported, not fatal.
pub fn load_recipes(dir: &Path) -> (Vec<Recipe>, Vec<String>) {
    let mut out = Vec::new();
    let mut errors = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (out, errors);
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    for d in dirs {
        let file = d.join("recipe.json");
        if !file.is_file() {
            continue;
        }
        match load(&d) {
            Ok(r) => out.push(r),
            Err(e) => errors.push(format!("{}: {e}", file.display())),
        }
    }
    (out, errors)
}

/// The inputs checked against the recipe's form: unknown fields refused, required ones present, types and ranges
/// right, defaults filled in. The result is what the engine gets.
pub fn check_inputs(r: &Recipe, given: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    check_form(&r.id, &r.inputs, given)
}

/// [`check_inputs`] against any form (a recipe's or a technique's); `owner` names it in messages.
pub fn check_form(
    owner: &str,
    form: &[Input],
    given: &Map<String, Value>,
) -> Result<Map<String, Value>, String> {
    for k in given.keys() {
        if !form.iter().any(|i| &i.id == k) {
            let known: Vec<&str> = form.iter().map(|i| i.id.as_str()).collect();
            return Err(format!(
                "{owner} has no input {k}; its inputs are {}",
                known.join(", ")
            ));
        }
    }
    let mut out = Map::new();
    for i in form {
        let v = match given.get(&i.id).filter(|v| !v.is_null()) {
            Some(v) => v.clone(),
            None => match &i.default {
                Some(d) => d.clone(),
                None if i.required => return Err(format!("{} needs {}", owner, i.id)),
                None => continue,
            },
        };
        let bad = |what: &str| Err(format!("{}: {} must be {what}", owner, i.id));
        match i.kind.as_str() {
            "text" | "asset" => match v.as_str() {
                Some(s) if !s.trim().is_empty() || !i.required => {}
                Some(_) => return Err(format!("{} needs {}", owner, i.id)),
                None => return bad("text"),
            },
            "choice" => match v.as_str() {
                Some(s) if i.options.iter().any(|o| o == s) => {}
                _ => return bad(&format!("one of {}", i.options.join(", "))),
            },
            "integer" | "number" => {
                let Some(n) = v.as_f64() else {
                    return bad("a number");
                };
                if i.kind == "integer" && n.fract() != 0.0 {
                    return bad("a whole number");
                }
                if i.min.is_some_and(|m| n < m) || i.max.is_some_and(|m| n > m) {
                    return bad(&format!(
                        "between {} and {}",
                        i.min.map_or("any".into(), |m| m.to_string()),
                        i.max.map_or("any".into(), |m| m.to_string())
                    ));
                }
            }
            other => {
                return Err(format!(
                    "{}: input {} has an unknown type {other}",
                    owner, i.id
                ));
            }
        }
        out.insert(i.id.clone(), v);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// What a kind of PC needs can differ (a Mac computes in another precision): the figure of that PC counts there, the
    /// common one everywhere else, and a recipe that says nothing of it is as it was.
    #[test]
    fn the_memory_it_needs_can_differ_by_platform() {
        let mut r = recipe();
        let common = r.vram_gb;
        assert_eq!(r.clone().on("mac"), r);
        r.vram_gb_on = BTreeMap::from([("mac".to_string(), common * 2.0)]);
        assert_eq!(r.vram_on("mac"), common * 2.0);
        assert_eq!(r.vram_on("windows-nvidia"), common);
        // Laid out for a PC it says one figure, and nothing that could be taken for another.
        let mac = r.clone().on("mac");
        assert_eq!((mac.vram_gb, mac.vram_gb_on.len()), (common * 2.0, 0));
        assert_eq!(mac.vram_on("mac"), common * 2.0);
        let pc = r.clone().on("windows-nvidia");
        assert_eq!((pc.vram_gb, pc.vram_gb_on.len()), (common, 0));
    }

    #[test]
    fn a_recipe_with_a_platform_or_an_amount_there_is_not_is_refused() {
        let with = |key: &str, gb: f64| {
            let mut r = recipe();
            r.vram_gb_on = BTreeMap::from([(key.to_string(), gb)]);
            check(&r)
        };
        for key in super::super::gpu::PLATFORMS {
            assert_eq!(with(key, 6.0), Ok(()), "{key}");
        }
        for (key, gb) in [
            ("macos", 6.0),
            ("", 6.0),
            ("mac", 0.0),
            ("mac", -1.0),
            ("mac", f64::NAN),
        ] {
            let e = with(key, gb).unwrap_err();
            assert!(e.contains("vramGbOn"), "{key} {gb}: {e}");
        }
    }

    #[test]
    fn a_code_recipe_without_a_pinned_commit_is_not_loaded() {
        let dir = std::env::temp_dir().join(format!("ovs-recipes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (id, rev) in [
            ("pinned", Some("0123456789abcdef0123456789abcdef01234567")),
            ("loose", None),
        ] {
            std::fs::create_dir_all(dir.join(id)).unwrap();
            let mut v = json!({"id": id, "name": id, "kind": "matte", "license": "MIT", "commercial": true, "vramGb": 1,
                "diskGb": 1, "python": {"packages": []}, "inputs": [], "output": "matte", "runner": "matte",
                "repo": "a/b", "remoteCode": true});
            if let Some(r) = rev {
                v["revision"] = json!(r);
            }
            std::fs::write(dir.join(id).join("recipe.json"), v.to_string()).unwrap();
        }
        let (ok, errors) = load_recipes(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            ok.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["pinned"]
        );
        assert!(
            errors.iter().any(|e| e.contains("pinned commit")),
            "{errors:?}"
        );
    }

    fn recipe() -> Recipe {
        serde_json::from_value(json!({
            "id": "img", "name": "Image", "kind": "image", "license": "Apache-2.0", "commercial": true,
            "vramGb": 16, "diskGb": 30, "python": {"packages": ["diffusers"], "torch": true},
            "inputs": [
                {"id": "prompt", "type": "text", "label": "Prompt", "required": true},
                {"id": "aspect", "type": "choice", "label": "Shape", "options": ["16:9", "1:1"], "default": "16:9"},
                {"id": "steps", "type": "integer", "label": "Steps", "min": 1, "max": 8, "default": 4},
                {"id": "seed", "type": "integer", "label": "Seed"}
            ],
            "output": "image"
        }))
        .unwrap()
    }
    fn m(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn fills_defaults_and_keeps_what_was_given() {
        let out = check_inputs(&recipe(), &m(json!({"prompt": "a cat", "seed": 7}))).unwrap();
        assert_eq!(
            Value::Object(out),
            json!({"prompt": "a cat", "aspect": "16:9", "steps": 4, "seed": 7})
        );
    }

    #[test]
    fn refuses_what_the_form_does_not_allow() {
        let r = recipe();
        for (given, says) in [
            (json!({}), "needs prompt"),
            (json!({"prompt": "  "}), "needs prompt"),
            (json!({"prompt": "x", "aspect": "4:3"}), "one of 16:9, 1:1"),
            (json!({"prompt": "x", "steps": 9}), "between 1 and 8"),
            (json!({"prompt": "x", "steps": 2.5}), "whole number"),
            (json!({"prompt": "x", "colour": "red"}), "no input colour"),
        ] {
            let e = check_inputs(&r, &m(given.clone())).unwrap_err();
            assert!(e.contains(says), "{given}: {e}");
        }
    }

    #[test]
    fn loads_recipes_by_folder_and_reports_broken_ones() {
        let root = std::env::temp_dir().join(format!("ovs-recipes-{}", crate::jobs::random_uuid()));
        let write = |id: &str, body: &str| {
            std::fs::create_dir_all(root.join(id)).unwrap();
            std::fs::write(root.join(id).join("recipe.json"), body).unwrap();
        };
        write("img", &serde_json::to_string(&recipe()).unwrap());
        write("broken", "{ not json");
        write("other", &serde_json::to_string(&recipe()).unwrap()); // id "img" in folder "other"
        let (list, errors) = load_recipes(&root);
        assert_eq!(
            list.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["img"]
        );
        assert_eq!(list[0].dir, root.join("img"));
        assert_eq!(errors.len(), 2, "{errors:?}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
