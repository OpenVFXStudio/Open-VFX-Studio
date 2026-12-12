//! Techniques on disk (stage 3c, Decision 6), as looks are kept ([`crate::looks::store`]):
//! `<home>/techniques/<id>/technique.json` is the latest version; each version saved over is kept as
//! `versions/<n>.json`. A version's code sits in the technique's folder as `v<n>-pipeline.py` and its preview as
//! `v<n>-preview.<ext>`, so a new version never writes over an old one's. A record names its files by plain file name
//! only (its code exactly `v<version>-pipeline.py`); one that names anything else (or whose id is not its folder's) is
//! not trusted and not listed.
//!
//! A new technique is made in `<home>/techniques/.partial/<uuid>` and moved into place in one rename; a removal moves
//! the folder out of the list first (`.partial` goes once empty). Saves and removals take one lock, so two saves never
//! pick the same id or version. A removed technique's id is kept in `<home>/techniques/.retired` and never given again.
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use axum::http::StatusCode;
use serde_json::json;

use super::{Technique, TechniqueFrom};
use crate::errors::{ApiError, ApiResult};
use crate::looks::store::{Picture, plain_file, valid_id};
use crate::models::recipe::Input;

const PARTIAL: &str = ".partial";
const RETIRED: &str = ".retired";
/// `{id: name}` of removed techniques: their last names, for the projects that still pin them.
const RETIRED_NAMES: &str = ".retired-names.json";
const RECORD: &str = "technique.json";
const VERSIONS: &str = "versions";

static LOCK: Mutex<()> = Mutex::new(());

/// `<home>/techniques`.
pub fn techniques_dir(home: &Path) -> PathBuf {
    home.join("techniques")
}

/// A technique's id from its name (as a look's: [`crate::looks::store::slug_with`]); `technique` when nothing is
/// left.
pub fn slug(name: &str) -> String {
    crate::looks::store::slug_with(name, "technique")
}

/// The code file of version `v`.
pub fn code_file(v: u32) -> String {
    format!("v{v}-pipeline.py")
}

/// A record is trusted when its id is its folder's, its code is its own version's file, and its preview a plain file
/// name.
fn trusted(t: &Technique, folder: &str) -> bool {
    t.id == folder
        && valid_id(&t.id)
        && t.version >= 1
        && t.code == code_file(t.version)
        && t.preview.as_deref().is_none_or(plain_file)
}

/// The folder of technique `id`, when it is a folder (never a link to one).
fn folder(home: &Path, id: &str) -> Option<PathBuf> {
    if !valid_id(id) {
        return None;
    }
    let d = techniques_dir(home).join(id);
    std::fs::symlink_metadata(&d)
        .is_ok_and(|m| m.is_dir())
        .then_some(d)
}

fn read_record(path: &Path, folder: &str) -> Option<Technique> {
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice::<Technique>(&bytes) {
        Ok(t) if trusted(&t, folder) => Some(t),
        Ok(_) => {
            eprintln!(
                "warning: the technique record {path:?} names files outside its folder; skipped"
            );
            None
        }
        Err(e) => {
            eprintln!("warning: the technique record {path:?} cannot be read ({e}); skipped");
            None
        }
    }
}

/// The latest version of technique `id`.
pub fn get(home: &Path, id: &str) -> Option<Technique> {
    read_record(&folder(home, id)?.join(RECORD), id)
}

/// Version `n` of technique `id` (the latest, or one kept in `versions/`).
pub fn get_version(home: &Path, id: &str, n: u32) -> Option<Technique> {
    let dir = folder(home, id)?;
    let latest = read_record(&dir.join(RECORD), id)?;
    if latest.version == n {
        return Some(latest);
    }
    read_record(&dir.join(VERSIONS).join(format!("{n}.json")), id).filter(|t| t.version == n)
}

