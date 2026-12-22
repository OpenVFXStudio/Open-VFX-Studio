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
//! - when they stand the test a fetched list stands: the maintainers' signature over a list that names each of the files
//!   with its SHA-256, no other file, this OVS can run it, and it was not withdrawn.
//!
//! Whose environment the model's Python is (they stay in the home) is told by the same digest: another version's goes
//! aside, and this one's comes back or is installed again.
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
use super::{Models, registry, store};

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
fn read(dir: &Path) -> Option<Files> {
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

/// Names entry `id` with just these files.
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

/// The list in the home with its signature.
fn home_list(m: &Models) -> Option<(Vec<u8>, Vec<u8>)> {
    list_in(&m.paths.home.join("registry"))
}

fn list_in(dir: &Path) -> Option<(Vec<u8>, Vec<u8>)> {
    Some((
        read_file(&dir.join(INDEX), registry::MAX_INDEX)?,
        read_file(&dir.join(SIG), registry::MAX_SIG)?,
    ))
}

/// Remembers the list as fetched and checked.
pub(super) fn keep_list(m: &Models, index: &[u8], sig: &[u8]) -> io::Result<()> {
    let dir = m.paths.home.join("registry");
    ovs_disk::write_whole(&dir.join(INDEX), index)?;
    ovs_disk::write_whole(&dir.join(SIG), sig)
}

/// Writes the files of entry `id` as this home has them beside its marker, and says so in the marker. The versions of
/// it that were kept before go.
pub fn keep(m: &Models, id: &str) -> io::Result<()> {
    let entry = entry_id(id);
    let files = read(&m.paths.registry_recipes().join(entry))
        .ok_or_else(|| io::Error::other(format!("the files of {id} do not read")))?;
    let digest = digest(entry, &files);
    let mut known = own(m);
    if known.insert(digest.clone()) {
        ovs_disk::write_whole(&own_file(m), serde_json::to_vec(&known)?)?;
    }
    let dir = beside(m, id, &digest);
    if read(&dir).as_ref() != Some(&files) {
        for (name, bytes) in &files {
            ovs_disk::write_whole(&dir.join(name), bytes)?;
        }
    }
    if let Some((index, sig)) = home_list(m)
        && registry::lists(m, &index, &sig, entry, &files)
    {
        ovs_disk::write_whole(&dir.join(INDEX), index)?;
        ovs_disk::write_whole(&dir.join(SIG), sig)?;
    }
    let env = m.paths.model_env(id);
    if env.is_dir() {
        ovs_disk::write_whole(&env.join(ENV), &digest)?;
    }
    store::set_marker_field(m, id, FIELD, json!(digest));
    drop_kept(m, id, Some(&dir));
    Ok(())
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
    if !folder::place(&m.paths.home).there() {
        return;
    }
    let own = own(m);
    let installed = m.paths.downloads().installed;
    for e in std::fs::read_dir(installed).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_suffix(".json")
            && let Err(e) = bring(m, id, &own)
        {
            eprintln!("warning: the files of {id} were not brought back: {e}");
        }
    }
}

fn bring(m: &Models, id: &str, own: &BTreeSet<String>) -> Result<(), String> {
    let entry = entry_id(id);
    let Some(wanted) = named(m, id).filter(|_| registry::plain(entry)) else {
        return Ok(());
    };
    let target = m.paths.registry_recipes().join(entry);
    let here = read(&target);
    if here.as_ref().is_some_and(|f| digest(entry, f) == wanted) {
        return fit_env(m, id, &wanted);
    }
    let from = beside(m, id, &wanted);
    let Some(files) = read(&from).filter(|f| digest(entry, f) == wanted) else {
        return Err("they are not there whole".into());
    };
    let signed = || {
        list_in(&from).is_some_and(|(index, sig)| registry::lists(m, &index, &sig, entry, &files))
            && !collection::seen(m).withdrawn.iter().any(|w| w.id == entry)
    };
    if !own.contains(&wanted) && !signed() {
        return Err("they are not signed by the collection".into());
    }
    let root = m.paths.home.join("registry");
    let staging = root.join(format!(".incoming-{}", crate::jobs::random_uuid()));
    let put = || -> Result<(), String> {
        // The bytes that were checked, not the files once more.
        let new = staging.join(entry);
        std::fs::create_dir_all(&new).map_err(|e| e.to_string())?;
        for (name, bytes) in &files {
            // Flushed: with their folder, as they are put in place (`swap_in`).
            std::fs::write(new.join(name), bytes).map_err(|e| e.to_string())?;
        }
        if collection::id_here(&new) != id {
            return Err("they are of another model".into());
        }
        let newer = m.paths.registry_newer().join(entry);
        let listed = |f: &Files| {
            home_list(m).is_some_and(|(index, sig)| registry::lists(m, &index, &sig, entry, f))
        };
        if here.as_ref().is_some_and(listed) {
            let waits = staging.join("newer");
            registry::copy_dir(&target, &waits).map_err(|e| e.to_string())?;
            registry::swap_in(&waits, &newer)?;
        }
        if newer.is_dir() && !collection::is_update(m, id, &new, &newer) {
            std::fs::remove_dir_all(&newer).map_err(|e| e.to_string())?;
        }
        // A home that has not fetched a list yet has no folder for one.
        std::fs::create_dir_all(m.paths.registry_recipes()).map_err(|e| e.to_string())?;
        registry::swap_in(&new, &target)
    };
    let done = put();
    let _ = std::fs::remove_dir_all(&staging);
    done.and_then(|()| fit_env(m, id, &wanted))
}

/// The environment of `id` is the one made for `wanted`, or there is none: then the model is offered for installing, and
/// never runs with the packages of another version.
fn fit_env(m: &Models, id: &str, wanted: &str) -> Result<(), String> {
    let env = m.paths.model_env(id);
    let of = std::fs::read_to_string(env.join(ENV)).ok();
    if of.as_deref() == Some(wanted) {
        return Ok(());
    }
    let aside = |d: &str| m.paths.envs().join(format!("{id}@{}", &d[..SHORT]));
    if let Some(of) = of.filter(|d| is_digest(d)) {
        let _ = std::fs::remove_dir_all(aside(&of));
        // Not flushed: an environment (gigabytes of packages) can be installed again.
        std::fs::rename(&env, aside(&of)).map_err(|e| e.to_string())?;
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
fn named(m: &Models, id: &str) -> Option<String> {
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
