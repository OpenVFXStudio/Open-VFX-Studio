//! Styles on disk, as techniques are kept ([`crate::techniques::store`]): `<home>/styles/<id>/style.json` is the newest
//! version; each version saved over is kept as `versions/<n>.json`. Reference pictures are stored once per style by
//! content, `refs/<sha256>.<png|jpg|webp>`, so versions share them and none is ever written over. A record is trusted
//! only when its id is its folder's and every picture it names is such a file, there, under its own hash's name; one
//! that is not is neither read nor listed.
//!
//! A new style is made in `<home>/styles/.partial/<uuid>` and moved into place in one rename; a removal moves the folder
//! out of the list first (`.partial` goes once empty). Saves, edits, renames and removals take one lock, so two saves
//! never pick the same id, name or version. A removed style's id is kept in `<home>/styles/.retired` (and its last name
//! in `.retired-names.json`) and never given again.
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use axum::http::StatusCode;
use indexmap::IndexMap;
use ovs_project::Actor;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::{Needs, RefSource, Style, StyleFrom, StyleRef};
use crate::errors::{ApiError, ApiResult};
use crate::looks::store::valid_id;

const PARTIAL: &str = ".partial";
const RETIRED: &str = ".retired";
/// `{id: name}` of removed styles: their last names, for the projects that still pin them.
const RETIRED_NAMES: &str = ".retired-names.json";
const RECORD: &str = "style.json";
const VERSIONS: &str = "versions";
const REFS: &str = "refs";
/// Ids the routes use for themselves (`/api/styles/import`, `/api/styles/stop-using`, `/api/styles/sources`): never given to a style.
const RESERVED: &[&str] = &["import", "stop-using", "sources"];

/// The longest name (trimmed, in characters).
pub const MAX_NAME: usize = 80;
/// The longest description, in characters.
pub const MAX_DESCRIPTION: usize = 1000;
/// The largest document, in bytes (200 KB).
pub const MAX_DOC: usize = 200 * 1024;
/// The most prompt words, and the longest one in characters.
pub const MAX_WORDS: usize = 24;
pub const MAX_WORD: usize = 2000;
/// The largest `data`, as JSON bytes (64 KB).
pub const MAX_DATA: usize = 64 * 1024;
/// The most reference pictures, and the largest one in bytes (8 MB).
pub const MAX_REFS: usize = 12;
pub const MAX_REF_BYTES: usize = 8 * 1024 * 1024;
/// The longest word key, picture label and change line, in characters.
const MAX_KEY: usize = 64;
const MAX_LABEL: usize = 200;
const MAX_CHANGE: usize = 1000;
/// The most entries in each needs list, and the longest text in one, in characters.
const MAX_NEEDS: usize = 64;
const MAX_NEED_TEXT: usize = 1000;

static LOCK: Mutex<()> = Mutex::new(());

/// `<home>/styles`.
pub fn styles_dir(home: &Path) -> PathBuf {
    home.join("styles")
}

/// A style's id from its name ([`crate::looks::store::slug_with`]); `style` when nothing is left.
pub fn slug(name: &str) -> String {
    crate::looks::store::slug_with(name, "style")
}

