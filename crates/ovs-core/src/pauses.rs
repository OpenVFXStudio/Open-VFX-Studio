//! `GET /api/audio/pauses?sequence=&tracks=a,b&start=&end=&clips=a,b&min=&fillers=1&words=um,uh&language=`: where nobody
//! speaks for `min` frames or longer, between the frames `start` and `end` (default: the whole sequence), or only while
//! these clips play. Answers, in frames: `{tracks, music, speaks, pauses: [{start, end, before?, after?}], unheard,
//! language?, words?, fillers?: [{start, end, text, before?, after?}], sounds?: [{start, end, before?, after?}], noUms?}`
//! (`words`: the ones looked for).
//!
//! `tracks` were listened to. Without any named that is every track with sound but music: one that steps back under others,
//! whose beats are marked, or (`music`) that never falls silent while another speaks. `speaks`: any word was heard at all.
//! The measure is ducking's (ovs-render `speech.rs`), with the same room left around the words; it needs no model.
//!
//! `before` and `after` are what is said there, and `fillers` (when asked for) the ums: both from the words a speech model
//! heard in the files (`models/said.rs`), put where the clips play them. `unheard`: the files nobody has listened to; `noUms`:
//! those a model listened to for the words alone. Models leave ums out: `sounds` are the places where somebody makes a sound
//! and no word stands for it.
use std::path::Path;

