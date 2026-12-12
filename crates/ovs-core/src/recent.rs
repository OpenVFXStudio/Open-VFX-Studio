//! Recent projects, kept in `<OVS home>/recent.json` (newest first, at most [`MAX_RECENT`], one entry per folder).
//! The studio's welcome screen lists them so reopening a project is one click.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const MAX_RECENT: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentProject {
    pub dir: String,
    pub name: String,
    pub opened_at: String,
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
fn same_dir(a: &str, b: &str) -> bool {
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

/// Puts `dir` at the top of the list. Failing to write is not an error for the caller (the list is a convenience).
/// Blocking.
pub fn remember(home: &Path, dir: &Path, name: &str) {
    let dir = dir.to_string_lossy().into_owned();
    let mut list = load_recent(home);
    list.retain(|p| !same_dir(&p.dir, &dir));
    list.insert(
        0,
        RecentProject {
            dir,
            name: name.to_string(),
            opened_at: ovs_project::history::now_iso(),
        },
    );
    list.truncate(MAX_RECENT);
    if let Ok(text) = serde_json::to_string_pretty(&list) {
        let _ = std::fs::create_dir_all(home);
        let _ = std::fs::write(recent_file(home), text);
    }
}
