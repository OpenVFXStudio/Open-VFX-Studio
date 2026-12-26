//! What the models, add-ons and Python environments take on the disk, and what would stop working without one.
//!
//! Every byte is counted once, so the rows add up to the total: files two models share are a row of their own, and so
//! is the Python they share. uv links the same package file into many environments; Windows then shows each one's full
//! size though the disk holds it once. Such files have the same name, size and time everywhere, which is how they are
//! known here.
//!
//! Environments hold hundreds of thousands of files, so the sizes are measured in the background ([`Storage`]) and the
//! last ones shown meanwhile.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;

use super::addons::AddonSource;
use super::recipe::Recipe;
use super::{Models, agent, agent_family, folder, folder_look, install, release};
use crate::errors::{ApiError, ApiResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Model,
    Addon,
    /// Files several installed models use (`by`); they go with the last of them.
    Shared,
    /// Python and the packages every model uses.
    Python,
    /// Downloaded files no installed model uses (a download that was stopped, a model being made).
    LeftFiles,
    /// The Python environment of a model that is not installed.
    LeftPython,
    /// The download library's own files.
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub kind: Kind,
    pub id: String,
    pub name: String,
    pub bytes: u64,
    /// Of these, its own Python environment.
    pub python: u64,
    /// The models this belongs to, by name (`shared`, and what a left download was for).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub by: Vec<String>,
    /// The person can remove it.
    pub remove: bool,
    /// It cannot come back by a download, for this is where it came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Origin>,
    /// There, but this home did not put it there and has not checked it ([`Models::unchecked`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unchecked: bool,
}

/// Where something came from that no download brings back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    /// The person's agent wrote it; its code goes with it ([`install::remove`]).
    Agent,
    /// The collection took it back since ([`super::collection`]): it is not installed again.
    TakenBack,
    /// An add-on the person brought in from a file.
    File,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sizes {
    /// Largest first.
    pub rows: Vec<Row>,
    pub total: u64,
    /// The part of the total in the OVS home whatever folder the models are in.
    pub python: u64,
    /// When it was measured (ms since the epoch).
    pub at: i64,
}

/// The last measurement, and whether one is being made.
#[derive(Debug, Default)]
pub struct Storage(Mutex<(Option<Arc<Sizes>>, bool)>);

impl Storage {
    /// The last sizes and whether newer ones are coming. `again`: measure now, unless that is going on.
    pub fn read(m: &Arc<Models>, again: bool) -> (Option<Arc<Sizes>>, bool) {
        let mut g = m.storage.0.lock().unwrap_or_else(|e| e.into_inner());
        if !g.1 && (again || g.0.is_none()) {
            g.1 = true;
            let m = m.clone();
            tokio::task::spawn_blocking(move || {
                // Whatever happens while reading, the next question may measure again.
                struct End<'a>(&'a Storage);
                impl Drop for End<'_> {
                    fn drop(&mut self) {
                        self.0.0.lock().unwrap_or_else(|e| e.into_inner()).1 = false;
                    }
                }
                let _end = End(&m.storage);
                let sizes = Arc::new(measure(&m));
                m.storage.0.lock().unwrap_or_else(|e| e.into_inner()).0 = Some(sizes);
            });
        }
        (g.0.clone(), g.1)
    }
}

/// Calls `f` for every file below `dir` with its name, size and time. Follows no link.
fn each(dir: &Path, f: &mut dyn FnMut(&std::ffi::OsStr, &std::fs::Metadata)) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            each(&e.path(), f);
        } else if !t.is_symlink()
            && let Ok(m) = e.metadata()
        {
            f(&e.file_name(), &m);
        }
    }
}

fn size_of(dir: &Path) -> u64 {
    let mut n = 0;
    each(dir, &mut |_, m| n += m.len());
    n
}

/// The folders directly in `dir`, by name.
fn folders(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    out.sort();
    out
}

