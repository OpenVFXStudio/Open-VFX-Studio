//! The files an installed entry of the collection was installed with (its recipe, adapter, package lock), kept beside its
//! marker, so that they go wherever the models go: the list in the home changes while a drive is away, and another home
//! that uses the folder may never have had that version. Without them a marker says "installed" of a model nobody can
//! run, and nobody knows which downloads are its own.
//!
//! `installed/<id>@<digest>/` holds the files and, when the list in the home has just this version, that list with its
//! signature. The marker names the digest (`list`). [`bring_back`] puts them in the home's list again.
//!
//! **A folder is something another person may hand over, so nothing in it is believed.** Files come back only
//! - when this home installed just these bytes itself: their digest is in `<home>/registry/installed.json`, which never
//!   leaves the home; or
//! - when they stand the test a fetched list stands ([`may_come`]): the maintainers' signature over a list that names each
//!   of the files with its SHA-256, no other file, this OVS can run it, it was not withdrawn, and the list is not older
//!   than the one here, which does not have the entry, or has it in just this version. An old list brings no old version over a newer one, as an old list
//!   is not taken from the site either. A home without a list fetches one first; until then the entry waits.
//!
//! The marker is written last and names the digest, so that a crash leaves the old version or the new one, never a mix:
//! [`bring_back`] makes the rest fit what the marker says. The same digest is in the environment of a model with its own
//! (they stay in the home), and comes off it before anything is installed there. An install during which a list came with
//! another version of the entry ends without a marker ([`version`], asked at its start and at its end), or the packages
//! of one version would get the name of the other. A model of the list counts as installed only when the marker, the
//! files in the home's list and the environment name the same version ([`fits`]).
//!
//! Whatever else is there stays where it is and is never read as a recipe. What an agent made is not kept here at all: it
//! has no signature, so it never comes in from a folder.
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::collection::{self, entry_id};
use super::folder;
use super::recipe::Recipe;
use super::{Models, builds, checked, list, registry, store};

/// The marker's field with the digest of the files.
const FIELD: &str = "list";
/// The file in an environment with the digest of the files it was made for.
const ENV: &str = "ovs-list";
const INDEX: &str = "index.json";
const SIG: &str = "index.json.sig";
/// How much of the digest is in the folder's name.
const SHORT: usize = 16;
/// Far more files than an entry has.
const MOST: usize = 64;

/// An entry's files by name.
pub(super) type Files = BTreeMap<String, Vec<u8>>;

