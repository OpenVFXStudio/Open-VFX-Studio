//! The generator (Open-VFX-Studio-dev specs/2026-12-07-generator-design.md): free open models run on the user's GPU,
//! installed in one click into `<OVS home>`, used from the studio's Generate tab or by the agent (MCP).
//!
//! - [`recipe`]: the recipe format and the form check.
//! - [`gpu`]: this PC's GPU and whether a recipe fits it.
//! - [`install`]: OVS's own `uv`, the Python environment with a GPU-matched PyTorch, packages and model files.
//! - [`generate`]: one job; a family recipe runs in the long-lived engine ([`engine`]), any other in its own engine
//!   process (`python -m ovs_engine generate`); its files made project media.
//! - [`engine`]: the engine the core keeps for family recipes, handing the GPU over between jobs.
pub mod addon_install;
pub mod addon_store;
pub mod addons;
pub mod again;
pub mod agent;
pub mod agent_family;
pub(crate) mod allowed;
pub mod between;
pub mod builds;
mod caption_times;
pub(crate) mod captions;
pub mod checked;
pub mod collection;
pub mod contract;
pub mod documents;
pub mod download;
pub mod engine;
pub mod family;
pub mod family_rules;
pub mod folder;
pub mod folder_gate;
pub mod folder_look;
pub mod folder_move;
pub mod folder_remove;
pub mod folder_routes;
pub mod generate;
pub mod generated;
pub mod gpu;
pub mod hub;
pub mod inspect;
pub mod install;
pub mod kept;
pub mod list;
pub mod locks;
pub mod notes;
mod once;
pub mod pictures;
pub mod points;
pub(crate) mod reads;
pub mod recipe;
pub mod recipe_card;
pub mod registry;
pub mod release;
pub mod routes;
pub mod runners;
pub mod said;
mod sha1;
pub mod speed;
pub mod storage;
pub mod store;
pub mod sysinfo;
pub mod trial;
mod upscale_try;
pub mod variants;
pub mod verdict;
pub mod work;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use tokio::sync::OnceCell;

use crate::agent_install::Fetch;
use crate::process::{SpawnSpec, Spawner, Stream, run_to_end, spawn_with};
use gpu::Gpu;
use recipe::Recipe;

/// Where the generator keeps its things, all under the OVS home (removed with it; nothing on the system) but for the
/// downloads, which the person may have moved ([`folder`]).
#[derive(Debug, Clone)]
pub struct Paths {
    pub home: PathBuf,
}

