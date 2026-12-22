//! Kept effects: an effect page kept for every project, as techniques are kept ([`crate::techniques::store`]):
//! `<home>/effects/<id>/effect.json` (`{id, title, from, keptAt, single}`) and `page/` with its files (a page file is
//! kept as `page/index.html`, a folder effect as the folder's files). No versions or pins: using one copies it into
//! the project ([`super::catalog::use_in`]).
//!
//! Ids are slugs of the title in any script (`네온-글로우`; `-2`, `-3`… when taken). A kept effect is made in `<home>/effects/.partial/<uuid>` and
//! moved into place in one rename; a removal moves the folder out of the list first. Keeps and removals take one lock,
//! so two never pick the same id. A removed id is kept in `<home>/effects/.retired` and never given again. Keeping the
//! same bytes again answers the effect kept already.
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use super::catalog::{Entry, INDEX, copy_into, same_content};
use crate::errors::{ApiError, ApiResult};

const PARTIAL: &str = ".partial";
const RETIRED: &str = ".retired";
const RECORD: &str = "effect.json";
const PAGE: &str = "page";

static LOCK: Mutex<()> = Mutex::new(());

/// A kept effect, as `effect.json` keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    pub id: String,
    /// The page's title when it was kept.
    pub title: String,
    /// The project path it was kept from (`effects/glow.html`, `effects/glow`).
    pub from: String,
    /// When it was kept (ms since the epoch).
    pub kept_at: i64,
    /// A page file (kept as `page/index.html`), not a folder.
    pub single: bool,
}

/// `<home>/effects`.
pub fn kept_dir(home: &Path) -> PathBuf {
    home.join("effects")
}

/// The longest slug, in characters.
const MAX_ID: usize = 48;

/// A kept effect's id from its title: its letters and digits in lower case, in any script (Windows takes them in file
/// names, and the id becomes the project file `effects/<id>.html` a clip names), every other run one `-`; `effect` when
/// nothing is left, `<id>-effect` for a Windows device name.
pub fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in title.to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_end_matches('-').chars().take(MAX_ID).collect();
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        "effect".into()
    } else if ovs_project::schema::is_device_name(&out) {
        format!("{out}-effect")
    } else {
        out
    }
}

/// A kept effect's id this build could have made (a [`slug`], possibly with `-<n>`): ASCII ids kept before Unicode
/// letters were taken are ones too.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().count() <= MAX_ID + 8
        && !id.starts_with('-')
        && !id.ends_with('-')
        && id
            .chars()
            .all(|c| c == '-' || (c.is_alphanumeric() && !c.is_uppercase()))
        && !ovs_project::schema::is_device_name(id)
}

/// The folder of kept effect `id`, when it is a folder (never a link to one).
pub fn folder(home: &Path, id: &str) -> Option<PathBuf> {
    if !valid_id(id) {
        return None;
    }
    let d = kept_dir(home).join(id);
    std::fs::symlink_metadata(&d)
        .is_ok_and(|m| m.is_dir())
        .then_some(d)
}

/// Kept effect `id`: its record, when its id is its folder's and its page is there.
pub fn get(home: &Path, id: &str) -> Option<Kept> {
    let dir = folder(home, id)?;
    let k: Kept = serde_json::from_slice(&std::fs::read(dir.join(RECORD)).ok()?).ok()?;
    let page = dir.join(PAGE).join(INDEX);
    (k.id == id && std::fs::symlink_metadata(&page).is_ok_and(|m| m.file_type().is_file()))
        .then_some(k)
}

/// The kept effect's files as an [`Entry`] named by its id (what `use` copies).
pub fn entry(home: &Path, k: &Kept) -> Option<Entry> {
    let page = folder(home, &k.id)?.join(PAGE);
    Some(Entry {
        abs: if k.single { page.join(INDEX) } else { page },
        single: k.single,
        name: k.id.clone(),
    })
}