/// The environments' own bytes by name, and what they and the shared one have in common.
fn pythons(home_envs: &Path, engine: &Path) -> (BTreeMap<String, u64>, u64) {
    let key = |name: &std::ffi::OsStr, m: &std::fs::Metadata| {
        let mut h = DefaultHasher::new();
        (name, m.len(), m.modified().ok()).hash(&mut h);
        h.finish()
    };
    let mut shared: HashSet<u64> = HashSet::new();
    let mut common = 0;
    // uv's cache first: what an environment has from there is the same file.
    for part in ["cache", "env", "python"] {
        each(&engine.join(part), &mut |n, m| {
            if shared.insert(key(n, m)) {
                common += m.len();
            }
        });
    }
    let mut seen: HashMap<u64, (usize, u64)> = HashMap::new();
    let names = folders(home_envs);
    for (i, name) in names.iter().enumerate() {
        each(&home_envs.join(name), &mut |n, m| {
            let k = key(n, m);
            if shared.contains(&k) {
                return;
            }
            match seen.get(&k) {
                None => {
                    seen.insert(k, (i, m.len()));
                }
                Some((of, len)) if *of != i => {
                    common += len;
                    shared.insert(k);
                    seen.remove(&k);
                }
                Some(_) => {}
            }
        });
    }
    let mut own: BTreeMap<String, u64> = names.iter().map(|n| (n.clone(), 0)).collect();
    for (i, len) in seen.into_values() {
        *own.entry(names[i].clone()).or_default() += len;
    }
    (own, common)
}

/// The repositories the installed models use, and those of models that are not installed (being made, or known).
struct Uses {
    /// repository → (id, name) of each installed model that uses it.
    installed: BTreeMap<String, Vec<(String, String)>>,
    others: BTreeMap<String, BTreeSet<String>>,
    /// A model is installed whose recipe OVS cannot read: which files it uses is not known.
    unknown: bool,
}

impl Uses {
    /// The folder `dir` of the cache belongs to no installed model. By the folder's name: two repositories can share
    /// one (`a/b` and `a--b`; on Windows also names that differ in case).
    fn left(&self, dir: &str) -> bool {
        let same = |a: &str| {
            if cfg!(windows) {
                a.to_lowercase() == dir.to_lowercase()
            } else {
                a == dir
            }
        };
        !self.unknown && !self.installed.keys().any(|r| same(&dir_of(r)))
    }
}

/// Whether the files of a repository are used by no installed model but `id`.
pub(super) fn unused_but_by(m: &Models, id: &str) -> impl Fn(&str) -> bool {
    let (_, u) = uses(m, Some(id));
    move |repo| u.left(&dir_of(repo))
}

/// The installed models and what is used, `but` one model left out.
fn uses(m: &Models, but: Option<&str>) -> (Vec<Recipe>, Uses) {
    let recipes = m.recipes();
    let marked = std::fs::read_dir(m.paths.downloads().installed);
    let known = |id: &str| recipes.iter().any(|r| r.id == id);
    let mut u = Uses {
        installed: BTreeMap::new(),
        others: BTreeMap::new(),
        unknown: match marked {
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
            Ok(mut rd) => rd.any(|e| {
                let name = e.map(|e| e.file_name().to_string_lossy().into_owned());
                name.is_ok_and(|n| {
                    n.strip_suffix(".json")
                        .is_some_and(|id| !known(id) && but != Some(id))
                })
            }),
        },
    };
    let mut here = Vec::new();
    for r in recipes {
        let is = m.paths.marked(&r.id) && but != Some(r.id.as_str());
        for repo in install::repos_of(m, &r) {
            if is {
                let of = u.installed.entry(repo).or_default();
                of.push((r.id.clone(), r.name.clone()));
            } else {
                u.others.entry(repo).or_default().insert(r.name.clone());
            }
        }
        // A newer version being made of it.
        if let Some((next, _)) = agent::next_recipe(&m.paths, &r.id) {
            for repo in install::repos_of(m, &next) {
                u.others.entry(repo).or_default().insert(r.name.clone());
            }
        }
        if is {
            here.push(r);
        }
    }
    (here, u)
}

const REPO: &str = "models--";

/// The folder of a repository in the cache. (Of a file from a release the same made of its key, to compare with.)
fn dir_of(repo: &str) -> String {
    format!("{REPO}{}", repo.replace('/', "--"))
}

