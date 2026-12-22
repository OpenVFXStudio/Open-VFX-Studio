//! Looks on disk (stage 3b, Decision 1): `<home>/looks/<id>/look.json` is the latest version; each version saved over
//! is kept as `versions/<n>.json`. A version's pictures sit in the look's folder as `v<n>-ref-<i>.<ext>` and
//! `v<n>-preview.<ext>`, so a new version never writes over an old one's. A record names its pictures by plain file
//! name only; one that names anything else (or whose id is not its folder's) is not trusted and not listed.
//!
//! A new look is made in `<home>/looks/.partial/<uuid>` and moved into place in one rename; a removal moves the folder
//! out of the list first (`.partial` goes once empty). Saves and removals take one lock, so two saves never pick the
//! same id or version. A removed look's id is kept in `<home>/looks/.retired` and never given again. A look with no
//! preview of its own (saved from ingredients) shows its first reference picture.
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use axum::http::StatusCode;
use serde_json::{Value, json};

use super::{Look, LookFrom, LookStyle, RefKind};
use crate::errors::{ApiError, ApiResult};

const PARTIAL: &str = ".partial";
const RETIRED: &str = ".retired";
const RECORD: &str = "look.json";
const VERSIONS: &str = "versions";
/// The longest id.
const MAX_ID: usize = 48;
/// The largest picture a look copies in.
pub const MAX_PICTURE_BYTES: u64 = 100 * 1024 * 1024;
/// The picture files a look keeps (lowercase extensions; `jpeg` is kept as `jpg`).
const PICTURE_EXTS: &[&str] = &["png", "jpg", "webp", "bmp", "gif", "tif", "tiff"];

static LOCK: Mutex<()> = Mutex::new(());

/// `<home>/looks`.
pub fn looks_dir(home: &Path) -> PathBuf {
    home.join("looks")
}

/// A look's id from its name: lowercase ASCII letters and digits, other runs as one `-`, at most 48 characters;
/// `look` when nothing is left (a name in Korean only), and a Windows device name (`con`, `nul`, `com1`, …) gets
/// `-look` after it. The name itself is kept as given; the id only names the folder.
pub fn slug(name: &str) -> String {
    slug_with(name, "look")
}

/// [`slug`] with `word` for what is kept (`look`, `technique`): the id when nothing is left, and after a device name.
pub fn slug_with(name: &str, word: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_end_matches('-').chars().take(MAX_ID).collect();
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        return word.into();
    }
    let device = matches!(out.as_str(), "con" | "prn" | "aux" | "nul")
        || ((out.starts_with("com") || out.starts_with("lpt"))
            && out.len() == 4
            && out.as_bytes()[3].is_ascii_digit());
    if device { format!("{out}-{word}") } else { out }
}

/// A look id this build could have made: a slug, possibly with `-<n>`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID + 8
        && !id.starts_with('-')
        && !id.ends_with('-')
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A file name in a record: one plain name in the look's (or technique's) folder.
pub(crate) fn plain_file(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !name.contains("..")
}

/// A record is trusted when its id is its folder's and every picture it names is a plain file name.
fn trusted(l: &Look, folder: &str) -> bool {
    l.id == folder
        && valid_id(&l.id)
        && l.version >= 1
        && l.references.iter().all(|r| plain_file(&r.file))
        && l.preview.as_deref().is_none_or(plain_file)
}

/// The folder of look `id`, when it is a folder (never a link to one).
fn folder(home: &Path, id: &str) -> Option<PathBuf> {
    if !valid_id(id) {
        return None;
    }
    let d = looks_dir(home).join(id);
    std::fs::symlink_metadata(&d)
        .is_ok_and(|m| m.is_dir())
        .then_some(d)
}

fn read_record(path: &Path, folder: &str) -> Option<Look> {
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice::<Look>(&bytes) {
        Ok(l) if trusted(&l, folder) => Some(l),
        Ok(_) => {
            eprintln!("warning: the look record {path:?} names files outside its folder; skipped");
            None
        }
        Err(e) => {
            eprintln!("warning: the look record {path:?} cannot be read ({e}); skipped");
            None
        }
    }
}