/// Whether `installed/<name>/` is one of these folders.
pub(super) fn is_folder(name: &str) -> bool {
    name.split_once('@').is_some_and(|(id, d)| {
        registry::plain(entry_id(id))
            && d.len() == SHORT
            && d.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// Whether such a folder has a file of this name.
pub(super) fn is_file(name: &str) -> bool {
    [INDEX, SIG].contains(&name) || registry::entry_file(name)
}

/// One file of at most `max` bytes; a link is none.
fn read_file(p: &Path, max: u64) -> Option<Vec<u8>> {
    let m = std::fs::symlink_metadata(p).ok()?;
    if !m.is_file() || m.len() > max {
        return None;
    }
    let mut out = Vec::new();
    std::fs::File::open(p)
        .ok()?
        .take(max + 1)
        .read_to_end(&mut out)
        .ok()?;
    (out.len() as u64 <= max).then_some(out)
}

/// The files of the entry in `dir`; `None`: there is no recipe, or something in it is not a plain file.
pub(super) fn read(dir: &Path) -> Option<Files> {
    if !std::fs::symlink_metadata(dir).ok()?.is_dir() {
        return None;
    }
    let mut out = Files::new();
    for e in std::fs::read_dir(dir).ok()? {
        let e = e.ok()?;
        let name = e.file_name().to_string_lossy().into_owned();
        if registry::entry_file(&name) {
            out.insert(name, read_file(&e.path(), registry::MAX_FILE)?);
        }
        if out.len() > MOST {
            return None;
        }
    }
    out.contains_key("recipe.json").then_some(out)
}

/// Writes `files` into the new folder `dir`, which [`registry::swap_in`] then puts in place.
pub(super) fn write_all(dir: &Path, files: &Files) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (name, bytes) in files {
        // Flushed: with the folder, by `swap_in`.
        std::fs::write(dir.join(name), bytes)?;
    }
    Ok(())
}

/// Names entry `id` with just these files.
/// The short name of the version of entry `id` in `dir`.
pub(super) fn version_of(id: &str, dir: &Path) -> Option<String> {
    let mut d = digest(id, &read(dir)?);
    d.truncate(SHORT);
    Some(d)
}

fn digest(id: &str, files: &Files) -> String {
    let mut h = Sha256::new();
    h.update(id.as_bytes());
    for (name, bytes) in files {
        h.update([0]);
        h.update(name.as_bytes());
        h.update([0]);
        h.update(Sha256::digest(bytes));
    }
    registry::hex(&h.finalize())
}

fn beside(m: &Models, id: &str, digest: &str) -> PathBuf {
    let name = format!("{id}@{}", &digest[..SHORT]);
    m.paths.downloads().installed.join(name)
}

/// The digests of what this home installed.
fn own_file(m: &Models) -> PathBuf {
    m.paths.home.join("registry").join("installed.json")
}

fn own(m: &Models) -> BTreeSet<String> {
    std::fs::read(own_file(m))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Where the list in the home is.
pub(super) fn list_file(m: &Models) -> PathBuf {
    m.paths.home.join("registry").join(INDEX)
}

/// The list in the home with its signature.
pub(super) fn home_list(m: &Models) -> Option<(Vec<u8>, Vec<u8>)> {
    list_in(&m.paths.home.join("registry"))
}

fn list_in(dir: &Path) -> Option<(Vec<u8>, Vec<u8>)> {
    Some((
        read_file(&dir.join(INDEX), registry::MAX_INDEX)?,
        read_file(&dir.join(SIG), registry::MAX_SIG)?,
    ))
}

/// Remembers the list as fetched and checked. Its signature goes first: whoever sees the new list finds that beside it.
pub(super) fn keep_list(m: &Models, index: &[u8], sig: &[u8]) -> io::Result<()> {
    let dir = m.paths.home.join("registry");
    ovs_disk::write_whole(&dir.join(SIG), sig)?;
    ovs_disk::write_whole(&dir.join(INDEX), index)
}

/// What `id` was installed with, all on the disk: the marker that is written next names it ([`Kept::name_in`]).
pub(super) struct Kept(String);

impl Kept {
    pub fn name_in(&self, marker: &mut Value) {
        marker[FIELD] = json!(self.0);
    }

    /// The marker is there: the versions kept before go.
    pub fn done(self, m: &Models, id: &str) {
        drop_kept(m, id, Some(&beside(m, id, &self.0)));
    }
}

/// Before the marker of entry `id` is written: its files as this home has them go beside it, and its environment says
/// that it is theirs.
pub(super) fn prepare(m: &Models, id: &str) -> io::Result<Kept> {
    let (files, digest) = here(m, id)
        .ok_or_else(|| io::Error::other(format!("the files of {id} in the list do not read")))?;
    let mut known = own(m);
    if known.insert(digest.clone()) {
        ovs_disk::write_whole(&own_file(m), serde_json::to_vec(&known)?)?;
    }
    write_beside(m, id, &files, &digest)?;
    let env = m.paths.model_env(id);
    if env.is_dir() {
        ovs_disk::write_whole(&env.join(ENV), &digest)?;
    }
    Ok(Kept(digest))
}

/// The version in `dir`, a folder of the list or of the updates that wait; `None`: another folder, or it does not read.
pub(super) fn version(m: &Models, id: &str, dir: &Path) -> Option<String> {
    let of_the_list = [m.paths.registry_recipes(), m.paths.registry_newer()];
    if !of_the_list.iter().any(|l| dir.starts_with(l)) {
        return None;
    }
    read(dir).map(|f| digest(entry_id(id), &f))
}

/// The files of entry `id` in the home's list, and their digest.
fn here(m: &Models, id: &str) -> Option<(Files, String)> {
    let entry = entry_id(id);
    let files = read(&m.paths.registry_recipes().join(entry))?;
    let digest = digest(entry, &files);
    Some((files, digest))
}

fn write_beside(m: &Models, id: &str, files: &Files, digest: &str) -> io::Result<()> {
    let dir = beside(m, id, digest);
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| !m.is_dir()) {
        return Err(io::Error::other(format!("{} is a link", dir.display())));
    }
    if read(&dir).as_ref() != Some(files) {
        for (name, bytes) in files {
            ovs_disk::write_whole(&dir.join(name), bytes)?;
        }
    }
    if let Some((index, sig)) = home_list(m)
        && list::lists(m, &index, &sig, entry_id(id), files)
    {
        ovs_disk::write_whole(&dir.join(INDEX), index)?;
        ovs_disk::write_whole(&dir.join(SIG), sig)?;
    }
    Ok(())
}

/// [`prepare`] for a marker that is there already.
pub fn keep(m: &Models, id: &str) -> io::Result<()> {
    let kept = prepare(m, id)?;
    store::set_marker_field(m, id, FIELD, json!(kept.0));
    if named(m, id).as_ref() != Some(&kept.0) {
        return Err(io::Error::other(format!(
            "the marker of {id} was not written"
        )));
    }
    kept.done(m, id);
    Ok(())
}

/// Takes the digest off the environment `env`, before anything is installed into it: half an install is no version's.
pub(super) fn unsay(env: &Path) -> io::Result<()> {
    match std::fs::remove_file(env.join(ENV)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Whether `r`, whose marker is there, is there in the version the home's list has, with that version's packages. (A
/// model of the older lists shares the engine's environment, and its marker may name no version.)
pub(super) fn fits(m: &Models, r: &Recipe) -> bool {
    if !r.dir.starts_with(m.paths.registry_recipes()) {
        return true;
    }
    let own_env = builds::own_env(r);
    match named(m, &r.id) {
        None => !own_env && r.dir.join("recipe.json").is_file(),
        Some(d) => {
            here(m, &r.id).is_some_and(|(_, h)| h == d)
                && (!own_env || made_for(&m.paths.model_env(&r.id)).as_ref() == Some(&d))
        }
    }
}

/// Whether the files in `dir`, a version of `id`, are those its marker names (or it names none).
pub(super) fn is_of(m: &Models, id: &str, dir: &Path) -> bool {
    named(m, id).is_none_or(|d| read(dir).is_some_and(|f| digest(entry_id(id), &f) == d))
}

/// The digest in the environment `env`.
fn made_for(env: &Path) -> Option<String> {
    let of = std::fs::read_to_string(env.join(ENV)).ok()?;
    is_digest(&of).then_some(of)
}

/// Where the environment `id` has now waits while another version's is in its place.
pub(super) fn env_aside(m: &Models, id: &str) -> PathBuf {
    let of = made_for(&m.paths.model_env(id));
    let of = of.map_or("old".to_string(), |d| d[..SHORT].to_string());
    m.paths.envs().join(format!("{id}@{of}"))
}

/// Removes what is kept of `id`, but for `not`.
pub(super) fn drop_kept(m: &Models, id: &str, not: Option<&Path>) {
    let installed = m.paths.downloads().installed;
    for e in std::fs::read_dir(installed).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let of = name.split_once('@').is_some_and(|(of, _)| of == id);
        // Its own files only, one by one: nothing is deleted through a link, and what somebody put there stays.
        if of
            && is_folder(&name)
            && Some(e.path().as_path()) != not
            && std::fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_dir())
        {
            for f in std::fs::read_dir(e.path()).into_iter().flatten().flatten() {
                if is_file(&f.file_name().to_string_lossy()) {
                    let _ = std::fs::remove_file(f.path());
                }
            }
            let _ = std::fs::remove_dir(e.path());
        }
    }
}

/// Puts the files each installed entry was installed with in the home's list again, where that has another version or
/// none: after the models were found in another folder. The version there now waits as an update. Blocking; nothing
/// installs or fetches a list meanwhile (who calls has the models alone, or serves nobody yet).
pub fn bring_back(m: &Models) {
    each(m, |_| true);
}

/// A list came: entries that waited for one ([`may_come`]). Only those the home has no files of, for others may be
/// being installed. The caller holds the list.
pub(super) fn bring_waiting(m: &Models) {
    each(m, |id| here(m, id).is_none());
}

/// Whether an entry in the folder waits for the first list of this home.
pub(super) fn waits(m: &Models) -> bool {
    collection::seen(m).generated.is_none() && markers(m).iter().any(|id| here(m, id).is_none())
}

/// The ids that have a marker naming a digest, or are of the list.
fn markers(m: &Models) -> Vec<String> {
    let installed = m.paths.downloads().installed;
    std::fs::read_dir(installed)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(".json")?.to_string()))
        .filter(|id| registry::plain(entry_id(id)))
        .filter(|id| named(m, id).is_some() || here(m, id).is_some())
        .collect()
}

fn each(m: &Models, which: impl Fn(&str) -> bool) {
    if !folder::place(&m.paths.home).there() {
        return;
    }
    let own = own(m);
    for id in markers(m).iter().filter(|id| which(id)) {
        if let Err(e) = bring(m, id, &own) {
            eprintln!("warning: the files of {id} were not brought back: {e}");
        }
    }
}

/// Makes the home fit what the marker of `id` says: after a crash, or an update that failed on its way.
pub(super) fn heal(m: &Models, id: &str) -> Result<(), String> {
    bring(m, id, &own(m))
}

/// An installed model of an older OVS, or one whose files beside it are gone: they are written once more.
fn make_up(m: &Models, id: &str, files: &Files, digest: &str) -> Result<(), String> {
    let ours = || {
        folder::place(&m.paths.home) == folder::Place::Usual
            && checked::knows(&m.paths.home, id)
            && m.recipe(id).is_some_and(|r| fits(m, &r))
    };
    let done = match named(m, id) {
        Some(_) if read(&beside(m, id, digest)).as_ref() == Some(files) => Ok(()),
        Some(_) => write_beside(m, id, files, digest),
        // That it is the version here only the home's own folder can say: no drive was away.
        None if ours() => keep(m, id),
        None => Ok(()),
    };
    done.map_err(|e| e.to_string())
}

fn bring(m: &Models, id: &str, own: &BTreeSet<String>) -> Result<(), String> {
    let entry = entry_id(id);
    let target = m.paths.registry_recipes().join(entry);
    let here = read(&target);
    let has = here.as_ref().map(|f| digest(entry, f));
    let Some(wanted) = named(m, id) else {
        return match (&here, &has) {
            (Some(f), Some(d)) => make_up(m, id, f, d),
            _ => Ok(()),
        };
    };
    if let (Some(f), true) = (&here, has.as_ref() == Some(&wanted)) {
        make_up(m, id, f, &wanted)?;
        return fit_env(m, id, &wanted);
    }
    let from = beside(m, id, &wanted);
    let Some(files) = read(&from).filter(|f| digest(entry, f) == wanted) else {
        return Err("they are not there whole".into());
    };
    if !own.contains(&wanted) {
        may_come(m, &from, entry, &files)?;
    }
    let root = m.paths.home.join("registry");
    let staging = root.join(format!(".incoming-{}", crate::jobs::random_uuid()));
    let put = || -> Result<(), String> {
        // The bytes that were checked, not the files once more.
        let new = staging.join(entry);
        write_all(&new, &files).map_err(|e| e.to_string())?;
        if collection::id_here(&new) != id {
            return Err("they are of another model".into());
        }
        let newer = m.paths.registry_newer().join(entry);
        let listed = |f: &Files| {
            home_list(m).is_some_and(|(index, sig)| list::lists(m, &index, &sig, entry, f))
        };
        if let Some(f) = here.as_ref().filter(|f| listed(f)) {
            let waits = staging.join("newer");
            write_all(&waits, f).map_err(|e| e.to_string())?;
            registry::swap_in(&waits, &newer)?;
        }
        if newer.is_dir() && !collection::is_update(m, id, &new, &newer) {
            std::fs::remove_dir_all(&newer).map_err(|e| e.to_string())?;
        }
        let of_the_list = list::here(m);
        let other = of_the_list
            .entries
            .get(entry)
            .is_some_and(|e| !e.is_just(&files));
        if other && !newer.is_dir() {
            let mut seen = collection::seen(m);
            seen.again = true;
            registry::write_seen(m, &seen);
        }
        // A home that has not fetched a list yet has no folder for one.
        std::fs::create_dir_all(m.paths.registry_recipes()).map_err(|e| e.to_string())?;
        registry::swap_in(&new, &target)
    };
    let done = put();
    let _ = std::fs::remove_dir_all(&staging);
    done.and_then(|()| fit_env(m, id, &wanted))
}

/// Whether `files` of `entry`, which this home did not install, may come out of the folder `from` beside a marker: as a
/// list from the site may.
fn may_come(m: &Models, from: &Path, entry: &str, files: &Files) -> Result<(), String> {
    let seen = collection::seen(m);
    let (Some(last), Some((mine, sig))) = (&seen.generated, home_list(m)) else {
        return Err("this home has no list of the collection to compare with yet".into());
    };
    if seen.withdrawn.iter().any(|w| w.id == entry) {
        return Err("it was withdrawn from the collection".into());
    }
    // Just what the list here offers.
    if list::lists(m, &mine, &sig, entry, files) {
        return Ok(());
    }
    let theirs = list_in(from).filter(|(i, s)| list::lists(m, i, s, entry, files));
    let Some((theirs, _)) = theirs else {
        return Err("they are not signed by the collection".into());
    };
    if registry::about(&mine).1.iter().any(|id| id == entry) {
        return Err("the list here has a version of its own".into());
    }
    match registry::too_old(registry::about(&theirs).0.as_deref(), last) {
        Some(why) => Err(why),
        None => Ok(()),
    }
}

/// The environment of `id` is the one made for `wanted`; else the model does not count as installed ([`fits`]) and never
/// runs with the packages of another version, or half of its own.
fn fit_env(m: &Models, id: &str, wanted: &str) -> Result<(), String> {
    let env = m.paths.model_env(id);
    let of = made_for(&env);
    if of.as_deref() == Some(wanted) {
        return Ok(());
    }
    let aside = |d: &str| m.paths.envs().join(format!("{id}@{}", &d[..SHORT]));
    if let Some(of) = of {
        let _ = std::fs::remove_dir_all(aside(&of));
        // Not flushed: an environment (gigabytes of packages) can be installed again.
        std::fs::rename(&env, aside(&of)).map_err(|e| e.to_string())?;
    } else if env.is_dir() && aside(wanted).is_dir() {
        // No version's: an install that did not end.
        std::fs::remove_dir_all(&env).map_err(|e| e.to_string())?;
    }
    if !env.exists() && aside(wanted).is_dir() {
        // Not flushed: as above.
        std::fs::rename(aside(wanted), &env).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn is_digest(d: &str) -> bool {
    d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The digest `id`'s marker names.
pub(super) fn named(m: &Models, id: &str) -> Option<String> {
    let v: Value = serde_json::from_slice(&std::fs::read(m.paths.marker(id)).ok()?).ok()?;
    let d = v[FIELD].as_str()?;
    is_digest(d).then(|| d.to_string())
}

#[cfg(test)]
mod tests {
    use super::super::collection::PREFIX;
    use super::*;

    #[test]
    fn only_plain_names_are_folders_of_kept_files() {
        assert!(is_folder(&format!("{PREFIX}cleaner@0123456789abcdef")));
        assert!(is_folder(&format!(
            "{PREFIX}{}@0123456789abcdef",
            "a".repeat(100)
        )));
        for n in [
            "cleaner",
            "cleaner@0123",
            "@0123456789abcdef",
            "..@0123456789abcdef",
            "a b@0123456789abcdef",
            "a@0123456789abcdeg",
        ] {
            assert!(!is_folder(n), "{n}");
        }
        assert!(is_file("adapter-cpu.py") && is_file(SIG) && !is_file("run.exe"));
    }

    #[test]
    fn a_digest_is_of_the_names_the_bytes_and_the_id() {
        let f = |l: &[(&str, &str)]| -> Files {
            l.iter()
                .map(|(n, b)| (n.to_string(), b.as_bytes().to_vec()))
                .collect()
        };
        let one = digest("a", &f(&[("adapter.py", "x"), ("recipe.json", "y")]));
        assert_eq!(one.len(), 64);
        for (id, l) in [
            ("b", f(&[("adapter.py", "x"), ("recipe.json", "y")])),
            ("a", f(&[("adapter.py", "y"), ("recipe.json", "x")])),
            ("a", f(&[("adapter1.py", "x"), ("recipe.json", "y")])),
            ("a", f(&[("recipe.json", "y")])),
        ] {
            assert_ne!(digest(id, &l), one);
        }
    }
}