/// Measures everything. Blocking (seconds: the environments).
pub fn measure(m: &Models) -> Sizes {
    let l = m.paths.downloads();
    let (here, u) = uses(m, None);
    let mut rows: Vec<Row> = Vec::new();
    let mut of_model: BTreeMap<String, u64> = BTreeMap::new();
    let row = |kind, id: &str, name: &str, bytes| Row {
        kind,
        id: id.into(),
        name: name.into(),
        bytes,
        python: 0,
        by: Vec::new(),
        remove: matches!(kind, Kind::Model | Kind::Addon | Kind::LeftFiles),
        from: None,
        unchecked: false,
    };
    let hub = l.hf.join("hub");
    let mut other = 0;
    let store = hub.join("blobs").canonicalize().ok();
    // The files in the store beside the repositories that are counted with a repository, the first with a link to it.
    let mut counted: HashSet<PathBuf> = HashSet::new();
    let mut of_repos = 0;
    // What is downloaded, each with the name it is used by, the one people see, and its bytes.
    let mut there = Vec::new();
    for dir in folders(&hub) {
        let mut bytes = size_of(&hub.join(&dir));
        match dir.strip_prefix(REPO).map(|r| r.replacen("--", "/", 1)) {
            Some(repo) => {
                for file in stored(store.as_deref(), &hub.join(&dir)) {
                    let len = std::fs::metadata(&file).map_or(0, |m| m.len());
                    if counted.insert(file) {
                        bytes += len;
                        of_repos += len;
                    }
                }
                there.push((repo.clone(), repo, u.left(&dir), bytes));
            }
            None => other += bytes,
        }
    }
    other = other.saturating_sub(of_repos);
    for dir in folders(&l.files) {
        let (key, mut name, mut bytes) = (release::key_of(&dir), None, 0);
        each(&l.files.join(&dir), &mut |n, m| {
            name = Some(n.to_string_lossy().into_owned());
            bytes += m.len();
        });
        let left = u.left(&dir_of(&key));
        there.push((key, name.unwrap_or(dir), left, bytes));
    }
    for (key, name, left, bytes) in there {
        match u.installed.get(&key).map(Vec::as_slice) {
            Some([(id, _)]) => *of_model.entry(id.clone()).or_default() += bytes,
            Some(many) if !many.is_empty() => rows.push(Row {
                by: many.iter().map(|(_, n)| n.clone()).collect(),
                ..row(Kind::Shared, &key, &name, bytes)
            }),
            _ if bytes > 0 => rows.push(Row {
                by: u.others.get(&key).into_iter().flatten().cloned().collect(),
                remove: left,
                ..row(Kind::LeftFiles, &key, &name, bytes)
            }),
            _ => {}
        }
    }
    for dir in folders(&l.hf) {
        if dir != "hub" {
            other += size_of(&l.hf.join(dir));
        }
    }
    let (mut own, mut common) = pythons(&m.paths.envs(), &m.paths.engine());
    // Whose they are is not known while the drive with the models is away: none is left over because of that.
    if !folder::place(&m.paths.home).there() {
        common += std::mem::take(&mut own).into_values().sum::<u64>();
    }
    for r in &here {
        let mut python = 0;
        if agent::own_env(r) {
            for env in [r.id.clone(), format!("{}.next", r.id)] {
                python += own.remove(&env).unwrap_or(0);
            }
        }
        let files = of_model.get(&r.id).copied().unwrap_or(0);
        let from = if r.source.as_deref() == Some("agent") {
            Some(Origin::Agent)
        } else {
            super::collection::withdrawn(m, r).map(|_| Origin::TakenBack)
        };
        rows.push(Row {
            python,
            from,
            unchecked: m.unchecked(&r.id),
            ..row(Kind::Model, &r.id, &r.name, files + python)
        });
    }
    for a in m.installed_addons() {
        let bytes = size_of(&l.addons.join(&a.id));
        rows.push(Row {
            from: (a.source == AddonSource::File).then_some(Origin::File),
            ..row(Kind::Addon, &a.id, &a.name, bytes)
        });
    }
    let mut python = common;
    for (id, bytes) in own {
        python += bytes;
        if bytes > 0 {
            rows.push(Row {
                remove: python_is_left(m, &id),
                ..row(Kind::LeftPython, &id, &id, bytes)
            });
        }
    }
    python += rows
        .iter()
        .filter(|r| r.kind == Kind::Model)
        .map(|r| r.python)
        .sum::<u64>();
    if common > 0 {
        rows.push(row(Kind::Python, "python", "Python", common));
    }
    if other > 0 {
        rows.push(row(Kind::Other, "other", "Other", other));
    }
    rows.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    Sizes {
        total: rows.iter().map(|r| r.bytes).sum(),
        rows,
        python,
        at: crate::jobs::now_ms(),
    }
}

/// What no longer works once a model or an add-on is gone, by name.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct UsedBy {
    pub looks: Vec<String>,
    pub techniques: Vec<String>,
    pub styles: Vec<String>,
}