/// The latest version of look `id`.
pub fn get(home: &Path, id: &str) -> Option<Look> {
    read_record(&folder(home, id)?.join(RECORD), id)
}

/// Version `n` of look `id` (the latest, or one kept in `versions/`).
pub fn get_version(home: &Path, id: &str, n: u32) -> Option<Look> {
    let dir = folder(home, id)?;
    let latest = read_record(&dir.join(RECORD), id)?;
    if latest.version == n {
        return Some(latest);
    }
    read_record(&dir.join(VERSIONS).join(format!("{n}.json")), id).filter(|l| l.version == n)
}

/// Every version of look `id` there is, oldest first (the latest included).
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
    if let Some(l) = get(home, id) {
        out.push(l.version);
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// The path of picture `file` of look `id` (a plain file in its folder), for using or serving it.
pub fn picture(home: &Path, id: &str, file: &str) -> Option<PathBuf> {
    if !plain_file(file) {
        return None;
    }
    let p = folder(home, id)?.join(file);
    std::fs::symlink_metadata(&p)
        .is_ok_and(|m| m.file_type().is_file())
        .then_some(p)
}

/// Every look's latest version, by name.
pub fn list(home: &Path) -> Vec<Look> {
    let mut out: Vec<Look> = std::fs::read_dir(looks_dir(home))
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

/// A picture to copy into a look: its file and what it is.
pub struct Picture {
    pub src: PathBuf,
    /// Its extension as kept (`png`, `jpg`, …).
    pub ext: String,
}

impl Picture {
    /// Checks `src` is a picture file OVS keeps (by extension) and not too large.
    pub fn of(src: PathBuf, what: &str) -> ApiResult<Picture> {
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .map(|e| if e == "jpeg" { "jpg".to_string() } else { e })
            .filter(|e| PICTURE_EXTS.contains(&e.as_str()))
            .ok_or_else(|| {
                ApiError::invalid(format!(
                    "{what}: not a picture file (png, jpg, webp, bmp, gif or tiff)"
                ))
            })?;
        let meta = std::fs::metadata(&src)
            .ok()
            .filter(std::fs::Metadata::is_file)
            .ok_or_else(|| ApiError::invalid(format!("{what}: its file is missing")))?;
        if meta.len() > MAX_PICTURE_BYTES {
            return Err(ApiError::invalid(format!(
                "{what}: the picture is larger than {} MB",
                MAX_PICTURE_BYTES / 1024 / 1024
            )));
        }
        Ok(Picture { src, ext })
    }
}

/// What a save writes: everything of a look but its id, name, version and time, with its pictures still to copy.
pub struct Draft {
    pub model: String,
    pub addons: Vec<super::LookAddon>,
    pub style: LookStyle,
    /// Each reference's picture, kind, add-on and (a control map) what it keeps of `meta.control`.
    pub references: Vec<(Picture, RefKind, Option<String>, Option<Value>)>,
    pub defaults: serde_json::Map<String, Value>,
    pub preview: Option<Picture>,
    pub from: Option<LookFrom>,
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(e.to_string())
}

/// Writes `l` as `dir/name` whole.
fn write_json(dir: &Path, name: &str, l: &Look) -> std::io::Result<()> {
    ovs_disk::write_whole(
        &dir.join(name),
        serde_json::to_vec_pretty(l).map_err(std::io::Error::other)?,
    )
}

/// Copies the draft's pictures into `dir` for version `v`; the look's references and preview, by file name. On an
/// error, what was copied is removed.
fn copy_pictures(
    dir: &Path,
    v: u32,
    d: &Draft,
) -> ApiResult<(Vec<super::LookRef>, Option<String>)> {
    let mut written: Vec<PathBuf> = Vec::new();
    let mut copy = |p: &Picture, stem: &str| -> ApiResult<String> {
        let file = format!("v{v}-{stem}.{}", p.ext);
        let to = dir.join(&file);
        std::fs::copy(&p.src, &to)
            .and_then(|_| ovs_disk::flush(&to))
            .map_err(|e| {
                ApiError::internal(format!("could not copy {:?} into the look: {e}", p.src))
            })?;
        written.push(to);
        Ok(file)
    };
    let done = (|| {
        let mut refs = Vec::new();
        for (i, (p, kind, addon, control)) in d.references.iter().enumerate() {
            refs.push(super::LookRef {
                file: copy(p, &format!("ref-{}", i + 1))?,
                kind: *kind,
                addon: addon.clone(),
                control: control.clone(),
            });
        }
        // No picture of its own (saved from ingredients): its first reference shows it.
        let preview = match d.preview.as_ref() {
            Some(p) => Some(copy(p, "preview")?),
            None => refs.first().map(|r: &super::LookRef| r.file.clone()),
        };
        Ok((refs, preview))
    })();
    if done.is_err() {
        for w in &written {
            let _ = std::fs::remove_file(w);
        }
    }
    done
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

/// Removes `.partial` when nothing is in it (a save or removal that ended leaves nothing behind).
fn drop_partial(root: &Path) {
    // `remove_dir` removes an empty folder only.
    let _ = std::fs::remove_dir(root.join(PARTIAL));
}

/// The ids of removed looks (`<home>/looks/.retired`, one a line): never given again, so a project that pinned a
/// removed look never runs a new look under its id.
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

fn retire(root: &Path, id: &str) -> std::io::Result<()> {
    use std::io::Write;
    let file = root.join(RETIRED);
    // Flushed: below.
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)?;
    writeln!(f, "{id}")?;
    ovs_disk::sync(&f, &file)
}

/// Saves look `name` (trimmed) from `d`. A new name makes a new look (a free slug of the name); the name of a look
/// there is (any case) is refused with 409 `LookExists` unless `overwrite`, which writes its next version and keeps
/// the one it replaces as `versions/<n>.json`.
pub fn save(home: &Path, name: &str, d: Draft, overwrite: bool) -> ApiResult<Look> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = looks_dir(home);
    std::fs::create_dir_all(&root).map_err(internal)?;
    clear_partial(&root);
    let name = name.trim();
    let at = crate::jobs::now_ms();
    if let Some(old) = list(home).into_iter().find(|l| same_name(&l.name, name)) {
        if !overwrite {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "LookExists",
                format!(
                    "A look named {} is there already: save with overwrite to make its version {}.",
                    old.name,
                    old.version + 1
                ),
            )
            .with_fields(json!({
                "look": old.id, "name": old.name, "version": old.version, "whyCode": "lookExists"
            })));
        }
        let dir = folder(home, &old.id).ok_or_else(|| internal("the look's folder went"))?;
        let v = old.version + 1;
        let (references, preview) = copy_pictures(&dir, v, &d)?;
        let versions = dir.join(VERSIONS);
        std::fs::create_dir_all(&versions).map_err(internal)?;
        write_json(&versions, &format!("{}.json", old.version), &old).map_err(internal)?;
        let l = Look {
            id: old.id.clone(),
            name: old.name.clone(),
            version: v,
            model: d.model,
            addons: d.addons,
            style: d.style,
            references,
            defaults: d.defaults,
            preview,
            from: d.from,
            at,
        };
        write_json(&dir, RECORD, &l).map_err(internal)?;
        return Ok(l);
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
        let (references, preview) = copy_pictures(&partial, 1, &d)?;
        let l = Look {
            id: id.clone(),
            name: name.to_string(),
            version: 1,
            model: d.model,
            addons: d.addons,
            style: d.style,
            references,
            defaults: d.defaults,
            preview,
            from: d.from,
            at,
        };
        write_json(&partial, RECORD, &l).map_err(internal)?;
        ovs_disk::publish(&partial, &root.join(&id)).map_err(internal)?;
        Ok(l)
    })();
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&partial);
    }
    drop_partial(&root);
    made
}

