//! Recent projects, kept in `<OVS home>/recent.json` (newest first, at most [`MAX_RECENT`], one entry per folder).
//! The home screen shows them, each in its shape, so going on with a project is one click. The size and rate are in
//! the list itself, and whether a project is still in its folder is asked of its drive aside ([`Presence`]): a drive
//! that sleeps or is not there never holds the home screen up.
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use ovs_project::Project;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::errors::{ApiError, ApiResult};
use crate::home_pictures::Pictures;

pub const MAX_RECENT: usize = 100;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RecentProject {
    pub dir: String,
    pub name: String,
    pub opened_at: String,
    /// The project's id (absent in lists written before 0.2.0, like the size and rate).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<i64>,
    /// Its pictures for the home screen. Their files go when no entry names them any more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pictures: Option<Pictures>,
}

pub fn recent_file(home: &Path) -> PathBuf {
    home.join("recent.json")
}

/// The list, newest first; empty when the file is missing or unreadable. Blocking.
pub fn load_recent(home: &Path) -> Vec<RecentProject> {
    std::fs::read_to_string(recent_file(home))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Same folder? Windows paths compare without case and with either slash.
pub(crate) fn same_dir(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let s = s.replace('\\', "/");
        let s = s.trim_end_matches('/');
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s.to_string()
        }
    };
    norm(a) == norm(b)
}

/// Changes the list, one change at a time. Failing to write is not an error (the list is a convenience).
fn change<R>(home: &Path, f: impl FnOnce(&mut Vec<RecentProject>) -> R) -> R {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let was = load_recent(home);
    let mut list = was.clone();
    let r = f(&mut list);
    list.truncate(MAX_RECENT);
    if list != was
        && let Ok(text) = serde_json::to_string_pretty(&list)
    {
        // Not written: the file still names the old pictures.
        if ovs_disk::write_whole(&recent_file(home), text).is_ok() {
            let now: HashSet<&str> = keys(&list).collect();
            for gone in keys(&was).filter(|k| !now.contains(k)) {
                crate::home_pictures::forget(home, gone);
            }
        }
    }
    r
}

/// The sets of pictures a list names.
fn keys(list: &[RecentProject]) -> impl Iterator<Item = &str> {
    (list.iter()).filter_map(|p| Some(p.pictures.as_ref()?.key.as_str()))
}

/// Gives the project in `dir` these pictures. The loops of the entries from place `loops` on are given up. Blocking.
pub(crate) fn pictured(home: &Path, dir: &Path, pictures: Pictures, loops: usize) {
    let (dir, key) = (dir.to_string_lossy(), pictures.key.clone());
    let there = change(home, |list| {
        for p in list
            .iter_mut()
            .skip(loops)
            .filter_map(|p| p.pictures.as_mut())
        {
            if p.loop_from.take().is_some() {
                crate::home_pictures::forget_loop(home, &p.key);
            }
        }
        let entry = list.iter_mut().find(|p| same_dir(&p.dir, &dir));
        entry.map(|p| p.pictures = Some(pictures)).is_some()
    });
    if !there {
        // Taken off the list meanwhile.
        crate::home_pictures::forget(home, &key);
    }
}

/// Puts the project in `dir` at the top of the list. Blocking.
pub fn remember(home: &Path, dir: &Path, project: &Project) {
    let dir = dir.to_string_lossy().into_owned();
    change(home, |list| {
        let id = Some(&project.id);
        let pictures = (list.iter_mut())
            .find(|p| same_dir(&p.dir, &dir) && (p.id.is_none() || p.id.as_ref() == id))
            .and_then(|p| p.pictures.take());
        list.retain(|p| !same_dir(&p.dir, &dir));
        list.insert(
            0,
            RecentProject {
                dir,
                name: project.name.clone(),
                opened_at: ovs_project::history::now_iso(),
                id: Some(project.id.clone()),
                fps: Some(project.fps),
                width: Some(project.width),
                height: Some(project.height),
                pictures,
            },
        );
    });
}

/// Takes the project in `dir` off the list; its files stay. Answers whether it was there. Blocking.
pub fn remove(home: &Path, dir: &str) -> bool {
    change(home, |list| {
        let n = list.len();
        list.retain(|p| !same_dir(&p.dir, dir));
        list.len() != n
    })
}