/// Every kept effect, by title.
pub fn list(home: &Path) -> Vec<Kept> {
    let mut out: Vec<Kept> = std::fs::read_dir(kept_dir(home))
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
        a.title
            .to_lowercase()
            .cmp(&b.title.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(e.to_string())
}

/// Removes what a keep or removal that did not end left in `.partial`. Under the lock.
fn clear_partial(root: &Path) {
    let p = root.join(PARTIAL);
    for e in std::fs::read_dir(&p).into_iter().flatten().flatten() {
        let x = e.path();
        let _ = if std::fs::symlink_metadata(&x).is_ok_and(|m| m.is_dir()) {
            std::fs::remove_dir_all(&x)
        } else {
            std::fs::remove_file(&x)
        };
    }
    let _ = std::fs::remove_dir(p);
}

/// The ids of removed kept effects (`.retired`, one a line): never given again.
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

/// Keeps effect `src` (its header's `title`; `from` its project path). The same bytes kept already (a file as a
/// file, a folder as a folder) answer that kept effect; else a new one with a free slug of the title.
pub fn keep(home: &Path, src: &Entry, title: &str, from: &str) -> ApiResult<Kept> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = kept_dir(home);
    std::fs::create_dir_all(&root).map_err(internal)?;
    clear_partial(&root);
    if let Some(k) = list(home).into_iter().find(|k| {
        k.single == src.single
            && entry(home, k).is_some_and(|e| same_content(&e.abs, k.single, &src.abs, src.single))
    }) {
        return Ok(k);
    }
    let base = slug(title);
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
        let page = partial.join(PAGE);
        if src.single {
            std::fs::create_dir_all(&page).map_err(internal)?;
            copy_into(&src.abs, true, &page.join(INDEX))?;
        } else {
            copy_into(&src.abs, false, &page)?;
        }
        let k = Kept {
            id: id.clone(),
            title: title.to_string(),
            from: from.to_string(),
            kept_at: crate::jobs::now_ms(),
            single: src.single,
        };
        let json = serde_json::to_vec_pretty(&k).map_err(internal)?;
        ovs_disk::write_whole(&partial.join(RECORD), json).map_err(internal)?;
        ovs_disk::publish(&partial, &root.join(&id)).map_err(internal)?;
        Ok(k)
    })();
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&partial);
    }
    let _ = std::fs::remove_dir(root.join(PARTIAL));
    made
}

/// Removes kept effect `id`: 400 for a bad id, 404 when there is none. Its id is retired first, then its folder
/// leaves the list in one rename and goes.
pub fn remove(home: &Path, id: &str) -> ApiResult<()> {
    if !valid_id(id) {
        return Err(ApiError::invalid(format!(
            "{id:?} is not a kept effect's id"
        )));
    }
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir =
        folder(home, id).ok_or_else(|| ApiError::not_found(format!("no kept effect {id}")))?;
    let root = kept_dir(home);
    retire(&root, id).map_err(internal)?;
    let trash_root = root.join(PARTIAL);
    std::fs::create_dir_all(&trash_root).map_err(internal)?;
    let trash = trash_root.join(format!(".removing-{}", crate::jobs::random_uuid()));
    // Not flushed: it is being removed.
    std::fs::rename(&dir, &trash).map_err(|e| {
        ApiError::new(
            StatusCode::CONFLICT,
            "Busy",
            format!("the kept effect {id} is in use and could not be removed ({e}); try again."),
        )
    })?;
    if let Err(e) = std::fs::remove_dir_all(&trash) {
        eprintln!("warning: the removed kept effect {id} left files in {trash:?}: {e}");
    }
    let _ = std::fs::remove_dir(trash_root);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("Neon Glitch"), "neon-glitch");
        assert_eq!(slug("글리치"), "글리치");
        assert_eq!(slug("네온 글로우!"), "네온-글로우");
        assert_eq!(slug("Ünïcode Glow"), "ünïcode-glow");
        assert_eq!(slug("!!! / ..."), "effect");
        assert_eq!(slug("CON"), "con-effect");
        assert_eq!(slug(&"가".repeat(60)).chars().count(), MAX_ID);
        for id in ["neon-glitch", "effect-2", "글리치", "네온-글로우-3"] {
            assert!(valid_id(id), "{id}");
        }
        for id in [
            "",
            "-a",
            "a-",
            "A",
            "a/b",
            "a.b",
            "..",
            "a b",
            "nul",
            "글리치\\x",
        ] {
            assert!(!valid_id(id), "{id}");
        }
    }
}
