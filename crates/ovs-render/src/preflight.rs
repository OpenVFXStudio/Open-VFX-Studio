//! Checks a sequence before rendering so a broken project fails with a clear list instead of an FFmpeg crash.
//! Port of `packages/render/src/preflight.ts`.
use std::collections::HashSet;
use std::path::Path;

use ovs_project::{AssetKind, ClipEffect, Item, State, TrackKind};
use serde::{Deserialize, Serialize};

use crate::compose::resolve::{Range, join_path};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "code")]
pub enum PreflightError {
    #[error("missing media {}", assets.join(", "))]
    MissingMedia { assets: Vec<String> },
    #[error("EmptyTimeline")]
    EmptyTimeline,
    /// A page effect that is on names a page that is not in the project (stage 3).
    #[error("the effect page {path} is missing")]
    MissingEffect { path: String },
    /// A page effect is on a clip of a sound (effects go on video and image clips).
    #[error("the clip {item} is sound only: effects go on video and image clips")]
    EffectOnSound { item: String },
    /// "Remove noise" is on, and the model has not cleaned all that these clips play.
    #[error("the noise is not removed yet from all of clip {}: do Remove noise again, or turn it off", items.join(", "))]
    NotCleaned { items: Vec<String> },
    /// These clips are smooth, and not all the pictures they show in between are made.
    #[error("the frames in between are not made yet for all of clip {}: switch Smooth on again in the Speed tab, or take it off", items.join(", "))]
    NotSmooth { items: Vec<String> },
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

/// What a sequence uses, nested sequences included: the assets of its clips, and its clips with a page effect that is
/// on (with their track's kind).
#[derive(Default)]
struct Used<'a> {
    seen: HashSet<String>,
    assets: HashSet<String>,
    pages: Vec<(&'a ovs_project::ClipItem, TrackKind)>,
    /// The pages of its transitions that play.
    cuts: Vec<&'a str>,
    /// Its clips that are heard with their noise removed.
    cleaned: Vec<&'a ovs_project::ClipItem>,
    /// Its clips that are seen and smooth.
    smooth: Vec<&'a ovs_project::ClipItem>,
}

impl<'a> Used<'a> {
    fn clip(&mut self, c: &'a ovs_project::ClipItem, kind: TrackKind, heard: bool) {
        self.assets.insert(c.asset.clone());
        if c.smooth.is_some()
            && kind == TrackKind::Video
            && self.smooth.iter().all(|o| o.id != c.id)
        {
            self.smooth.push(c);
        }
        let clean = c.sound.is_some_and(|s| s.tone.clean.is_some());
        if heard && clean && c.audio != Some(false) && self.cleaned.iter().all(|o| o.id != c.id) {
            self.cleaned.push(c);
        }
    }
}

/// Walks sequence `id`: all of it, or only its items that show in `part`.
fn visit<'a>(state: &'a State, id: &str, part: Option<Range>, u: &mut Used<'a>) {
    if !u.seen.insert(id.to_string()) {
        return;
    }
    let Some(seq) = state.sequences.get(id) else {
        return;
    };
    // A sound track that another track's solo silences is not rendered, so what it uses is not needed.
    let used = |t: &&ovs_project::Track| !t.muted && (t.kind != TrackKind::Audio || seq.heard(t));
    let shows = |it: &&Item| part.is_none_or(|p| it.start() < p.end && it.end() > p.start);
    for t in seq.tracks.iter().filter(used) {
        for c in ovs_project::cuts::track_cuts(t) {
            if part.is_some_and(|p| c.start >= p.end || c.end <= p.start) {
                continue;
            }
            // Both its clips show in it, past their own ends too.
            for it in [c.from, c.to] {
                if let Item::Clip(c) = it {
                    u.clip(c, t.kind, seq.heard(t));
                }
            }
            if t.kind == TrackKind::Video && !ovs_project::cuts::is_cut_kind(&c.transition.kind) {
                u.cuts.push(&c.transition.kind);
            }
        }
        for it in t.items.iter().filter(shows) {
            match it {
                Item::Clip(c) => {
                    u.clip(c, t.kind, seq.heard(t));
                    if c.effects
                        .iter()
                        .flatten()
                        .any(|e| e.on() && e.as_page().is_some())
                    {
                        u.pages.push((c, t.kind));
                    }
                }
                Item::Sequence(s) => visit(state, &s.sequence, None, u),
                _ => {}
            }
        }
    }
}

