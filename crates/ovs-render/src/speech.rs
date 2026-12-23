//! Where a track speaks and how loud it is there: read from the peaks of its files (the ones the timeline draws), through
//! each clip's place, speed, volume and faders. One measure for all who ask: ducking (`duck.rs`), and where a cut by the
//! words may go.
use std::collections::BTreeMap;
use std::path::Path;

use ovs_project::cuts::ramp_gain;
use ovs_project::ops::State;
use ovs_project::sound::mix_matrix;
use ovs_project::{Asset, TrackKind};

use crate::compose::resolve::{Layer, LayerKind, LayerSource, Range, resolve_timeline};
use crate::compose::values::values_at;
use crate::scene::{RenderError, sha};
use crate::speed_media::{bad, stamp};

/// The timeline is looked at in steps of 10 ms, as the peaks are.
pub const STEPS: f64 = 100.0;
/// Under this (-50 dBFS) nobody hears a word.
const SILENT: f64 = 0.0032;
/// A file speaks where it is within this of its own loud words (-24 dB); what is under it is room and breath.
const UNDER_WORDS: f64 = 0.063;
/// Steps: a pause inside a sentence, the shortest thing that counts as a word, and the room left around words.
pub const BREATH: i64 = 25;
pub const WORD: i64 = 12;
pub const AROUND: i64 = 5;

/// A file's loudest sample in each 10 ms, and from what level on it speaks.
#[derive(Default)]
pub struct Peaks {
    peaks: Vec<f32>,
    words: f64,
}

impl Peaks {
    fn new(peaks: Vec<f32>) -> Peaks {
        let mut loud: Vec<f32> = peaks.iter().copied().filter(|p| *p > 0.0).collect();
        loud.sort_by(f32::total_cmp);
        // The loudest second, or the loudest hundredth of a short file: one knock does not count, and few words in a long
        // recording do.
        let over = (loud.len() / 100).min(100);
        let top = loud.len().checked_sub(1 + over).map_or(0.0, |i| loud[i]);
        Peaks {
            peaks,
            words: (f64::from(top) * UNDER_WORDS).max(SILENT),
        }
    }
}

/// The peaks the import made for the timeline, else made now (`cache/sound/`).
pub async fn peaks_of(asset: &Asset, dir: &Path) -> Result<Peaks, RenderError> {
    #[derive(serde::Deserialize)]
    struct File {
        peaks: Vec<f32>,
    }
    let read = async |p: &Path| -> Option<Vec<f32>> {
        let b = tokio::fs::read(p).await.ok()?;
        Some(serde_json::from_slice::<File>(&b).ok()?.peaks)
    };
    if let Some(w) = asset.meta.get("waveform").and_then(|w| w.as_str())
        && let Some(p) = read(&dir.join(w)).await
    {
        return Ok(Peaks::new(p));
    }
    let src = dir.join(&asset.path);
    if !asset.has_audio || !tokio::fs::try_exists(&src).await? {
        return Ok(Peaks::default());
    }
    let file = dir.join("cache").join("sound").join(format!(
        "{}.json",
        sha(&[b"peaks-2", stamp(&src)?.as_bytes()])
    ));
    if let Some(p) = read(&file).await {
        return Ok(Peaks::new(p));
    }
    ovs_media::make_waveform(&src, &file).await?;
    let p = read(&file).await;
    Ok(Peaks::new(p.ok_or_else(|| {
        bad(format!("the peaks of {} cannot be read", asset.path))
    })?))
}

/// What is heard in one step of 10 ms.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Step {
    /// Its loudest sample against the level from which its file speaks (1); 0 where nobody would hear it.
    pub level: f64,
    pub speaks: bool,
}

