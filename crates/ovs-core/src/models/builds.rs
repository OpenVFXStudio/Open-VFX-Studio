//! One entry of the model collection for many kinds of PC (spec: Open-VFX-Studio-dev
//! specs/2026-12-23-model-connections-design.md). What every PC shares is the recipe itself; `builds` holds, per kind
//! of card, only what differs there and what is known: tried (by whom does not matter: when, on what, how long), not
//! tried, or does not run and why. The core lays the build of this PC over the shared part ([`for_pc`]) and from then
//! on sees one plain recipe, so an install fetches that build's files and packages only. A recipe without `builds`
//! (OVS's own, a Hugging Face model's, an agent's) passes through unchanged.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::gpu::{Gpu, platform_key};
use super::recipe::{ModelFiles, PythonNeeds, Recipe};

/// What models run on, by PyTorch's names: NVIDIA, AMD, Intel, Apple, and no card. An entry speaks of each; a build is
/// for one of these, or for one on one system (`linux-rocm`). One this OVS does not know is passed over, so a later OVS
/// can have more. `scripts/collection.mjs` has the same list.
pub const RUNS_ON: [&str; 5] = ["cuda", "rocm", "xpu", "mps", "cpu"];

/// The jobs of OVS that a model can do for it, and the version of what each asks (its inputs and output) this OVS
/// speaks. An entry made for another version is left out. `scripts/collection.mjs` has the same table.
pub const JOBS: [(&str, u32); 6] = [
    ("clean-sound", 1),
    ("track-points", 1),
    ("remove-object", 1),
    ("cut-out", 1),
    ("upscale-video", 1),
    ("frames-between", 1),
];

/// What a recipe of the collection says beyond a plain one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// The job of OVS it does, by that job's rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<JobOf>,
    /// The oldest OVS that reads and runs it (`0.2.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_ovs: Option<String>,
    /// By what they run on ([`RUNS_ON`]), or that on one system (`windows-cuda`): the narrower one wins. Empty once
    /// this PC's was laid over the recipe.
    #[serde(default, skip_serializing)]
    pub builds: BTreeMap<String, Build>,
    /// This PC's build, once chosen.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub build: Option<Here>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobOf {
    pub id: String,
    pub contract: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Tried,
    NotTried,
    DoesNotRun,
}

/// One run on a real PC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tried {
    /// The day (`2026-12-23`).
    pub date: String,
    /// `windows`, `linux` or `macos`: a run on one says nothing of another.
    pub system: String,
    pub card: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    /// The piece of work it was given.
    pub work: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// What was not written down at the time (a record from before the collection).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One kind of PC: its state, and only what differs from the shared part. A field that is there replaces the shared
/// one whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Build {
    pub state: State,
    #[serde(default)]
    pub tried: Vec<Tried>,
    /// `does-not-run`: why.
    #[serde(default)]
    pub why: Option<String>,
    /// What to know before using it there.
    #[serde(default)]
    pub limits: Option<String>,
    #[serde(default)]
    pub files: Option<Vec<ModelFiles>>,
    #[serde(default)]
    pub python: Option<PythonNeeds>,
    /// Its own adapter file, beside `recipe.json` (`adapter-cpu.py`).
    #[serde(default)]
    pub adapter: Option<String>,
    #[serde(default)]
    pub vram_gb: Option<f64>,
    #[serde(default)]
    pub disk_gb: Option<f64>,
    /// Handed to the adapter (`ovs_engine.util.build_settings()`).
    #[serde(default)]
    pub settings: Option<Value>,
}

/// The build this PC gets.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Here {
    /// Its name in the entry; empty when the entry has none for this PC.
    pub key: String,
    /// The state on this PC: tried only when it was tried on this system.
    pub state: State,
    /// The newest run on this system, else the newest one anywhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tried: Option<Tried>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limits: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adapter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<Value>,
}

/// What a PC's models run on. The engine has PyTorch for NVIDIA, Apple Silicon and the CPU: a PC with an AMD or Intel
/// card takes the CPU's build until [`Gpu::backend`] says `rocm` or `xpu`.
fn runs_on(os: &str, gpu: &Gpu) -> &'static str {
    match os {
        "macos" => "mps",
        _ => gpu.backend(),
    }
}

