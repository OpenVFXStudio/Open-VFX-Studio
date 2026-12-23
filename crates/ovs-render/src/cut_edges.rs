//! Where a cut by the words goes: the times of spoken words are some hundredths of a second out, so a cut made exactly
//! there bites into the word beside it or leaves a bit of the one that goes. Each edge moves to the quietest place near
//! it, heard as [`crate::speech`] hears it. Nothing is cut here: the ranges come back, one for one.
use std::path::Path;

use ovs_project::cut_range::{REACH, cut_through, merge_ranges};
use ovs_project::ops::State;
use ovs_project::{Item, Sequence, Track, TrackKind};

use crate::compose::resolve::Range;
use crate::scene::RenderError;
use crate::speech::{STEPS, TrackSound, sound_of};

/// What the whole way costs: a place that far off must be this much quieter (dB).
const FAR_DB: f64 = 8.0;
/// An edge leaves its place only for one this much quieter (dB).
const GAIN_DB: f64 = 3.0;
/// Quieter than this against the level from which a file speaks is silence, and silence is all one.
const SILENCE: f64 = 0.1;

/// What is known of the place where a sequence is cut, all in its frames.
#[derive(Default)]
pub struct Around {
    /// The words of its captions, `[start, end)`; a line whose words have no times is one word.
    pub words: Vec<(i64, i64)>,
    /// Where something already begins or ends on a track the cut goes through: past it an edge would leave a few frames of
    /// another shot.
    pub walls: Vec<i64>,
    /// The end of the sequence.
    pub end: i64,
}

fn listened(t: &Track) -> bool {
    // Music has no words: it steps back under them, or its beats are marked.
    let music = |i: &Item| matches!(i, Item::Clip(c) if c.beats == Some(true));
    t.kind != TrackKind::Caption && t.duck.is_none() && !t.items.iter().any(music)
}

impl Around {
    fn of(seq: &Sequence, tracks: Option<&[String]>) -> Around {
        let mut out = Around::default();
        for t in &seq.tracks {
            for it in &t.items {
                out.end = out.end.max(it.end());
                match it {
                    Item::Caption(c) if !t.muted => match c.words.as_deref() {
                        Some(w) if !w.is_empty() => out
                            .words
                            .extend(w.iter().map(|w| (c.start + w.start, c.start + w.end))),
                        _ => out.words.push((c.start, c.start + c.duration)),
                    },
                    Item::Caption(_) => {}
                    _ if cut_through(t, tracks) => out.walls.extend([it.start(), it.end()]),
                    _ => {}
                }
            }
        }
        out
    }
}

/// The ranges (in frames; those that touch are one) with each edge at the quietest place within 0.15 s, never inside a
/// word that stays, by what is heard on the tracks the cut goes through.
pub async fn word_edges(
    state: &State,
    sequence: &str,
    ranges: &[(i64, i64)],
    tracks: Option<&[String]>,
    dir: &Path,
) -> Result<Vec<(i64, i64)>, RenderError> {
    let ranges = merge_ranges(ranges);
    let (Some(seq), Some(first), Some(last)) =
        (state.sequences.get(sequence), ranges.first(), ranges.last())
    else {
        return Ok(ranges);
    };
    let ear = seq.tracks.iter();
    let ear: Vec<String> = ear
        .filter(|t| cut_through(t, tracks) && listened(t))
        .map(|t| t.id.clone())
        .collect();
    let fps = state.project.fps;
    let room = reach(fps) + 2;
    let around = Around::of(seq, tracks);
    let heard = Range {
        start: (first.0 - room).max(0),
        end: (last.1 + room).min(around.end.max(1)),
    };
    let sounds = sound_of(state, sequence, Some(&ear), heard, dir).await?;
    Ok(quiet_edges(&ranges, &around, &sounds, fps))
}

fn reach(fps: f64) -> i64 {
    (REACH * fps).round() as i64
}

