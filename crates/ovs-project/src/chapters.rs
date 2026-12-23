//! The chapter markers of a video as the list YouTube makes its chapters from, and what YouTube would not take. The twin of
//! `packages/project/src/chapters.ts`; conformance/plan/chapters.json pins both.
use serde::Serialize;

use crate::schema::{Marker, MarkerKind};

/// YouTube's rules: this many chapters at least, each this many seconds or longer.
const MIN: usize = 3;
const SECONDS: i64 = 10;

/// Why YouTube shows no chapters (`at`: the chapter's time, as written in the list).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "why", rename_all = "camelCase")]
pub enum ChapterProblem {
    /// Fewer than three.
    Few,
    /// The first is not at 00:00.
    First,
    Name {
        at: String,
    },
    /// Shorter than 10 s.
    Short {
        at: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Chapters {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<ChapterProblem>,
}

/// Whole seconds as YouTube reads them: 01:05, and 1:01:05 from an hour on.
fn said(sec: i64) -> String {
    let (h, m, s) = (sec / 3600, sec / 60 % 60, sec % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// The chapters of the part `[from, to)` (frames) of a video, one a line; `None` when it has none. The part begins with
/// the chapter that runs there. Times are cut to whole seconds, never rounded up past the chapter's start.
pub fn chapters_of(markers: &[Marker], fps: f64, from: i64, to: i64) -> Option<Chapters> {
    let mut all: Vec<&Marker> = markers
        .iter()
        .filter(|m| m.kind == MarkerKind::Chapter && m.at < to)
        .collect();
    all.sort_by_key(|m| m.at);
    // Of those at or before the part's start only the last one still runs.
    let first = all
        .iter()
        .filter(|m| m.at <= from)
        .count()
        .saturating_sub(1);
    let sec = |frames: i64| (frames as f64 / fps + 1e-6).floor() as i64;
    let list: Vec<(i64, String)> = all[first..]
        .iter()
        .map(|m| {
            let name: Vec<&str> = m.label.split_whitespace().collect();
            (sec(m.at.max(from) - from), name.join(" "))
        })
        .collect();
    if list.is_empty() {
        return None;
    }
    let lines: Vec<String> = list
        .iter()
        .map(|(at, name)| format!("{} {name}", said(*at)).trim_end().to_string())
        .collect();
    let end = sec(to - from);
    let next = |i: usize| list.get(i + 1).map_or(end, |c| c.0);
    let problem = if list.len() < MIN {
        Some(ChapterProblem::Few)
    } else if list[0].0 != 0 {
        Some(ChapterProblem::First)
    } else if let Some((at, _)) = list.iter().find(|c| c.1.is_empty()) {
        Some(ChapterProblem::Name { at: said(*at) })
    } else {
        let short = (0..list.len()).find(|&i| next(i) - list[i].0 < SECONDS);
        short.map(|i| ChapterProblem::Short {
            at: said(list[i].0),
        })
    };
    Some(Chapters {
        text: lines.join("\n"),
        problem,
    })
}
