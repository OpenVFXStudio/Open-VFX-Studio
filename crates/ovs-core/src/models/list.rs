//! The signed list of the model collection as this home has it (`<home>/registry/index.json` with its signature), and the
//! files of one entry, fetched when it is installed ([`bring`]).
//!
//! The list says of each entry all the library shows (`card`: its recipe without the texts only an installed model
//! needs), and names its files with their SHA-256 and the builds each is for ([`super::builds`]). So however many entries
//! there are, a PC fetches one file, and of an entry only what its kind of PC runs, once somebody installs it.
//! `<home>/registry/recipes` holds the installed entries, and one whose install is under way. `scripts/registry-sign.mjs`
//! makes the list.
//!
//! It is read once and kept in memory until the file changes ([`Once`]).
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use ed25519_dalek::VerifyingKey;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::builds::{LeftOut, State};
use super::collection::{self, Withdrawn, entry_id};
use super::family::{self, Family};
use super::recipe::{self, Recipe};
use super::registry::{self, entry_file, hex, plain, swap_in};
use super::{Models, builds, install, kept};
use crate::jobs::JobError;

/// The form of the list this OVS reads.
pub(super) const VERSION: u32 = 3;

#[derive(Debug, Deserialize)]
pub(super) struct Index {
    pub version: u32,
    /// When the list was made (ISO 8601 UTC, so later sorts after).
    #[serde(default)]
    pub generated: Option<String>,
    pub recipes: Vec<Entry>,
    /// Verified add-ons: each entry's files are `<base>/addons/<path>`.
    #[serde(default)]
    pub addons: Option<Vec<Entry>>,
    /// Files no add-on may use.
    #[serde(default)]
    pub blocked: Option<Vec<Blocked>>,
    /// Entries taken back: all of them, each time (absent: a list from before, which changes nothing).
    #[serde(default)]
    pub withdrawn: Option<Vec<Withdrawn>>,
}

