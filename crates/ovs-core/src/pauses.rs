//! `GET /api/audio/pauses?sequence=&tracks=a,b&start=&end=&min=`: where nobody speaks for `min` frames or longer, between
//! the frames `start` and `end` (default: the whole sequence). `{tracks, pauses: [[start, end], …], speaks}`, in frames:
//! which tracks were listened to, and whether any word was heard at all. Without `tracks`: every track with sound but
//! those that get quieter for others (music). The measure is ducking's (ovs-render `speech.rs`), with the same room left
//! around the words.
use axum::Json;
use axum::extract::State;
use axum::http::Uri;
use ovs_render::Range;
use ovs_render::speech::{AROUND, BREATH, STEPS, TrackSound, WORD, joined, runs, sound_of};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::routes::Query;
use crate::server::AppState;

/// The steps (from, to) without a word that are at least `min` long, and whether there is a word.
fn quiet(sounds: &[TrackSound], from: i64, to: i64, min: i64) -> (Vec<(i64, i64)>, bool) {
    let on = sounds.iter().flat_map(|s| runs(&s.steps, s.from)).collect();
    let mut out = vec![];
    let (mut at, mut speaks) = (from, false);
    // A click is no word, and a breath inside a sentence no pause.
    for (s, e) in joined(on, BREATH)
        .into_iter()
        .filter(|(s, e)| e - s >= WORD)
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

pub(crate) async fn pauses(State(app): State<AppState>, uri: Uri) -> ApiResult<Json<Value>> {
    let q = Query::of(&uri);
    let (dir, state) = app.svc.require()?;
    let id = q
        .opt_str("sequence")?
        .unwrap_or_else(|| state.project.main_sequence.clone());
    let seq = state
        .sequences
        .get(&id)
        .ok_or_else(|| ApiError::not_found(format!("sequence {id} not found")))?;
    let named = q.opt_str("tracks")?;
    let tracks: Vec<String> = match &named {
        Some(n) => n.split(',').map(str::to_string).collect(),
        None => (seq.tracks.iter())
            .filter(|t| t.duck.is_none())
            .map(|t| t.id.clone())
            .collect(),
    };
    let length = ovs_render::preflight::sequence_length(&state, &id);
    let start = q.int("start", 0, false)?.unwrap_or(0);
    let end = q.int("end", 0, false)?.unwrap_or(length).min(length);
    let min = q.int("min", 1, true)?.unwrap_or(1);
    let fps = state.project.fps;
    let sounds = sound_of(&state, &id, Some(&tracks), Range { start, end }, &dir).await?;
    let step = |f: i64| (f as f64 / fps * STEPS).round() as i64;
    let (found, speaks) = quiet(&sounds, step(start), step(end), step(min).max(1));
    // Whole frames inside the pause (a cut there touches no word), and up to the ends of what was asked for.
    let frame = |s: i64| s as f64 / STEPS * fps;
    let first = |s: i64| (frame(s) - 1e-6).ceil() as i64;
    let last = |s: i64| (frame(s) + 1e-6).floor() as i64;
    let found: Vec<[i64; 2]> = found
        .iter()
        .map(|&(s, e)| {
            [
                if s == step(start) { start } else { first(s) },
                if e == step(end) { end } else { last(e) },
            ]
        })
        .filter(|[s, e]| e > s)
        .collect();
    let heard: Vec<&str> = sounds.iter().map(|s| s.track.as_str()).collect();
    Ok(Json(
        json!({ "tracks": heard, "pauses": found, "speaks": speaks }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovs_render::speech::Step;

    #[test]
    fn a_pause_is_between_words_and_not_in_a_sentence() {
        let word = Step {
            level: 2.0,
            speaks: true,
        };
        let mut steps = vec![Step::default(); 1000];
        // Two words with a breath between them, a click, and a last word.
        for (s, e) in [(100, 150), (170, 220), (400, 405), (800, 900)] {
            steps[s..e].fill(word);
        }
        let one = TrackSound {
            track: "a".into(),
            from: 0,
            steps,
        };
        assert_eq!(
            quiet(std::slice::from_ref(&one), 0, 1000, 70),
            (vec![(0, 95), (225, 795), (905, 1000)], true)
        );
        assert_eq!(quiet(&[one], 0, 1000, 100).0, [(225, 795)]);
        assert_eq!(quiet(&[], 0, 1000, 70), (vec![(0, 1000)], false));
    }
}