/// The file extension of a picture from its first bytes (PNG, JPEG or WebP), never from a name.
pub fn picture_ext(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        Some("png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

fn sha_hex(b: &[u8]) -> String {
    crate::jobs::hex(&Sha256::digest(b))
}

/// The hash a picture file of a style is named by: its name is `<64 lowercase hex>.<png|jpg|webp>`.
fn ref_sha(file: &str) -> Option<&str> {
    let (sha, ext) = file.split_once('.')?;
    (sha.len() == 64
        && sha.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        && matches!(ext, "png" | "jpg" | "webp"))
    .then_some(sha)
}

/// A regular file (never a link).
fn is_file(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file())
}

/// A record is trusted when its id is its folder's and every picture it names is in the folder's `refs/` under its own
/// hash's name.
fn trusted(s: &Style, folder: &str, dir: &Path) -> bool {
    s.id == folder
        && valid_id(&s.id)
        && s.version >= 1
        && s.refs.iter().all(|r| {
            ref_sha(&r.file) == Some(r.sha256.as_str()) && is_file(&dir.join(REFS).join(&r.file))
        })
}

/// The folder of style `id`, when it is a folder (never a link to one).
fn folder(home: &Path, id: &str) -> Option<PathBuf> {
    if !valid_id(id) {
        return None;
    }
    let d = styles_dir(home).join(id);
    std::fs::symlink_metadata(&d)
        .is_ok_and(|m| m.is_dir())
        .then_some(d)
}

/// The record at `path` of the style in `dir` (folder name `id`), when trusted.
fn read_record(dir: &Path, path: &Path, id: &str) -> Option<Style> {
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice::<Style>(&bytes) {
        Ok(s) if trusted(&s, id, dir) => Some(s),
        Ok(_) => {
            eprintln!(
                "warning: the style record {path:?} is not its folder's or names pictures it does not have; skipped"
            );
            None
        }
        Err(e) => {
            eprintln!("warning: the style record {path:?} cannot be read ({e}); skipped");
            None
        }
    }
}

/// The newest version of style `id`.
pub fn get(home: &Path, id: &str) -> Option<Style> {
    let dir = folder(home, id)?;
    read_record(&dir, &dir.join(RECORD), id)
}

/// Version `n` of style `id` (the newest, or one kept in `versions/`).
pub fn get_version(home: &Path, id: &str, n: u32) -> Option<Style> {
    let dir = folder(home, id)?;
    let newest = read_record(&dir, &dir.join(RECORD), id)?;
    if newest.version == n {
        return Some(newest);
    }
    read_record(&dir, &dir.join(VERSIONS).join(format!("{n}.json")), id).filter(|s| s.version == n)
}

/// Every version of style `id` there is, oldest first (the newest included).
pub fn versions(home: &Path, id: &str) -> Vec<u32> {
    let Some(dir) = folder(home, id) else {
        return vec![];
    };
    let Some(newest) = get(home, id) else {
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
        .filter(|n| *n < newest.version)
        .collect();
    out.push(newest.version);
    out.sort_unstable();
    out.dedup();
    out
}

/// Every style's newest version, by name.
pub fn list(home: &Path) -> Vec<Style> {
    let mut out: Vec<Style> = std::fs::read_dir(styles_dir(home))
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

/// The path of reference picture `file` of style `id` (a regular file in its `refs/`, named by a hash), for serving
/// it.
pub fn ref_path(home: &Path, id: &str, file: &str) -> Option<PathBuf> {
    ref_sha(file)?;
    let p = folder(home, id)?.join(REFS).join(file);
    is_file(&p).then_some(p)
}

/// The same name, as people mean it: spaces around and case do not count.
fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// What a new style is made from: everything but its id, name, version and time.
#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub description: Option<String>,
    pub doc: String,
    pub words: IndexMap<String, String>,
    pub data: Option<Map<String, Value>>,
    pub refs: Vec<RefSource>,
    pub needs: Needs,
    pub change: Option<String>,
    pub from: Option<StyleFrom>,
    pub by: Option<Actor>,
}

/// A new version: what changes (`None` keeps the newest version's; an empty description or `data` object clears it),
/// and `change`, one line saying what (required). `refs` is the whole new list. `by` is who saves it.
#[derive(Debug, Clone, Default)]
pub struct Edit {
    pub description: Option<String>,
    pub doc: Option<String>,
    pub words: Option<IndexMap<String, String>>,
    pub data: Option<Map<String, Value>>,
    pub refs: Option<Vec<RefSource>>,
    pub needs: Option<Needs>,
    pub change: String,
    pub from: Option<StyleFrom>,
    pub by: Option<Actor>,
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(e.to_string())
}

/// Trimmed; `None` when nothing is left.
fn clean(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// `None` for an empty object.
fn some_data(d: Option<Map<String, Value>>) -> Option<Map<String, Value>> {
    d.filter(|m| !m.is_empty())
}

/// A name trimmed, when it is one a style may have.
fn check_name(name: &str) -> ApiResult<String> {
    let n = name.trim();
    if n.is_empty() {
        return Err(ApiError::invalid("name: give the style a name"));
    }
    if n.chars().count() > MAX_NAME {
        return Err(ApiError::invalid(format!(
            "name: at most {MAX_NAME} characters"
        )));
    }
    Ok(n.to_string())
}

/// Holds a record to the limits (its pictures were checked as they were read).
fn check(s: &Style) -> ApiResult<()> {
    let bad = |m: String| Err(ApiError::invalid(m));
    let chars = |s: &str| s.chars().count();
    if let Some(d) = &s.description
        && chars(d) > MAX_DESCRIPTION
    {
        return bad(format!("description: at most {MAX_DESCRIPTION} characters"));
    }
    if s.doc.len() > MAX_DOC {
        return bad(format!(
            "doc: at most 200 KB ({MAX_DOC} bytes), not {}",
            s.doc.len()
        ));
    }
    if s.words.len() > MAX_WORDS {
        return bad(format!(
            "words: at most {MAX_WORDS} keys, not {}",
            s.words.len()
        ));
    }
    for (k, w) in &s.words {
        if k.trim().is_empty() || chars(k) > MAX_KEY {
            return bad(format!(
                "words: a key is 1 to {MAX_KEY} characters, not {k:?}"
            ));
        }
        if chars(w) > MAX_WORD {
            return bad(format!("words.{k}: at most {MAX_WORD} characters"));
        }
    }
    if let Some(d) = &s.data {
        let n = serde_json::to_vec(d).map_err(internal)?.len();
        if n > MAX_DATA {
            return bad(format!(
                "data: at most 64 KB ({MAX_DATA} bytes) as JSON, not {n}"
            ));
        }
    }
    if s.refs.len() > MAX_REFS {
        return bad(format!(
            "refs: at most {MAX_REFS} pictures, not {}",
            s.refs.len()
        ));
    }
    for (i, r) in s.refs.iter().enumerate() {
        if chars(&r.label) > MAX_LABEL {
            return bad(format!(
                "refs[{i}]: a label of at most {MAX_LABEL} characters"
            ));
        }
    }
    if let Some(c) = &s.change
        && chars(c) > MAX_CHANGE
    {
        return bad(format!("change: at most {MAX_CHANGE} characters"));
    }
    let n = &s.needs;
    let lists = [
        ("models", n.models.len()),
        ("looks", n.looks.len()),
        ("techniques", n.techniques.len()),
        ("voices", n.voices.len()),
    ];
    if let Some((list, len)) = lists.iter().find(|(_, len)| *len > MAX_NEEDS) {
        return bad(format!(
            "needs.{list}: at most {MAX_NEEDS} entries, not {len}"
        ));
    }
    let texts = n
        .models
        .iter()
        .flat_map(|m| [m.id.as_deref().unwrap_or(""), &m.name, &m.why])
        .chain(n.looks.iter().flat_map(|l| [l.name.as_str(), &l.why]))
        .chain(
            n.techniques
                .iter()
                .chain(&n.voices)
                .flat_map(|t| [t.name.as_str(), &t.what]),
        );
    for t in texts {
        if chars(t) > MAX_NEED_TEXT {
            return bad(format!(
                "needs: each text at most {MAX_NEED_TEXT} characters"
            ));
        }
    }
    Ok(())
}

/// Where a picture's bytes come from when it is put in a style's `refs/`.
enum Put<'a> {
    Bytes(&'a [u8]),
    Copy(PathBuf),
}

/// Reads `srcs` as the pictures of a version: new bytes sniffed, size-checked and hashed; kept ones looked up in
/// `kept` (the `refs/` of the style they belong to). 400 `refs[<i>]: <why>` for the first bad one.
fn plan_refs<'a>(
    srcs: &'a [RefSource],
    kept: Option<&Path>,
) -> ApiResult<Vec<(StyleRef, Put<'a>)>> {
    if srcs.len() > MAX_REFS {
        return Err(ApiError::invalid(format!(
            "refs: at most {MAX_REFS} pictures, not {}",
            srcs.len()
        )));
    }
    srcs.iter()
        .enumerate()
        .map(|(i, s)| {
            let bad = |why: String| ApiError::invalid(format!("refs[{i}]: {why}"));
            match s {
                RefSource::Bytes { bytes, kind, label } => {
                    if bytes.len() > MAX_REF_BYTES {
                        return Err(bad(format!(
                            "over 8 MB ({} bytes); a picture is at most {MAX_REF_BYTES} bytes",
                            bytes.len()
                        )));
                    }
                    let ext = picture_ext(bytes)
                        .ok_or_else(|| bad("not a PNG, JPEG or WebP picture".into()))?;
                    let sha = sha_hex(bytes);
                    Ok((
                        StyleRef {
                            file: format!("{sha}.{ext}"),
                            sha256: sha,
                            kind: *kind,
                            label: label.clone(),
                        },
                        Put::Bytes(bytes),
                    ))
                }
                RefSource::Kept { file, kind, label } => {
                    let sha = ref_sha(file)
                        .ok_or_else(|| bad(format!("{file:?} is not a picture of a style")))?;
                    let src = kept
                        .map(|d| d.join(file))
                        .filter(|p| is_file(p))
                        .ok_or_else(|| bad(format!("the style has no picture {file}")))?;
                    Ok((
                        StyleRef {
                            file: file.clone(),
                            sha256: sha.to_string(),
                            kind: *kind,
                            label: label.clone(),
                        },
                        Put::Copy(src),
                    ))
                }
            }
        })
        .collect()
}

/// Writes `bytes` as `dir/name` whole (a temporary file renamed over it).
fn write_whole(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = dir.join(format!(".{name}.tmp"));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, dir.join(name))
}

fn write_json(dir: &Path, name: &str, s: &Style) -> std::io::Result<()> {
    write_whole(
        dir,
        name,
        &serde_json::to_vec_pretty(s).map_err(std::io::Error::other)?,
    )
}

/// Puts the planned pictures in `dir/refs/`, each once: one there already (same name, so same bytes) is left as it is.
fn put_refs(dir: &Path, plan: &[(StyleRef, Put)]) -> ApiResult<()> {
    let refs = dir.join(REFS);
    std::fs::create_dir_all(&refs).map_err(internal)?;
    for (r, put) in plan {
        if is_file(&refs.join(&r.file)) {
            continue;
        }
        match put {
            Put::Bytes(b) => write_whole(&refs, &r.file, b).map_err(internal)?,
            Put::Copy(src) => {
                let tmp = refs.join(format!(".{}.tmp", r.file));
                std::fs::copy(src, &tmp)
                    .and_then(|_| std::fs::rename(&tmp, refs.join(&r.file)))
                    .map_err(|e| {
                        let _ = std::fs::remove_file(&tmp);
                        ApiError::internal(format!("could not copy the picture {}: {e}", r.file))
                    })?;
            }
        }
    }
    Ok(())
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

/// The ids of removed styles (`.retired`, one a line): never given again, so a project that pinned a removed style
/// never reads another one under its id.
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

/// The last name of removed style `id` (kept when it was removed), if known.
pub fn retired_name(home: &Path, id: &str) -> Option<String> {
    retired_names(&styles_dir(home))
        .remove(id)
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|n| !n.trim().is_empty())
}

fn retired_names(root: &Path) -> Map<String, Value> {
    std::fs::read(root.join(RETIRED_NAMES))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, v)| v.is_string())
        .collect()
}

