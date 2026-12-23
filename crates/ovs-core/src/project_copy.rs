//! File > Save a copy: a project's folder made anew as a project of its own (spec Open-VFX-Studio-dev
//! specs/2026-12-23-timelines.md, part 2).
//!
//! The copy is made of the open project as it is in memory at one moment, or of another one as it is on disk, so a save
//! that is being written never lands in it by half. What a person writes (scenes, effects, LUTs, looks) is copied. The
//! media are not doubled: files elsewhere stay links to where they are, and those in the project's folder are the same
//! files under a second name (hard links), so either project can be deleted without the other losing any. The history,
//! the conversations and jobs under way stay with the original.
use std::collections::BTreeSet;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::extract::State as AxState;
use axum::routing::post;
use axum::{Json, Router};
use ovs_project::{State, Store, new_id};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::import::{is_inside_rel, relative, resolve};
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::service::{default_actor, read_project_file};

pub fn router() -> Router<AppState> {
    Router::new().route("/api/project/copy", post(copy))
}

/// What a person or an agent writes: each project's own.
const WRITTEN: [&str; 4] = ["scenes", "effects", "luts", "looks"];
const PACKAGES: [&str; 3] = ["package.json", "package-lock.json", "pnpm-lock.yaml"];
/// What models made and the project does not name: a clip's sound and pictures, found by the content of its file, without
/// which a cleaned or smooth clip of the copy could not be exported, and the words heard in a file, found by its asset.
const MADE: [&str; 3] = [
    "media/clean",
    "media/smooth",
    crate::models::said::WORDS_DIR,
];
/// Everything a copy is made of besides its project file.
const FOLDERS: [&str; 10] = [
    "sequences",
    "assets",
    "scenes",
    "history",
    "cache",
    "effects",
    "luts",
    "looks",
    "generated",
    "media",
];

struct Copy {
    from: PathBuf,
    to: PathBuf,
    state: State,
    /// Its open timeline.
    open: String,
    /// Copies the media too, those from elsewhere into `assets/`.
    media: bool,
}

/// `{dir?, to, name?, media?, actor?}`: `dir` any project's folder (default: the open one), `to` a new or empty folder,
/// `name` its own (default: the folder's). Answers `{dir, name}`; the copy is in the recent projects and not opened.
async fn copy(AxState(app): AxState<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let to = PathBuf::from(f.str("to")?);
    if !to.is_absolute() {
        return Err(ApiError::invalid("to: the whole path of a folder"));
    }
    let to = resolve(Path::new("."), to);
    let name = f.opt_str("name")?.map(|n| n.trim().to_string());
    let media = f.opt_bool("media")?.unwrap_or(false);
    app.svc
        .check_stopped(&f.opt_actor("actor")?.unwrap_or_else(default_actor))?;
    let asked = f.opt_str("dir")?.map(|d| resolve(Path::new("."), d));
    let open = match &asked {
        Some(d) => app.svc.require_in(d).ok(),
        None => Some(app.svc.require()?),
    };
    let (from, state, shown) = match (open, asked) {
        (Some((dir, state)), _) => (dir, state, Some(app.svc.open_sequence()?)),
        (None, Some(dir)) => {
            let d = dir.clone();
            let (state, shown) =
                blocking(move || Ok((read_project_file(&d)?, crate::timelines::remembered(&d))))
                    .await?;
            (dir, Arc::new(state), shown)
        }
        (None, None) => return Err(ApiError::no_project()),
    };
    if is_inside_rel(&relative(&from, &to)) {
        return Err(ApiError::invalid(
            "to: a folder outside the project's own folder",
        ));
    }
    let mut state = State::clone(&state);
    let folder = to.file_name().map(|n| n.to_string_lossy().into_owned());
    let name = name
        .filter(|n| !n.is_empty())
        .or(folder)
        .unwrap_or_else(|| state.project.name.clone());
    state.project.id = new_id("p");
    state.project.name.clone_from(&name);
    let open = shown.unwrap_or_else(|| state.project.main_sequence.clone());
    let home = app.home.clone();
    blocking(move || {
        let made = Copy {
            from,
            to,
            state,
            open,
            media,
        };
        made.make()?;
        crate::recent::remember(&home, &made.to, &made.state.project.name);
        Ok(Json(
            json!({ "dir": made.to.to_string_lossy(), "name": made.state.project.name }),
        ))
    })
    .await
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
}