/// `l` in each step it plays in, from the first (counted from the timeline's start) on.
pub fn steps_of(l: &Layer, p: &Peaks, fps: f64) -> (i64, Vec<Step>) {
    let from = (l.start as f64 / fps * STEPS).round() as i64;
    let to = (l.end as f64 / fps * STEPS).round() as i64;
    let LayerSource::File { in_sec, .. } = l.source else {
        return (from, vec![]);
    };
    if p.peaks.is_empty() {
        return (from, vec![]);
    }
    let [a, b, c, d] = mix_matrix(&l.mix);
    let strips = ((a * a + b * b + c * c + d * d) / 2.0).sqrt();
    // The second of the file played at a timeline frame.
    let map = l.time_map();
    let at = |frame: f64| match map {
        Some(m) => m.key_time(frame - l.start as f64) / fps,
        None => in_sec + (frame - l.start as f64) / fps,
    };
    let step = |k: i64| {
        let frame = |k: i64| (k as f64 / STEPS * fps).clamp(l.start as f64, l.end as f64);
        let (s, e) = (at(frame(k)) * STEPS, at(frame(k + 1)) * STEPS);
        let i = (s.min(e) + 0.01).floor().max(0.0) as usize;
        let j = ((s.max(e) - 0.01).ceil().max(0.0) as usize).max(i + 1);
        let loud = (i..j.min(p.peaks.len()))
            .map(|i| p.peaks[i])
            .fold(0.0f32, f32::max);
        let level = f64::from(loud);
        let gain =
            10f64.powf(values_at(l, frame(k)).volume_db / 20.0) * ramp_gain(&l.ramps, frame(k));
        if level * gain * strips <= SILENT {
            return Step::default();
        }
        Step {
            level: level / p.words,
            speaks: level > p.words,
        }
    };
    (from, (from..to).map(step).collect())
}

/// Adds the runs of steps (from, to) in which `l` speaks.
pub fn heard(l: &Layer, p: &Peaks, fps: f64, on: &mut Vec<(i64, i64)>) {
    let (from, steps) = steps_of(l, p, fps);
    on.extend(runs(&steps, from));
}

/// The runs of steps (from, to) that speak, the first step being number `from`.
pub fn runs(steps: &[Step], from: i64) -> Vec<(i64, i64)> {
    let mut on = vec![];
    let mut run: Option<i64> = None;
    for (k, s) in (from..).zip(steps) {
        match (s.speaks, run) {
            (true, None) => run = Some(k),
            (false, Some(s)) => {
                on.push((s, k));
                run = None;
            }
            _ => {}
        }
    }
    if let Some(s) = run {
        on.push((s, from + steps.len() as i64));
    }
    on
}