/// Keeps `name` as removed style `id`'s last name (best effort: the removal goes on without it).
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
        eprintln!("warning: could not keep the removed style {id}'s name: {e}");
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

/// 409 `StyleExists`: `other` already has that name.
fn exists(other: &Style) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "StyleExists",
        format!(
            "A style named {} is there already: choose another name.",
            other.name
        ),
    )
    .with_fields(json!({
        "style": other.id, "name": other.name, "version": other.version, "whyCode": "styleExists"
    }))
}

/// 409 `StyleExists` when a style other than `except` has `name` (any case).
fn name_free(home: &Path, name: &str, except: Option<&str>) -> ApiResult<()> {
    match list(home)
        .into_iter()
        .find(|o| Some(o.id.as_str()) != except && same_name(&o.name, name))
    {
        Some(other) => Err(exists(&other)),
        None => Ok(()),
    }
}

/// 404 `StyleNotFound`: there is no style `id`. The one answer for it, from the store and every route.
pub fn not_found(id: &str) -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "StyleNotFound",
        format!("there is no style {id}."),
    )
    .with_fields(json!({ "style": id, "whyCode": "styleNotFound" }))
}

/// Makes `s` (checked) a new style: a free id from its name (never a retired one), its pictures put in, built in
/// `.partial` and moved into place in one rename. Under the lock.
fn make(home: &Path, mut s: Style, plan: &[(StyleRef, Put)]) -> ApiResult<Style> {
    let root = styles_dir(home);
    std::fs::create_dir_all(&root).map_err(internal)?;
    clear_partial(&root);
    name_free(home, &s.name, None)?;
    let base = slug(&s.name);
    let gone = retired(&root);
    s.id = (1..)
        .map(|n| {
            if n == 1 {
                base.clone()
            } else {
                format!("{base}-{n}")
            }
        })
        .find(|c| {
            std::fs::symlink_metadata(root.join(c)).is_err()
                && !gone.contains(c)
                && !RESERVED.contains(&c.as_str())
        })
        .expect("a free id");
    let partial = root.join(PARTIAL).join(crate::jobs::random_uuid());
    std::fs::create_dir_all(&partial).map_err(internal)?;
    let made = (|| {
        put_refs(&partial, plan)?;
        write_json(&partial, RECORD, &s).map_err(internal)?;
        std::fs::rename(&partial, root.join(&s.id)).map_err(internal)?;
        Ok(s)
    })();
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&partial);
    }
    drop_partial(&root);
    made
}

