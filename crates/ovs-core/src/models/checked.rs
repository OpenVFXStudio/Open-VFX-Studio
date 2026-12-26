//! Files of a models' folder that this home did not put there itself run only after they were checked.
//!
//! A folder outside the home ([`super::folder`]) is something another person may hand over, or change while its drive is
//! away, and model files are programs too: Python beside the weights that a model loads, pickled weights, TorchScript, a
//! `config.json` that names a class in one of those. So everything but `.safetensors` and `.gguf` counts as code here
//! ([`is_weights`]); there is no list of what is dangerous that could miss something.
//!
//! `<home>/registry/model-files.json` ([`Record`]), which never leaves the home, says for each such folder (by the id in
//! its mark) which models this home put there or checked, and the SHA-256 of their files. The usual place has no entry
//! and is not checked, unless a chosen folder is moved into it: then that folder's comes along before the first file does
//! ([`comes_home`]), so that no move, whole or stopped, makes known what was not.
//!
//! - **Known** ([`knows`]): a model whose marker is in such a folder counts as installed only when the record names it. In
//!   a folder of another home none is: it is there, not checked, and Install checks it.
//! - **Install** ([`fetch`]): each file is compared with the recipe's SHA-256 where it has one, else with what Hugging Face
//!   says of that commit (the SHA-256 of a large file, git's name of a small one). Where no commit is named only the one
//!   the branch is now counts ([`branch`]), not any that Hugging Face knows. Equal files stay, so nothing is downloaded
//!   again; others are put aside and fetched. Without an answer nothing is touched and it stays unchecked.
//! - **Before a run** ([`before_run`], after it waited for its turn): the code files of the model are the recorded ones,
//!   a branch is the recorded commit, and no other file lies beside them. Large files are read once while the folder
//!   stays there, the others each time. The run then downloads nothing.
//! - **When a folder comes into use** ([`look_again`]): the same for every known model, the large files by their size only.
//!
//! Python's own copies of the code are kept in the home (`PYTHONPYCACHEPREFIX`; older ones, `__pycache__`, go before each
//! look), and so are transformers' (`HF_MODULES_CACHE`), for neither would be seen here.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::family::Family;
use super::folder::{self, Place};
use super::folder_move::{PART, aside, is_aside};
use super::hub::{self, Listed, Named};
use super::recipe::{ModelFiles, Recipe, is_commit};
use super::sha1::Sha1;
use super::{Models, Paths, registry, store};
use crate::jobs::{JobCtx, JobError};
use crate::process::BoxFuture;

/// The key of the usual place in the [`Record`]; a folder's is its id.
const USUAL: &str = "usual";
/// Up to this size a file is read each time it is looked at, larger ones once ([`Hashes`]).
const SMALL: u64 = 4 << 20;
/// The largest config that is looked at for code in another repository.
const CONFIG: u64 = 4 << 20;
/// Hugging Face takes no larger file but as a large one, which has its SHA-256.
const GIT_NAMED: u64 = 100 << 20;

/// The code of the refusal when a file is not what was checked, and when Hugging Face does not answer.
pub const NOT_CHECKED: &str = "ModelNotChecked";
pub const NO_ANSWER: &str = "ModelCheckOffline";

/// A file as it was put there or checked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Of {
    size: u64,
    sha256: String,
}

/// What this home knows of one folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Known {
    /// This home made it: what the download library keeps beside the files is this home's too.
    ours: bool,
    models: BTreeSet<String>,
    /// By their path in a [`folder::Layout`].
    files: BTreeMap<String, Of>,
}

type Record = BTreeMap<String, Known>;

fn file(home: &Path) -> PathBuf {
    home.join("registry").join("model-files.json")
}

/// `None`: there is none. One that does not read knows nothing, of the usual place neither.
fn read(home: &Path) -> Option<Record> {
    let nothing = || Record::from([(USUAL.into(), Known::default())]);
    match std::fs::read(file(home)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(_) => Some(nothing()),
        Ok(b) => Some(serde_json::from_slice(&b).unwrap_or_else(|_| nothing())),
    }
}

/// One change at a time in this program.
static WRITING: Mutex<()> = Mutex::new(());

fn change(home: &Path, f: impl FnOnce(&mut Record)) -> io::Result<()> {
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let mut r = read(home).unwrap_or_default();
    let was = r.clone();
    f(&mut r);
    if r == was {
        return Ok(());
    }
    ovs_disk::write_whole(&file(home), serde_json::to_vec(&r)?)
}

fn key(place: &Place) -> &str {
    match place {
        Place::Moved(n) => &n.id,
        _ => USUAL,
    }
}

/// What is known of the folder in use; `None`: it is this home's own usual place, where nothing is checked.
fn known_here(home: &Path) -> Option<Known> {
    let place = folder::place(home);
    let of = read(home).and_then(|mut r| r.remove(key(&place)));
    if place == Place::Usual {
        return of;
    }
    Some(of.unwrap_or_default())
}

/// Whether model `id` was put into the folder in use by this home, or checked there.
pub(super) fn knows(home: &Path, id: &str) -> bool {
    known_here(home).is_none_or(|k| k.models.contains(id))
}