/// Renames look `id` to `name` (trimmed): the record and every kept version, the id, versions and pictures as they
/// were. 404 when there is no such look; 409 `LookExists` when another look has that name (any case).
pub fn rename(home: &Path, id: &str, name: &str) -> ApiResult<Look> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let name = name.trim();
    let dir = folder(home, id).ok_or_else(|| ApiError::not_found(format!("no look {id}")))?;
    let mut l = get(home, id).ok_or_else(|| ApiError::not_found(format!("no look {id}")))?;
    if let Some(other) = list(home)
        .into_iter()
        .find(|o| o.id != id && same_name(&o.name, name))
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "LookExists",
            format!(
                "A look named {} is there already: choose another name.",
                other.name
            ),
        )
        .with_fields(json!({
            "look": other.id, "name": other.name, "version": other.version, "whyCode": "lookExists"
        })));
    }
    let versions = dir.join(VERSIONS);
    for n in self::versions(home, id) {
        if n == l.version {
            continue;
        }
        if let Some(mut old) = read_record(&versions.join(format!("{n}.json")), id) {
            old.name = name.to_string();
            write_json(&versions, &format!("{n}.json"), &old).map_err(internal)?;
        }
    }
    l.name = name.to_string();
    write_json(&dir, RECORD, &l).map_err(internal)?;
    Ok(l)
}