/// `(models, add-ons)`: id → what uses it. Reads the kept looks, techniques and styles. Blocking.
pub fn used_by(home: &Path) -> (BTreeMap<String, UsedBy>, BTreeMap<String, UsedBy>) {
    let mut models: BTreeMap<String, UsedBy> = BTreeMap::new();
    let mut addons: BTreeMap<String, UsedBy> = BTreeMap::new();
    let (mut looks, mut techniques) = (BTreeMap::new(), BTreeMap::new());
    for l in crate::looks::store::list(home) {
        let of = models.entry(l.model.clone()).or_default();
        of.looks.push(l.name.clone());
        for a in &l.addons {
            let of = &mut addons.entry(a.id.clone()).or_default().looks;
            if of.last() != Some(&l.name) {
                of.push(l.name.clone());
            }
        }
        looks.insert(l.name.clone(), l);
    }
    for t in crate::techniques::store::list(home) {
        for id in &t.models {
            let of = models.entry(id.clone()).or_default();
            of.techniques.push(t.name.clone());
        }
        for id in &t.addons {
            let of = addons.entry(id.clone()).or_default();
            of.techniques.push(t.name.clone());
        }
        techniques.insert(t.name.clone(), t);
    }
    for s in crate::styles::store::list(home) {
        // Its own models, and those of the looks and techniques it needs.
        let mut m: BTreeSet<&str> = s
            .needs
            .models
            .iter()
            .filter_map(|n| n.id.as_deref())
            .collect();
        let mut a: BTreeSet<&str> = BTreeSet::new();
        for l in s.needs.looks.iter().filter_map(|n| looks.get(&n.name)) {
            m.insert(&l.model);
            a.extend(l.addons.iter().map(|a| a.id.as_str()));
        }
        for t in s
            .needs
            .techniques
            .iter()
            .filter_map(|n| techniques.get(&n.name))
        {
            m.extend(t.models.iter().map(String::as_str));
            a.extend(t.addons.iter().map(String::as_str));
        }
        for id in m {
            models
                .entry(id.into())
                .or_default()
                .styles
                .push(s.name.clone());
        }
        for id in a {
            addons
                .entry(id.into())
                .or_default()
                .styles
                .push(s.name.clone());
        }
    }
    (models, addons)
}

/// Free bytes at the downloads, and at the home when that is another drive. Blocking.
pub fn free(m: &Models) -> (u64, Option<u64>) {
    let d = folder_look::drives();
    let (at, home) = (
        folder_look::free_at(&m.paths.hf(), &d),
        folder_look::free_at(&m.paths.home, &d),
    );
    let moved = folder::place(&m.paths.home).folder().is_some();
    (at, (moved && at != home).then_some(home))
}

/// Whether environment `id` belongs to no model: none installed, kept or being made has it by its id.
fn python_is_left(m: &Models, id: &str) -> bool {
    let of = id.strip_suffix(".next").unwrap_or(id);
    !m.paths.marked(of)
        && agent::state(&m.paths, of) == agent::AgentState::None
        && !agent_family::unfinished(&m.paths, of)
}

/// Refuses an install that would not fit: `files_gb` where the models are, `env_gb` (Python) in the home, which may be
/// another drive.
pub async fn room(m: &Models, name: &str, files_gb: f64, env_gb: f64) -> ApiResult<()> {
    let free_gb = m.system().await.free_disk_gb;
    let paths = m.paths.clone();
    let home_free = tokio::task::spawn_blocking(move || {
        let moved = folder::place(&paths.home).folder().is_some();
        moved.then(|| folder_look::free_at(&paths.home, &folder_look::drives()) as f64 / GB)
    })
    .await
    .ok()
    .flatten();
    let (need, python) = match home_free {
        None => (files_gb + env_gb, None),
        Some(free) => (files_gb, (free < 1.1 * env_gb).then_some(free)),
    };
    if free_gb < 1.1 * need {
        return Err(no_room(name, need, free_gb, false));
    }
    match python {
        Some(free) => Err(no_room(name, env_gb, free, true)),
        None => Ok(()),
    }
}

const GB: f64 = 1_073_741_824.0;

/// 409 `NotEnoughDisk`. `python`: what is short is the drive with the OVS home, where moving the models does not help.
pub(super) fn no_room(name: &str, need: f64, free: f64, python: bool) -> ApiError {
    let gb = |n: f64| {
        if n < 10.0 {
            format!("{n:.1}")
        } else {
            format!("{n:.0}")
        }
    };
    let what = if python {
        "disk space for its Python"
    } else {
        "disk space"
    };
    let mut e = ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "NotEnoughDisk",
        format!(
            "{name} needs {} GB of {what}; {} GB is free.{}",
            gb(need),
            gb(free),
            if python {
                ""
            } else {
                " The user can move the models to another drive (Settings › Models)."
            }
        ),
    )
    .with_fields(serde_json::json!({
        "name": name, "needGb": need, "freeGb": free, "python": python,
    }));
    if !python {
        e = e.with_link(None, Some("models"));
    }
    e
}