/// Model `id` is no longer known in the folder in use.
pub(super) fn forget(home: &Path, id: &str) {
    if known_here(home).is_none_or(|k| !k.models.contains(id)) {
        return;
    }
    let place = folder::place(home);
    let done = change(home, |r| {
        if let Some(k) = r.get_mut(key(&place)) {
            k.models.remove(id);
        }
    });
    if let Err(e) = done {
        eprintln!("warning: {id} could not be noted as not checked: {e}");
    }
}

/// A move is about to copy the downloads of the folder `from` into the usual place, which is empty. Should it stop, what
/// came is there and no more known than it was; without an entry it would be taken for this home's own.
pub(super) fn comes_home(home: &Path, from: Option<&str>) -> io::Result<()> {
    change(home, |r| {
        let known = from.and_then(|f| r.get(f)).cloned().unwrap_or_default();
        r.insert(USUAL.to_string(), known);
    })
}

/// The downloads of `home` are about to be used in the place `to` (a folder's id; `None`: the usual one), copied out of
/// `from`. What was known of the old place is known of the new one, and no more; of a usual place without a record all is
/// this home's own: `copied`, each file with its size and the SHA-256 it was copied with.
pub(super) fn moved(
    home: &Path,
    from: Option<&str>,
    to: Option<&str>,
    copied: impl IntoIterator<Item = (String, u64, [u8; 32])>,
) -> io::Result<()> {
    change(home, |r| {
        let known = match (r.get(from.unwrap_or(USUAL)), from) {
            (Some(k), _) => k.clone(),
            (None, Some(_)) => Known::default(),
            (None, None) => {
                let mut k = Known {
                    ours: true,
                    ..Known::default()
                };
                for (rel, size, sha) in copied {
                    if let Some(id) = marker_id(&rel) {
                        k.models.insert(id.to_string());
                    } else if rel.starts_with("hf/hub/")
                        && (rel.contains("/snapshots/") || rel.contains("/refs/"))
                    {
                        let sha256 = registry::hex(&sha);
                        k.files.insert(rel, Of { size, sha256 });
                    }
                }
                k
            }
        };
        r.insert(to.unwrap_or(USUAL).to_string(), known);
    })
}

fn marker_id(rel: &str) -> Option<&str> {
    let name = rel.strip_prefix("installed/")?.strip_suffix(".json")?;
    (!name.contains('/')).then_some(name)
}

/// The two kinds of file that hold numbers and nothing else.
fn is_weights(name: &str) -> bool {
    let n = name.to_lowercase();
    n.ends_with(".safetensors") || n.ends_with(".gguf")
}

// ---------------------------------------------------------------------------------------------------------------------
// What is there
// ---------------------------------------------------------------------------------------------------------------------

/// A file of one commit of a repository.
struct Found {
    path: PathBuf,
    /// Its path in the repository.
    name: String,
    /// Its path in a [`folder::Layout`].
    rel: String,
    size: u64,
    /// Nanoseconds since 1970.
    at: u64,
    /// It is no file of the repository's folder: a link that leads out of it.
    odd: bool,
}

fn written_at(m: &std::fs::Metadata) -> u64 {
    let t = m.modified().ok();
    t.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}

fn is_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

