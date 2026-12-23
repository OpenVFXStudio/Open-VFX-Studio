//! Ducking: a track (music) that steps back while other tracks speak (`ovs_project::sound::Duck`). Where they speak is
//! read from the peaks of their files (`speech.rs`), so a line turned down to nothing pushes nothing away. The answer is a
//! line of points per ducked track, worked out here once: the render's mix, the preview's sound and the timeline's drawing
//! all follow it (`duck_db`).
use std::collections::BTreeMap;
use std::path::Path;

use ovs_project::ops::State;
use ovs_project::sound::{Duck, DuckPoints};
use ovs_project::{Item, Sequence, Track, TrackKind};

use crate::compose::resolve::{Layer, LayerKind, LayerSource, Range, resolve_timeline};
use crate::scene::RenderError;
use crate::speech::{AROUND, BREATH, Peaks, STEPS, WORD, heard, joined, peaks_of};

/// The points of every ducked track, by sequence and track.
pub type Ducking = BTreeMap<String, BTreeMap<String, DuckPoints>>;

/// The sequences of `state` that play in `root`, itself first.
fn played<'a>(state: &'a State, root: &str) -> Vec<&'a Sequence> {
    let mut out: Vec<&Sequence> = vec![];
    let mut next = vec![root.to_string()];
    while let Some(id) = next.pop() {
        let Some(seq) = state.sequences.get(&id) else {
            continue;
        };
        if out.iter().any(|s| s.id == id) {
            continue;
        }
        out.push(seq);
        for it in seq.tracks.iter().flat_map(|t| &t.items) {
            if let Item::Sequence(s) = it {
                next.push(s.sequence.clone());
            }
        }
    }
    out
}

/// The tracks `track` steps back for: those it names, or every other one with sound that does not step back itself.
fn speakers<'a>(seq: &'a Sequence, track: &Track, duck: &Duck) -> Vec<&'a str> {
    seq.tracks
        .iter()
        .filter(|t| t.id != track.id && t.kind != TrackKind::Caption)
        .filter(|t| match &duck.under {
            Some(ids) => ids.contains(&t.id),
            None => t.duck.is_none(),
        })
        .map(|t| t.id.as_str())
        .collect()
}

/// What every ducked track that plays in sequence `root` does. Files that are gone say nothing.
pub async fn ducking(state: &State, root: &str, dir: &Path) -> Result<Ducking, RenderError> {
    let mut out = Ducking::new();
    let mut peaks: BTreeMap<String, Peaks> = BTreeMap::new();
    for seq in played(state, root) {
        let end = seq.tracks.iter().flat_map(|t| &t.items).map(Item::end);
        let range = Range {
            start: 0,
            end: end.max().unwrap_or(0),
        };
        for track in seq.tracks.iter().filter(|t| !t.muted && range.end > 0) {
            let Some(duck) = &track.duck else { continue };
            let from = speakers(seq, track, duck);
            // The speech alone, as it is heard: the others are off, so a solo among them still silences it.
            let mut alone = state.clone();
            for t in &mut alone.sequences[&seq.id].tracks {
                t.muted |= !from.contains(&t.id.as_str());
            }
            let layers = resolve_timeline(&alone, &seq.id, range, "")?;
            let mut on = vec![];
            for l in layers.iter().filter(|l| l.kind == LayerKind::Audio) {
                let LayerSource::File { asset_id, .. } = &l.source else {
                    continue;
                };
                let Some(asset) = state.project.assets.get(asset_id) else {
                    continue;
                };
                if !peaks.contains_key(asset_id) {
                    peaks.insert(asset_id.clone(), peaks_of(asset, dir).await?);
                }
                heard(l, &peaks[asset_id], state.project.fps, &mut on);
            }
            let points = points(on, duck, state.project.fps);
            out.entry(seq.id.clone())
                .or_default()
                .insert(track.id.clone(), points);
        }
    }
    Ok(out)
}

/// The points that say what `layers` do in their own frames: what a slice of the mix is made of besides its layers.
pub(crate) fn ducking_in(layers: &[Layer], all: &Ducking) -> Vec<DuckPoints> {
    let mut out = vec![];
    for l in layers {
        for d in &l.ducks {
            let Some(p) = all.get(&d.sequence).and_then(|s| s.get(&d.track)) else {
                continue;
            };
            let (from, to) = ((l.start - d.shift) as f64, (l.end - d.shift) as f64);
            // The points in between and the one on either side.
            let a = p.partition_point(|q| q.0 <= from).saturating_sub(1);
            let b = (p.partition_point(|q| q.0 < to) + 1).min(p.len());
            let shift = d.shift as f64;
            out.push(p[a.min(b)..b].iter().map(|q| (q.0 + shift, q.1)).collect());
        }
    }
    out
}

/// The line of a ducked track: all the way down when a word begins (it knows what comes), and back up after the last one.
/// A pause too short to come back in stays down, so the music does not pump between sentences.
fn points(on: Vec<(i64, i64)>, duck: &Duck, fps: f64) -> DuckPoints {
    let words: Vec<(i64, i64)> = joined(on, BREATH)
        .into_iter()
        .filter(|(s, e)| e - s >= WORD)
        .map(|(s, e)| (s - AROUND, e + AROUND))
        .collect();
    let stay = ((2.0 * duck.fade + 0.5) * STEPS).round() as i64;
    let frame = |sec: f64| (sec * fps * 1000.0).round() / 1000.0;
    joined(words, stay)
        .into_iter()
        .flat_map(|(s, e)| {
            let (s, e) = (s as f64 / STEPS, e as f64 / STEPS);
            [
                (frame(s - duck.fade), 0.0),
                (frame(s), -duck.by),
                (frame(e), -duck.by),
                (frame(e + duck.fade), 0.0),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_back_before_the_words_and_does_not_pump_between_them() {
        let duck = Duck {
            by: 12.0,
            fade: 0.5,
            under: None,
        };
        // Words at 1.0..1.8 and 2.0..3.0 (a breath between), a click at 5.0, a sentence at 4.0 that is too near to come
        // back for, one at 8.0.
        let on = vec![(800, 900), (100, 180), (200, 300), (400, 450), (600, 603)];
        let p = points(on, &duck, 30.0);
        assert_eq!(
            p,
            [
                (13.5, 0.0),
                (28.5, -12.0),
                (136.5, -12.0),
                (151.5, 0.0),
                (223.5, 0.0),
                (238.5, -12.0),
                (271.5, -12.0),
                (286.5, 0.0)
            ]
        );
        assert!(points(vec![], &duck, 30.0).is_empty());
    }
}