/// [`word_edges`] with what is heard given. `ranges`: in order, none touching the next.
pub fn quiet_edges(
    ranges: &[(i64, i64)],
    around: &Around,
    sounds: &[TrackSound],
    fps: f64,
) -> Vec<(i64, i64)> {
    let n = reach(fps);
    let middle = |w: &(i64, i64)| (w.0 + w.1) as f64 / 2.0;
    let walls = || around.walls.iter().copied();
    let mut out: Vec<(i64, i64)> = vec![];
    for (i, &(a, b)) in ranges.iter().enumerate() {
        // What lies in it by its middle goes; every other word stays.
        let goes = |w: &&(i64, i64)| (a as f64..b as f64).contains(&middle(w));
        let gone = || around.words.iter().filter(goes);
        let stays = |w: &&(i64, i64)| !goes(w);
        let before = around.words.iter().filter(stays);
        let before = before.filter(|w| middle(w) < a as f64).map(|w| w.1).max();
        let after = around.words.iter().filter(stays);
        let after = after.filter(|w| middle(w) >= b as f64).map(|w| w.0).min();

        // Never past the middle of the first word that goes, nor of the last one.
        let half = gone().map(|w| middle(w).floor() as i64).min();
        let lo = [Some(0), Some(a - n), before, out.last().map(|r| r.1)];
        let lo = lo.into_iter().flatten().chain(walls().filter(|w| *w <= a));
        let hi = [Some(b - 1), Some(a + n), half];
        let hi = hi.into_iter().flatten().chain(walls().filter(|w| *w >= a));
        let start = quietest(a, lo.max(), hi.min(), sounds, fps);

        let half = gone().map(|w| middle(w).ceil() as i64).max();
        let lo = [Some(start + 1), Some(b - n), half];
        let lo = lo.into_iter().flatten().chain(walls().filter(|w| *w <= b));
        let next = ranges.get(i + 1).map(|r| r.0);
        let hi = [Some(around.end.max(b)), Some(b + n), after, next];
        let hi = hi.into_iter().flatten().chain(walls().filter(|w| *w >= b));
        out.push((start, quietest(b, lo.max(), hi.min(), sounds, fps)));
    }
    out
}

/// The quietest frame boundary of `lo..=hi` near `at`. `at` itself when nothing there is clearly quieter, or when there is
/// no room at all.
fn quietest(at: i64, lo: Option<i64>, hi: Option<i64>, sounds: &[TrackSound], fps: f64) -> i64 {
    let (lo, hi) = (lo.unwrap_or(at), hi.unwrap_or(at));
    if lo > hi {
        return at;
    }
    // Music without a mark, a machine that hums: a sound that never stops says nothing about where the words are.
    let stops = |s: &&TrackSound| (lo..=hi).any(|f| loud(s, f, fps) < 1.0);
    let some: Vec<&TrackSound> = sounds.iter().filter(stops).collect();
    let ear = if some.is_empty() {
        sounds.iter().collect()
    } else {
        some
    };
    let db = |f: i64| {
        let level = ear.iter().map(|s| loud(s, f, fps)).fold(SILENCE, f64::max);
        20.0 * level.log10()
    };
    let cost = |f: i64| db(f) + (f - at).abs() as f64 / fps / REACH * FAR_DB;
    let best = (lo..=hi).min_by(|x, y| {
        let near = (x - at).abs().cmp(&(y - at).abs());
        cost(*x).total_cmp(&cost(*y)).then(near)
    });
    match best {
        // A word that stays reaches over the edge.
        Some(f) if at < lo || at > hi => f,
        Some(f) if cost(f) + GAIN_DB <= cost(at) => f,
        _ => at,
    }
}