fn not_there(p: &Path) -> bool {
    matches!(std::fs::symlink_metadata(p), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

/// The commits of `repo` that are there: `rev`, or all when it names none ([`branch`] says which one is loaded).
fn commits(paths: &Paths, repo: &str, rev: Option<&str>) -> io::Result<Vec<String>> {
    if let Some(r) = rev.filter(|r| is_commit(r)) {
        return Ok(vec![r.to_string()]);
    }
    let dir = paths.repo_dir(repo).join("snapshots");
    if not_there(&dir) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)? {
        out.push(e?.file_name().to_string_lossy().into_owned());
    }
    out.sort();
    Ok(out)
}

/// The file that says which commit the branch `rev` of `repo` is (`None`: `main`), when there is one: what is loaded by
/// the name of a branch, or by none, is that commit. Nothing is loaded by a branch without it.
fn branch(paths: &Paths, repo: &str, rev: Option<&str>) -> io::Result<Option<Found>> {
    let rev = rev.filter(|r| !r.is_empty()).unwrap_or("main");
    if is_commit(rev) {
        return Ok(None);
    }
    let root = paths.repo_dir(repo);
    let name = root.file_name().unwrap_or_default().to_string_lossy();
    let rel = format!("hf/hub/{name}/refs/{rev}");
    let mut path = root.clone();
    for part in ["", "refs"].into_iter().chain(rev.split('/')) {
        if !part.is_empty() {
            path.push(part);
        }
        if not_there(&path) {
            return Ok(None);
        }
        if !is_dir(&path) {
            break;
        }
    }
    let m = std::fs::symlink_metadata(&path)?;
    Ok(Some(Found {
        odd: !m.is_file() || path != root.join("refs").join(rev),
        path,
        name: String::new(),
        rel,
        size: m.len(),
        at: written_at(&m),
    }))
}

/// The files of a commit. Python's own copies of code are removed on the way: it makes them again.
fn files_of(paths: &Paths, repo: &str, rev: &str) -> io::Result<Vec<Found>> {
    let root = paths.repo_dir(repo);
    let snapshots = root.join("snapshots");
    let dir = snapshots.join(rev);
    let name = root.file_name().unwrap_or_default().to_string_lossy();
    let rel = format!("hf/hub/{name}/snapshots/{rev}");
    for d in [&root, &snapshots, &dir] {
        if not_there(d) {
            return Ok(Vec::new());
        }
        if !is_dir(d) {
            return Ok(vec![Found {
                path: d.clone(),
                name: String::new(),
                rel,
                size: 0,
                at: 0,
                odd: true,
            }]);
        }
    }
    let mut out = Vec::new();
    walk(&dir, "", &rel, &stores(&root)?, &mut out)?;
    Ok(out)
}

/// Where the cache keeps the files the links of the repository `root` lead to: its own `blobs`, and the store for all of
/// them beside it, which OVS 0.2.0 let the library fill.
fn stores(root: &Path) -> io::Result<Vec<PathBuf>> {
    [Some(root), root.parent()]
        .into_iter()
        .flatten()
        .map(|d| d.join("blobs"))
        .filter(|b| is_dir(b))
        .map(|b| b.canonicalize())
        .collect()
}

fn walk(
    dir: &Path,
    above: &str,
    rel: &str,
    blobs: &[PathBuf],
    out: &mut Vec<Found>,
) -> io::Result<()> {
    let copies = dir.file_name().is_some_and(|d| d == "__pycache__");
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let path = e.path();
        let last = e.file_name().to_string_lossy().into_owned();
        let m = std::fs::symlink_metadata(&path)?;
        let name = format!("{above}{last}");
        if m.is_dir() {
            walk(&path, &format!("{name}/"), rel, blobs, out)?;
            if last == "__pycache__" {
                // Only when nothing is left in it.
                let _ = std::fs::remove_dir(&path);
            }
            continue;
        }
        // Put aside, or never finished: no loader takes a file of such a name.
        if is_aside(&last) || last.ends_with(PART) {
            continue;
        }
        if copies && m.is_file() && last.ends_with(".pyc") && std::fs::remove_file(&path).is_ok() {
            continue;
        }
        let mut f = Found {
            rel: format!("{rel}/{name}"),
            name,
            size: m.len(),
            at: written_at(&m),
            odd: false,
            path,
        };
        if m.is_symlink() {
            // The cache's own: to a file among its blobs ([`stores`]).
            let to = f.path.canonicalize().ok();
            match to.filter(|t| blobs.iter().any(|b| t.starts_with(b)) && t.is_file()) {
                Some(t) => {
                    let m = std::fs::metadata(t)?;
                    (f.size, f.at) = (m.len(), written_at(&m));
                }
                None => f.odd = true,
            }
        }
        out.push(f);
    }
    Ok(())
}

/// The SHA-256 of large files read in this session, by path with the size and time they had. Both are the choice of who
/// has the drive, so nothing is remembered of a folder that was away ([`seen_away`]).
pub(crate) type Hashes = Arc<Mutex<HashMap<PathBuf, (u64, u64, String)>>>;

pub(super) type Stopped<'a> = &'a (dyn Fn() -> bool + Sync);

/// The file's SHA-256, and git's name of it when it is small enough to have one that counts.
fn both(path: &Path, size: u64, stopped: Stopped<'_>) -> io::Result<(String, String)> {
    let mut f = std::fs::File::open(path)?;
    let (mut sha, mut git) = (Sha256::new(), Sha1::of_blob(size));
    let mut buf = vec![0; 1 << 20];
    loop {
        if stopped() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok((registry::hex(&sha.finalize()), git.done()));
        }
        sha.update(&buf[..n]);
        if size <= GIT_NAMED {
            git.update(&buf[..n]);
        }
    }
}