/// Makes style `name` (trimmed) at version 1 from `d`. 409 `StyleExists` when a style has that name (any case); 400
/// `Invalid` past a limit or for a picture that is not one; nothing is saved then.
pub fn create(home: &Path, name: &str, d: Draft) -> ApiResult<Style> {
    let name = check_name(name)?;
    let plan = plan_refs(&d.refs, None)?;
    let s = Style {
        id: String::new(),
        name,
        version: 1,
        description: clean(d.description),
        doc: d.doc,
        words: d.words,
        data: some_data(d.data),
        refs: plan.iter().map(|(r, _)| r.clone()).collect(),
        needs: d.needs,
        change: clean(d.change),
        from: d.from,
        by: d.by,
        at: ovs_project::history::now_iso(),
    };
    check(&s)?;
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    make(home, s, &plan)
}

/// Saves a new version of style `id`: the fields `e` gives, the others the newest version's; the version it replaces
/// is kept as `versions/<n>.json`. 400 `Invalid` without a `change`; 404 when there is no such style.
pub fn edit(home: &Path, id: &str, e: Edit) -> ApiResult<Style> {
    let change = e.change.trim().to_string();
    if change.is_empty() {
        return Err(ApiError::invalid(
            "change: say in one line what this version changes",
        ));
    }
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = folder(home, id).ok_or_else(|| not_found(id))?;
    let old = get(home, id).ok_or_else(|| not_found(id))?;
    let plan = match &e.refs {
        Some(srcs) => Some(plan_refs(srcs, Some(&dir.join(REFS)))?),
        None => None,
    };
    let s = Style {
        id: old.id.clone(),
        name: old.name.clone(),
        version: old.version + 1,
        description: match e.description {
            Some(d) => clean(Some(d)),
            None => old.description.clone(),
        },
        doc: e.doc.unwrap_or_else(|| old.doc.clone()),
        words: e.words.unwrap_or_else(|| old.words.clone()),
        data: match e.data {
            Some(d) => some_data(Some(d)),
            None => old.data.clone(),
        },
        refs: match &plan {
            Some(p) => p.iter().map(|(r, _)| r.clone()).collect(),
            None => old.refs.clone(),
        },
        needs: e.needs.unwrap_or_else(|| old.needs.clone()),
        change: Some(change),
        from: e.from.or_else(|| old.from.clone()),
        by: e.by,
        at: ovs_project::history::now_iso(),
    };
    check(&s)?;
    if let Some(p) = &plan {
        put_refs(&dir, p)?;
    }
    let versions = dir.join(VERSIONS);
    std::fs::create_dir_all(&versions).map_err(internal)?;
    write_json(&versions, &format!("{}.json", old.version), &old).map_err(internal)?;
    write_json(&dir, RECORD, &s).map_err(internal)?;
    Ok(s)
}

