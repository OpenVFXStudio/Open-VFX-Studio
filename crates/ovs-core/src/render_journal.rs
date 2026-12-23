//! Renders in progress, kept in `<project>/cache/renders.json` so a render a crash interrupts can be resumed (the
//! renderer skips the chunks it already finished). An entry is written when a render is queued, its progress is kept
//! in 10% steps, and it is removed when the render ends (done, failed or cancelled). Entries whose job is not alive
//! in this core are the interrupted ones.
//!
//! It is also the export queue on disk: entries are in the queue's order ([`order`]), and what closing OVS cuts off
//! or never lets start stays in it ([`closing`]), to be offered when the project opens again.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingRender {
    pub job_id: String,
    pub sequence: String,
    pub preset: String,
    pub out_file: String,
    pub started_at: String,
    pub progress: f64,
    /// Render options, so a resumed render keeps them (absent: the preset's size, standard quality).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// The part of the video it renders (absent: all of it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<crate::service::RenderRange>,
    /// What it is saved as (absent: H.264), and whether its background is transparent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alpha: bool,
    /// Whether its captions are also written as a file beside it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subtitles: bool,
}

pub fn journal_file(project_dir: &Path) -> PathBuf {
    project_dir.join("cache").join("renders.json")
}

/// One lock for every journal: reads and writes stay whole, and a render that ends before its queue-time entry is
/// written is never journaled afterwards.
struct Journal {
    ended: HashSet<String>,
    /// Jobs that were live when OVS closed.
    closing: HashSet<String>,
    /// The project each render of this core is of: another one may be open when it is cancelled or moved.
    dirs: HashMap<String, PathBuf>,
}
fn journal() -> &'static Mutex<Journal> {
    static J: OnceLock<Mutex<Journal>> = OnceLock::new();
    J.get_or_init(|| {
        Mutex::new(Journal {
            ended: HashSet::new(),
            closing: HashSet::new(),
            dirs: HashMap::new(),
        })
    })
}

fn read(project_dir: &Path) -> Vec<PendingRender> {
    std::fs::read(journal_file(project_dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write(project_dir: &Path, list: &[PendingRender]) {
    if let Ok(bytes) = serde_json::to_vec_pretty(list) {
        let _ = ovs_disk::write_whole(&journal_file(project_dir), bytes);
    }
}

/// Every entry. Blocking.
pub fn load(project_dir: &Path) -> Vec<PendingRender> {
    let _g = journal().lock().unwrap_or_else(|e| e.into_inner());
    read(project_dir)
}

/// Adds (or replaces) an entry, unless its render has already ended. Blocking.
pub fn upsert(project_dir: &Path, entry: PendingRender) {
    let mut g = journal().lock().unwrap_or_else(|e| e.into_inner());
    if g.ended.contains(&entry.job_id) {
        return;
    }
    g.dirs
        .insert(entry.job_id.clone(), project_dir.to_path_buf());
    let mut list = read(project_dir);
    list.retain(|e| e.job_id != entry.job_id);
    list.push(entry);
    write(project_dir, &list);
}

/// Updates an entry's progress when it moved by at least 10%. Blocking.
pub fn progress(project_dir: &Path, job_id: &str, frac: f64) {
    let g = journal().lock().unwrap_or_else(|e| e.into_inner());
    if g.ended.contains(job_id) {
        return;
    }
    let mut list = read(project_dir);
    let Some(e) = list.iter_mut().find(|e| e.job_id == job_id) else {
        return;
    };
    let step = (frac * 10.0).floor() / 10.0;
    if step <= e.progress {
        return;
    }
    e.progress = step;
    write(project_dir, &list);
}

/// The render ended (any way): drop its entry for good. Blocking.
pub fn ended(project_dir: &Path, job_id: &str) {
    let mut g = journal().lock().unwrap_or_else(|e| e.into_inner());
    g.ended.insert(job_id.to_string());
    g.dirs.remove(job_id);
    remove_locked(project_dir, job_id);
}

/// The user cancelled a render that was still waiting: its entry goes from its own project. Blocking.
pub fn cancelled(job_id: &str) {
    let mut g = journal().lock().unwrap_or_else(|e| e.into_inner());
    g.ended.insert(job_id.to_string());
    if let Some(dir) = g.dirs.remove(job_id) {
        remove_locked(&dir, job_id);
    }
}

/// OVS is closing: these renders are cancelled by that, not by the user.
pub fn closing(jobs: &[String]) {
    let mut g = journal().lock().unwrap_or_else(|e| e.into_inner());
    g.closing.extend(jobs.iter().cloned());
}

/// The render was cancelled: its entry goes, unless it was OVS closing that did it. Blocking.
pub fn cut_off(project_dir: &Path, job_id: &str) {
    let closing = {
        let g = journal().lock().unwrap_or_else(|e| e.into_inner());
        g.closing.contains(job_id)
    };
    if !closing {
        ended(project_dir, job_id);
    }
}

/// Puts the entries of `ids` in that order, among themselves, in each project they are of. Blocking.
pub fn order(ids: &[String]) {
    let g = journal().lock().unwrap_or_else(|e| e.into_inner());
    let dirs: BTreeSet<&PathBuf> = ids.iter().filter_map(|i| g.dirs.get(i)).collect();
    for dir in dirs {
        order_locked(dir, ids);
    }
}

fn order_locked(project_dir: &Path, ids: &[String]) {
    let mut list = read(project_dir);
    let place = |e: &PendingRender| ids.iter().position(|i| *i == e.job_id);
    let slots: Vec<usize> = (0..list.len())
        .filter(|&k| place(&list[k]).is_some())
        .collect();
    let mut moved: Vec<PendingRender> = slots.iter().map(|&k| list[k].clone()).collect();
    moved.sort_by_key(place);
    for (k, e) in slots.into_iter().zip(moved) {
        list[k] = e;
    }
    write(project_dir, &list);
}

/// Drops an entry (resumed or dismissed). True when there was one. Blocking.
pub fn remove(project_dir: &Path, job_id: &str) -> bool {
    let _g = journal().lock().unwrap_or_else(|e| e.into_inner());
    remove_locked(project_dir, job_id)
}

fn remove_locked(project_dir: &Path, job_id: &str) -> bool {
    let mut list = read(project_dir);
    let before = list.len();
    list.retain(|e| e.job_id != job_id);
    if list.len() == before {
        return false;
    }
    write(project_dir, &list);
    true
}
