//! The effect pages there are to choose from and the files behind them: built-ins (`<playbooks>/effects/`), the open
//! project's (`<project>/effects/`) and kept ones ([`super::store`]). An effect is a file `<name>.html` or a folder
//! `<name>/` with its `index.html`; the page's first line is its header ([`ovs_project::effect_page`]).
//!
//! Using a built-in or kept effect copies it into the project's `effects/` (so the project renders on another PC):
//! `<name>.html` or `<name>/`; when that name holds the same bytes already (a file, or every file of a folder by its
//! relative path) it is reused, when it holds other bytes the copy is `<name>-2`, `-3`… Copies are made under a
//! temporary name and renamed into place. Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages ("Calls", Task 4).
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ovs_project::effect_page::{EffectHeader, parse_effect_header};
use ovs_project::schema::is_effect_path;
use serde_json::{Map, Value, json};

use crate::errors::{ApiError, ApiResult};

/// The most bytes of an effect page read or written (its HTML; a folder's other files are not read as text).
pub const MAX_PAGE_BYTES: u64 = 1 << 20;
/// The most files, and bytes in all, of a folder effect that is copied (used or kept).
pub const MAX_FOLDER_FILES: usize = 1000;
pub const MAX_FOLDER_BYTES: u64 = 256 << 20;
/// The page of a folder effect.
pub const INDEX: &str = "index.html";

/// One `use` at a time, so two never pick the same free name.
static USE_LOCK: Mutex<()> = Mutex::new(());

/// An effect on disk: a page file, or a folder with its `index.html`.
#[derive(Debug, Clone)]
pub struct Entry {
    /// The file or the folder.
    pub abs: PathBuf,
    /// A file (`<name>.html`), not a folder.
    pub single: bool,
    /// The name (a file's without `.html`).
    pub name: String,
}

impl Entry {
    /// The page: the file, or the folder's `index.html`.
    pub fn page(&self) -> PathBuf {
        if self.single {
            self.abs.clone()
        } else {
            self.abs.join(INDEX)
        }
    }

    /// Its path in a project: `effects/<name>.html` or `effects/<name>`.
    pub fn project_path(&self) -> String {
        if self.single {
            format!("effects/{}.html", self.name)
        } else {
            format!("effects/{}", self.name)
        }
    }
}

fn is_file(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file())
}

fn is_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// A name OVS keeps for itself or a file system leaves out: hidden, temporary.
fn hidden(name: &str) -> bool {
    name.starts_with('.') || name.ends_with(".tmp")
}

/// The effect named by the entry `file_name` of an effects folder, if it is one: `<name>.html` (a regular file) or a
/// folder (not named `….html`) with an `index.html`.
fn entry_of(dir: &Path, file_name: &str) -> Option<Entry> {
    if hidden(file_name) {
        return None;
    }
    let abs = dir.join(file_name);
    if let Some(stem) = file_name.strip_suffix(".html") {
        return (!stem.is_empty() && is_file(&abs)).then(|| Entry {
            abs,
            single: true,
            name: stem.to_string(),
        });
    }
    (is_dir(&abs) && is_file(&abs.join(INDEX))).then(|| Entry {
        abs,
        single: false,
        name: file_name.to_string(),
    })
}

/// Every effect in folder `dir` (`<playbooks>/effects`, `<project>/effects`), by name.
pub fn entries(dir: &Path) -> Vec<Entry> {
    let mut out: Vec<Entry> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| entry_of(dir, e.file_name().to_str()?))
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then(b.single.cmp(&a.single)));
    out
}

/// The text of page `path`: a regular file of UTF-8 text, at most [`MAX_PAGE_BYTES`]. The message says what is wrong.
pub fn read_page(path: &Path) -> Result<String, String> {
    if !is_file(path) {
        return Err("the page is not there".into());
    }
    let f = std::fs::File::open(path).map_err(|e| format!("the page cannot be read: {e}"))?;
    let mut bytes = Vec::new();
    f.take(MAX_PAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("the page cannot be read: {e}"))?;
    if bytes.len() as u64 > MAX_PAGE_BYTES {
        return Err(format!(
            "the page is larger than {} KiB",
            MAX_PAGE_BYTES >> 10
        ));
    }
    String::from_utf8(bytes).map_err(|_| "the page is not UTF-8 text".into())
}