/// Every version of technique `id` there is, oldest first (the latest included).
pub fn versions(home: &Path, id: &str) -> Vec<u32> {
    let Some(dir) = folder(home, id) else {
        return vec![];
    };
    let mut out: Vec<u32> = std::fs::read_dir(dir.join(VERSIONS))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_suffix(".json")?
                .parse::<u32>()
                .ok()
        })
        .collect();
    if let Some(t) = get(home, id) {
        out.push(t.version);
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// A plain file `file` of technique `id` (a regular file in its folder, never a link).
fn file_of(home: &Path, id: &str, file: &str) -> Option<PathBuf> {
    if !plain_file(file) {
        return None;
    }
    let p = folder(home, id)?.join(file);
    std::fs::symlink_metadata(&p)
        .is_ok_and(|m| m.file_type().is_file())
        .then_some(p)
}

/// The code of version `t` (its own file in the technique's folder, UTF-8, at most
/// [`crate::pipelines::run::MAX_CODE`] bytes).
pub fn code(home: &Path, t: &Technique) -> Option<String> {
    let p = file_of(home, &t.id, &t.code)?;
    if std::fs::metadata(&p).ok()?.len() > crate::pipelines::run::MAX_CODE as u64 {
        return None;
    }
    std::fs::read_to_string(p).ok()
}

/// The path of picture `file` of technique `id` (its preview), for serving it.
pub fn picture(home: &Path, id: &str, file: &str) -> Option<PathBuf> {
    file_of(home, id, file)
}

/// Every technique's latest version, by name.
pub fn list(home: &Path) -> Vec<Technique> {
    let mut out: Vec<Technique> = std::fs::read_dir(techniques_dir(home))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            if name.starts_with('.') {
                return None;
            }
            get(home, &name)
        })
        .collect();
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

/// The same name, as people mean it: spaces around and case do not count.
fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// What a save writes: everything of a technique but its id, name, version and time, its preview still to copy.
pub struct Draft {
    pub code: String,
    pub inputs: Vec<Input>,
    pub models: Vec<String>,
    pub addons: Vec<String>,
    pub description: Option<String>,
    /// No description was given: a new version keeps the one before's.
    pub keep_description: bool,
    pub preview: Option<Picture>,
    pub from: Option<TechniqueFrom>,
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(e.to_string())
}

/// Writes `bytes` as `dir/name` whole (a temporary file renamed over it).
fn write_whole(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = dir.join(format!(".{name}.tmp"));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, dir.join(name))
}

fn write_json(dir: &Path, name: &str, t: &Technique) -> std::io::Result<()> {
    write_whole(
        dir,
        name,
        &serde_json::to_vec_pretty(t).map_err(std::io::Error::other)?,
    )
}

/// Writes the draft's code and preview into `dir` for version `v`: the code's file and the preview's file name. On an
/// error, what was written is removed.
fn write_files(dir: &Path, v: u32, d: &Draft) -> ApiResult<(String, Option<String>)> {
    let code = code_file(v);
    write_whole(dir, &code, d.code.as_bytes()).map_err(internal)?;
    let preview = match &d.preview {
        None => None,
        Some(p) => {
            let file = format!("v{v}-preview.{}", p.ext);
            if let Err(e) = std::fs::copy(&p.src, dir.join(&file)) {
                let _ = std::fs::remove_file(dir.join(&code));
                return Err(ApiError::internal(format!(
                    "could not copy {:?} into the technique: {e}",
                    p.src
                )));
            }
            Some(file)
        }
    };
    Ok((code, preview))
}

/// Removes what a save or removal that did not end left in `.partial`. Under the lock.
fn clear_partial(root: &Path) {
    let p = root.join(PARTIAL);
    let Ok(rd) = std::fs::read_dir(&p) else {
        return;
    };
    for e in rd.flatten() {
        let x = e.path();
        let _ = if std::fs::symlink_metadata(&x).is_ok_and(|m| m.is_dir()) {
            std::fs::remove_dir_all(&x)
        } else {
            std::fs::remove_file(&x)
        };
    }
    drop_partial(root);
}