/// Saves version `version` of style `id` (the newest without it) as a new style `name` at version 1, with the fields
/// `over` gives changed at once (its kept pictures are the source style's); its pictures are copied by hash. `change`
/// says `Saved from <name> version <n>` unless `over` says otherwise. 404 when there is no such version; 409
/// `StyleExists` when the name is taken.
pub fn copy(
    home: &Path,
    id: &str,
    version: Option<u32>,
    name: &str,
    over: Edit,
) -> ApiResult<Style> {
    let name = check_name(name)?;
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = folder(home, id).ok_or_else(|| not_found(id))?;
    let src = match version {
        Some(n) => get_version(home, id, n)
            .ok_or_else(|| ApiError::not_found(format!("no version {n} of style {id}")))?,
        None => get(home, id).ok_or_else(|| not_found(id))?,
    };
    let src_refs = dir.join(REFS);
    let plan = match &over.refs {
        Some(srcs) => plan_refs(srcs, Some(&src_refs))?,
        None => src
            .refs
            .iter()
            .map(|r| (r.clone(), Put::Copy(src_refs.join(&r.file))))
            .collect(),
    };
    let change = match over.change.trim() {
        "" => format!("Saved from {} version {}", src.name, src.version),
        c => c.to_string(),
    };
    let s = Style {
        id: String::new(),
        name,
        version: 1,
        description: match over.description {
            Some(d) => clean(Some(d)),
            None => src.description,
        },
        doc: over.doc.unwrap_or(src.doc),
        words: over.words.unwrap_or(src.words),
        data: match over.data {
            Some(d) => some_data(Some(d)),
            None => src.data,
        },
        refs: plan.iter().map(|(r, _)| r.clone()).collect(),
        needs: over.needs.unwrap_or(src.needs),
        change: Some(change),
        from: over.from.or(src.from),
        by: over.by,
        at: ovs_project::history::now_iso(),
    };
    check(&s)?;
    make(home, s, &plan)
}