/// The header of page `path`, read as [`read_page`] reads it.
pub fn read_header(path: &Path) -> Result<EffectHeader, String> {
    parse_effect_header(&read_page(path)?)
}

/// `{name, title, about, settings, alpha, ko?, i18n?}` of the effect at `dir/rel` (a page file, or a folder with its
/// `index.html`); a page whose header cannot be read is `{name, title: name, about: "", settings: [], alpha: false,
/// error}` with the message. The callers add `use`, `path` or `id`.
pub fn effect_card(dir: &Path, rel: &str) -> Value {
    let abs = dir.join(rel);
    let last = rel.rsplit('/').next().unwrap_or(rel);
    let (name, page) = match last.strip_suffix(".html") {
        Some(stem) if !is_dir(&abs) => (stem, abs.clone()),
        _ => (last, abs.join(INDEX)),
    };
    let mut card = Map::new();
    card.insert("name".into(), json!(name));
    match read_header(&page) {
        Ok(h) => {
            card.insert("title".into(), json!(h.title));
            card.insert("about".into(), json!(h.about));
            card.insert("settings".into(), json!(h.settings));
            card.insert("alpha".into(), json!(h.alpha));
            if let Some(ko) = &h.ko {
                card.insert("ko".into(), json!(ko));
            }
            if let Some(i18n) = &h.i18n {
                card.insert("i18n".into(), json!(i18n));
            }
        }
        Err(e) => {
            card.insert("title".into(), json!(name));
            card.insert("about".into(), json!(""));
            card.insert("settings".into(), json!([]));
            card.insert("alpha".into(), json!(false));
            card.insert("error".into(), json!(e));
        }
    }
    Value::Object(card)
}

/// The built-in effects (`<playbooks>/effects/`), each with `use: "builtin:<name>"`.
pub fn builtin_cards(playbooks: &Path) -> Vec<Value> {
    let dir = playbooks.join("effects");
    entries(&dir)
        .iter()
        .map(|e| {
            let mut c = effect_card(&dir, &file_name(e));
            c["use"] = json!(format!("builtin:{}", e.name));
            c
        })
        .collect()
}

/// The open project's effects (`<project>/effects/`), each with `use` and `path` its project path, and `copyOf` the
/// `use` of the first of `sources` (built-in and kept effects, as `(use, entry)`) that holds the same bytes, while it
/// does ([`same_effect`]): a copy that was edited is no longer one.
pub fn project_cards(project: &Path, sources: &[(String, Entry)]) -> Vec<Value> {
    let dir = project.join("effects");
    entries(&dir)
        .iter()
        .map(|e| {
            let mut c = effect_card(&dir, &file_name(e));
            c["use"] = json!(e.project_path());
            c["path"] = json!(e.project_path());
            if let Some((u, _)) = sources
                .iter()
                .find(|(_, s)| same_effect(&s.abs, s.single, &e.abs, e.single))
            {
                c["copyOf"] = json!(u);
            }
            c
        })
        .collect()
}

fn file_name(e: &Entry) -> String {
    if e.single {
        format!("{}.html", e.name)
    } else {
        e.name.clone()
    }
}

/// Built-in effect `name`: only a name the built-ins list has, never a path.
pub fn builtin(playbooks: &Path, name: &str) -> Option<Entry> {
    entries(&playbooks.join("effects"))
        .into_iter()
        .find(|e| e.name == name)
}

/// The effect at project path `path`: `effects/<name>.html` (a file) or `effects/<name>` (a folder with its
/// `index.html`), straight under `effects/`. 400 for any other path, 404 when it is not there.
pub fn project_entry(project: &Path, path: &str) -> ApiResult<Entry> {
    let rest = path
        .strip_prefix("effects/")
        .filter(|r| is_effect_path(path) && !hidden(r))
        .ok_or_else(|| {
            ApiError::invalid(format!(
                "{path:?} is not an effect of the project: effects/<name>.html or effects/<name> (list_effects lists them)"
            ))
        })?;
    entry_of(&project.join("effects"), rest).ok_or_else(|| {
        ApiError::not_found(format!(
            "there is no effect {path} in the project (list_effects lists them)"
        ))
    })
}