/// The project that was in `dir` is in `to` now: its entry keeps its place in the list. `to` must hold that project
/// (by its id, when the list knows it). Blocking: reads `to`'s project.json.
pub fn find(home: &Path, dir: &str, to: &Path) -> ApiResult<()> {
    let found = std::fs::read(to.join("project.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(|v| v["name"].is_string())
        .ok_or_else(|| ApiError::not_found(format!("No project in {}.", to.display())))?;
    let to = to.to_string_lossy().into_owned();
    change(home, |list| {
        let i = list
            .iter()
            .position(|p| same_dir(&p.dir, dir))
            .ok_or_else(|| ApiError::not_found(format!("{dir} is not in the list.")))?;
        if list[i].id.is_some() && list[i].id.as_deref() != found["id"].as_str() {
            return Err(ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "OtherProject",
                format!(
                    "{to} holds another project ({}), not {}.",
                    found["name"].as_str().unwrap_or_default(),
                    list[i].name
                ),
            ));
        }
        list[i].dir = to.clone();
        let mut n = 0;
        // Once each, should the found folder have been in the list already.
        list.retain(|p| {
            let here = n == i || !same_dir(&p.dir, &to);
            n += 1;
            here
        });
        Ok(())
    })
}

/// What a project's drive said: whether the folder still holds a project, and its size (only asked for entries that
/// do not carry it themselves).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Seen {
    pub exists: bool,
    pub fps: Option<f64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
}

/// Looks at a project's folder. Blocking, for as long as its drive takes.
pub fn look_at(p: &RecentProject) -> Seen {
    let file = Path::new(&p.dir).join("project.json");
    if p.width.is_some() {
        return Seen {
            exists: file.is_file(),
            ..Seen::default()
        };
    }
    let meta: Value = std::fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    Seen {
        exists: !meta.is_null() || file.is_file(),
        fps: meta["fps"].as_f64(),
        width: meta["width"].as_i64(),
        height: meta["height"].as_i64(),
    }
}

type Look = dyn Fn(&RecentProject) -> Seen + Send + Sync;

#[derive(Default)]
struct Known {
    seen: HashMap<String, Seen>,
    /// The drives being looked at now.
    busy: HashSet<String>,
}

/// Whether the recent projects are where the list says: asked of every drive on a thread of its own, so a drive that
/// sleeps, or a share that is not there, keeps nobody waiting.
#[derive(Clone)]
pub struct Presence {
    look: Arc<Look>,
    /// Called when an answer came that nobody waited for any more.
    later: Arc<dyn Fn() + Send + Sync>,
    known: Arc<(Mutex<Known>, Condvar)>,
}

/// The drive (or share) a folder is on.
fn drive(dir: &str) -> String {
    match Path::new(dir).components().next() {
        Some(Component::Prefix(p)) => p.as_os_str().to_string_lossy().to_lowercase(),
        _ => String::new(),
    }
}

impl Presence {
    pub fn new(
        look: impl Fn(&RecentProject) -> Seen + Send + Sync + 'static,
        later: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Presence {
            look: Arc::new(look),
            later: Arc::new(later),
            known: Arc::default(),
        }
    }

    /// What is known of each project of `list`, after looking again for `wait` at most. `None`: its drive has not
    /// answered yet (`later` is called when it does). Blocking for `wait`.
    pub fn look(&self, list: &[RecentProject], wait: Duration) -> Vec<Option<Seen>> {
        let mut drives: HashMap<String, Vec<RecentProject>> = HashMap::new();
        for p in list {
            drives.entry(drive(&p.dir)).or_default().push(p.clone());
        }
        let (lock, ready) = &*self.known;
        let mine: Vec<String> = drives.keys().cloned().collect();
        let mut known = lock.lock().unwrap_or_else(|e| e.into_inner());
        for (d, projects) in drives {
            if !known.busy.insert(d.clone()) {
                continue;
            }
            let me = self.clone();
            let asked = Instant::now();
            let run = move || {
                let seen: Vec<(String, Seen)> = projects
                    .iter()
                    .map(|p| (p.dir.clone(), (me.look)(p)))
                    .collect();
                let (lock, ready) = &*me.known;
                let mut known = lock.lock().unwrap_or_else(|e| e.into_inner());
                known.busy.remove(&d);
                let mut news = false;
                for (dir, s) in seen {
                    news |= known.seen.insert(dir, s.clone()) != Some(s);
                }
                ready.notify_all();
                drop(known);
                if news && asked.elapsed() >= wait {
                    (me.later)();
                }
            };
            if std::thread::Builder::new()
                .name("recent-projects".into())
                .spawn(run)
                .is_err()
            {
                known.busy.clear();
            }
        }
        let until = Instant::now() + wait;
        while mine.iter().any(|d| known.busy.contains(d)) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            known = ready
                .wait_timeout(known, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        list.iter()
            .map(|p| known.seen.get(&p.dir).cloned())
            .collect()
    }
}
