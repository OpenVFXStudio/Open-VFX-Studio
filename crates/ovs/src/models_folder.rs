//! `ovs models-folder`: what the uninstaller cannot know by itself. Exit code 0: there are models (`--text` names the
//! folders), or with `--delete` everything went; 3: none; 5: something stayed (`--text` names it); 1: it failed.
use std::path::Path;

use ovs_core::models::folder_remove::{delete_all, found, say};
use ovs_core::session::ovs_home;

/// How many files that stayed are named.
const NAMED: usize = 6;

pub fn run(text: &Path, delete: bool) -> i32 {
    let home = ovs_home();
    let (lines, code): (Vec<String>, i32) = if delete {
        match delete_all(&home) {
            Ok(Some(d)) if d.kept.is_empty() => (Vec::new(), 0),
            Ok(Some(d)) => {
                let mut l: Vec<String> = d
                    .kept
                    .iter()
                    .take(NAMED)
                    .map(|p| p.display().to_string())
                    .collect();
                if d.kept.len() > NAMED {
                    l.push("…".into());
                }
                (l, 5)
            }
            // In use by an OVS that still runs.
            Ok(None) => {
                let at = found(&home);
                (at.iter().map(|(p, _)| p.display().to_string()).collect(), 5)
            }
            Err(e) => (vec![e.to_string()], 1),
        }
    } else {
        let at = found(&home);
        let one = |(p, b): &(std::path::PathBuf, u64)| {
            format!("{} ({:.1} GB)", p.display(), *b as f64 / 1_073_741_824.0)
        };
        let code = if at.is_empty() { 3 } else { 0 };
        (at.iter().map(one).collect(), code)
    };
    match say(text, &lines) {
        Ok(()) => code,
        Err(_) => 1,
    }
}