use axum::Json;
use axum::extract::State;
use axum::http::Uri;
use ovs_project::cut_range::merge_ranges;
use ovs_project::{Asset, ClipItem, Item, Sequence, State as Project};
use ovs_render::Range;
use ovs_render::cut_edges::listened;
use ovs_render::speech::{
    AROUND, BREATH, STEPS, TrackSound, WORD, joined, never_silent, runs, sound_of,
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::models::captions::Shown;
use crate::models::said::{speaks as may_speak, words_of};
use crate::routes::Query;
use crate::server::AppState;
use crate::settings::load_settings;

/// Quiet beside an um that goes with it; longer is a pause of its own (steps).
const BESIDE: i64 = 30;
/// How far an um's edge as the model heard it may be from the quiet beside it (steps).
const NEAR: i64 = 15;
/// What is said round a place: as many letters on each side (a Chinese one counts twice), and no farther off (seconds).
const LETTERS: usize = 28;
const FAR: f64 = 4.0;

/// Sounds without a word (steps): this much quiet lies between two of them, one is this long at least and at most.
const APART: i64 = 18;
const SOUND: (i64, i64) = (10, 150);
/// How much of the sound a word usually has for each of its letters it needs for certain.
const NEEDS: f64 = 0.4;

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Row {
    start: i64,
    end: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    before: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    after: String,
}

/// The steps (from, to) without a word that are at least `min` long, and whether there is a word.
fn quiet(sounds: &[&TrackSound], from: i64, to: i64, min: i64) -> (Vec<(i64, i64)>, bool) {
    let on = sounds.iter().flat_map(|s| runs(&s.steps, s.from)).collect();
    let mut out = vec![];
    let (mut at, mut speaks) = (from, false);
    // A click is no word, and a breath inside a sentence no pause.
    for (s, e) in joined(on, BREATH)
        .into_iter()
        .filter(|(s, e)| e - s >= WORD && *e > from && *s < to)
    {
        speaks = true;
        if s - AROUND - at >= min {
            out.push((at, s - AROUND));
        }
        at = at.max(e + AROUND);
    }
    if to - at >= min {
        out.push((at, to));
    }
    (out, speaks)
}

/// A word said on the timeline: from when to when, in seconds.
type Said = (f64, f64, String);

/// The words `clip` plays of those said in its file.
fn played(clip: &ClipItem, words: &[Said], fps: f64) -> Vec<Said> {
    let Some(shown) = Shown::of(clip) else {
        return vec![];
    };
    let frame = |s: f64| (s * fps).round() as i64;
    let on = |w: &&Said| shown.shows(frame((w.0 + w.1) / 2.0));
    let put = |(i, w): (usize, &Said)| {
        // What comes before the first word of a clip is another sentence.
        let space = if i == 0 && !w.2.starts_with(' ') {
            " "
        } else {
            ""
        };
        let at = |s: f64| shown.at(frame(s)) as f64 / fps;
        (at(w.0), at(w.1), format!("{space}{}", w.2))
    };
    words.iter().filter(on).enumerate().map(put).collect()
}

/// Whether anybody speaks on the clip's track while it plays.
fn sounds_in(s: &TrackSound, clip: &ClipItem, fps: f64) -> bool {
    let step = |f: i64| ((f as f64 / fps * STEPS) as i64 - s.from).max(0) as usize;
    let (a, b) = (step(clip.start), step(clip.start + clip.len()));
    let part = s.steps.iter().skip(a).take(b - a);
    part.filter(|s| s.speaks).count() as i64 >= WORD
}

/// What is said on each of the tracks listened to, in order, and the files nobody has listened to. Blocking.
fn said_on(
    dir: &Path,
    state: &Project,
    seq: &Sequence,
    sounds: &[&TrackSound],
    within: &[(i64, i64)],
) -> (Vec<Vec<Said>>, Vec<String>, Vec<String>) {
    let fps = state.project.fps;
    let (mut unheard, mut no_ums): (Vec<String>, Vec<String>) = (vec![], vec![]);
    let mut all = vec![];
    for s in sounds {
        let track = seq.tracks.iter().find(|t| t.id == s.track);
        let mut said: Vec<Said> = vec![];
        for i in track.iter().flat_map(|t| &t.items) {
            let Item::Clip(c) = i else { continue };
            let end = c.start + c.len();
            let asked = within.iter().any(|(a, b)| c.start < *b && end > *a);
            let asset: Option<&Asset> = state.project.assets.get(&c.asset);
            let Some(asset) = asset.filter(|a| asked && may_speak(a) && sounds_in(s, c, fps))
            else {
                continue;
            };
            match words_of(dir, asset) {
                Some((w, ums)) => {
                    said.extend(played(c, &w, fps));
                    if !ums && !no_ums.contains(&asset.id) {
                        no_ums.push(asset.id.clone());
                    }
                }
                None if !unheard.contains(&asset.id) => unheard.push(asset.id.clone()),
                None => {}
            }
        }
        said.sort_by(|a, b| a.0.total_cmp(&b.0));
        all.push(said);
    }
    (all, unheard, no_ums)
}

/// The sounds of a track (`talk`: the runs somebody speaks in, steps) that none of its `words` stands for. A word has its
/// sound from its end back, since a model gives it the quiet and the um before it too; once it has enough for its
/// letters, what else sounds in its time is nobody's. Only near words: a door in a scene without any is no um.
fn wordless(talk: &[(i64, i64)], words: &[Said]) -> Vec<(i64, i64)> {
    let runs = joined(talk.to_vec(), APART);
    let shared = |r: &(i64, i64), a: f64, b: f64| (r.1 as f64).min(b) - (r.0 as f64).max(a);
    // Start, end, letters; a number is said in more sounds than it has digits.
    let words: Vec<(f64, f64, f64)> = words
        .iter()
        .map(|w| {
            let n = w.2.chars().filter(|c| c.is_alphabetic()).count();
            let digits = w.2.chars().any(char::is_numeric);
            let n = if digits { f64::INFINITY } else { n as f64 };
            (w.0 * STEPS, w.1 * STEPS, n)
        })
        .filter(|w| w.2 > 0.0)
        .collect();
    let near = |w: &(f64, f64, f64)| {
        let first = runs.partition_point(|r| (r.1 as f64) <= w.0);
        let last = runs.partition_point(|r| (r.0 as f64) < w.1);
        first..last.max(first)
    };
    let sound =
        |w: &(f64, f64, f64)| -> f64 { runs[near(w)].iter().map(|r| shared(r, w.0, w.1)).sum() };
    let mut rates: Vec<f64> = words.iter().map(|w| sound(w) / w.2).collect();
    rates.retain(|r| *r > 0.0);
    rates.sort_by(f64::total_cmp);
    let Some(rate) = rates.get(rates.len() / 2) else {
        return vec![];
    };
    let mut taken = vec![false; runs.len()];
    for w in &words {
        let mut have = 0.0;
        for i in near(w).rev() {
            let (r, on) = (runs[i], shared(&runs[i], w.0, w.1));
            // The edge of a neighbour's sound is not its own.
            if on < (0.3 * (r.1 - r.0) as f64).min(3.0) {
                continue;
            }
            if have >= NEEDS * rate * w.2 {
                break;
            }
            taken[i] = true;
            have += on;
        }
    }
    let far = FAR * STEPS;
    let spoken = |r: &(i64, i64)| words.iter().any(|w| shared(r, w.0 - far, w.1 + far) > 0.0);
    // Several in one place are speech that the model left out, not ums.
    let free: Vec<usize> = (0..runs.len()).filter(|i| !taken[*i]).collect();
    let alone = |i: usize| {
        let side = |j: Option<usize>| j.is_some_and(|j| j < runs.len() && !taken[j]);
        !(side(i.checked_sub(1)) || side(Some(i + 1)))
    };
    free.into_iter()
        .filter(|i| alone(*i))
        .map(|i| runs[i])
        .filter(|r| (SOUND.0..=SOUND.1).contains(&(r.1 - r.0)) && spoken(r))
        .collect()
}

/// All that is said, in order; what two microphones heard, once.
fn together(tracks: &[Vec<Said>]) -> Vec<Said> {
    let mut all: Vec<Said> = tracks.iter().flatten().cloned().collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<Said> = vec![];
    for w in all {
        let twice = |o: &Said| o.1 > w.0 && o.2.trim().eq_ignore_ascii_case(w.2.trim());
        if !out.iter().rev().take(6).any(twice) {
            out.push(w);
        }
    }
    out
}

/// As many of the words as fit beside a place.
fn few<'a>(words: impl Iterator<Item = &'a Said>) -> Vec<&'a str> {
    let mut have = 0;
    let mut out = vec![];
    for w in words {
        if have >= LETTERS {
            break;
        }
        have += (w.2.chars())
            .map(|c| if u32::from(c) > 0x1100 { 2 } else { 1 })
            .sum::<usize>();
        out.push(w.2.as_str());
    }
    out
}