/// How loud a track is around a cut at frame `f`, over the frame on each side of it.
fn loud(s: &TrackSound, f: i64, fps: f64) -> f64 {
    let half = (STEPS / fps).max(2.0);
    let mid = f as f64 / fps * STEPS;
    let (from, to) = ((mid - half).round() as i64, (mid + half).round() as i64);
    let steps = (from..to).filter_map(|k| s.steps.get(usize::try_from(k - s.from).ok()?));
    steps.map(|s| s.level).fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::Step;

    /// 100 fps, so that a frame is a step: what `words` says is spoken, the rest is at `level`.
    fn track(words: &[(i64, i64)], level: f64) -> TrackSound {
        let on = |k: i64| words.iter().any(|w| (w.0..w.1).contains(&k));
        let step = |k| match on(k) {
            true => Step {
                level: 10.0,
                speaks: true,
            },
            false => Step {
                level,
                speaks: level >= 1.0,
            },
        };
        TrackSound {
            track: "a".into(),
            from: 0,
            steps: (0..400).map(step).collect(),
        }
    }
    fn at(range: (i64, i64), words: &[(i64, i64)], walls: &[i64], s: &[TrackSound]) -> (i64, i64) {
        let around = Around {
            words: words.to_vec(),
            walls: walls.to_vec(),
            end: 400,
        };
        quiet_edges(&[range], &around, s, 100.0)[0]
    }

    #[test]
    fn an_edge_leaves_the_word_it_bites() {
        // The word that stays runs 8 on past its time, the one that goes stops 10 before its own.
        let s = [track(&[(50, 108), (115, 190), (203, 300)], 0.0)];
        let words = [(50, 100), (100, 195), (203, 300)];
        let (a, b) = at((100, 200), &words, &[], &s);
        assert!((108..=115).contains(&a), "{a}");
        assert!((190..=203).contains(&b), "{b}");
        // Already quiet: it stays.
        let s = [track(&[(50, 90), (110, 190), (210, 300)], 0.0)];
        assert_eq!(at((100, 200), &[], &[], &s), (100, 200));
    }

    #[test]
    fn never_into_a_word_that_stays() {
        // It is quieter 8 before, but by the captions that is inside the word that stays.
        let s = [track(&[(0, 88), (96, 400)], 0.0)];
        assert_eq!(at((100, 200), &[(50, 100), (100, 200)], &[], &s).0, 100);
        assert!((88..=96).contains(&at((100, 200), &[(50, 88), (100, 200)], &[], &s).0));
        // One that reaches over the edge is spared, on both sides.
        let words = [(50, 106), (106, 196), (196, 300)];
        assert_eq!(at((100, 200), &words, &[], &[track(&[], 0.0)]), (106, 196));
        // One that reaches far over it (another language's line) says nothing.
        let words = [(0, 130), (300, 400)];
        assert_eq!(at((100, 200), &words, &[], &[track(&[], 0.0)]), (100, 200));
    }

    #[test]
    fn a_cut_that_is_there_is_kept() {
        let s = [track(&[(50, 108), (115, 400)], 0.0)];
        assert_eq!(at((100, 200), &[], &[100], &s).0, 100);
        // Nor does an edge go past one.
        let a = at((100, 200), &[], &[104], &s).0;
        assert!((100..=104).contains(&a), "{a}");
    }

    #[test]
    fn what_never_stops_is_not_listened_to() {
        let voice = track(&[(50, 108), (115, 400)], 0.0);
        let music = track(&[(0, 400)], 5.0);
        let a = at((100, 200), &[], &[], &[music.clone(), voice]).0;
        assert!((108..=115).contains(&a), "{a}");
        // Alone it changes nothing, and neither does no sound at all.
        assert_eq!(at((100, 200), &[], &[], &[music]), (100, 200));
        assert_eq!(at((100, 200), &[], &[], &[]), (100, 200));
    }

    #[test]
    fn two_ranges_never_meet() {
        let s = [track(&[(0, 400)], 1.0)];
        let around = Around {
            end: 400,
            ..Around::default()
        };
        let got = quiet_edges(&[(100, 110), (112, 114)], &around, &s, 100.0);
        assert!(
            got[0].0 < got[0].1 && got[0].1 <= got[1].0 && got[1].0 < got[1].1,
            "{got:?}"
        );
    }
}