impl Paths {
    pub fn uv_dir(&self) -> PathBuf {
        self.home.join("runtime").join("uv")
    }
    pub fn uv(&self) -> PathBuf {
        self.uv_dir()
            .join(if cfg!(windows) { "uv.exe" } else { "uv" })
    }
    pub fn engine(&self) -> PathBuf {
        self.home.join("engine")
    }
    /// The one Python environment v1's recipes share.
    pub fn env(&self) -> PathBuf {
        self.engine().join("env")
    }
    pub fn python(&self) -> PathBuf {
        Paths::python_in(&self.env())
    }
    /// What OVS and agents wrote about models (recipes, families, guides, agent-made models). The model files are in
    /// [`Paths::hf`].
    pub fn models(&self) -> PathBuf {
        self.home.join("models")
    }
    /// Where the downloads are.
    pub fn downloads(&self) -> folder::Layout {
        folder::place(&self.home).layout(&self.home)
    }
    /// Model files (the Hugging Face cache layout, `HF_HOME`).
    pub fn hf(&self) -> PathBuf {
        self.downloads().hf
    }
    /// The folder of one repository's files in [`Paths::hf`].
    pub fn repo_dir(&self, repo: &str) -> PathBuf {
        self.hf()
            .join("hub")
            .join(format!("models--{}", repo.replace('/', "--")))
    }
    /// How to prompt each model, as agents saved it from its documentation: `<id>.md`.
    pub fn guides(&self) -> PathBuf {
        self.models().join("guides")
    }
    /// Recipes generated for models installed from Hugging Face.
    pub fn generated_recipes(&self) -> PathBuf {
        self.models().join("recipes")
    }
    /// Families made on this PC (generated from a Hugging Face repository, or made by the user's agent), beside the
    /// shipped ones: `<id>/family.json` and `family.py`.
    pub fn home_families(&self) -> PathBuf {
        self.models().join("families")
    }
    /// An agent-made model's own Python environment.
    pub fn model_env(&self, id: &str) -> PathBuf {
        self.envs().join(id)
    }
    /// The agent-made models' own Python environments. They stay in the home: they have absolute paths in them and
    /// share their files with uv's cache.
    pub fn envs(&self) -> PathBuf {
        self.home.join("envs")
    }
    /// The python of the environment `env`.
    pub fn python_in(env: &Path) -> PathBuf {
        if cfg!(windows) {
            env.join("Scripts").join("python.exe")
        } else {
            env.join("bin").join("python")
        }
    }
    /// Models the user's agent made to run here (`agent`): `<id>/next/` and `<id>/working/`.
    pub fn agent_models(&self) -> PathBuf {
        self.models().join("agent")
    }
    /// The verified online list, as last fetched and checked.
    pub fn registry_recipes(&self) -> PathBuf {
        self.home.join("registry").join("recipes")
    }
    /// Newer versions of installed models of that list, waiting for the user to take them ([`collection`]).
    pub fn registry_newer(&self) -> PathBuf {
        self.home.join("registry").join("newer")
    }
    /// Installed add-ons (LoRA, ControlNet, IP-Adapter): `<id>/addon.json` with the files beside it.
    pub fn addons(&self) -> PathBuf {
        self.downloads().addons
    }
    /// The verified add-ons of the online list, as last fetched and checked (`<id>.json` each), and its blocked
    /// hashes (`blocked.json`).
    pub fn registry_addons(&self) -> PathBuf {
        self.home.join("registry").join("addons")
    }
    /// `<id>.json` once a recipe is installed.
    pub fn marker(&self, id: &str) -> PathBuf {
        self.downloads().installed.join(format!("{id}.json"))
    }
    /// Whether model `id` may have files here: its marker is there, or cannot be asked for. For deleting what no model
    /// uses; whether it can run is [`Models::installed`].
    pub(crate) fn marked(&self, id: &str) -> bool {
        !matches!(std::fs::symlink_metadata(self.marker(id)), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    }
    /// The environment every `uv` and engine process gets: their files stay where OVS keeps them.
    pub fn env_vars(&self) -> Vec<(String, String)> {
        let s = |p: PathBuf| p.to_string_lossy().to_string();
        vec![
            (
                "UV_PYTHON_INSTALL_DIR".into(),
                s(self.engine().join("python")),
            ),
            ("UV_CACHE_DIR".into(), s(self.engine().join("cache"))),
            ("UV_PYTHON_PREFERENCE".into(), "only-managed".into()),
            // No `uv.toml`, the user's or one in a folder above: packages come from where OVS says.
            ("UV_NO_CONFIG".into(), "1".into()),
            ("HF_HOME".into(), s(self.hf())),
            // Copies of the code of models, which Python runs: in the home, wherever the models are ([`checked`]).
            ("HF_MODULES_CACHE".into(), s(self.engine().join("modules"))),
            // Python's copies of the code it runs, too, never beside the engine: that lies in the installed app, and a file more
            // there breaks the app's signature on a Mac.
            (
                "PYTHONPYCACHEPREFIX".into(),
                s(self.engine().join("pycache")),
            ),
            ("HF_HUB_DISABLE_TELEMETRY".into(), "1".into()),
            // Each repository's files in its own folder, where OVS measures, checks, moves and deletes them: not in a
            // store beside them (`hub/blobs`), which nothing but that library empties.
            ("HF_HUB_DISABLE_SHARED_BLOBS".into(), "1".into()),
            // Never a token Hugging Face's own tools saved (OVS reads none): only the download step is handed one.
            ("HF_HUB_DISABLE_IMPLICIT_TOKEN".into(), "1".into()),
            ("PYTHONUTF8".into(), "1".into()),
            ("PYTHONUNBUFFERED".into(), "1".into()),
        ]
    }
}

/// The settings for uv and pip among the variables `names` (another index, extra constraints, another list of Pythons).
fn uv_settings(names: impl Iterator<Item = std::ffi::OsString>) -> Vec<std::ffi::OsString> {
    names
        .filter(|n| {
            let n = n.to_string_lossy().to_uppercase();
            n.starts_with("UV_") || n.starts_with("PIP_")
        })
        .collect()
}

impl Paths {
    /// `spec` with [`Paths::env_vars`], and without what the user's own shell may have set: a setting for uv or pip
    /// ([`uv_settings`]), or a Hugging Face token or endpoint. An OVS process uses only the token OVS hands it (`HF_TOKEN`,
    /// set on the download step after this), and that token must go to huggingface.co, the host OVS checked it with,
    /// never to a mirror `HF_ENDPOINT` names.
    pub fn apply_env(&self, spec: SpawnSpec) -> SpawnSpec {
        let mut spec = spec.uses_models(&self.home);
        for k in uv_settings(std::env::vars_os().map(|(k, _)| k)) {
            spec = spec.env_remove(k);
        }
        for (k, v) in self.env_vars() {
            spec = spec.env(k, v);
        }
        spec.env_remove("HF_TOKEN")
            .env_remove("HUGGING_FACE_HUB_TOKEN")
            .env_remove("HF_ENDPOINT")
    }
}

/// The repository a model is from: that of its first files.
pub fn makers_repo(r: &Recipe) -> Option<&str> {
    r.files
        .first()
        .map(|f| f.repo.as_str())
        .filter(|r| store::plain_repo(r))
}

/// A recipe as the studio and the agent see it: the recipe, whether it is installed, and whether it fits this PC.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    #[serde(flatten)]
    pub recipe: Recipe,
    pub installed: bool,
    /// It is in the models' folder, not checked yet ([`Models::unchecked`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unchecked: bool,
    /// Not installed: what an install fetches on this PC.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download: Option<download::Download>,
    /// `fits`, `tight`, `tooBig`, `cpu` or `unsupported` (see [`gpu::fit`]).
    pub fit: &'static str,
    /// An agent-made model: `working`, or `notWorkingYet` (with the last try's error).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_state: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_error: Option<String>,
    /// An agent-made model whose adapter loads a decoder in half precision: what to change ([`agent::note_of`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Of an installed entry of the collection with code of its own: that file, for an agent asked to mend it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adapter_file: Option<String>,
    /// Never seen working on this kind of PC, and what its test said, if it failed ([`trial::start`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub can_try: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trial_error: Option<String>,
    /// A family model: which kinds of add-on it takes and for which base models (`addons.lora` and so on).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub addons: Option<addons::AddonSupport>,
    /// What its licence allows, from OVS's one table (the studio shows this; it never works one out itself).
    pub label: crate::licence::Label,
    /// A detector that makes control maps (`make_control_map`), not media: `generate` refuses it (stage 2d).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub control_detector: bool,
    /// How to prompt it, from its official documentation, as an agent saved it (`set_model_guide`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_notes: Option<String>,
    /// All an agent saved about it from its maker's documents, `promptNotes` among it as `prompting` ([`notes`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<notes::Notes>,
    /// An agent-made family written by older model rules: what each newer version added ([`family_rules::behind`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules_behind: Vec<&'static str>,
    /// How fast it ran last on this PC (seconds per step, at what size): [`speed::of`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<speed::Speed>,
}

