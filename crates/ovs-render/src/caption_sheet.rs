//! A caption in which the word being said stands out: everything it looks like while it is spoken, drawn once as one
//! sheet of pictures one under the other, and the filter that shows the right one at each frame. So a caption is one
//! file and one input of the graph however many words it has.
use serde::{Deserialize, Serialize};

use crate::compose::resolve::SaidWord;

/// The pictures of a caption after its first file: `each` output pixels high, first the one before any word is said,
/// then one for each word. More than one file only where a sheet would be taller than [`TALLEST`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sheet {
    pub each: i64,
    pub states: usize,
    /// The files after the first one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<String>,
}

/// The tallest picture that is drawn, in output pixels (a page is drawn into textures of 16384 at most).
const TALLEST: i64 = 8192;

impl Sheet {
    /// How many states one file of a caption `each` pixels high holds.
    pub(crate) fn per_file(each: i64) -> usize {
        (TALLEST / each.max(1)).max(1) as usize
    }
}

/// One file of a sheet laid on the picture: from which output frame to which (inclusive), and the filters that make it a
/// stream of its own there.
pub(crate) struct Shown {
    pub file: usize,
    pub from: i64,
    pub to: i64,
    pub filter: String,
}

/// The files of `sheet` that show between the output frames `start` and `end` (exclusive), for words said at the output
/// frames `at` (they may lie before `start`).
pub(crate) fn shown(sheet: &Sheet, at: &[i64], start: i64, end: i64, fps: &str) -> Vec<Shown> {
    let per = Sheet::per_file(sheet.each);
    // The state at a frame is the number of words that have begun, so state k begins with word k - 1.
    let begins = |state: usize| match state.checked_sub(1) {
        None => start,
        Some(word) => at.get(word).copied().unwrap_or(end).clamp(start, end),
    };
    let mut out = vec![];
    for file in 0..=sheet.more.len() {
        let states = (file * per)..((file + 1) * per).min(sheet.states);
        let (from, until) = (begins(states.start), begins(states.end));
        let until = if states.end >= sheet.states {
            end
        } else {
            until
        };
        if until <= from {
            continue;
        }
        // Words said at once, or before it starts, are one step of several pictures.
        let mut steps: Vec<(i64, usize)> = vec![];
        for state in states.skip(1) {
            let frame = begins(state) - from;
            match steps.last_mut() {
                Some((f, n)) if *f == frame => *n += 1,
                _ => steps.push((frame, 1)),
            }
        }
        let step = |(frame, n): (i64, usize)| match (frame, n) {
            (f, _) if f >= until - from => None,
            (f, n) if f <= 0 => Some(n.to_string()),
            (f, 1) => Some(format!("gte(n,{f})")),
            (f, n) => Some(format!("{n}*gte(n,{f})")),
        };
        let steps: Vec<String> = steps.into_iter().filter_map(step).collect();
        let y = match steps.as_slice() {
            [] => "0".to_string(),
            some => format!("{}*({})", sheet.each, some.join("+")),
        };
        let frames = until - from;
        // One frame of output for each frame it shows, each half a frame early: the other picture's clock may round the
        // other way.
        let filter = format!(
            "loop=loop={}:size=1,settb=expr=1/(2*{fps}),setpts=2*(N+{from})-1,crop=w=iw:h={}:x=0:y='{y}'",
            frames - 1,
            sheet.each,
        );
        out.push(Shown {
            file,
            from,
            to: until - 1,
            filter,
        });
    }
    out
}

/// The words in what a caption is found by: the pieces its text is said in, not when.
pub(crate) fn pieces(words: &[SaidWord]) -> Vec<&str> {
    words.iter().map(|w| w.text.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::{Sheet, shown};

    #[test]
    fn each_word_has_its_picture_from_the_frame_it_is_said_at() {
        let sheet = |each, states, more: usize| Sheet {
            each,
            states,
            more: vec![String::new(); more],
        };
        let of = |s: &Sheet, at: &[i64], start, end| -> Vec<_> {
            let y = |f: &str| {
                f.split("y='")
                    .nth(1)
                    .unwrap()
                    .trim_end_matches('\'')
                    .to_string()
            };
            let all = shown(s, at, start, end, "30").into_iter();
            all.map(|p| (p.file, p.from, p.to, y(&p.filter))).collect()
        };
        let s = sheet(100, 4, 0);
        let y = "100*(gte(n,5)+gte(n,20)+gte(n,30))";
        assert_eq!(of(&s, &[15, 30, 40], 10, 60), [(0, 10, 59, y.into())]);
        // Begun before it shows (a part of the timeline, a trim), two at once, one after its end.
        let y = "100*(1+2*gte(n,10))".to_string();
        assert_eq!(
            of(&sheet(100, 5, 0), &[-5, 10, 10, 90], 0, 60),
            [(0, 0, 59, y)]
        );
        assert_eq!(of(&s, &[70, 80, 90], 0, 60), [(0, 0, 59, "0".into())]);
        // Two states in a file: each file shows while one of its own does.
        let tall = sheet(4000, 4, 1);
        assert_eq!(
            of(&tall, &[15, 30, 40], 10, 60),
            [
                (0, 10, 29, "4000*(gte(n,5))".into()),
                (1, 30, 59, "4000*(gte(n,10))".into())
            ]
        );
        assert_eq!(
            of(&tall, &[0, 0, 40], 10, 60),
            [(1, 10, 59, "4000*(gte(n,30))".into())]
        );
    }
}
