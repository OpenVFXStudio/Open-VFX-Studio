//! `ovs models-folder`: what the uninstaller cannot know by itself. Exit code 0: there are models (`--text` names the
//! folders), or with `--delete` everything went; 3: none; 4: they are on a drive that is not there (named); 5: something
//! stayed (named); 1: it failed. With `--made` the same of what an agent made for models, by name.
use std::path::{Path, PathBuf};

use ovs_core::models::folder_remove::{delete_all, delete_made, found, made, out_of_reach, say};
use ovs_core::session::ovs_home;

/// How many names there is room for.
const NAMED: usize = 6;

fn first(mut l: Vec<String>) -> Vec<String> {
    if l.len() > NAMED {
        l.truncate(NAMED);
        l.push("…".into());
    }
    l
}

fn named(paths: &[PathBuf]) -> Vec<String> {
    first(paths.iter().map(|p| p.display().to_string()).collect())
}

/// What stayed, and the code for it.
fn stayed(kept: &[PathBuf]) -> (Vec<String>, i32) {
    (named(kept), if kept.is_empty() { 0 } else { 5 })
}

fn failed(e: &std::io::Error) -> (Vec<String>, i32) {
    (vec![e.to_string()], 1)
}

pub fn run(text: &Path, delete: bool, of_agents: bool) -> i32 {
    let home = ovs_home();
    let (lines, code) = match (of_agents, delete) {
        (false, false) => {
            let one = |(p, b): &(PathBuf, u64)| {
                format!("{} ({:.1} GB)", p.display(), *b as f64 / 1_073_741_824.0)
            };
            let (at, away) = (found(&home), out_of_reach(&home));
            match (at.is_empty(), away.is_empty()) {
                (false, _) => (at.iter().map(one).collect(), 0),
                (true, false) => (named(&away), 4),
                (true, true) => (Vec::new(), 3),
            }
        }
        (false, true) => match delete_all(&home) {
            Ok(Some(d)) => stayed(&d.kept),
            // In use by an OVS that still runs.
            Ok(None) => (
                found(&home)
                    .iter()
                    .map(|(p, _)| p.display().to_string())
                    .collect(),
                5,
            ),
            Err(e) => failed(&e),
        },
        (true, false) => {
            let l = made(&home);
            let code = if l.is_empty() { 3 } else { 0 };
            (first(l), code)
        }
        (true, true) => match delete_made(&home) {
            Ok(Some(kept)) => stayed(&kept),
            Ok(None) => (vec![home.join("models").display().to_string()], 5),
            Err(e) => failed(&e),
        },
    };
    match say(text, &lines) {
        Ok(()) => code,
        Err(_) => 1,
    }
}