pub struct Models {
    pub recipes_dir: PathBuf,
    /// Shipped model families (`families/`): by default beside `recipes_dir`, as in the dev checkout and the installer.
    pub families_dir: PathBuf,
    /// Shipped verified add-ons (`addons/<id>.json`): beside `recipes_dir` too.
    pub addons_dir: PathBuf,
    /// The engine's Python package (`engine/`, holding `ovs_engine`).
    pub engine_src: PathBuf,
    pub paths: Paths,
    pub spawner: Arc<dyn Spawner>,
    pub fetch: Arc<dyn Fetch>,
    /// The long-lived engine family recipes run in; other GPU work asks it to make room first.
    pub engines: Arc<engine::Engines>,
    /// `None`: read `nvidia-smi` once.
    gpu: OnceCell<Gpu>,
    /// Tests fix the PC's specs here.
    system_override: std::sync::Mutex<Option<sysinfo::SystemInfo>>,
    /// The system models are chosen for ([`Models::place`]).
    place: std::sync::Mutex<sysinfo::Place>,
    /// Hugging Face repositories read recently (search results need each one's files), for a few minutes.
    pub(crate) hub_cache:
        std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, hub::HfRepo)>>,
    /// Add-on searches and preview pictures read recently ([`addon_store`]), for a few minutes.
    pub(crate) addon_search_cache: std::sync::Mutex<
        std::collections::HashMap<String, (std::time::Instant, Vec<hub::HfModel>)>,
    >,
    /// Add-on searches that failed recently (key, when, why): not asked again for a minute.
    pub(crate) addon_search_failed:
        std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, String)>>,
    pub(crate) preview_cache:
        std::sync::Mutex<std::collections::HashMap<String, addon_store::Preview>>,
    /// What Hugging Face said about repositories inspected recently ([`inspect::metadata`]), for a few minutes.
    pub(crate) inspect_cache: std::sync::Mutex<
        std::collections::HashMap<String, (std::time::Instant, inspect::Metadata)>,
    >,
    /// Agents' install requests waiting for the user (in memory: they end with the app).
    pub(crate) approvals: std::sync::Mutex<Vec<store::Approval>>,
    /// One refresh of the verified list at a time (the startup check and the store button can overlap).
    pub(crate) registry_lock: tokio::sync::Mutex<()>,
    /// The list here, and what is known of it ([`list::here`], [`collection::seen`]).
    list: once::Once<list::List>,
    seen: once::Once<collection::Seen>,
    /// One look at the online list when it is due ([`registry::refresh_when_due`]): a second waits and finds it done.
    pub(crate) registry_due: tokio::sync::Mutex<()>,
    /// Agent-made model id → its last install-and-try job.
    pub(crate) agent_jobs: std::sync::Mutex<std::collections::HashMap<String, String>>,
    /// Held while an agent-made family's version being made is written or its install-and-trial job starts, so a
    /// newer version never replaces the one a job (or the user's yes) is about ([`agent_family`]).
    pub(crate) family_lock: std::sync::Mutex<()>,
    /// What they take on the disk, as last measured.
    pub(crate) storage: storage::Storage,
    /// What model files read in this session hold ([`checked`]).
    pub(crate) hashes: checked::Hashes,
    /// The repositories an install is downloading into now ([`checked::fetch`]).
    pub(crate) fetching: checked::Fetching,
    /// The makers' documents agents were given ([`documents`]).
    pub(crate) shelf: documents::Shelf,
    /// Whose signature a list of the collection needs, when it is not [`registry::REGISTRY_PUBLIC_KEY`] (tests).
    registry_key: std::sync::OnceLock<[u8; 32]>,
    /// Where the user's Hugging Face account is kept (the server hands it over at start; none: no account).
    secrets: std::sync::OnceLock<Arc<dyn crate::secrets::Secrets>>,
}