#[derive(Debug, Deserialize, serde::Serialize)]
pub(super) struct Blocked {
    pub sha256: String,
    #[serde(default)]
    pub why: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Entry {
    pub id: String,
    /// The oldest OVS that reads its files.
    #[serde(default)]
    needs_ovs: Option<String>,
    /// Its recipe as the library shows it (an add-on has none).
    #[serde(default)]
    card: Value,
    /// Its parts and the sizes each comes in (`family.json`), when the engine runs it by a family.
    #[serde(default)]
    family: Value,
    pub files: Vec<FileEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct FileEntry {
    pub path: String,
    pub sha256: String,
    /// The builds it is for; absent: all.
    #[serde(default, rename = "for")]
    of: Option<Vec<String>>,
}

impl FileEntry {
    pub fn is(&self, bytes: &[u8]) -> bool {
        hex(&Sha256::digest(bytes)) == self.sha256.to_lowercase()
    }
}

/// An entry this OVS can run.
#[derive(Debug)]
pub(super) struct Listed {
    /// Its recipe as the list has it, under its id in the collection.
    pub card: Recipe,
    pub family: Option<Family>,
    files: Vec<FileEntry>,
}

impl Listed {
    /// The files a PC with the build `key` needs.
    pub fn files_for(&self, key: Option<&str>) -> impl Iterator<Item = &FileEntry> {
        self.files.iter().filter(move |f| {
            f.of.as_ref()
                .is_none_or(|of| key.is_some_and(|k| of.iter().any(|o| o == k)))
        })
    }

    /// Whether `files` are all that one kind of PC needs of it, and nothing else.
    pub fn is_just(&self, files: &kept::Files) -> bool {
        let just = |key: Option<&str>| {
            let mut named = 0;
            let mut all = self.files_for(key).inspect(|_| named += 1);
            all.all(|f| files.get(&f.path).is_some_and(|b| f.is(b))) && {
                drop(all);
                named == files.len()
            }
        };
        let builds = &self.card.entry.builds;
        if builds.is_empty() {
            return just(None);
        }
        let mut runs = builds.iter().filter(|(_, b)| b.state != State::DoesNotRun);
        runs.any(|(key, _)| just(Some(key)))
    }
}

/// What a list has for this OVS, by id.
#[derive(Debug, Default)]
pub(super) struct List {
    /// `false`: there is none here, or not one this OVS takes.
    pub reads: bool,
    pub entries: BTreeMap<String, Listed>,
    pub left_out: Vec<LeftOut>,
}

/// The entries of `index` this OVS can run, whose files go to `dir`. An error: something in it no list of ours has.
pub(super) fn check(index: &mut Index, dir: &Path) -> Result<List, String> {
    let version = env!("CARGO_PKG_VERSION");
    let mut out = List {
        reads: true,
        ..List::default()
    };
    for e in &mut index.recipes {
        let bad_id = || format!("the model list has a bad id {:?}", e.id);
        if !plain(&e.id) {
            return Err(bad_id());
        }
        // Made for a newer OVS: its card and files may be of a kind this one does not know.
        if let Some(l) = builds::left_out(&e.id, e.needs_ovs.as_deref(), None, version) {
            out.left_out.push(l);
            continue;
        }
        if let Some(f) = e.files.iter().find(|f| !entry_file(&f.path)) {
            return Err(format!("the model list has a bad file {:?}", f.path));
        }
        let unread = || LeftOut {
            id: e.id.clone(),
            needs_ovs: None,
        };
        let card = serde_json::from_value::<Recipe>(std::mem::take(&mut e.card));
        let Some(mut card) = card.ok().filter(|c| recipe::check(c).is_ok()) else {
            // A later OVS may know what it says.
            out.left_out.push(unread());
            continue;
        };
        if card.id != e.id {
            return Err(bad_id());
        }
        if let Some(l) = collection::left_out(&e.id, &card) {
            out.left_out.push(l);
            continue;
        }
        card.dir = dir.join(&e.id);
        let files = std::mem::take(&mut e.files);
        let mut family = serde_json::from_value::<Option<Family>>(e.family.take()).unwrap_or(None);
        if !whole(&card, family.as_ref(), &files) {
            out.left_out.push(unread());
            continue;
        }
        if let Some(f) = &mut family {
            f.dir = card.dir.clone();
        }
        let entry = Listed {
            card,
            family,
            files,
        };
        out.entries.insert(e.id.clone(), entry);
    }
    Ok(out)
}

/// Whether an entry that names a family brings it: its own, the list's word of it and both files. One that names none
/// brings none.
fn whole(card: &Recipe, family: Option<&Family>, files: &[FileEntry]) -> bool {
    let has = |name: &str| files.iter().any(|f| f.path == name);
    match &card.family {
        None => family.is_none() && !has("family.json") && !has("family.py"),
        Some(id) => {
            *id == card.id
                && family.is_some_and(|f| family::check(f, &card.id).is_ok())
                && has("family.json")
                && has("family.py")
        }
    }
}

/// `index` when it is a list of the collection (signed with `sig`) in the form this OVS reads.
fn read(m: &Models, index: &[u8], sig: &[u8]) -> Option<Index> {
    let key = VerifyingKey::from_bytes(m.registry_key()).ok()?;
    if registry::signed(index, sig, &key) != Ok(true) {
        return None;
    }
    let index: Index = serde_json::from_slice(index).ok()?;
    (index.version == VERSION).then_some(index)
}

/// The list here.
pub(super) fn here(m: &Models) -> Arc<List> {
    m.list.get(&kept::list_file(m), || {
        let read = kept::home_list(m).and_then(|(index, sig)| read(m, &index, &sig));
        read.and_then(|mut i| check(&mut i, &m.paths.registry_recipes()).ok())
            .unwrap_or_default()
    })
}

/// Whether `index` is a list of the collection (signed with `sig`) that this OVS would take, whose entry `id` is just
/// these files and one this OVS can run.
pub(super) fn lists(m: &Models, index: &[u8], sig: &[u8], id: &str, files: &kept::Files) -> bool {
    let Some(mut index) = read(m, index, sig) else {
        return false;
    };
    if registry::too_old(
        index.generated.as_deref(),
        registry::floor(m.registry_key()),
    )
    .is_some()
    {
        return false;
    }
    index.recipes.retain(|e| e.id == id);
    let Ok(list) = check(&mut index, Path::new("")) else {
        return false;
    };
    list.entries.get(id).is_some_and(|e| e.is_just(files))
}

/// `r` without what the list does not say: what a person was told before an install.
fn told(r: &Recipe) -> Recipe {
    let mut r = r.clone();
    r.guide = None;
    r.python.lock_bytes.clear();
    r.files.iter_mut().for_each(|f| f.sha256.clear());
    r.inputs.iter_mut().for_each(|i| i.hint = None);
    if let Some(b) = &mut r.entry.build {
        b.settings = None;
    }
    r
}

/// Of a family, what the list says of it: its parts, their sizes and files.
fn told_parts(f: Family) -> Family {
    let mut f = f;
    f.dir.clear();
    for v in f.parts.values_mut().flat_map(|p| &mut p.variants) {
        v.files.sha256.clear();
    }
    f
}

/// `r` with all its files here: of an entry that is not installed, those this kind of PC runs are fetched, checked by
/// the signed list and put with the installed ones. When the site has others by now, its new list comes first; the
/// install goes on when that says the same of the entry as the person was told.
pub async fn bring(m: &Models, r: Recipe) -> Result<Recipe, JobError> {
    if !r.dir.starts_with(m.paths.registry_recipes()) {
        return Ok(r);
    }
    let gpu = m.gpu().await;
    let r = collection::here(m, r);
    let parts = m.family_of(&r).map(told_parts);
    let mut asked_again = false;
    loop {
        let from = collection::seen(m).from.or_else(registry::registry_url);
        let no = {
            let _one_at_a_time = m.registry_lock.lock().await;
            // An installed version stays as it is.
            if m.paths.marker(&r.id).is_file() && r.dir.join("recipe.json").is_file() {
                return Ok(r);
            }
            let list = here(m);
            let Some(e) = list.entries.get(entry_id(&r.id)) else {
                return Err(install::list_changed(&r));
            };
            let version = r.entry.build.as_ref().and_then(|b| b.version.as_deref());
            let here = |whole| builds::for_pc_as(whole, m.place().os, &gpu, version);
            let now = here(collection::listed(e.card.clone()));
            let parts_now = e.family.clone().map(|mut f| {
                f.id = now.family.clone().unwrap_or_default();
                told_parts(f)
            });
            if told(&now) != told(&r) || parts_now != parts {
                return Err(install::list_changed(&r));
            }
            let key = now.entry.build.as_ref().map(|b| b.key.as_str());
            match fetch(m, from.as_deref(), e, key).await {
                Ok(()) => {
                    let whole = recipe::load(&r.dir).map_err(JobError::failed)?;
                    return Ok(here(collection::listed(whole)));
                }
                Err(e) => e,
            }
        };
        let new_list = match &from {
            Some(base) if !asked_again => {
                registry::refresh_with_key(m, base, m.registry_key()).await
            }
            _ => return Err(JobError::failed(no)),
        };
        if new_list.is_err() {
            return Err(JobError::failed(no));
        }
        asked_again = true;
    }
}

/// Puts the files of `e` for the build `key` where the home has them, fetching those that are not there.
async fn fetch(
    m: &Models,
    base: Option<&str>,
    e: &Listed,
    key: Option<&str>,
) -> Result<(), String> {
    let (id, target) = (&e.card.id, &e.card.dir);
    let mut files = kept::Files::new();
    let mut new = false;
    for f in e.files_for(key) {
        let bytes = match std::fs::read(target.join(&f.path)).ok().filter(|b| f.is(b)) {
            Some(b) => b,
            None => {
                new = true;
                get_file(m, base, id, f).await?
            }
        };
        files.insert(f.path.clone(), bytes);
    }
    let there = || std::fs::read_dir(target).map_or(0, |d| d.count());
    if !new && there() == files.len() {
        return Ok(());
    }
    let staging = m
        .paths
        .home
        .join("registry")
        .join(format!(".incoming-{}", crate::jobs::random_uuid()));
    let put = || -> Result<(), String> {
        kept::write_all(&staging, &files).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(m.paths.registry_recipes()).map_err(|e| e.to_string())?;
        swap_in(&staging, target)
    };
    let done = put();
    let _ = std::fs::remove_dir_all(&staging);
    done
}

/// The file `f` of entry `id` from the site at `base`, as the list names it.
pub(super) async fn get_file(
    m: &Models,
    base: Option<&str>,
    id: &str,
    f: &FileEntry,
) -> Result<Vec<u8>, String> {
    let base = base.ok_or("there is no address to fetch the model's files from")?;
    let url = format!("{base}/{id}/{}", f.path);
    let bytes = registry::get(m, url, registry::MAX_FILE, &format!("{id}/{}", f.path)).await?;
    if !f.is(&bytes) {
        return Err(format!(
            "{id}/{} does not match the signed list, so it is not used. Try again in a few minutes.",
            f.path
        ));
    }
    Ok(bytes)
}