/// The page effects of the clips that have them on: a page that is not in the project, or that is on a sound.
fn effect_errors(
    state: &State,
    pages: &[(&ovs_project::ClipItem, TrackKind)],
    cuts: &[&str],
    project_dir: &str,
) -> Vec<PreflightError> {
    let mut errors = vec![];
    let mut missing: Vec<String> = vec![];
    for (c, kind) in pages {
        let sound = *kind == TrackKind::Audio
            || state
                .project
                .assets
                .get(&c.asset)
                .is_some_and(|a| a.kind == AssetKind::Audio);
        if sound {
            errors.push(PreflightError::EffectOnSound { item: c.id.clone() });
            continue;
        }
        for p in c
            .effects
            .iter()
            .flatten()
            .filter(|e| e.on())
            .filter_map(ClipEffect::as_page)
        {
            if !missing.contains(&p.effect)
                && crate::effects::page_file(Path::new(project_dir), &p.effect).is_none()
            {
                missing.push(p.effect.clone());
            }
        }
    }
    for p in cuts {
        if !missing.iter().any(|m| m == p)
            && crate::effects::page_file(Path::new(project_dir), p).is_none()
        {
            missing.push(p.to_string());
        }
    }
    missing.sort();
    errors.extend(
        missing
            .into_iter()
            .map(|path| PreflightError::MissingEffect { path }),
    );
    errors
}

/// `project_dir` resolves relative asset paths (`""`: relative to the process cwd).
pub fn preflight(state: &State, sequence_id: &str, project_dir: &str) -> PreflightResult {
    let whole = Range {
        start: 0,
        end: sequence_length(state, sequence_id),
    };
    preflight_part(state, sequence_id, project_dir, whole)
}

/// [`preflight`] of a render of `part`: what only the rest of the sequence uses is not needed.
pub fn preflight_part(
    state: &State,
    sequence_id: &str,
    project_dir: &str,
    part: Range,
) -> PreflightResult {
    let mut errors = vec![];
    let mut warnings = vec![];

    let total = sequence_length(state, sequence_id);
    let whole = part.start <= 0 && part.end >= total;
    let mut used = Used::default();
    visit(state, sequence_id, (!whole).then_some(part), &mut used);
    let mut ids: Vec<String> = used.assets.iter().cloned().collect();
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
    errors.extend(effect_errors(state, &used.pages, &used.cuts, project_dir));
    let not_cleaned: Vec<String> = used
        .cleaned
        .iter()
        .filter(|c| {
            let Some(a) = state.project.assets.get(&c.asset).filter(|a| a.has_audio) else {
                return false;
            };
            let src = Path::new(&join_path(project_dir, &a.path)).to_path_buf();
            src.exists()
                && crate::tone::ClipSoundReq::of(state, c, src)
                    .is_some_and(|r| crate::clean::of(&r, Path::new(project_dir)).is_err())
        })
        .map(|c| c.id.clone())
        .collect();
    if !not_cleaned.is_empty() {
        errors.push(PreflightError::NotCleaned { items: not_cleaned });
    }
    let not_smooth: Vec<String> = (used.smooth.iter())
        .filter_map(|c| crate::smooth::SmoothReq::on(state, c, project_dir).map(|r| (c, r)))
        .filter(|(_, r)| r.src.exists() && !matches!(r.find(Path::new(project_dir)), Ok(Some(_))))
        .map(|(c, _)| c.id.clone())
        .collect();
    if !not_smooth.is_empty() {
        errors.push(PreflightError::NotSmooth { items: not_smooth });
    }

    if total == 0 {
        errors.push(PreflightError::EmptyTimeline);
        return PreflightResult { errors, warnings };
    }

    if let Some(seq) = state.sequences.get(sequence_id) {
        let gaps = ovs_project::black_gaps(seq).into_iter();
        warnings.extend(gaps.map(|(at, end)| PreflightWarning::Gap {
            at,
            frames: end - at,
        }));
    }
    PreflightResult { errors, warnings }
}