impl Models {
    pub fn new(
        recipes_dir: PathBuf,
        engine_src: PathBuf,
        home: PathBuf,
        spawner: Arc<dyn Spawner>,
        fetch: Arc<dyn Fetch>,
        gpu: Option<Gpu>,
    ) -> Models {
        let cell = OnceCell::new();
        if let Some(g) = gpu {
            let _ = cell.set(g);
        }
        let families_dir = recipes_dir
            .parent()
            .map(|p| p.join("families"))
            .unwrap_or_else(|| PathBuf::from("families"));
        let addons_dir = recipes_dir
            .parent()
            .map(|p| p.join("addons"))
            .unwrap_or_else(|| PathBuf::from("addons"));
        Models {
            recipes_dir,
            families_dir,
            addons_dir,
            engine_src,
            paths: Paths { home },
            spawner,
            fetch,
            engines: Arc::new(engine::Engines::new()),
            gpu: cell,
            system_override: std::sync::Mutex::new(None),
            place: std::sync::Mutex::new(sysinfo::Place::HERE),
            hub_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            addon_search_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            addon_search_failed: std::sync::Mutex::new(std::collections::HashMap::new()),
            preview_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            inspect_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            approvals: std::sync::Mutex::new(Vec::new()),
            registry_lock: tokio::sync::Mutex::new(()),
            registry_due: tokio::sync::Mutex::new(()),
            agent_jobs: std::sync::Mutex::new(std::collections::HashMap::new()),
            family_lock: std::sync::Mutex::new(()),
            storage: Default::default(),
            hashes: Default::default(),
            fetching: Default::default(),
            shelf: Default::default(),
            list: Default::default(),
            seen: Default::default(),
            registry_key: std::sync::OnceLock::new(),
            secrets: std::sync::OnceLock::new(),
        }
    }

    /// Where to find the user's Hugging Face account (set once; a second call changes nothing).
    pub fn use_secrets(&self, secrets: Arc<dyn crate::secrets::Secrets>) {
        let _ = self.secrets.set(secrets);
    }

    /// Tests sign with a key of their own (set once; a second call changes nothing).
    pub fn use_registry_key(&self, key: [u8; 32]) {
        let _ = self.registry_key.set(key);
    }

    pub(crate) fn registry_key(&self) -> &[u8; 32] {
        self.registry_key
            .get()
            .unwrap_or(&registry::REGISTRY_PUBLIC_KEY)
    }

    pub(crate) fn secrets(&self) -> Option<Arc<dyn crate::secrets::Secrets>> {
        self.secrets.get().cloned()
    }

    /// A Hugging Face account is connected (offline: the stored entry is read, not checked and not renewed). It
    /// decides whether a gated model is offered, so it is asked only for a gated one; the token itself is read only
    /// when a gated repository is read.
    pub(crate) fn account_connected(&self) -> bool {
        self.secrets().is_some_and(|s| {
            crate::secrets::read_hf_now(s.as_ref())
                .is_some_and(|c| !c.dead(crate::secrets::now_ms()))
        })
    }

    /// Use this folder of families (the server resolves it like the recipes: `OVS_FAMILIES`, next to the binary, the
    /// workspace).
    pub fn with_families_dir(mut self, dir: PathBuf) -> Models {
        self.families_dir = dir;
        self
    }

    /// Use this folder of shipped verified add-ons (tests).
    pub fn with_addons_dir(mut self, dir: PathBuf) -> Models {
        self.addons_dir = dir;
        self
    }

    /// The family `id`, if it reads: a shipped one first, else one made on this PC ([`Paths::home_families`]), else one of
    /// the list.
    pub fn family(&self, id: &str) -> Option<family::Family> {
        family::load_families(&self.families_dir)
            .0
            .remove(id)
            .or_else(|| {
                family::load_families(&self.paths.home_families())
                    .0
                    .remove(id)
            })
            .or_else(|| collection::families(self).find(|f| f.id == id))
    }

    /// The family of `r`. One of the list brings its own: that of an update is the update's.
    pub fn family_of(&self, r: &Recipe) -> Option<family::Family> {
        if collection::from_list(self, r) {
            collection::family_of(self, r)
        } else {
            self.family(r.family.as_deref()?)
        }
    }

    /// Every family that reads, by id: the shipped ones, then those made on this PC; a shipped id wins.
    pub fn families(&self) -> std::collections::BTreeMap<String, family::Family> {
        let mut out = family::load_families(&self.families_dir).0;
        for (id, f) in family::load_families(&self.paths.home_families()).0 {
            out.entry(id).or_insert(f);
        }
        for f in collection::families(self) {
            out.entry(f.id.clone()).or_insert(f);
        }
        out
    }

    /// Every recipe OVS knows: shipped with the app, from the verified online list, generated for models installed
    /// from Hugging Face, and the working versions of models the user's agent made. A later folder does not replace an
    /// id an earlier one has, but the online list never takes the place of a model made on this PC. An entry with
    /// builds comes as this PC's ([`collection::here`]).
    pub fn recipes(&self) -> Vec<Recipe> {
        let mut out: Vec<Recipe> = recipe::load_recipes(&self.recipes_dir)
            .0
            .into_iter()
            .map(|r| collection::here(self, r))
            .collect();
        let mut mine = recipe::load_recipes(&self.paths.generated_recipes()).0;
        for r in agent::load_working(&self.paths.agent_models()) {
            if !mine.iter().any(|o| o.id == r.id) {
                mine.push(collection::here(self, r));
            }
        }
        for r in collection::entries(self, &out.clone()) {
            if !out.iter().chain(&mine).any(|o| o.id == r.id) {
                out.push(r);
            }
        }
        for r in mine {
            if !out.iter().any(|o| o.id == r.id) {
                out.push(r);
            }
        }
        out
    }