/// Every regular file under `dir` (relative, `/`-separated, sorted); links and temporary files left out. Refused when
/// there are more than [`MAX_FOLDER_FILES`] or more than [`MAX_FOLDER_BYTES`] in all.
pub fn folder_files(dir: &Path) -> ApiResult<Vec<String>> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<String>, bytes: &mut u64) -> ApiResult<()> {
        let rd = std::fs::read_dir(dir).map_err(|e| io(format!("cannot read {dir:?}"), e))?;
        for e in rd.flatten() {
            let Some(name) = e.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if name.ends_with(".tmp") {
                continue;
            }
            let r = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let Ok(m) = std::fs::symlink_metadata(e.path()) else {
                continue;
            };
            if m.is_dir() {
                walk(&e.path(), &r, out, bytes)?;
            } else if m.file_type().is_file() {
                *bytes += m.len();
                out.push(r);
            }
            if out.len() > MAX_FOLDER_FILES {
                return Err(ApiError::invalid(format!(
                    "the effect folder holds more than {MAX_FOLDER_FILES} files"
                )));
            }
            if *bytes > MAX_FOLDER_BYTES {
                return Err(ApiError::invalid(format!(
                    "the effect folder holds more than {} MiB",
                    MAX_FOLDER_BYTES >> 20
                )));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, "", &mut out, &mut 0)?;
    out.sort();
    Ok(out)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) {
        (Ok(ma), Ok(mb)) if ma.file_type().is_file() && mb.file_type().is_file() => {
            ma.len() == mb.len()
                && matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y)
        }
        _ => false,
    }
}

/// True when the two hold the same bytes: two files, or two folders with the same files (by relative path) each the
/// same.
pub fn same_content(a: &Path, a_single: bool, b: &Path, b_single: bool) -> bool {
    match (a_single, b_single) {
        (true, true) => same_file(a, b),
        (false, false) => match (folder_files(a), folder_files(b)) {
            (Ok(x), Ok(y)) => x == y && x.iter().all(|f| same_file(&a.join(f), &b.join(f))),
            _ => false,
        },
        _ => false,
    }
}

/// A file-system error as a 500 naming what was being done.
/// [`same_content`], but the words a page has in other languages (its header's `ko` and `i18n`) may differ: a copy that
/// a project took of a built-in effect stays that effect's copy when OVS translates its words elsewhere.
pub fn same_effect(a: &Path, a_single: bool, b: &Path, b_single: bool) -> bool {
    let same_page = |a: &Path, b: &Path| {
        same_file(a, b)
            || matches!((read_page(a), read_page(b)), (Ok(x), Ok(y)) if without_words(&x).is_some_and(|x| Some(x) == without_words(&y)))
    };
    match (a_single, b_single) {
        (true, true) => same_page(a, b),
        (false, false) => match (folder_files(a), folder_files(b)) {
            (Ok(x), Ok(y)) => {
                x == y
                    && x.iter().all(|f| {
                        let (a, b) = (a.join(f), b.join(f));
                        if f == INDEX {
                            same_page(&a, &b)
                        } else {
                            same_file(&a, &b)
                        }
                    })
            }
            _ => false,
        },
        _ => false,
    }
}

/// A page's header without its words in other languages, and the text under it.
fn without_words(page: &str) -> Option<(EffectHeader, &str)> {
    let mut h = parse_effect_header(page).ok()?;
    h.ko = None;
    h.i18n = None;
    Some((h, page.split_once('\n')?.1))
}

fn io(what: String, e: std::io::Error) -> ApiError {
    ApiError::internal(format!("{what}: {e}"))
}