/// Removes `.partial` when nothing is in it.
fn drop_partial(root: &Path) {
    let _ = std::fs::remove_dir(root.join(PARTIAL));
}

/// The ids of removed techniques (`.retired`, one a line): never given again, so a project that pinned a removed
/// technique never runs another one under its id.
fn retired(root: &Path) -> Vec<String> {
    std::fs::read_to_string(root.join(RETIRED))
        .map(|s| {
            s.lines()
                .map(str::trim)
                .filter(|l| valid_id(l))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The last name of removed technique `id` (kept when it was removed), if known.
pub fn retired_name(home: &Path, id: &str) -> Option<String> {
    retired_names(&techniques_dir(home))
        .remove(id)
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|n| !n.trim().is_empty())
}

fn retired_names(root: &Path) -> serde_json::Map<String, serde_json::Value> {
    std::fs::read(root.join(RETIRED_NAMES))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, v)| v.is_string())
        .collect()
}

/// Keeps `name` as removed technique `id`'s last name (best effort: the removal goes on without it).
fn keep_name(root: &Path, id: &str, name: &str) {
    let mut names = retired_names(root);
    names.insert(id.to_string(), json!(name));
    let tmp = root.join(format!(
        "{RETIRED_NAMES}.{}.tmp",
        crate::jobs::random_uuid()
    ));
    let written = serde_json::to_vec_pretty(&names)
        .map_err(std::io::Error::other)
        .and_then(|b| std::fs::write(&tmp, b))
        .and_then(|()| std::fs::rename(&tmp, root.join(RETIRED_NAMES)));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        eprintln!("warning: could not keep the removed technique {id}'s name: {e}");
    }
}

fn retire(root: &Path, id: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(RETIRED))?;
    writeln!(f, "{id}")
}

/// 409 `TechniqueExists`: `other` already has that name.
fn exists(other: &Technique, what: String) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "TechniqueExists", what).with_fields(json!({
        "technique": other.id, "name": other.name, "version": other.version, "description": other.description,
        "whyCode": "techniqueExists"
    }))
}

/// Saves technique `name` (trimmed) from `d`. A new name makes a new technique (a free slug of the name); the name of
/// one there is (any case) is refused with 409 `TechniqueExists` unless `overwrite`, which writes its next version and
/// keeps the one it replaces as `versions/<n>.json` (its code file stays); with no description given, the new version keeps
/// the old one's.
pub fn save(home: &Path, name: &str, d: Draft, overwrite: bool) -> ApiResult<Technique> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = techniques_dir(home);
    std::fs::create_dir_all(&root).map_err(internal)?;
    clear_partial(&root);
    let name = name.trim();
    let at = crate::jobs::now_ms();
    if let Some(old) = list(home).into_iter().find(|t| same_name(&t.name, name)) {
        if !overwrite {
            return Err(exists(
                &old,
                format!(
                    "A technique named {} is there already: save with overwrite to make its version {}.",
                    old.name,
                    old.version + 1
                ),
            ));
        }
        let dir = folder(home, &old.id).ok_or_else(|| internal("the technique's folder went"))?;
        let v = old.version + 1;
        let (code, preview) = write_files(&dir, v, &d)?;
        let versions = dir.join(VERSIONS);
        std::fs::create_dir_all(&versions).map_err(internal)?;
        write_json(&versions, &format!("{}.json", old.version), &old).map_err(internal)?;
        let t = Technique {
            id: old.id.clone(),
            name: old.name.clone(),
            version: v,
            description: if d.keep_description {
                old.description.clone()
            } else {
                d.description
            },
            code,
            inputs: d.inputs,
            models: d.models,
            addons: d.addons,
            preview,
            from: d.from,
            at,
        };
        write_json(&dir, RECORD, &t).map_err(internal)?;
        return Ok(t);
    }
    let base = slug(name);
    let gone = retired(&root);
    let id = (1..)
        .map(|n| {
            if n == 1 {
                base.clone()
            } else {
                format!("{base}-{n}")
            }
        })
        .find(|c| std::fs::symlink_metadata(root.join(c)).is_err() && !gone.contains(c))
        .expect("a free id");
    let partial = root.join(PARTIAL).join(crate::jobs::random_uuid());
    std::fs::create_dir_all(&partial).map_err(internal)?;
    let made = (|| {
        let (code, preview) = write_files(&partial, 1, &d)?;
        let t = Technique {
            id: id.clone(),
            name: name.to_string(),
            version: 1,
            description: d.description,
            code,
            inputs: d.inputs,
            models: d.models,
            addons: d.addons,
            preview,
            from: d.from,
            at,
        };
        write_json(&partial, RECORD, &t).map_err(internal)?;
        std::fs::rename(&partial, root.join(&id)).map_err(internal)?;
        Ok(t)
    })();
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&partial);
    }
    drop_partial(&root);
    made
}