    /// This PC's GPU if it was asked already (`None`: nobody did yet).
    pub(crate) fn gpu_known(&self) -> Option<Gpu> {
        if let Some(s) = self.system_override.lock().unwrap().as_ref() {
            return Some(s.gpu.clone());
        }
        self.gpu.get().cloned()
    }

    /// The Hugging Face account changed (connected, replaced, signed in, removed, found refused): what an earlier
    /// account read is not reused. Inspections are dropped, and so are gated repositories' kept metadata.
    pub fn forget_account_reads(&self) {
        self.inspect_cache.lock().unwrap().clear();
        self.hub_cache
            .lock()
            .unwrap()
            .retain(|_, (_, r)| !r.model.gated);
    }

    /// Tests: the PC's specs to use instead of reading them.
    /// Reads Hugging Face repositories afresh next time (tests move a repository on).
    pub fn forget_hub_cache(&self) {
        self.hub_cache.lock().unwrap().clear();
        self.addon_search_cache.lock().unwrap().clear();
        self.addon_search_failed.lock().unwrap().clear();
        self.preview_cache.lock().unwrap().clear();
        self.inspect_cache.lock().unwrap().clear();
    }

    pub fn set_system_for_tests(&self, s: Option<sysinfo::SystemInfo>) {
        if let Some(s) = &s {
            self.play_for_tests(sysinfo::Place::named(&s.os));
        }
        *self.system_override.lock().unwrap() = s;
    }

    /// The system models are chosen, locked and judged for: this one, but in a test that plays another PC.
    pub fn place(&self) -> sysinfo::Place {
        *self.place.lock().unwrap()
    }

    /// Plays a PC with another system, for what is asked of it about models. Say it before the first question.
    pub fn play_for_tests(&self, at: sysinfo::Place) {
        *self.place.lock().unwrap() = at;
    }

    pub fn recipe(&self, id: &str) -> Option<Recipe> {
        self.recipes().into_iter().find(|r| r.id == id)
    }

