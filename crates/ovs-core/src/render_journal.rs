//! Renders in progress, kept in `<project>/cache/renders.json` so a render a crash interrupts can be resumed (the
//! renderer skips the chunks it already finished). An entry is written when a render is queued, its progress is kept
//! in 10% steps, and it is removed when the render ends (done, failed or cancelled). Entries whose job is not alive
//! in this core are the interrupted ones.
use std::collections::HashSet;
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
}

pub fn journal_file(project_dir: &Path) -> PathBuf {
    project_dir.join("cache").join("renders.json")
}

/// One lock for every journal: reads and writes stay whole, and a render that ends before its queue-time entry is
/// written is never journaled afterwards.
struct Journal {
    ended: HashSet<String>,
}
fn journal() -> &'static Mutex<Journal> {
    static J: OnceLock<Mutex<Journal>> = OnceLock::new();
    J.get_or_init(|| {
        Mutex::new(Journal {
            ended: HashSet::new(),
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
    let file = journal_file(project_dir);
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(list) {
        let tmp = file.with_extension("json.tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &file);
        }
    }
}

/// Every entry. Blocking.
pub fn load(project_dir: &Path) -> Vec<PendingRender> {
    let _g = journal().lock().unwrap_or_else(|e| e.into_inner());
    read(project_dir)
}

/// Adds (or replaces) an entry, unless its render has already ended. Blocking.
pub fn upsert(project_dir: &Path, entry: PendingRender) {
    let g = journal().lock().unwrap_or_else(|e| e.into_inner());
    if g.ended.contains(&entry.job_id) {
        return;
    }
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
    remove_locked(project_dir, job_id);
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