/// `r` with the build of a PC with `os` and `gpu` laid over it. A recipe without builds, or one that has its build
/// already, is returned as it is.
pub fn for_pc(r: Recipe, os: &str, gpu: &Gpu) -> Recipe {
    let on = runs_on(os, gpu);
    let narrow = format!("{os}-{on}");
    let key = if r.entry.builds.contains_key(&narrow) {
        narrow
    } else {
        on.to_string()
    };
    with_build(r, &key, os, &platform_key(os, gpu))
}

/// `r` with its build `key`, on the system `os`; `platform` is what the verdict calls this PC ([`platform_key`]).
pub fn with_build(r: Recipe, key: &str, os: &str, platform: &str) -> Recipe {
    // No PC in mind (two versions of an entry are compared): what it says of each stays.
    let mut r = if platform.is_empty() {
        r
    } else {
        r.on(platform)
    };
    if r.entry.builds.is_empty() {
        return r;
    }
    let mut builds = std::mem::take(&mut r.entry.builds);
    let Some(b) = builds.remove(key) else {
        r.entry.build = Some(Here {
            key: String::new(),
            state: State::DoesNotRun,
            tried: None,
            why: Some("Its entry says nothing of this kind of PC.".into()),
            limits: None,
            adapter: None,
            settings: None,
        });
        r.platforms = BTreeMap::from([(platform.to_string(), "unsupported".to_string())]);
        return r;
    };
    let newest = |here: bool| {
        b.tried
            .iter()
            .filter(|t| !here || t.system == os)
            .max_by(|x, y| x.date.cmp(&y.date))
            .cloned()
    };
    let (mine, any) = (newest(true), newest(false));
    let state = match b.state {
        State::Tried if mine.is_none() => State::NotTried,
        s => s,
    };
    let word = match (state, platform.ends_with("-none")) {
        (State::Tried, false) => "works",
        (State::Tried, true) => "slower",
        (State::NotTried, _) => "untested",
        (State::DoesNotRun, _) => "unsupported",
    };
    r.platforms = BTreeMap::from([(platform.to_string(), word.to_string())]);
    if let Some(files) = b.files {
        r.files = files;
    }
    if let Some(python) = b.python {
        r.python = python;
    }
    r.vram_gb = b.vram_gb.unwrap_or(r.vram_gb);
    r.disk_gb = b.disk_gb.unwrap_or(r.disk_gb);
    r.entry.build = Some(Here {
        key: key.to_string(),
        state,
        tried: mine.or(any),
        why: b.why,
        limits: b.limits,
        adapter: b.adapter,
        settings: b.settings,
    });
    r
}

/// An entry of the collection with its own `adapter.py`: it gets a Python environment of its own, with exactly the
/// packages its lock names, and runs offline. One that a runner or a family of the engine runs shares the engine's.
pub fn own_env(r: &Recipe) -> bool {
    (r.entry.build.is_some() || !r.entry.builds.is_empty())
        && r.runner.is_none()
        && r.family.is_none()
}

/// The adapter file of this PC's build.
pub fn adapter_file(r: &Recipe) -> &str {
    r.entry
        .build
        .as_ref()
        .and_then(|b| b.adapter.as_deref())
        .filter(|f| super::registry::plain(f))
        .unwrap_or("adapter.py")
}

/// Why this OVS leaves an entry out, when it does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeftOut {
    pub id: String,
    /// The OVS version it needs, when that is the reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_ovs: Option<String>,
}

/// Whether OVS `version` runs what `needs_ovs` and `job` ask for: `None` when it does.
pub fn left_out(
    id: &str,
    needs_ovs: Option<&str>,
    job: Option<&JobOf>,
    version: &str,
) -> Option<LeftOut> {
    if let Some(needs) = needs_ovs.filter(|n| !at_least(version, n)) {
        return Some(LeftOut {
            id: id.into(),
            needs_ovs: Some(needs.into()),
        });
    }
    // A job made by other rules, or one this OVS does not have, would be called with inputs it does not know.
    let speaks = job.is_none_or(|j| JOBS.contains(&(j.id.as_str(), j.contract)));
    (!speaks).then(|| LeftOut {
        id: id.into(),
        needs_ovs: None,
    })
}