    /// What the rules added since agent-made model `r`'s family was written ([`family_rules::behind`]); empty for
    /// shipped and generated families, which OVS updates itself.
    pub(crate) fn rules_behind(&self, r: &Recipe) -> Vec<&'static str> {
        if !agent_family::made_by_agent(r) {
            return Vec::new();
        }
        self.family_of(&r)
            .map(|f| family_rules::behind(f.rules))
            .unwrap_or_default()
    }

    /// Lays `given` over the notes saved for model `id` ([`notes::patched`]), one still being made to work too.
    /// `Err(None)`: no such model. With the examples no document given has ([`documents`]).
    pub async fn set_notes(
        &self,
        id: &str,
        given: &Value,
    ) -> Result<(notes::Notes, Vec<usize>), Option<String>> {
        let r = self
            .recipe(id)
            .or_else(|| agent::next_recipe(&self.paths, id).map(|(r, _)| r))
            .ok_or(None)?;
        let inputs: Vec<&str> = r.inputs.iter().map(|i| i.id.as_str()).collect();
        let n = notes::patched(notes::read(&self.paths, id), given, &inputs)?;
        let (n, odd) = self.check_notes(makers_repo(&r), n).await;
        notes::save(&self.paths, id, &n)
            .map_err(|e| format!("the notes could not be saved: {e}"))?;
        Ok((n, odd))
    }

    /// Installed: its marker is there, this home put it there or checked it ([`checked`]), in the version the home's
    /// list has ([`kept`]), and the python of its environment is there (its own, for an agent-made model).
    pub fn installed(&self, id: &str) -> bool {
        if !self.paths.marker(id).is_file() || !checked::knows(&self.paths.home, id) {
            return false;
        }
        let Some(r) = self.recipe(id) else {
            return self.paths.python().is_file();
        };
        kept::fits(self, &r)
            && install::python_for(self, &r).is_file()
            && release::there(&self.paths, &r)
    }

    /// It is in the models' folder, but this home neither put it there nor checked it: Install does.
    pub fn unchecked(&self, id: &str) -> bool {
        self.paths.marker(id).is_file() && !checked::knows(&self.paths.home, id)
    }

    /// The Hugging Face cache folder of one repository's commit.
    pub(crate) fn snapshot_dir(&self, f: &recipe::ModelFiles) -> PathBuf {
        self.paths
            .repo_dir(&f.repo)
            .join("snapshots")
            .join(f.revision.clone().unwrap_or_default())
    }

    /// Every file `f` names is in the cache (each `allow` pattern matches a file; no patterns: any file). Files the
    /// `shared` patterns name do not count: a part's `transformer/*` is not installed by the recipe's shared
    /// `transformer/config.json` alone.
    fn files_on_disk(&self, f: &recipe::ModelFiles, shared: &[String]) -> bool {
        fn walk(dir: &Path, rel: &str, out: &mut Vec<String>) {
            let Ok(rd) = std::fs::read_dir(dir) else {
                return;
            };
            for e in rd.flatten() {
                let name = format!("{rel}{}", e.file_name().to_string_lossy());
                if e.path().is_dir() {
                    walk(&e.path(), &format!("{name}/"), out);
                } else {
                    out.push(name);
                }
            }
        }
        let mut have = Vec::new();
        walk(&self.snapshot_dir(f), "", &mut have);
        have.retain(|h| !shared.iter().any(|s| family::glob_match(s, h)));
        if f.allow.is_empty() {
            return !have.is_empty();
        }
        f.allow
            .iter()
            .all(|a| have.iter().any(|h| family::glob_match(a, h)))
    }

    /// Part -> the variants installed for model `id`. From its marker; an install from before families (a marker
    /// without `variants`, the whole model as one diffusers folder) counts as each part's `bf16` variant whose files
    /// are on disk. Either way a variant made from the same files as an installed one (fp8 cast from the bf16 files when
    /// loaded) counts too; the family's order.
    pub fn installed_variants(&self, id: &str) -> std::collections::BTreeMap<String, Vec<String>> {
        let marker: Option<Value> = std::fs::read_to_string(self.paths.marker(id))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        let Some(marker) = marker else {
            return Default::default();
        };
        let family = self
            .recipe(id)
            .and_then(|r| self.family_of(&r).map(|f| (r, f)));
        let have: std::collections::BTreeMap<String, Vec<String>> = match marker.get("variants") {
            // Recorded: believe it or nothing (a damaged record must not claim bf16 for a quantised install).
            Some(v) => match serde_json::from_value(v.clone()) {
                Ok(have) => have,
                Err(e) => {
                    eprintln!("warning: the install record of {id} has unreadable variants: {e}");
                    return Default::default();
                }
            },
            None => {
                let Some((r, f)) = &family else {
                    return Default::default();
                };
                f.parts
                    .iter()
                    .filter_map(|(name, part)| {
                        let v = part.variants.iter().find(|v| {
                            v.id == "bf16" && self.files_on_disk(&v.files, &shared_of(r, &v.files))
                        })?;
                        Some((name.clone(), vec![v.id.clone()]))
                    })
                    .collect()
            }
        };
        let Some((_, f)) = family else {
            return have;
        };
        have.into_iter()
            .map(|(name, ids)| {
                let Some(part) = f.parts.get(&name) else {
                    return (name, ids);
                };
                let installed_files: Vec<&recipe::ModelFiles> = part
                    .variants
                    .iter()
                    .filter(|v| ids.contains(&v.id))
                    .map(|v| &v.files)
                    .collect();
                let mut all: Vec<String> = part
                    .variants
                    .iter()
                    .filter(|v| ids.contains(&v.id) || installed_files.contains(&&v.files))
                    .map(|v| v.id.clone())
                    .collect();
                // Ids the family no longer has stay as recorded.
                all.extend(
                    ids.into_iter()
                        .filter(|i| !part.variants.iter().any(|v| &v.id == i)),
                );
                (name, all)
            })
            .collect()
    }

    /// This PC's GPU (asked once).
    pub async fn gpu(&self) -> Gpu {
        if let Some(s) = self.system_override.lock().unwrap().as_ref() {
            return s.gpu.clone();
        }
        let (at, spawner) = (self.place(), self.spawner.clone());
        self.gpu
            .get_or_init(|| async move { detect_gpu(at, spawner).await.unwrap_or_else(Gpu::none) })
            .await
            .clone()
    }

    /// The GPU, when it was looked for already (a message has no time to look).
    pub(crate) fn gpu_seen(&self) -> Option<Gpu> {
        let fixed = self.system_override.lock().unwrap();
        let fixed = fixed.as_ref().map(|s| s.gpu.clone());
        fixed.or_else(|| self.gpu.get().cloned())
    }

    /// The user's settings now (blocking read of the small file, off the async threads).
    pub async fn settings(&self) -> crate::settings::Settings {
        let home = self.paths.home.clone();
        tokio::task::spawn_blocking(move || crate::settings::load_settings(&home))
            .await
            .unwrap_or_default()
    }

    /// Which variant of each part a run of model `id` takes on this PC (planned for the whole card, at the user's
    /// quality and RAM share, as a run plans when nothing else holds the GPU) beside what the install recorded as
    /// chosen: `{runs: {part: variant}, chosen: {part: [variant]}, differs: {part: variant}, slow}`. `differs`: the
    /// parts whose running variant is not one the user installed (FP8 chosen, bf16 from the same files runs because
    /// it fits). `runs` is null for a model with no family, one not installed, or one that cannot run here.
    /// `None`: no such model.
    pub async fn runs_here(&self, id: &str) -> Option<Value> {
        let r = self.recipe(id)?;
        let none = || Some(serde_json::json!({ "runs": null }));
        let Some(f) = self.family_of(&r) else {
            return none();
        };
        let installed = self.installed_variants(id);
        if installed.is_empty() {
            return none();
        }
        // What the install recorded (before same-file variants are counted); an install from before families
        // recorded none: what is installed then is what was chosen.
        let chosen: std::collections::BTreeMap<String, Vec<String>> =
            std::fs::read_to_string(self.paths.marker(id))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .and_then(|v| serde_json::from_value(v.get("variants")?.clone()).ok())
                .unwrap_or_else(|| installed.clone());
        let (sys, settings) = (self.system().await, self.settings().await);
        let budget = variants::Budget {
            vram_gb: variants::vram_budget(variants::Vram::Card(sys.gpu.vram_gb)),
            ram_gb: sys.ram_gb * settings.engine_ram_share,
        };
        let f = variants::on(&f, sys.gpu.backend());
        let Ok(pick) = variants::pick_run(&f, &installed, budget, settings.model_quality) else {
            return none();
        };
        let runs: serde_json::Map<String, Value> = pick
            .parts
            .iter()
            .map(|(p, c)| (p.clone(), Value::String(c.variant.clone())))
            .collect();
        let differs: serde_json::Map<String, Value> = pick
            .parts
            .iter()
            .filter(|(p, c)| chosen.get(*p).is_some_and(|ids| !ids.contains(&c.variant)))
            .map(|(p, c)| (p.clone(), Value::String(c.variant.clone())))
            .collect();
        Some(
            serde_json::json!({ "runs": runs, "chosen": chosen, "differs": differs, "slow": pick.slow }),
        )
    }

    /// The quality and RAM share the user chose.
    pub async fn prefs(&self) -> variants::Prefs {
        variants::Prefs::from(&self.settings().await)
    }

    /// This PC with its GPU `gpu`, and the user's prefs, for a message: read here and now (a small file, the RAM and disks).
    pub(crate) fn system_with(&self, gpu: Gpu) -> (sysinfo::SystemInfo, variants::Prefs) {
        let fixed = self.system_override.lock().unwrap().clone();
        let settings = crate::settings::load_settings(&self.paths.home);
        (
            fixed.unwrap_or_else(|| sysinfo::read(&self.paths.hf(), self.place().os, gpu)),
            variants::Prefs::from(&settings),
        )
    }

    /// This PC now: the GPU (cached), RAM and the free space where models download.
    pub async fn system(&self) -> sysinfo::SystemInfo {
        if let Some(s) = self.system_override.lock().unwrap().clone() {
            return s;
        }
        let gpu = self.gpu().await;
        let (at, paths) = (self.place(), self.paths.clone());
        tokio::task::spawn_blocking(move || sysinfo::read(&paths.hf(), at.os, gpu))
            .await
            .unwrap_or_else(|_| sysinfo::SystemInfo {
                os: at.os.into(),
                gpu: Gpu::none(),
                ram_gb: 0.0,
                free_disk_gb: 0.0,
            })
    }

    /// Whether `r` fits this PC's GPU: a family recipe by what the variants this PC would install need.
    fn fit_of(
        &self,
        r: &Recipe,
        sys: &sysinfo::SystemInfo,
        prefs: variants::Prefs,
    ) -> &'static str {
        let family = self.family_of(&r);
        let mut r = r.clone();
        r.vram_gb = verdict::needs(&r, family.as_ref(), sys, prefs).0;
        r.vram_gb_on.clear();
        gpu::fit(&r, self.place().os, &sys.gpu)
    }

    pub async fn list(&self) -> (Gpu, Vec<ModelStatus>) {
        let gpu = self.gpu().await;
        let sys = self.system().await;
        let prefs = self.prefs().await;
        let mut list: Vec<ModelStatus> = self
            .recipes()
            .into_iter()
            .map(|r| {
                let agent = r.source.as_deref() == Some("agent");
                let notes = notes::read(&self.paths, &r.id);
                let installed = self.installed(&r.id);
                ModelStatus {
                    installed,
                    download: (!installed).then(|| store::download_of(self, &r, &sys, prefs)),
                    unchecked: self.unchecked(&r.id),
                    fit: self.fit_of(&r, &sys, prefs),
                    agent_state: agent.then_some("working"),
                    agent_error: agent
                        .then(|| agent::next_error(&self.paths, &r.id))
                        .flatten(),
                    note: agent::note_of(&r),
                    adapter_file: (installed && builds::own_env(&r))
                        .then(|| r.dir.join(builds::adapter_file(&r)))
                        .map(|p| p.to_string_lossy().into_owned()),
                    can_try: trial::can(self, &r),
                    trial_error: store::failed_try(self, &r.id, "trial"),
                    addons: self.family_of(&r).map(|f| self.addon_support(&f)),
                    control_detector: crate::controls::is_detector(&r.id),
                    label: crate::licence::recipe_label(&r),
                    prompt_notes: notes.as_ref().and_then(|n| n.prompting.clone()),
                    notes,
                    rules_behind: self.rules_behind(&r),
                    speed: speed::of(&self.paths.models(), &r.id),
                    recipe: r,
                }
            })
            .collect();
        // Agent-made models that have not worked yet: agents see them, and why.
        if let Ok(rd) = std::fs::read_dir(self.paths.agent_models()) {
            for e in rd.flatten() {
                let id = e.file_name().to_string_lossy().to_string();
                if let agent::AgentState::NotWorkingYet { error } = agent::state(&self.paths, &id)
                    && let Some((r, _)) = agent::next_recipe(&self.paths, &id)
                {
                    let r = collection::here(self, r);
                    let notes = notes::read(&self.paths, &r.id);
                    list.push(ModelStatus {
                        installed: false,
                        download: None,
                        unchecked: false,
                        fit: gpu::fit(&r, self.place().os, &gpu),
                        agent_state: Some("notWorkingYet"),
                        agent_error: error,
                        note: agent::note_of(&r),
                        adapter_file: None,
                        can_try: false,
                        trial_error: None,
                        addons: None,
                        control_detector: false,
                        label: crate::licence::recipe_label(&r),
                        prompt_notes: notes.as_ref().and_then(|n| n.prompting.clone()),
                        notes,
                        rules_behind: Vec::new(), // not working yet: its next try is written by today's rules
                        speed: None,
                        recipe: r,
                    });
                }
            }
        }
        (gpu, list)
    }
}