/// What is said before and after `from..to` (seconds).
fn round(said: &[Said], from: f64, to: f64) -> (String, String) {
    let mid = |w: &Said| (w.0 + w.1) / 2.0;
    let first = said.partition_point(|w| mid(w) < from);
    let last = said.partition_point(|w| mid(w) <= to);
    let near = said[..first].iter().rev().take_while(|w| from - w.1 < FAR);
    let mut before = few(near);
    before.reverse();
    let after = few(said[last..].iter().take_while(|w| w.0 - to < FAR));
    (before.concat().trim().into(), after.concat().trim().into())
}

/// An um from `s` to `e` (steps, as the model heard it) with the quiet beside it, as far as that is no pause of its own:
/// from there the room stays that stays around every word. `talk`: the runs somebody speaks in.
fn with_quiet(talk: &[(i64, i64)], (s, e): (i64, i64)) -> (i64, i64) {
    let mid = (s + e) / 2;
    let gaps: Vec<(i64, i64)> = talk.windows(2).map(|w| (w[0].1, w[1].0)).collect();
    let near = |edge: i64, g: &&(i64, i64)| g.0 <= edge + NEAR && g.1 >= edge - NEAR;
    let before = gaps.iter().rev().find(|g| g.1 <= mid && near(s, g));
    let after = gaps.iter().find(|g| g.0 >= mid && near(e, g));
    let from = match before {
        Some(g) if g.1 - g.0 < BESIDE => (g.0 + AROUND).min(g.1),
        Some(g) => g.1 - AROUND,
        None => s,
    };
    let to = match after {
        Some(g) if g.1 - g.0 < BESIDE => (g.1 - AROUND).max(g.0),
        Some(g) => g.0 + AROUND,
        None => e,
    };
    if from < to { (from, to) } else { (s, e) }
}

