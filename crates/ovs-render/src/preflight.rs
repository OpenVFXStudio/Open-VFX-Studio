//! Checks a sequence before rendering so a broken project fails with a clear list instead of an FFmpeg crash.
//! Port of `packages/render/src/preflight.ts`.
use std::collections::HashSet;
use std::path::Path;

use ovs_project::{Item, State, TrackKind};
use serde::{Deserialize, Serialize};

use crate::compose::resolve::join_path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum PreflightError {
    MissingMedia { assets: Vec<String> },
    EmptyTimeline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code")]
pub enum PreflightWarning {
    Gap { at: i64, frames: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightResult {
    pub errors: Vec<PreflightError>,
    pub warnings: Vec<PreflightWarning>,
}

/// Length in frames of a sequence: the end of its last item on any unmuted track.
pub fn sequence_length(state: &State, sequence_id: &str) -> i64 {
    let mut end = 0;
    if let Some(seq) = state.sequences.get(sequence_id) {
        for t in seq.tracks.iter().filter(|t| !t.muted) {
            for it in &t.items {
                end = end.max(it.end());
            }
        }
    }
    end
}

fn visit(state: &State, id: &str, seen: &mut HashSet<String>, used: &mut HashSet<String>) {
    if !seen.insert(id.to_string()) {
        return;
    }
    let Some(seq) = state.sequences.get(id) else {
        return;
    };
    for t in seq.tracks.iter().filter(|t| !t.muted) {
        for it in &t.items {
            match it {
                Item::Clip(c) => {
                    used.insert(c.asset.clone());
                }
                Item::Sequence(s) => visit(state, &s.sequence, seen, used),
                _ => {}
            }
        }
    }
}

/// `project_dir` resolves relative asset paths (`""`: relative to the process cwd).
pub fn preflight(state: &State, sequence_id: &str, project_dir: &str) -> PreflightResult {
    let mut errors = vec![];
    let mut warnings = vec![];

    let (mut used, mut seen) = (HashSet::new(), HashSet::new());
    visit(state, sequence_id, &mut seen, &mut used);
    let mut ids: Vec<String> = used.into_iter().collect();
    ids.sort();
    let missing: Vec<String> = ids
        .into_iter()
        .filter(|id| match state.project.assets.get(id) {
            Some(a) => !Path::new(&join_path(project_dir, &a.path)).exists(),
            None => true,
        })
        .collect();
    if !missing.is_empty() {
        errors.push(PreflightError::MissingMedia { assets: missing });
    }

    let total = sequence_length(state, sequence_id);
    if total == 0 {
        errors.push(PreflightError::EmptyTimeline);
        return PreflightResult { errors, warnings };
    }

    let mut spans: Vec<(i64, i64)> = vec![];
    if let Some(seq) = state.sequences.get(sequence_id) {
        for t in seq
            .tracks
            .iter()
            .filter(|t| !t.muted && t.kind == TrackKind::Video)
        {
            spans.extend(t.items.iter().map(|it| (it.start(), it.end())));
        }
    }
    spans.sort_by_key(|s| s.0);
    let mut cursor = 0;
    for (s, e) in spans {
        if s > cursor {
            warnings.push(PreflightWarning::Gap {
                at: cursor,
                frames: s - cursor,
            });
        }
        cursor = cursor.max(e);
    }
    if cursor < total {
        warnings.push(PreflightWarning::Gap {
            at: cursor,
            frames: total - cursor,
        });
    }
    PreflightResult { errors, warnings }
}