/// The GPU of this PC, whose system is `at`: none when `OVS_GPU=none` hides it; on a Mac its chip; else NVIDIA from `nvidia-smi` (shipped with the driver); else,
/// on Windows, a discrete AMD or Intel GPU from the registry's display adapters (their models run on the CPU for
/// now, but the PC says which GPU it has). `None` when there is none it can name.
async fn detect_gpu(at: sysinfo::Place, spawner: Arc<dyn Spawner>) -> Option<Gpu> {
    if gpu::hidden() {
        return None;
    }
    if at.os == "macos" {
        let (chip, ram) = tokio::task::spawn_blocking(sysinfo::chip_and_ram)
            .await
            .ok()?;
        return Gpu::apple(&chip, ram);
    }
    let smi = SpawnSpec::new("nvidia-smi").args([
        "--query-gpu=name,memory.total",
        "--format=csv,noheader,nounits",
    ]);
    if let Some(g) = read_stdout(spawner.clone(), smi)
        .await
        .and_then(|out| gpu::parse_nvidia_smi(&out))
    {
        return Some(g);
    }
    if at.os == "windows" {
        let reg = SpawnSpec::new("reg").args(["query", gpu::WINDOWS_ADAPTERS_KEY, "/s"]);
        return read_stdout(spawner, reg)
            .await
            .and_then(|out| gpu::parse_windows_adapters(&out));
    }
    None
}