/// Removes look `id` and every version of it: 400 for a bad id, 404 when there is none. Its folder leaves the list in
/// one rename, then goes.
pub fn remove(home: &Path, id: &str) -> ApiResult<()> {
    if !valid_id(id) {
        return Err(ApiError::invalid(format!("{id:?} is not a look id")));
    }
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = folder(home, id).ok_or_else(|| ApiError::not_found(format!("no look {id}")))?;
    let root = looks_dir(home);
    // Retired first: should the removal stop halfway, the id is still never given to another look.
    retire(&root, id).map_err(internal)?;
    let trash_root = root.join(PARTIAL);
    std::fs::create_dir_all(&trash_root).map_err(internal)?;
    let trash = trash_root.join(format!(".removing-{}", crate::jobs::random_uuid()));
    // Not flushed: it is being removed.
    std::fs::rename(&dir, &trash).map_err(|e| {
        ApiError::new(
            StatusCode::CONFLICT,
            "Busy",
            format!("the look {id} is in use and could not be removed ({e}); try again."),
        )
    })?;
    if let Err(e) = std::fs::remove_dir_all(&trash) {
        eprintln!("warning: the removed look {id} left files in {trash:?}: {e}");
    }
    drop_partial(&root);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("Neon Nights"), "neon-nights");
        assert_eq!(slug("  -Neon--Nights!- "), "neon-nights");
        assert_eq!(slug("수채화 스타일"), "look");
        assert_eq!(slug("수채화 v2"), "v2");
        assert_eq!(slug("../../etc"), "etc");
        assert_eq!(slug("CON"), "con-look");
        assert_eq!(slug("com1"), "com1-look");
        assert_eq!(slug("com"), "com");
        assert_eq!(slug("console"), "console");
        assert_eq!(slug(&"a".repeat(60)).len(), 48);
        assert_eq!(slug(&format!("{}-b", "a".repeat(47))), "a".repeat(47));
    }

    #[test]
    fn ids_and_files() {
        assert!(valid_id("neon-2"));
        for bad in ["", "..", "a/b", "a\\b", "Neon", "-a", "a-", "수채화", "a.b"] {
            assert!(!valid_id(bad), "{bad}");
        }
        assert!(plain_file("v1-ref-1.png"));
        for bad in [
            "", "../x.png", "a/b.png", "a\\b.png", ".hidden", "C:x.png", "a..png",
        ] {
            assert!(!plain_file(bad), "{bad}");
        }
    }
}