/// Puts the copy `tmp` in place as `dst`, never replacing what is there: a file by a hard link then the temporary
/// name removed (the link fails when `dst` is there); where hard links cannot be made (some drives), and for a
/// folder, a rename once `dst` is seen not to be there (the callers hold [`USE_LOCK`] or the kept store's lock).
fn put_in_place(tmp: &Path, single: bool, dst: &Path) -> ApiResult<()> {
    let taken = || ApiError::invalid(format!("{dst:?} is there already; nothing was replaced"));
    ovs_disk::flush(tmp).map_err(|e| io("cannot write the copy to the disk".into(), e))?;
    if single {
        match std::fs::hard_link(tmp, dst) {
            Ok(()) => {
                let _ = std::fs::remove_file(tmp);
                return Ok(());
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(taken()),
            Err(_) => {}
        }
    }
    if std::fs::symlink_metadata(dst).is_ok() {
        return Err(taken());
    }
    ovs_disk::publish(tmp, dst).map_err(|e| io("cannot put the copy in place".into(), e))
}

/// Copies the file or folder `src` to `dst` (which is not there, and is never replaced): into a temporary name beside
/// it, then put in place ([`put_in_place`]). A folder's links and temporary files are left out. The folder caps are
/// 400; a file-system error is 500.
pub fn copy_into(src: &Path, single: bool, dst: &Path) -> ApiResult<()> {
    let parent = dst
        .parent()
        .ok_or_else(|| ApiError::internal("no folder to copy into"))?;
    std::fs::create_dir_all(parent).map_err(|e| io(format!("cannot make {parent:?}"), e))?;
    let tmp = parent.join(format!(".copy-{}.tmp", crate::jobs::random_uuid()));
    let made = (|| {
        if single {
            std::fs::copy(src, &tmp).map_err(|e| io(format!("cannot copy {src:?}"), e))?;
        } else {
            for f in folder_files(src)? {
                let to = tmp.join(&f);
                if let Some(p) = to.parent() {
                    std::fs::create_dir_all(p).map_err(|e| io(format!("cannot make {p:?}"), e))?;
                }
                std::fs::copy(src.join(&f), &to).map_err(|e| io(format!("cannot copy {f}"), e))?;
            }
            std::fs::create_dir_all(&tmp).map_err(|e| io(format!("cannot make {tmp:?}"), e))?;
        }
        put_in_place(&tmp, single, dst)
    })();
    // Whatever is left under the temporary name goes (after a hard link, nothing is).
    let _ = if single {
        std::fs::remove_file(&tmp)
    } else {
        std::fs::remove_dir_all(&tmp)
    };
    made
}

/// Refuses (400) to write through a link: every folder from `<project>/effects` down to the parent of `rel` (a
/// project-relative file path under `effects/`) that is there must be a real folder, not a junction or a symbolic
/// link (nor a file), as the catalog never follows one.
pub fn check_real_folders(project: &Path, rel: &str) -> ApiResult<()> {
    let parts: Vec<&str> = rel.split('/').collect();
    let mut at = project.to_path_buf();
    for (i, part) in parts[..parts.len().saturating_sub(1)].iter().enumerate() {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Err(_) => return Ok(()),
            Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {}
            Ok(_) => {
                return Err(ApiError::invalid(format!(
                    "{} is a link (a junction or a symbolic link) or a file, not a folder: OVS writes effects only \
                     into real folders of the project",
                    parts[..=i].join("/")
                )));
            }
        }
    }
    Ok(())
}

/// Writes page `text` as project file `file` (from [`page_target`], effect `effect`) under [`USE_LOCK`], so a write and
/// a `use` never cross: refused through a link ([`check_real_folders`]) and when the other form of the name is there
/// (a file beside a folder, or a folder beside a file); written whole ([`crate::routes::write_whole`]).
pub fn write_page(project: &Path, file: &str, effect: &str, text: &str) -> ApiResult<()> {
    let _g = USE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    check_real_folders(project, file)?;
    let single = file == effect;
    let other = if single {
        project.join(effect.trim_end_matches(".html"))
    } else {
        project.join(format!("{effect}.html"))
    };
    if std::fs::symlink_metadata(&other).is_ok() {
        return Err(ApiError::invalid(format!(
            "{effect}: the project has an effect of that name as a {} already; choose another name",
            if single { "folder" } else { "file" }
        )));
    }
    ovs_disk::write_whole(&project.join(file), text)
        .map_err(|e| io(format!("cannot write {file}"), e))
}