impl Copy {
    fn make(&self) -> ApiResult<()> {
        let there = match std::fs::read_dir(&self.to) {
            Ok(mut all) => {
                if all.next().is_some() {
                    return Err(ApiError::new(
                        axum::http::StatusCode::CONFLICT,
                        "NotEmpty",
                        format!("{} is not empty: choose a new folder", self.to.display()),
                    ));
                }
                true
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(refused(&self.to, &e)),
        };
        std::fs::create_dir_all(&self.to).map_err(|e| refused(&self.to, &e))?;
        self.fill().inspect_err(|_| {
            // It was empty: all that is in these is what was made just now.
            for d in FOLDERS.iter().chain(&["node_modules"]) {
                let _ = std::fs::remove_dir_all(self.to.join(d));
            }
            for f in PACKAGES.iter().chain(&["project.json"]) {
                let _ = std::fs::remove_file(self.to.join(f));
            }
            if !there {
                let _ = std::fs::remove_dir(&self.to);
            }
        })
    }

    /// The project file comes last: until then the folder is no project.
    fn fill(&self) -> ApiResult<()> {
        for d in &FOLDERS[..5] {
            let d = self.to.join(d);
            std::fs::create_dir_all(&d).map_err(|e| refused(&d, &e))?;
        }
        for d in WRITTEN {
            tree(&self.from.join(d), &self.to.join(d), &copy_file)?;
        }
        for d in MADE {
            tree(&self.from.join(d), &self.to.join(d), &|a, b| {
                match same_file(a, b).or_else(|_| copy_file(a, b)) {
                    // Tidied away meanwhile.
                    Err(_) if !a.exists() => Ok(()),
                    r => r,
                }
            })?;
        }
        for f in PACKAGES {
            let from = self.from.join(f);
            if from.is_file() {
                copy_file(&from, &self.to.join(f))?;
            }
        }
        // Thousands of files nobody edits.
        tree(
            &self.from.join("node_modules"),
            &self.to.join("node_modules"),
            &|a, b| same_file(a, b).or_else(|_| copy_file(a, b)),
        )?;

        let mut state = self.state.clone();
        let mut taken = BTreeSet::new();
        for a in state.project.assets.values_mut() {
            let file = resolve(&self.from, &a.path);
            let inside = is_inside_rel(&relative(&self.from, &file));
            if inside {
                let to = self.to.join(relative(&self.from, &file));
                if !file.is_file() || to.exists() {
                    continue;
                }
                if self.media {
                    copy_file(&file, &to)?;
                } else if same_file(&file, &to).is_err() {
                    // Another drive, or one without second names: a link to where it is.
                    a.path = file.to_string_lossy().into_owned();
                }
            } else if self.media && file.is_file() {
                let to = free(&self.to.join("assets"), &file, &mut taken);
                copy_file(&file, &to)?;
                a.path = relative(&self.to, &to).replace('\\', "/");
            } else {
                // One written from the project's folder (../footage/a.mp4) is not at the same place from here.
                a.path = file.to_string_lossy().into_owned();
            }
        }
        // What else the project names in its folder: previews, masks, pictures of comments.
        let mut named = BTreeSet::new();
        let all = json!({ "project": state.project, "sequences": state.sequences });
        strings(&all, &mut named);
        for n in named {
            let n = Path::new(n);
            let made = n.starts_with("cache").then(|| beside(&self.from.join(n)));
            for from in made.unwrap_or_else(|| vec![self.from.join(n)]) {
                let to = self.to.join(relative(&self.from, &from));
                if !to.exists() && from.is_file() {
                    same_file(&from, &to).or_else(|_| copy_file(&from, &to))?;
                }
            }
        }
        crate::timelines::remember(&self.to, &self.open);
        let ids: Vec<String> = state.sequences.keys().cloned().collect();
        Store::new(&self.to)
            .save(&state, &ids)
            .map_err(|e| ApiError::internal(e.to_string()))
    }
}

fn refused(at: &Path, e: &io::Error) -> ApiError {
    let said = format!("{}: {e}", at.display());
    match e.kind() {
        io::ErrorKind::NotFound => ApiError::not_found(said),
        _ => ApiError::invalid(said),
    }
}

/// A file OVS made and those that belong to it, which the project does not name: of the strips of small pictures
/// (`<id>.jpg`) also `<id>-1.jpg` and on, and `<id>.json`, which says what is on them.
fn beside(file: &Path) -> Vec<PathBuf> {
    let (Some(folder), Some(stem)) = (file.parent(), file.file_stem()) else {
        return vec![];
    };
    let stem = stem.to_string_lossy();
    let own = |f: &PathBuf| {
        let name = f.file_name().unwrap_or_default().to_string_lossy();
        let rest = name.strip_prefix(&*stem);
        rest.is_some_and(|r| r.starts_with(['.', '-']))
    };
    let all = std::fs::read_dir(folder).into_iter().flatten().flatten();
    all.map(|e| e.path()).filter(own).collect()
}

fn folder_of(file: &Path) -> ApiResult<()> {
    let Some(d) = file.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(d).map_err(|e| refused(d, &e))
}

fn copy_file(from: &Path, to: &Path) -> ApiResult<()> {
    folder_of(to)?;
    std::fs::copy(from, to).map_err(|e| refused(from, &e))?;
    Ok(())
}

/// `to` is the file `from` under a second name; its content stays while either is there.
fn same_file(from: &Path, to: &Path) -> ApiResult<()> {
    folder_of(to)?;
    std::fs::hard_link(from, to).map_err(|e| refused(from, &e))
}

/// Every file under `from`, with `each`. What is a link to somewhere else is left out.
fn tree(from: &Path, to: &Path, each: &dyn Fn(&Path, &Path) -> ApiResult<()>) -> ApiResult<()> {
    let all = match std::fs::read_dir(from) {
        Ok(all) => all,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(refused(from, &e)),
    };
    for entry in all {
        let entry = entry.map_err(|e| refused(from, &e))?;
        let kind = entry.file_type().map_err(|e| refused(from, &e))?;
        let to = to.join(entry.file_name());
        if kind.is_dir() {
            tree(&entry.path(), &to, each)?;
        } else if kind.is_file() {
            each(&entry.path(), &to)?;
        }
    }
    Ok(())
}

/// `<folder>/<the file's name>`, with a number when another one here has it.
fn free(folder: &Path, file: &Path, taken: &mut BTreeSet<String>) -> PathBuf {
    let part = |p: Option<&std::ffi::OsStr>| p.map(|s| s.to_string_lossy().into_owned());
    let stem = part(file.file_stem()).unwrap_or_else(|| "file".into());
    let ext = part(file.extension()).map_or(String::new(), |e| format!(".{e}"));
    let mut name = format!("{stem}{ext}");
    let mut n = 2;
    while !taken.insert(name.to_lowercase()) || folder.join(&name).exists() {
        name = format!("{stem}-{n}{ext}");
        n += 1;
    }
    folder.join(name)
}

/// Every text in `v` that may be the path of a file in the project's folder.
fn strings<'a>(v: &'a Value, out: &mut BTreeSet<&'a str>) {
    match v {
        Value::String(s) => {
            let path = Path::new(s);
            if s.len() < 1024
                && s.contains('/')
                && path.components().all(|c| matches!(c, Component::Normal(_)))
            {
                out.insert(s);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| strings(x, out)),
        _ => {}
    }
}