/// What `spec` writes to stdout, when it starts and ends within 10 s.
async fn read_stdout(spawner: Arc<dyn Spawner>, spec: SpawnSpec) -> Option<String> {
    let sp = spawn_with(spawner, spec).await.ok()?;
    let mut out = String::new();
    let cancel = tokio_util::sync::CancellationToken::new();
    let run = run_to_end(sp, &cancel, |k, l| {
        if k == Stream::Stdout {
            out.push_str(&l);
            out.push('\n');
        }
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), run)
        .await
        .ok()?
        .ok()?;
    Some(out)
}

/// The recipe JSON a client sends back as is (the folder path is local).
pub fn status_json(gpu: &Gpu, list: &[ModelStatus], models_dir: &Path) -> Value {
    serde_json::json!({ "gpu": gpu, "models": list, "modelsDir": models_dir.to_string_lossy() })
}

/// `true` when `p` is inside `root` (both made absolute; no `..` escape).
pub(crate) fn inside(root: &Path, p: &Path) -> bool {
    let (Ok(r), Ok(c)) = (root.canonicalize(), p.canonicalize()) else {
        return false;
    };
    c.starts_with(r)
}

/// The `allow` patterns of `r`'s own (shared) files in the snapshot `f` lives in: same repository, same commit (or a
/// recipe entry with none).
fn shared_of(r: &Recipe, f: &recipe::ModelFiles) -> Vec<String> {
    r.files
        .iter()
        .filter(|s| s.repo == f.repo && (s.revision.is_none() || s.revision == f.revision))
        .flat_map(|s| s.allow.iter().cloned())
        .collect()
}

/// `id` as a file name: anything but letters, digits, `.`, `_` and `-` becomes `-` (a model id is one already).
fn safe_file_name(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::uv_settings;

    /// A shell's own settings for uv and pip (another index, extra constraints) never reach an install; the rest do.
    #[test]
    fn the_shells_uv_and_pip_settings_are_found() {
        let names = ["PATH", "UV_INDEX_URL", "Pip_Extra_Index_Url", "MY_UV_X"];
        let got = uv_settings(names.iter().map(std::ffi::OsString::from));
        assert_eq!(got, ["UV_INDEX_URL", "Pip_Extra_Index_Url"]);
    }

    /// A Mac's GPU is its chip, and there are packages for it: what the store offers can be installed.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn this_macs_gpu_is_its_chip() {
        use super::{detect_gpu, locks, sysinfo};
        let at = sysinfo::Place::HERE;
        let g = detect_gpu(at, crate::process::real_spawner()).await;
        if at.arch != "aarch64" {
            assert_eq!(g, None);
            return;
        }
        let g = g.unwrap();
        assert_eq!((g.vendor.as_str(), g.backend()), ("apple", "mps"));
        assert!(g.name.starts_with("Apple") && g.vram_gb > 4.0, "{g:?}");
        assert!(locks::of(at, g.backend()).is_some());
    }
}