/// Version `have` is `needs` or newer, by the numbers between the dots. A `needs` that is no version is never met.
fn at_least(have: &str, needs: &str) -> bool {
    let nums = |s: &str| -> Option<Vec<u64>> {
        s.split(['-', '+'])
            .next()?
            .split('.')
            .map(|p| p.parse().ok())
            .collect()
    };
    match (nums(have), nums(needs)) {
        (Some(mut h), Some(mut n)) => {
            let len = h.len().max(n.len());
            h.resize(len, 0);
            n.resize(len, 0);
            h >= n
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn gpu(vendor: &str) -> Gpu {
        Gpu {
            vendor: vendor.into(),
            name: vendor.into(),
            vram_gb: 16.0,
        }
    }

    fn entry(builds: Value) -> Recipe {
        serde_json::from_value(json!({
            "id": "m", "name": "M", "kind": "audio", "license": "MIT", "commercial": true, "vramGb": 8, "diskGb": 3,
            "python": {"torch": true, "packages": ["numpy"]}, "inputs": [], "output": "audio",
            "files": [{"repo": "a/b", "revision": "c1", "allow": ["big.safetensors"]}],
            "platforms": {"windows-nvidia": "works"},
            "builds": builds,
        }))
        .unwrap()
    }

    fn ran(system: &str) -> Value {
        json!({"date": "2026-12-23", "system": system, "card": "RTX", "work": "10 s"})
    }

    #[test]
    fn a_recipe_without_builds_is_unchanged() {
        let mut r = entry(json!({}));
        r.entry = Entry::default();
        assert_eq!(for_pc(r.clone(), "windows", &gpu("nvidia")), r);
    }

    /// What a build says it needs wins over the shared part's word for that kind of PC.
    #[test]
    fn the_memory_of_a_kind_of_pc_holds_where_its_build_says_none() {
        let mut r = entry(json!({
            "cuda": {"state": "tried", "tried": [ran("windows")]},
            "cpu": {"state": "not-tried", "vramGb": 2},
        }));
        r.vram_gb_on = BTreeMap::from([
            ("windows-nvidia".to_string(), 5.0),
            ("windows-none".to_string(), 7.0),
        ]);
        let (n, c) = (
            for_pc(r.clone(), "windows", &gpu("nvidia")),
            for_pc(r.clone(), "windows", &gpu("none")),
        );
        assert_eq!((n.vram_gb, c.vram_gb), (5.0, 2.0));
        // Without a PC in mind nothing of it is lost: an update that changes only this is seen as one.
        assert_eq!(
            with_build(r.clone(), "cuda", "windows", "").vram_gb_on,
            r.vram_gb_on
        );
    }

    #[test]
    fn a_pc_gets_its_own_build_and_nothing_of_the_others() {
        let r = entry(json!({
            "cuda": {"state": "tried", "tried": [ran("windows")]},
            "cpu": {"state": "not-tried", "vramGb": 2, "adapter": "adapter-cpu.py", "settings": {"tile": 256},
                "files": [{"repo": "a/b", "revision": "c1", "allow": ["small.onnx"]}],
                "python": {"packages": ["onnxruntime"]}},
        }));
        let n = for_pc(r.clone(), "windows", &gpu("nvidia"));
        assert_eq!(n.files[0].allow, ["big.safetensors"]);
        assert_eq!((n.vram_gb, adapter_file(&n)), (8.0, "adapter.py"));
        assert_eq!(n.platforms["windows-nvidia"], "works");
        assert!(n.entry.builds.is_empty());
        let c = for_pc(r, "windows", &gpu("none"));
        assert_eq!(c.files[0].allow, ["small.onnx"]);
        assert_eq!(c.python.packages, ["onnxruntime"]);
        assert!(!c.python.torch);
        // What it does not say is the shared one's.
        assert_eq!((c.vram_gb, c.disk_gb), (2.0, 3.0));
        assert_eq!(adapter_file(&c), "adapter-cpu.py");
        let b = c.entry.build.unwrap();
        assert_eq!((b.key.as_str(), b.state), ("cpu", State::NotTried));
        assert_eq!(b.settings, Some(json!({"tile": 256})));
        assert_eq!(c.platforms["windows-none"], "untested");
    }

    #[test]
    fn the_build_of_a_system_wins_over_the_cards() {
        let r = entry(json!({
            "cuda": {"state": "tried", "tried": [ran("windows")]},
            "linux-cuda": {"state": "does-not-run", "why": "No wheel."},
        }));
        let l = for_pc(r.clone(), "linux", &gpu("nvidia"));
        assert_eq!(l.entry.build.unwrap().why.as_deref(), Some("No wheel."));
        assert_eq!(l.platforms["linux-nvidia"], "unsupported");
        assert_eq!(
            for_pc(r, "windows", &gpu("nvidia"))
                .entry
                .build
                .unwrap()
                .key,
            "cuda"
        );
    }

    #[test]
    fn a_run_on_windows_does_not_count_on_linux() {
        let r = entry(json!({"cuda": {"state": "tried", "tried": [ran("windows")]}}));
        let l = for_pc(r, "linux", &gpu("nvidia"));
        assert_eq!(l.platforms["linux-nvidia"], "untested");
        let b = l.entry.build.unwrap();
        assert_eq!(b.state, State::NotTried);
        assert_eq!(b.tried.unwrap().system, "windows");
    }

    #[test]
    fn amd_and_intel_take_the_cpu_build_until_the_engine_knows_them() {
        let r = entry(json!({
            "rocm": {"state": "not-tried"}, "xpu": {"state": "not-tried"},
            "cpu": {"state": "tried", "tried": [ran("windows")]},
        }));
        for vendor in ["amd", "intel"] {
            let p = for_pc(r.clone(), "windows", &gpu(vendor));
            assert_eq!(p.entry.build.unwrap().key, "cpu");
            assert_eq!(p.platforms["windows-none"], "slower");
        }
    }

    #[test]
    fn a_pc_the_entry_does_not_mention_cannot_install_it() {
        let r = entry(json!({"cuda": {"state": "not-tried"}}));
        let c = for_pc(r, "windows", &gpu("none"));
        assert_eq!(c.entry.build.unwrap().state, State::DoesNotRun);
        assert_eq!(c.platforms["windows-none"], "unsupported");
    }

    #[test]
    fn an_entry_for_a_newer_ovs_or_another_contract_is_left_out() {
        let job = |id: &str, contract| JobOf {
            id: id.into(),
            contract,
        };
        assert_eq!(left_out("m", Some("0.2.0"), None, "0.2.0"), None);
        assert_eq!(left_out("m", Some("0.2"), None, "0.10.1"), None);
        assert_eq!(
            left_out("m", Some("0.10.0"), None, "0.2.9"),
            Some(LeftOut {
                id: "m".into(),
                needs_ovs: Some("0.10.0".into())
            })
        );
        assert!(left_out("m", Some("soon"), None, "9.0.0").is_some());
        assert_eq!(
            left_out("m", None, Some(&job("clean-sound", 1)), "0.2.0"),
            None
        );
        assert!(left_out("m", None, Some(&job("clean-sound", 2)), "0.2.0").is_some());
        assert!(left_out("m", None, Some(&job("wash-car", 1)), "0.2.0").is_some());
    }

    #[test]
    fn only_an_entry_with_its_own_adapter_has_its_own_environment() {
        let mut r = entry(json!({"cuda": {"state": "not-tried"}}));
        assert!(own_env(&r));
        r.runner = Some("matte".into());
        assert!(!own_env(&r));
        assert!(!own_env(&Recipe {
            runner: None,
            entry: Entry::default(),
            ..r
        }));
    }
}