/// Renames style `id` to `name` (trimmed): the record and every kept version, the id, versions and pictures as they
/// were. 404 when there is no such style; 409 `StyleExists` when another has that name (any case).
pub fn rename(home: &Path, id: &str, name: &str) -> ApiResult<Style> {
    let name = check_name(name)?;
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = folder(home, id).ok_or_else(|| not_found(id))?;
    let mut s = get(home, id).ok_or_else(|| not_found(id))?;
    name_free(home, &name, Some(id))?;
    let versions = dir.join(VERSIONS);
    for n in self::versions(home, id) {
        if n == s.version {
            continue;
        }
        if let Some(mut old) = read_record(&dir, &versions.join(format!("{n}.json")), id) {
            old.name = name.clone();
            write_json(&versions, &format!("{n}.json"), &old).map_err(internal)?;
        }
    }
    s.name = name;
    write_json(&dir, RECORD, &s).map_err(internal)?;
    Ok(s)
}

/// Removes style `id` and every version of it: 400 for a bad id, 404 when there is none. Its id is retired first (and
/// its name kept); its folder leaves the list in one rename, then goes.
pub fn remove(home: &Path, id: &str) -> ApiResult<()> {
    if !valid_id(id) {
        return Err(ApiError::invalid(format!("{id:?} is not a style id")));
    }
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = folder(home, id).ok_or_else(|| not_found(id))?;
    let root = styles_dir(home);
    let name = read_record(&dir, &dir.join(RECORD), id).map(|s| s.name);
    // Retired first: should the removal stop halfway, the id is still never given to another style.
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
            format!("the style {id} is in use and could not be removed ({e}); try again."),
        )
    })?;
    if let Err(e) = std::fs::remove_dir_all(&trash) {
        eprintln!("warning: the removed style {id} left files in {trash:?}: {e}");
    }
    drop_partial(&root);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_sniffs_and_ref_names() {
        assert_eq!(slug("Neon 네온"), "neon");
        assert_eq!(slug("내 스타일"), "style");
        assert_eq!(slug("NUL"), "nul-style");
        assert_eq!(picture_ext(b"\x89PNG\r\n"), Some("png"));
        assert_eq!(picture_ext(b"\xFF\xD8\xFF\xE0"), Some("jpg"));
        assert_eq!(picture_ext(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(picture_ext(b"RIFF\0\0\0\0WAVE"), None);
        assert_eq!(picture_ext(b"GIF89a"), None);
        let h = "a".repeat(64);
        assert_eq!(ref_sha(&format!("{h}.png")), Some(h.as_str()));
        assert_eq!(ref_sha(&format!("{h}.gif")), None);
        assert_eq!(ref_sha(&format!("{}.png", "A".repeat(64))), None);
        assert_eq!(ref_sha("../x.png"), None);
    }
}