pub(crate) async fn pauses(State(app): State<AppState>, uri: Uri) -> ApiResult<Json<Value>> {
    let q = Query::of(&uri);
    let (dir, state) = app.svc.require()?;
    let id = q
        .opt_str("sequence")?
        .map_or_else(|| app.svc.open_sequence(), Ok)?;
    let seq = state
        .sequences
        .get(&id)
        .ok_or_else(|| ApiError::not_found(format!("sequence {id} not found")))?;
    let list = |key: &str| -> ApiResult<Option<Vec<String>>> {
        let l = q.opt_str(key)?;
        Ok(l.map(|l| l.split(',').map(str::to_string).collect()))
    };
    let named = list("tracks")?;
    let tracks: Vec<String> = match &named {
        Some(n) => n.clone(),
        None => (seq.tracks.iter())
            .filter(|t| listened(t))
            .map(|t| t.id.clone())
            .collect(),
    };
    let length = ovs_render::preflight::sequence_length(&state, &id);
    let (first_of, last_of) = (q.int("start", 0, false)?, q.int("end", 0, false)?);
    let start = first_of.unwrap_or(0);
    let end = last_of.unwrap_or(length).min(length);
    let min = q.int("min", 1, true)?.unwrap_or(1);
    let clips = list("clips")?;
    let mut within: Vec<(i64, i64)> = match &clips {
        None => vec![],
        Some(clips) => {
            let mut parts = vec![];
            for id in clips {
                let mut items = seq.tracks.iter().flat_map(|t| &t.items);
                let i = items
                    .find(|i| i.id() == id)
                    .ok_or_else(|| ApiError::not_found(format!("clip {id} not found")))?;
                parts.push((i.start().max(start), i.end().min(end)));
            }
            merge_ranges(&parts)
        }
    };
    let fps = state.project.fps;
    // All of it, though only a part was asked for: what never falls silent shows in the whole.
    let whole = Range {
        start: 0,
        end: length,
    };
    let sounds = sound_of(&state, &id, Some(&tracks), whole, &dir).await?;
    let music = match named {
        Some(_) => vec![],
        None => never_silent(&sounds),
    };
    let heard: Vec<TrackSound> = (sounds.into_iter())
        .filter(|s| !music.contains(&s.track))
        .collect();
    let ear: Vec<&TrackSound> = heard.iter().collect();
    if clips.is_none() {
        // Before the first clip that speaks and after the last one is an opening and an end, not a pause; whoever wants
        // them names them.
        let items = || {
            let on = |t: &&ovs_project::Track| heard.iter().any(|s| s.track == t.id);
            seq.tracks.iter().filter(on).flat_map(|t| &t.items)
        };
        let from = items()
            .map(|i| i.start())
            .min()
            .filter(|_| first_of.is_none());
        let to = items().map(|i| i.end()).max().filter(|_| last_of.is_none());
        within = vec![(start.max(from.unwrap_or(start)), end.min(to.unwrap_or(end)))];
    }

    let step = |f: i64| (f as f64 / fps * STEPS).round() as i64;
    // Whole frames inside the pause (a cut there touches no word), and up to the ends of what was asked for.
    let frame = |s: i64| s as f64 / STEPS * fps;
    let first = |s: i64| (frame(s) - 1e-6).ceil() as i64;
    let last = |s: i64| (frame(s) + 1e-6).floor() as i64;
    let mut speaks = false;
    let mut found: Vec<(i64, i64)> = vec![];
    for &(start, end) in &within {
        let (rows, any) = quiet(&ear, step(start), step(end), step(min).max(1));
        speaks |= any;
        found.extend(rows.into_iter().map(|(s, e)| {
            (
                if s == step(start) { start } else { first(s) },
                if e == step(end) { end } else { last(e) },
            )
        }));
    }
    found.retain(|(s, e)| e > s);

    // What is said, from the words kept with the files.
    let (said, unheard, no_ums) = {
        let (dir, state, id) = (dir.clone(), state.clone(), id.clone());
        let (heard, within) = (heard.clone(), within.clone());
        let read = move || {
            let ear: Vec<&TrackSound> = heard.iter().collect();
            said_on(&dir, &state, &state.sequences[&id], &ear, &within)
        };
        tokio::task::spawn_blocking(read)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
    };
    let all = together(&said);
    let row = |(start, end): (i64, i64), text: Option<String>| {
        let (before, after) = round(&all, start as f64 / fps, end as f64 / fps);
        Row {
            start,
            end,
            text,
            before,
            after,
        }
    };
    let pauses: Vec<Row> = found.into_iter().map(|p| row(p, None)).collect();
    let tracks: Vec<&str> = ear.iter().map(|s| s.track.as_str()).collect();
    let mut out = json!({ "tracks": tracks, "music": music, "speaks": speaks, "pauses": pauses, "unheard": unheard });

    let own = list("words")?;
    if own.is_none() && q.opt_str("fillers")?.is_none() {
        return Ok(Json(out));
    }
    let guessed = crate::fillers::language_of(&all);
    let language = q.opt_str("language")?.or(guessed.map(str::to_string));
    let words = match own {
        Some(w) => w,
        None => {
            let home = app.home.clone();
            let s = tokio::task::spawn_blocking(move || load_settings(&home)).await;
            let mut lists = crate::fillers::lists(&s.unwrap_or_default());
            let l = language.clone().unwrap_or_else(|| "en".into());
            lists
                .remove(&l)
                .ok_or_else(|| ApiError::invalid(format!("language: {l} has no list")))?
        }
    };
    let on = ear.iter().flat_map(|s| runs(&s.steps, s.from)).collect();
    let talk: Vec<(i64, i64)> = (joined(on, AROUND + 1).into_iter())
        .filter(|(s, e)| e - s >= AROUND)
        .collect();
    // A sound with the quiet beside it, in frames cut as the pauses' own edges are, so that a pause beside it touches it.
    let place = |steps: (i64, i64)| {
        let (from, to) = with_quiet(&talk, steps);
        let mid = frame((steps.0 + steps.1) / 2) as i64;
        let part = within.iter().find(|(a, b)| (*a..*b).contains(&mid))?;
        let (from, to) = (last(from).max(part.0), first(to).min(part.1));
        (from < to).then_some((from, to))
    };
    let mut fillers: Vec<Row> = vec![];
    for track in &said {
        for f in crate::fillers::find(track, &words) {
            let (s, e) = (track[f.from].0, track[f.to].1);
            let text: String = track[f.from..=f.to].iter().map(|w| w.2.as_str()).collect();
            let steps = ((s * STEPS).round() as i64, (e * STEPS).round() as i64);
            let Some((from, to)) = place(steps) else {
                continue;
            };
            // Two microphones heard the same one.
            if !fillers.iter().any(|r| r.start < to && r.end > from) {
                fillers.push(row((from, to), Some(text.trim().into())));
            }
        }
    }
    fillers.sort_by_key(|r| r.start);
    let mut sounds: Vec<Row> = vec![];
    for (track, s) in said.iter().zip(&ear) {
        for steps in wordless(&runs(&s.steps, s.from), track) {
            // On another microphone it may be a word.
            let (a, b) = (steps.0 as f64 / STEPS, steps.1 as f64 / STEPS);
            let word = |t: &Vec<Said>| t.iter().any(|w| w.0 < b && w.1 > a);
            if said.iter().any(|t| !std::ptr::eq(t, track) && word(t)) {
                continue;
            }
            let Some((from, to)) = place(steps) else {
                continue;
            };
            if !fillers
                .iter()
                .chain(&sounds)
                .any(|r| r.start < to && r.end > from)
            {
                sounds.push(row((from, to), None));
            }
        }
    }
    sounds.sort_by_key(|r| r.start);
    out["sounds"] = json!(sounds);
    out["noUms"] = json!(no_ums);
    out["fillers"] = json!(fillers);
    out["language"] = json!(language);
    out["words"] = json!(words);
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovs_render::speech::Step;

    fn track(on: &[(usize, usize)]) -> TrackSound {
        let word = Step {
            level: 2.0,
            speaks: true,
        };
        let mut steps = vec![Step::default(); 1000];
        for &(s, e) in on {
            steps[s..e].fill(word);
        }
        TrackSound {
            track: "a".into(),
            from: 0,
            steps,
        }
    }

    #[test]
    fn a_pause_is_between_words_and_not_in_a_sentence() {
        // Two words with a breath between them, a click, and a last word.
        let one = track(&[(100, 150), (170, 220), (400, 405), (800, 900)]);
        assert_eq!(
            quiet(&[&one], 0, 1000, 70),
            (vec![(0, 95), (225, 795), (905, 1000)], true)
        );
        assert_eq!(quiet(&[&one], 0, 1000, 100).0, [(225, 795)]);
        // A part of it: only the words in it count.
        assert_eq!(quiet(&[&one], 300, 700, 70), (vec![(300, 700)], false));
        assert_eq!(quiet(&[], 0, 1000, 70), (vec![(0, 1000)], false));
    }

    #[test]
    fn an_um_goes_with_the_quiet_beside_it() {
        // A word, 0.2 s, an um, 0.8 s, a word.
        let talk = [(100, 150), (170, 200), (280, 350)];
        // The model has it a little off.
        assert_eq!(with_quiet(&talk, (165, 208)), (155, 205));
        assert_eq!(with_quiet(&talk, (175, 195)), (155, 205));
        // Said in one breath with the words round it: as the model heard it.
        assert_eq!(with_quiet(&[(100, 350)], (165, 208)), (165, 208));
        assert_eq!(with_quiet(&[], (165, 208)), (165, 208));
    }

    #[test]
    fn a_sound_no_word_stands_for() {
        let w = |s: f64, e: f64, t: &str| (s, e, t.to_string());
        // "so", a sound between, "we go home" whose time begins with a sound of its own and the quiet after it.
        let talk = [(20, 60), (100, 130), (200, 225), (250, 290), (300, 340)];
        let words = [
            w(0.2, 0.6, "so"),
            w(1.9, 2.9, " good"),
            w(3.0, 3.4, " home"),
        ];
        assert_eq!(wordless(&talk, &words), [(100, 130), (200, 225)]);
        // A word that needs all of it, and a number.
        let words = [
            w(0.2, 0.6, "so"),
            w(1.0, 2.9, " understanding"),
            w(3.0, 3.4, " home"),
        ];
        assert_eq!(wordless(&talk, &words), []);
        let words = [w(0.2, 0.6, "so"), w(1.0, 2.9, " 400"), w(3.0, 3.4, " home")];
        assert_eq!(wordless(&talk, &words), []);
        // Speech the model left out, a click, a long noise, and a door where nobody speaks.
        let gap = [(20, 60), (100, 130), (160, 190), (220, 250), (300, 340)];
        let ends = [w(0.2, 0.6, "so"), w(3.0, 3.4, " home")];
        assert_eq!(wordless(&gap, &ends), []);
        assert_eq!(wordless(&[(20, 60), (100, 105), (300, 340)], &ends), []);
        assert_eq!(wordless(&[(20, 60), (100, 270), (300, 340)], &ends), []);
        assert_eq!(wordless(&[(20, 60), (900, 930)], &ends[..1]), []);
        assert_eq!(wordless(&[(900, 930)], &[]), []);
    }

    #[test]
    fn what_is_said_round_a_place() {
        let words = [
            "so",
            " I",
            " went",
            " um",
            " home",
            " and",
            " slept",
            " for a very",
            " long time",
        ];
        let at = |(i, w): (usize, &&str)| (i as f64, i as f64 + 0.5, w.to_string());
        let said: Vec<Said> = words.iter().enumerate().map(at).collect();
        let (before, after) = round(&said, 3.0, 3.5);
        assert_eq!(before, "so I went");
        assert_eq!(after, "home and slept for a very");
        assert_eq!(round(&said, 60.0, 61.0), (String::new(), String::new()));
        // The same words on two tracks are one.
        let later = said.iter().map(|w| (w.0 + 0.1, w.1 + 0.1, w.2.clone()));
        let two = [said.clone(), later.collect()];
        assert_eq!(together(&two), said);
    }
}