/// Runs closer than `gap` become one.
pub fn joined(mut on: Vec<(i64, i64)>, gap: i64) -> Vec<(i64, i64)> {
    on.sort_unstable();
    let mut out: Vec<(i64, i64)> = vec![];
    for (s, e) in on {
        match out.last_mut() {
            Some(last) if s - last.1 < gap => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

/// A track that goes on this long without a breath is music (or a noise), when somebody speaks on another meanwhile.
const UNBROKEN: i64 = 2000;
/// In a short video so is one that goes on for four fifths of it, and for this long.
const UNBROKEN_SHORT: i64 = 600;

/// The tracks that never fall silent while another one speaks: waiting for quiet there finds no pause anywhere.
pub fn never_silent(sounds: &[TrackSound]) -> Vec<String> {
    let runs_of = |s: &TrackSound| joined(runs(&s.steps, s.from), BREATH);
    let all: Vec<Vec<(i64, i64)>> = sounds.iter().map(runs_of).collect();
    let length = sounds.iter().map(|s| s.steps.len() as i64).max();
    let enough = (length.unwrap_or(0) * 4 / 5).clamp(UNBROKEN_SHORT, UNBROKEN);
    let long = |r: &Vec<(i64, i64)>| r.iter().copied().find(|(s, e)| e - s >= enough);
    let mut out = vec![];
    for (i, own) in all.iter().enumerate() {
        let Some((s, e)) = long(own) else { continue };
        let mut others = (0..)
            .zip(&all)
            .filter(|(k, r)| *k != i && long(r).is_none());
        let words = |r: &Vec<(i64, i64)>| r.iter().any(|(a, b)| b - a >= WORD && *a < e && *b > s);
        if others.any(|(_, r)| words(r)) {
            out.push(sounds[i].track.clone());
        }
    }
    out
}

/// A track's sound over a stretch of a sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackSound {
    pub track: String,
    /// The number of the first step, counted from the sequence's start (`STEPS` a second).
    pub from: i64,
    pub steps: Vec<Step>,
}

/// What each of `tracks` (none named: every one that is not muted) sounds like in `range` (frames) of a sequence, each by
/// itself: a solo, or music over it, changes nothing. Tracks without sound there are left out; files that are gone are
/// silent.
pub async fn sound_of(
    state: &State,
    sequence: &str,
    tracks: Option<&[String]>,
    range: Range,
    dir: &Path,
) -> Result<Vec<TrackSound>, RenderError> {
    let fps = state.project.fps;
    let Some(seq) = state.sequences.get(sequence) else {
        return Ok(vec![]);
    };
    let from = (range.start as f64 / fps * STEPS).round() as i64;
    let to = (range.end as f64 / fps * STEPS).round() as i64;
    let mut peaks: BTreeMap<String, Peaks> = BTreeMap::new();
    let mut out = vec![];
    let asked = |id: &String| tracks.is_none_or(|t| t.contains(id));
    let mut alone = state.clone();
    for track in &seq.tracks {
        if track.muted || track.kind == TrackKind::Caption || !asked(&track.id) || to <= from {
            continue;
        }
        for t in &mut alone.sequences[&seq.id].tracks {
            t.muted = t.id != track.id;
            t.solo = false;
        }
        let mut steps = vec![Step::default(); (to - from) as usize];
        let mut sounds = false;
        let layers = resolve_timeline(&alone, &seq.id, range, "")?;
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
            let (first, own) = steps_of(l, &peaks[asset_id], fps);
            sounds |= !own.is_empty();
            for (k, s) in (first - from..).zip(own) {
                // Two sounds at once (a crossfade, a nested sequence): the louder one.
                if let Some(at) = usize::try_from(k).ok().and_then(|k| steps.get_mut(k)) {
                    at.level = at.level.max(s.level);
                    at.speaks |= s.speaks;
                }
            }
        }
        if sounds {
            out.push(TrackSound {
                track: track.id.clone(),
                from,
                steps,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_speaks_near_its_own_loud_words() {
        let mut v = vec![0.01f32; 9000];
        v.extend(vec![0.5f32; 150]);
        v.push(1.0);
        let p = Peaks::new(v);
        assert!((p.words - 0.5 * UNDER_WORDS).abs() < 1e-6);
        assert_eq!(Peaks::new(vec![0.0; 10]).words, SILENT);
    }

    #[test]
    fn music_never_falls_silent() {
        let on = Step {
            level: 2.0,
            speaks: true,
        };
        let track = |id: &str, parts: &[(usize, usize)]| {
            let mut steps = vec![Step::default(); 3000];
            for &(s, e) in parts {
                steps[s..e].fill(on);
            }
            TrackSound {
                track: id.into(),
                from: 0,
                steps,
            }
        };
        let words = track("voice", &[(100, 180), (300, 360)]);
        let bed = track("bed", &[(0, 1500), (1510, 3000)]);
        assert_eq!(never_silent(&[words.clone(), bed.clone()]), ["bed"]);
        // Nobody speaks over it: it may be the talk itself.
        assert_eq!(never_silent(std::slice::from_ref(&bed)), [""; 0]);
        assert_eq!(never_silent(&[bed.clone(), track("b", &[])]), [""; 0]);
        // It ends before anybody speaks.
        let late = track("late", &[(2800, 2900)]);
        let first = track("first", &[(0, 2100)]);
        assert_eq!(never_silent(&[late, first]), [""; 0]);
        // Under a short video it never gets as far as 20 s.
        let short = |mut t: TrackSound, len: usize| {
            t.steps.truncate(len);
            t
        };
        let part = [short(words, 1500), short(bed, 1500)];
        assert_eq!(never_silent(&part), ["bed"]);
        let talk = track("talk", &[(700, 1400)]);
        let words = track("voice", &[(100, 180), (900, 960)]);
        assert_eq!(
            never_silent(&[short(words, 1500), short(talk, 1500)]),
            [""; 0]
        );
    }

    #[test]
    fn runs_of_what_speaks() {
        let on = Step {
            level: 2.0,
            speaks: true,
        };
        let off = Step::default();
        assert_eq!(runs(&[off, on, on, off, on], 10), [(11, 13), (14, 15)]);
        assert_eq!(joined(vec![(14, 15), (11, 13)], 2), [(11, 15)]);
    }
}