/// The folder was not there, or another one comes into use.
pub(super) fn seen_away(m: &Models) {
    m.hashes.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn sha_of(hashes: &Hashes, f: &Found, stopped: Stopped<'_>) -> io::Result<String> {
    sha_with(hashes, &f.path, (f.size, f.at), stopped)
}

/// The SHA-256 of the file `path`.
pub(super) fn sha_at(hashes: &Hashes, path: &Path, stopped: Stopped<'_>) -> io::Result<String> {
    let m = std::fs::metadata(path)?;
    sha_with(hashes, path, (m.len(), written_at(&m)), stopped)
}

fn sha_with(
    hashes: &Hashes,
    path: &Path,
    now: (u64, u64),
    stopped: Stopped<'_>,
) -> io::Result<String> {
    let (size, at) = now;
    if size <= SMALL {
        return Ok(both(path, size, stopped)?.0);
    }
    let lock = || hashes.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((s, t, sha)) = lock().get(path)
        && (*s, *t) == now
        && at != 0
    {
        return Ok(sha.clone());
    }
    let (sha, _) = both(path, size, stopped)?;
    lock().insert(path.to_path_buf(), (size, at, sha.clone()));
    Ok(sha)
}

// ---------------------------------------------------------------------------------------------------------------------
// Before a run
// ---------------------------------------------------------------------------------------------------------------------

/// The repositories (with the commit) `r` loads: its own, and those of the family's installed variants.
fn used(m: &Models, r: &Recipe, family: Option<&Family>) -> BTreeSet<(String, Option<String>)> {
    let mut out: BTreeSet<_> = r
        .files
        .iter()
        .map(|f| (f.repo.clone(), f.revision.clone()))
        .collect();
    if let Some(repo) = &r.repo
        && !out.iter().any(|(o, _)| o == repo)
    {
        out.insert((repo.clone(), r.revision.clone()));
    }
    let own = r.family.as_deref().filter(|_| family.is_none());
    let own = own.and_then(|id| m.family(id));
    if let Some(f) = family.or(own.as_ref()) {
        let files = named(m, r, f).map(|(_, v)| (v.files.repo.clone(), v.files.revision.clone()));
        out.extend(files);
    }
    out
}

/// The variants of `f` that the marker of `r` names, each with its part.
fn named<'a>(
    m: &Models,
    r: &Recipe,
    f: &'a Family,
) -> impl Iterator<Item = (&'a String, &'a super::family::Variant)> {
    let have = m.installed_variants(&r.id);
    f.parts
        .iter()
        .flat_map(|(part, p)| p.variants.iter().map(move |v| (part, v)))
        .filter(move |(part, v)| have.get(*part).is_some_and(|ids| ids.contains(&v.id)))
}