/// Deletes downloaded files (`python: false`, a repository) or an environment (`true`) that no installed model uses.
/// The caller has the models alone, and they are there. Blocking.
pub fn clear_left(m: &Models, id: &str, python: bool) -> ApiResult<()> {
    let not_left = || ApiError::not_found(format!("{id} is not left over: nothing was deleted"));
    let (root, name) = if python {
        if !python_is_left(m, id) {
            return Err(not_left());
        }
        (m.paths.envs(), id.to_string())
    } else {
        let dir = dir_of(id);
        if !uses(m, None).1.left(&dir) {
            return Err(not_left());
        }
        match release::folder_of(&m.paths, id)
            .as_deref()
            .map(|d| (d.parent(), d.file_name()))
        {
            Some((Some(root), Some(name))) => (root.into(), name.to_string_lossy().into_owned()),
            Some(_) => return Err(not_left()),
            None => (m.paths.hf().join("hub"), dir),
        }
    };
    // One of the folders that are there, by its name: never a path.
    if !folders(&root).contains(&name) {
        return Err(not_left());
    }
    remove_repo(&root.join(&name)).map_err(|e| ApiError::internal(format!("{id}: {e}")))
}

/// Deletes the files in the store beside the repositories (`hub/blobs`) that no link in `hub` leads to: OVS 0.2.0 left
/// them there when it removed a model. None when a link or a folder cannot be read. Only while nothing downloads into
/// `hub`, which is OVS's own cache. Blocking.
pub(super) fn sweep(hub: &Path) {
    /// Adds what the links below `dir` lead to.
    fn led_to(dir: &Path, out: &mut HashSet<PathBuf>) -> std::io::Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let t = e.file_type()?;
            if t.is_dir() {
                led_to(&e.path(), out)?;
            } else if t.is_symlink() {
                match e.path().canonicalize() {
                    Ok(to) => drop(out.insert(to)),
                    // Leads nowhere.
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }
    let store = hub.join("blobs");
    if !std::fs::symlink_metadata(&store).is_ok_and(|m| m.is_dir()) {
        return;
    }
    let mut used = HashSet::new();
    let read = std::fs::read_dir(hub).and_then(|rd| {
        for e in rd {
            let e = e?;
            if e.file_type()?.is_dir() && e.path() != store {
                led_to(&e.path(), &mut used)?;
            }
        }
        store.canonicalize()
    });
    let Ok(store) = read else { return };
    for two in folders(&store).into_iter().filter(|n| n.len() == 2) {
        let dir = store.join(&two);
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name();
            let Some((hash, more)) = name.to_str().and_then(|n| n.split_at_checked(64)) else {
                continue;
            };
            let known = release::is_sha256(hash) && hash.starts_with(&two);
            // Beside a file: who used it, and its lock.
            let known = known && matches!(more, "" | ".refs" | ".lock" | ".lock.soft");
            if known && e.file_type().is_ok_and(|t| t.is_file()) && !used.contains(&dir.join(hash))
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
        // Only when nothing is left in it.
        let _ = std::fs::remove_dir(&dir);
    }
}

/// The files in the store beside the repositories (`hub/blobs`, its real path) that the repository in the folder `repo`
/// has a link to.
fn stored(store: Option<&Path>, repo: &Path) -> Vec<PathBuf> {
    let Some(store) = store else {
        return Vec::new();
    };
    let entries = std::fs::read_dir(repo.join("blobs"));
    let links = entries.into_iter().flatten().flatten();
    links
        .filter(|e| e.file_type().is_ok_and(|t| t.is_symlink()))
        .filter_map(|e| e.path().canonicalize().ok())
        .filter(|to| to.starts_with(store) && to.is_file())
        .collect()
}

/// Deletes the folder `dir` of a repository in the Hugging Face cache, and the files it has in the store beside the
/// repositories (`hub/blobs/<2 letters>/<hash>`, with `<hash>.refs` beside it), which OVS 0.2.0 let the library fill.
/// What another repository has a link to stays.
pub(super) fn remove_repo(dir: &Path) -> std::io::Result<()> {
    let hub = dir.parent().unwrap_or(dir);
    let store = hub.join("blobs").canonicalize().ok();
    let gone = stored(store.as_deref(), dir);
    std::fs::remove_dir_all(dir)?;
    if gone.is_empty() {
        return Ok(());
    }
    let used: BTreeSet<PathBuf> = folders(hub)
        .iter()
        .flat_map(|repo| stored(store.as_deref(), &hub.join(repo)))
        .collect();
    for file in gone.iter().filter(|f| !used.contains(*f)) {
        let _ = std::fs::remove_file(file);
        let _ = std::fs::remove_file(file.with_extension("refs"));
    }
    Ok(())
}