/// Renames technique `id` to `name` (trimmed): the record and every kept version, the id, versions and files as they
/// were. 404 when there is no such technique; 409 `TechniqueExists` when another has that name (any case).
pub fn rename(home: &Path, id: &str, name: &str) -> ApiResult<Technique> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let name = name.trim();
    let missing = || ApiError::not_found(format!("no technique {id}"));
    let dir = folder(home, id).ok_or_else(missing)?;
    let mut t = get(home, id).ok_or_else(missing)?;
    if let Some(other) = list(home)
        .into_iter()
        .find(|o| o.id != id && same_name(&o.name, name))
    {
        return Err(exists(
            &other,
            format!(
                "A technique named {} is there already: choose another name.",
                other.name
            ),
        ));
    }
    let versions = dir.join(VERSIONS);
    for n in self::versions(home, id) {
        if n == t.version {
            continue;
        }
        if let Some(mut old) = read_record(&versions.join(format!("{n}.json")), id) {
            old.name = name.to_string();
            write_json(&versions, &format!("{n}.json"), &old).map_err(internal)?;
        }
    }
    t.name = name.to_string();
    write_json(&dir, RECORD, &t).map_err(internal)?;
    Ok(t)
}

/// Removes technique `id` and every version of it: 400 for a bad id, 404 when there is none. Its folder leaves the
/// list in one rename, then goes.
pub fn remove(home: &Path, id: &str) -> ApiResult<()> {
    if !valid_id(id) {
        return Err(ApiError::invalid(format!("{id:?} is not a technique id")));
    }
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = folder(home, id).ok_or_else(|| ApiError::not_found(format!("no technique {id}")))?;
    let root = techniques_dir(home);
    let name = read_record(&dir.join(RECORD), id).map(|t| t.name);
    // Retired first: should the removal stop halfway, the id is still never given to another technique.
    retire(&root, id).map_err(internal)?;
    if let Some(name) = name {
        keep_name(&root, id, &name);
    }
    let trash_root = root.join(PARTIAL);
    std::fs::create_dir_all(&trash_root).map_err(internal)?;
    let trash = trash_root.join(format!(".removing-{}", crate::jobs::random_uuid()));
    std::fs::rename(&dir, &trash).map_err(|e| {
        ApiError::new(
            StatusCode::CONFLICT,
            "Busy",
            format!("the technique {id} is in use and could not be removed ({e}); try again."),
        )
    })?;
    if let Err(e) = std::fs::remove_dir_all(&trash) {
        eprintln!("warning: the removed technique {id} left files in {trash:?}: {e}");
    }
    drop_partial(&root);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_and_code_files() {
        assert_eq!(slug("Anime 사진"), "anime");
        assert_eq!(slug("사진"), "technique");
        assert_eq!(slug("NUL"), "nul-technique");
        assert_eq!(code_file(3), "v3-pipeline.py");
    }
}