/// The repositories a config names as the place of its model's code (`auto_map`: `org/name--file.Class`).
fn named_elsewhere(f: &Found) -> Vec<String> {
    fn texts(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.extend(
                s.split_once("--")
                    .map(|(repo, _)| repo.to_string())
                    .filter(|r| store::plain_repo(r)),
            ),
            Value::Array(a) => a.iter().for_each(|v| texts(v, out)),
            Value::Object(o) => o.values().for_each(|v| texts(v, out)),
            _ => {}
        }
    }
    fn maps(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(o) => o.iter().for_each(|(k, v)| match k.as_str() {
                "auto_map" => texts(v, out),
                _ => maps(v, out),
            }),
            Value::Array(a) => a.iter().for_each(|v| maps(v, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if f.name.ends_with(".json")
        && f.size <= CONFIG
        && let Ok(v) = std::fs::read(&f.path)
            .and_then(|b| serde_json::from_slice::<Value>(&b).map_err(io::Error::other))
    {
        maps(&v, &mut out);
    }
    out
}

/// What a look at a model's files needs, apart from [`Models`], for a thread of its own.
struct Looking {
    paths: Paths,
    hashes: Hashes,
    used: BTreeSet<(String, Option<String>)>,
    known: Known,
}

impl Looking {
    fn at(m: &Models, r: &Recipe, family: Option<&Family>, known: Known) -> Looking {
        Looking {
            paths: m.paths.clone(),
            hashes: m.hashes.clone(),
            used: used(m, r, family),
            known,
        }
    }

    /// The first file that is not what this home put there or checked; `None`: all are. `quick`: large ones by size.
    fn wrong(&self, quick: bool) -> io::Result<Option<PathBuf>> {
        let mut todo: Vec<(String, Option<String>)> = self.used.iter().cloned().collect();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let known = |f: &Found| self.known.files.get(&f.rel).filter(|of| of.size == f.size);
        while let Some((repo, rev)) = todo.pop() {
            if let Some(b) = branch(&self.paths, &repo, rev.as_deref())? {
                let right = match known(&b).filter(|_| !b.odd) {
                    Some(of) => sha_of(&self.hashes, &b, &|| false)? == of.sha256,
                    None => false,
                };
                if !right {
                    return Ok(Some(b.path));
                }
            }
            for rev in commits(&self.paths, &repo, rev.as_deref())? {
                for f in files_of(&self.paths, &repo, &rev)? {
                    if f.odd {
                        return Ok(Some(f.path));
                    }
                    if is_weights(&f.name) {
                        continue;
                    }
                    let right = match known(&f) {
                        Some(of) => {
                            quick && f.size > SMALL
                                || sha_of(&self.hashes, &f, &|| false)? == of.sha256
                        }
                        None => false,
                    };
                    if !right {
                        return Ok(Some(f.path));
                    }
                    for r in named_elsewhere(&f) {
                        if seen.insert(r.clone()) {
                            todo.push((r, None));
                        }
                    }
                }
            }
        }
        Ok(None)
    }
}

/// That the files of a model were looked at ([`before_run`]): what [`super::install::Runs`] asks for.
#[derive(Debug, Clone, Copy)]
pub struct Checked {
    /// They are in a place that is checked: the run takes these and downloads none.
    pub(super) offline: bool,
}

/// Looks at the files of `r` (of `family`, when that is not kept yet) before a program loads them. Refused when one is
/// not what this home put there or checked: the model is not known from then on, and Install checks it.
pub async fn before_run(
    m: &Models,
    r: &Recipe,
    family: Option<&Family>,
) -> Result<Checked, JobError> {
    super::release::look(m, r).await?;
    let home = &m.paths.home;
    let mut path = PathBuf::new();
    // Twice: an install may have been putting files there, and have recorded them, while the first look went on.
    for _ in 0..2 {
        let Some(known) = known_here(home) else {
            return Ok(Checked { offline: false });
        };
        let look = Looking::at(m, r, family, known);
        let wrong = tokio::task::spawn_blocking(move || look.wrong(false))
            .await
            .map_err(JobError::failed)?
            .map_err(|e| JobError::failed(format!("The files of {} do not read: {e}", r.name)))?;
        let Some(p) = wrong else {
            return Ok(Checked { offline: true });
        };
        path = p;
        // Another model that has the same repository is being installed: its files are compared when they are all there.
        let coming = m.fetching.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if coming.iter().any(|d| path.starts_with(d)) {
            return Err(refused(
                "ModelsInUse",
                format!(
                    "{} was not started: files it loads too are being downloaded. Try again when that is done.",
                    r.name
                ),
            ));
        }
    }
    forget(home, &r.id);
    Err(refused(
        NOT_CHECKED,
        format!(
            "{} was not started: {} was changed, or OVS did not put it there. Install the model again to have its files \
             checked; what is right is not downloaded again.",
            r.name,
            path.display()
        ),
    ))
}

fn refused(code: &str, message: String) -> JobError {
    JobError::Refused {
        code: code.into(),
        message,
        url: None,
        settings: None,
    }
}

/// The folder came into use (at the start, or its drive is back): the known models whose code is not what it was are not
/// known any more. Large files are asked for their size only; [`before_run`] reads them. Blocking.
pub fn look_again(m: &Models) {
    seen_away(m);
    let home = &m.paths.home;
    if known_here(home).is_none() || !folder::place(home).there() {
        return;
    }
    // What does not read now is looked at again before it runs.
    let wrong = |r: &Recipe| {
        let known = known_here(home).unwrap_or_default();
        Looking::at(m, r, None, known).wrong(true).ok().flatten()
    };
    for r in m.recipes() {
        // Twice: an install may have been putting files there while the first look went on.
        if m.paths.marker(&r.id).is_file()
            && knows(home, &r.id)
            && wrong(&r).is_some()
            && let Some(p) = wrong(&r)
        {
            let p = p.display();
            eprintln!(
                "warning: {} is not used until it is checked: {p} was changed",
                r.id
            );
            forget(home, &r.id);
        }
    }
}

/// How much of `r` is there: what an install of an unchecked model reads and does not download.
pub(super) fn bytes_there(m: &Models, r: &Recipe, family: Option<&Family>) -> u64 {
    let mut n = super::release::bytes_there(&m.paths, r);
    for (repo, rev) in used(m, r, family) {
        for rev in commits(&m.paths, &repo, rev.as_deref()).unwrap_or_default() {
            let files = files_of(&m.paths, &repo, &rev).unwrap_or_default();
            n += files.iter().map(|f| f.size).sum::<u64>();
        }
    }
    n
}

/// Whether the add-ons `ids` may be used in a run: in a place that is checked, each file is one the add-on names, with
/// that SHA-256, is weights or a config, and is not on the blocked list. What an add-on says of itself came with the
/// folder, so the bytes are asked.
pub async fn before_addons(m: &Models, ids: Vec<String>) -> Result<(), JobError> {
    if ids.is_empty() || known_here(&m.paths.home).is_none() {
        return Ok(());
    }
    let (hashes, blocked) = (m.hashes.clone(), m.blocked());
    let addons: Vec<_> = ids
        .iter()
        .filter_map(|id| m.addon(id))
        .map(|a| (super::addon_install::files_dir(m, &a.id), a))
        .collect();
    let look = move || -> io::Result<Option<(String, String)>> {
        for (dir, a) in addons {
            let mut found = Vec::new();
            if is_dir(&dir) {
                walk(&dir, "", "", &[], &mut found)?;
            } else if !not_there(&dir) {
                return Ok(Some((a.name, "its folder is a link".into())));
            }
            // What the engine is told to load is among the files that are looked at.
            let there = |what: &str, folder: bool| {
                let what = what.replace('\\', "/");
                let within = format!("/{}/", what.trim_end_matches('/'));
                found.iter().any(|f| match folder {
                    true => format!("/{}", f.name).contains(&within),
                    false => f.name == what,
                })
            };
            for (what, folder) in [(&a.weight, false), (&a.encoder, true)] {
                if let Some(p) = what.as_ref().filter(|p| !there(p, folder)) {
                    return Ok(Some((a.name, format!("{p} is not one of its files"))));
                }
            }
            for f in found {
                let of = a.files.iter().find(|x| x.path == f.name);
                let kind = is_weights(&f.name) || f.name.to_lowercase().ends_with(".json");
                let Some(of) = of.filter(|_| kind && !f.odd) else {
                    return Ok(Some((
                        a.name,
                        format!("{} is not one of its files", f.name),
                    )));
                };
                let sha = sha_of(&hashes, &f, &|| false)?;
                if let Some((_, why)) = blocked.iter().find(|(b, _)| *b == sha) {
                    return Ok(Some((
                        a.name,
                        format!("the verified list blocks it ({why})"),
                    )));
                }
                if !of.sha256.eq_ignore_ascii_case(&sha) {
                    let why = format!("{} is not the file it was added with", f.name);
                    return Ok(Some((a.name, why)));
                }
            }
        }
        Ok(None)
    };
    let bad = tokio::task::spawn_blocking(look)
        .await
        .map_err(JobError::failed)?
        .map_err(|e| JobError::failed(format!("The files of an add-on do not read: {e}")))?;
    match bad {
        None => Ok(()),
        Some((name, why)) => Err(refused(
            "AddonNotUsed",
            format!("The add-on {name} was not used: {why}. Remove it and add it again."),
        )),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The check of an install
// ---------------------------------------------------------------------------------------------------------------------

/// What an install found right, to be recorded with [`know`]; `None`: in a place that is not checked.
pub(super) struct Right(Option<BTreeMap<String, Of>>);

/// What Hugging Face has, by repository and commit (of a recipe that names no commit also under "").
type Answers = BTreeMap<(String, String), Listed>;

/// The folders of repositories that files come into now, one entry for each install and repository.
pub(crate) type Fetching = Arc<Mutex<Vec<PathBuf>>>;

/// While it lives, files come into `dirs`.
struct Coming {
    all: Fetching,
    dirs: Vec<PathBuf>,
}

impl Coming {
    fn into(m: &Models, files: &[ModelFiles]) -> Coming {
        let dirs: Vec<PathBuf> = files.iter().map(|f| m.paths.repo_dir(&f.repo)).collect();
        let all = m.fetching.clone();
        all.lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(dirs.iter().cloned());
        Coming { all, dirs }
    }
}

impl Drop for Coming {
    fn drop(&mut self) {
        let mut all = self.all.lock().unwrap_or_else(|e| e.into_inner());
        for d in &self.dirs {
            if let Some(i) = all.iter().position(|x| x == d) {
                all.swap_remove(i);
            }
        }
    }
}

/// Downloads `files` of `r` with `get`. In a place that is checked what is there already is compared first, what came is
/// compared after, and only files that are right stay under their names.
pub(super) async fn fetch<G>(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    mut files: Vec<ModelFiles>,
    get: G,
) -> Result<Right, JobError>
where
    G: Fn(Vec<ModelFiles>) -> BoxFuture<'static, Result<(), JobError>> + Send + Sync,
{
    let Some(known) = known_here(&m.paths.home) else {
        get(files).await?;
        return Ok(Right(None));
    };
    let mut answers = Answers::new();
    ask(m, r, &files, &mut answers).await?;
    let mut check = Check {
        paths: m.paths.clone(),
        hashes: m.hashes.clone(),
        doubt: !known.ours,
        known: known.files,
        right: BTreeMap::new(),
        aside: Vec::new(),
        elsewhere: BTreeSet::new(),
    };
    ctx.log("Checking the files that are there…".to_string());
    check = check.run(ctx, &files, &answers, true).await?;
    for _ in 0..4 {
        let _coming = Coming::into(m, &files);
        let before = check.clone();
        let came = match get(files.clone()).await {
            Ok(()) => check.run(ctx, &files, &answers, false).await,
            Err(e) => Err(e),
        };
        check = match came {
            Ok(c) => c,
            // Another model may load the same repository: what came of it so far is compared and known, or put aside.
            Err(e) => {
                before.settle(m, files, answers).await;
                return Err(e);
            }
        };
        // As above, and before the files are no longer said to be coming: this model's marker is written later.
        found_right(&m.paths.home, check.right.clone()).map_err(JobError::failed)?;
        // Code the model takes from another repository belongs to it: as that one's `main` is now, whatever commit the
        // recipe itself has of it.
        let pinned = |f: &ModelFiles| f.revision.as_deref().is_some_and(is_commit);
        let more: Vec<ModelFiles> = std::mem::take(&mut check.elsewhere)
            .into_iter()
            .filter(|e| files.iter().all(|f| &f.repo != e || pinned(f)))
            .map(|repo| ModelFiles {
                allow: vec!["*.py".into(), "*.json".into()],
                revision: None,
                gated: files.iter().any(|f| f.repo == repo && f.gated),
                sha256: BTreeMap::new(),
                repo,
            })
            .collect();
        if check.aside.is_empty() && more.is_empty() {
            return Ok(Right(Some(check.right)));
        }
        if !more.is_empty() {
            files.extend(more);
            ask(m, r, &files, &mut answers).await?;
            check = check.run(ctx, &files, &answers, true).await?;
        }
    }
    Err(refused(
        "ModelDownloadDiffers",
        format!(
            "{} was not installed: what is downloaded for it is not what Hugging Face says it has. Try again later.",
            r.name
        ),
    ))
}

/// Whether Hugging Face answers for `r`: asked before an install of an unchecked model does anything else.
pub(super) async fn can_ask(m: &Models, r: &Recipe) -> Result<(), JobError> {
    let first: Vec<ModelFiles> = r.files.first().cloned().into_iter().collect();
    ask(m, r, &first, &mut Answers::new()).await
}

/// Asks for the commit of each of `files` that is not in `answers`: the one it names, or what its branch is now. Of
/// other commits that are there nothing is asked, for Hugging Face answers for a stranger's pull request too.
async fn ask(
    m: &Models,
    r: &Recipe,
    files: &[ModelFiles],
    answers: &mut Answers,
) -> Result<(), JobError> {
    let no = |e: String| {
        refused(
            NO_ANSWER,
            format!(
                "The files of {} could not be checked: {} They stay as they are; try again with the internet.",
                r.name,
                e.trim_end_matches('.').to_string() + "."
            ),
        )
    };
    let token = super::install::download_token(m, files)
        .await
        .map_err(|e| no(e.message().unwrap_or_default().to_string()))?;
    for f in files {
        let of = (f.repo.clone(), f.revision.clone().unwrap_or_default());
        if answers.contains_key(&of) {
            continue;
        }
        let rev = Some(of.1.as_str())
            .filter(|r| !r.is_empty())
            .unwrap_or("main");
        let got = hub::listed(m.fetch.clone(), token.clone(), &f.repo, rev)
            .await
            .map_err(no)?;
        answers.insert((f.repo.clone(), got.sha.clone()), got.clone());
        answers.insert(of, got);
    }
    Ok(())
}

#[derive(Clone)]
struct Check {
    paths: Paths,
    hashes: Hashes,
    /// Not everything the download library may take is this home's: weights are compared too after a download.
    doubt: bool,
    known: BTreeMap<String, Of>,
    right: BTreeMap<String, Of>,
    aside: Vec<PathBuf>,
    /// Repositories that configs name as the place of code.
    elsewhere: BTreeSet<String>,
}

impl Check {
    /// `before`: what is there before a download, else what is there after it.
    async fn run(
        mut self,
        ctx: &JobCtx,
        files: &[ModelFiles],
        answers: &Answers,
        before: bool,
    ) -> Result<Check, JobError> {
        let (cancel, files, answers) = (ctx.cancel_token(), files.to_vec(), answers.clone());
        self.aside.clear();
        let done = tokio::task::spawn_blocking(move || {
            for f in &files {
                self.repo(f, &answers, before, &|| cancel.is_cancelled())
                    .map_err(|e| (e, f.repo.clone()))?;
            }
            Ok(self)
        });
        let done: Result<Check, (io::Error, String)> = done.await.map_err(JobError::failed)?;
        if ctx.is_cancelled() {
            return Err(JobError::Cancelled);
        }
        let check = done.map_err(|(e, repo)| {
            JobError::failed(format!("The files of {repo} could not be checked: {e}"))
        })?;
        for p in &check.aside {
            let p = p.display();
            ctx.log(format!("Put aside, not what Hugging Face has: {p}"));
        }
        Ok(check)
    }

    /// The check after a download that failed or was cancelled.
    async fn settle(mut self, m: &Models, files: Vec<ModelFiles>, answers: Answers) {
        let home = m.paths.home.clone();
        let done = tokio::task::spawn_blocking(move || {
            for f in &files {
                self.repo(f, &answers, false, &|| false)?;
            }
            found_right(&home, self.right)
        });
        if let Err(e) = done.await.unwrap_or_else(|e| Err(io::Error::other(e))) {
            eprintln!("warning: what was downloaded was not checked: {e}");
        }
    }

    fn repo(
        &mut self,
        f: &ModelFiles,
        answers: &Answers,
        before: bool,
        stopped: Stopped<'_>,
    ) -> io::Result<()> {
        for rev in commits(&self.paths, &f.repo, f.revision.as_deref())? {
            let listed = answers.get(&(f.repo.clone(), rev.clone()));
            for x in files_of(&self.paths, &f.repo, &rev)? {
                self.file(f, x, listed, before, stopped)?;
            }
        }
        if let Some(b) = branch(&self.paths, &f.repo, f.revision.as_deref())? {
            let now = answers.get(&(f.repo.clone(), f.revision.clone().unwrap_or_default()));
            self.branch(b, now)?;
        }
        if before && !self.doubt {
            self.doubt = self.loose(&f.repo)?;
        }
        Ok(())
    }

    /// What a branch is said to be: the commit Hugging Face says it is `now`, or the one recorded before.
    fn branch(&mut self, b: Found, now: Option<&Listed>) -> io::Result<()> {
        if !b.odd && b.size <= SMALL {
            let (sha256, _) = both(&b.path, b.size, &|| false)?;
            let of = Of {
                size: b.size,
                sha256,
            };
            let is_now = now.is_some_and(|l| {
                of.sha256 == registry::hex(&Sha256::digest(&l.sha)) && of.size == l.sha.len() as u64
            });
            if is_now || self.known.get(&b.rel) == Some(&of) {
                self.right.insert(b.rel, of);
                return Ok(());
            }
        }
        self.aside.push(b.path.clone());
        put_aside(&b.path)
    }

    fn file(
        &mut self,
        f: &ModelFiles,
        x: Found,
        listed: Option<&Listed>,
        before: bool,
        stopped: Stopped<'_>,
    ) -> io::Result<()> {
        let weights = is_weights(&x.name);
        let had = self.right.get(&x.rel).or_else(|| self.known.get(&x.rel));
        let had = had.filter(|of| of.size == x.size && !x.odd);
        if let Some(of) = had
            && (weights || sha_of(&self.hashes, &x, stopped)? == of.sha256)
        {
            self.elsewhere.extend(named_elsewhere(&x));
            return Ok(());
        }
        // (Weights of a commit nothing is known of hold no code either, and are too large to fetch again.)
        if weights && !x.odd && (listed.is_none() || !before && !self.doubt) {
            return Ok(());
        }
        // Only a file of the right size is read.
        if let Some((_, named)) = listed
            .and_then(|l| l.files.get(&x.name))
            .filter(|(size, _)| *size == x.size && !x.odd)
        {
            let (sha, git) = both(&x.path, x.size, stopped)?;
            let same = match (f.sha256.get(&x.name), named) {
                (Some(s), _) | (None, Named::Sha256(s)) => s.eq_ignore_ascii_case(&sha),
                (None, Named::Git(s)) => s.eq_ignore_ascii_case(&git),
                (None, Named::Nothing) => {
                    let e = format!("Hugging Face does not say what {} is.", x.name);
                    return Err(io::Error::other(e));
                }
            };
            if same {
                self.elsewhere.extend(named_elsewhere(&x));
                let of = Of {
                    size: x.size,
                    sha256: sha,
                };
                self.right.insert(x.rel, of);
                return Ok(());
            }
        }
        self.aside.push(x.path.clone());
        put_aside(&x.path)
    }

    /// Whether the cache of `repo` holds bytes no compared file leads to: a download that stopped, or something put there
    /// for the download library to take.
    fn loose(&self, repo: &str) -> io::Result<bool> {
        let blobs = self.paths.repo_dir(repo).join("blobs");
        if not_there(&blobs) {
            return Ok(false);
        }
        let mut led = BTreeSet::new();
        for rev in commits(&self.paths, repo, None)? {
            for f in files_of(&self.paths, repo, &rev)? {
                if self.right.contains_key(&f.rel) || self.known.contains_key(&f.rel) {
                    led.insert(f.path.canonicalize()?);
                }
            }
        }
        for e in std::fs::read_dir(blobs)? {
            let e = e?;
            let (p, name) = (e.path(), e.file_name());
            if is_aside(&name.to_string_lossy()) {
                continue;
            }
            match p.canonicalize() {
                Ok(to) if led.contains(&to) => {}
                Ok(_) => return Ok(true),
                // A link whose file in the store was put aside holds nothing.
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(false)
    }
}

/// Gives the file another name, under which nothing loads it. Of a link: the file it leads to in the cache; the link
/// itself holds nothing and goes.
fn put_aside(path: &Path) -> io::Result<()> {
    if !std::fs::symlink_metadata(path)?.is_symlink() {
        return aside(path);
    }
    let blobs = path
        .ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "snapshots"))
        .and_then(Path::parent)
        .and_then(|root| stores(root).ok());
    if let (Some(blobs), Ok(to)) = (blobs, path.canonicalize())
        && blobs.iter().any(|b| to.starts_with(b))
        && to.is_file()
    {
        aside(&to)?;
    }
    std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path))
}

/// These files of the folder in use are right, whichever model loads them.
fn found_right(home: &Path, files: BTreeMap<String, Of>) -> io::Result<()> {
    let place = folder::place(home);
    change(home, |r| {
        let k = r.entry(key(&place).to_string()).or_default();
        k.files.extend(files);
    })
}

/// The files of `id` in the folder in use are right: it is known from now on.
pub(super) fn know(home: &Path, id: &str, right: Right) -> io::Result<()> {
    let Some(files) = right.0 else {
        return Ok(());
    };
    let place = folder::place(home);
    change(home, |r| {
        let k = r.entry(key(&place).to_string()).or_default();
        k.models.insert(id.to_string());
        k.files.extend(files);
    })
}

/// The variants (part, id, files) an unchecked `r` has there, as its marker says: an install of it takes them too, so
/// that they are checked and not left behind.
pub(super) fn variants_there(
    m: &Models,
    r: &Recipe,
    family: Option<&Family>,
) -> Vec<(String, String, ModelFiles)> {
    let Some(f) = family.filter(|_| m.unchecked(&r.id)) else {
        return Vec::new();
    };
    named(m, r, f)
        .filter(|(_, v)| m.files_on_disk(&v.files, &super::shared_of(r, &v.files)))
        .map(|(part, v)| (part.clone(), v.id.clone(), v.files.clone()))
        .collect()
}