/// Copies effect `src` into `<project>/effects/` as `name` ([`Entry::single`] decides `<name>.html` or `<name>/`):
/// the name taken by the same effect is reused ([`same_effect`]); taken by others (either form), `<name>-2`, `-3`… The project path and
/// whether a copy was made.
pub fn use_in(project: &Path, src: &Entry, name: &str) -> ApiResult<(String, bool)> {
    let _g = USE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    check_real_folders(project, &format!("effects/{name}.html"))?;
    let dir = project.join("effects");
    for n in 1..=1000 {
        let cand = if n == 1 {
            name.to_string()
        } else {
            format!("{name}-{n}")
        };
        let file = dir.join(format!("{cand}.html"));
        let folder = dir.join(&cand);
        let (mine, other) = if src.single {
            (&file, &folder)
        } else {
            (&folder, &file)
        };
        let path = Entry {
            abs: mine.clone(),
            single: src.single,
            name: cand.clone(),
        }
        .project_path();
        if let Ok(m) = std::fs::symlink_metadata(mine) {
            // A link is never followed: the name is taken.
            if !m.file_type().is_symlink() && same_effect(&src.abs, src.single, mine, src.single) {
                return Ok((path, false));
            }
            continue;
        }
        if std::fs::symlink_metadata(other).is_ok() {
            continue;
        }
        copy_into(&src.abs, src.single, mine)?;
        return Ok((path, true));
    }
    Err(ApiError::invalid(format!(
        "no free name for {name} in the project's effects/"
    )))
}

/// Where a page written to `path` goes and the effect it is: a bare name goes under `effects/`, `.html` is added when
/// missing; the page is `effects/<name>.html` (the effect is that file) or `effects/<name>/index.html` (the effect is
/// the folder). `(file, effect path)`, both project-relative; the message says what a path may be.
pub fn page_target(path: &str) -> Result<(String, String), String> {
    let mut p = path.replace('\\', "/");
    if !p.contains('/') {
        p = format!("effects/{p}");
    }
    if !p.ends_with(".html") {
        p.push_str(".html");
    }
    let refuse = || {
        format!(
            "{path:?}: an effect page is written as effects/<name>.html, or effects/<name>/index.html for a folder effect"
        )
    };
    let Some(rest) = p.strip_prefix("effects/") else {
        return Err(refuse());
    };
    let parts: Vec<&str> = rest.split('/').collect();
    let effect = match parts.as_slice() {
        [file] if !hidden(file) && file.len() > ".html".len() => p.clone(),
        [folder, INDEX] if !hidden(folder) && !folder.ends_with(".html") => {
            format!("effects/{folder}")
        }
        _ => return Err(refuse()),
    };
    // The effect is what a clip names, so the effect path's rule (one level under effects/) holds for it.
    if !is_effect_path(&effect) {
        return Err(refuse());
    }
    Ok((p, effect))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_targets() {
        let t = |p: &str| page_target(p).map_err(|_| ());
        assert_eq!(
            t("glow"),
            Ok(("effects/glow.html".into(), "effects/glow.html".into()))
        );
        assert_eq!(
            t("effects/물결 효과"),
            Ok((
                "effects/물결 효과.html".into(),
                "effects/물결 효과.html".into()
            ))
        );
        assert_eq!(
            t("effects\\ripple\\index.html"),
            Ok(("effects/ripple/index.html".into(), "effects/ripple".into()))
        );
        for bad in [
            "scenes/a.html",
            "effects/a/b.html",
            "effects/a/b/index.html",
            "effects/.x.html",
            "effects/x.html/index.html",
            "effects/.html",
            "effects/../a.html",
            "effects/a./index.html",
            "/effects/a.html",
            "C:/effects/a.html",
        ] {
            assert_eq!(t(bad), Err(()), "{bad}");
        }
    }

    #[test]
    fn a_copy_never_replaces_what_is_there_and_io_errors_are_500() {
        let t =
            std::env::temp_dir().join(format!("ovs-effect-copy-{}", crate::jobs::random_uuid()));
        std::fs::create_dir_all(&t).unwrap();
        let (src, dst) = (t.join("src.html"), t.join("dst.html"));
        std::fs::write(&src, "new").unwrap();
        std::fs::write(&dst, "other").unwrap();
        assert!(copy_into(&src, true, &dst).is_err());
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), "other");
        let names: Vec<_> = std::fs::read_dir(&t)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names.len(), 2, "no temporary file left: {names:?}");
        let e = copy_into(&t.join("none.html"), true, &t.join("x.html")).unwrap_err();
        assert_eq!(e.status.as_u16(), 500);
        let _ = std::fs::remove_dir_all(&t);
    }
}
