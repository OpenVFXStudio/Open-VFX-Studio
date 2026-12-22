//! The words of a caption with their times (`CaptionItem.words`): pieces of its text, in order, that together are the
//! text exactly, spaces included. A piece is what the speech model gave, never found by looking for spaces: Japanese
//! and Chinese have none, and a Korean word keeps its particle. Times are frames from the caption's start, so a move
//! changes nothing; they may lie outside the caption (a trim and its way back lose nothing). Port of
//! `packages/project/src/caption-words.ts`; `conformance/captions/words.json` pins both, so nothing here goes by a
//! rule only one of the two languages has.
use serde::{Deserialize, Serialize};

use crate::schema::num;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptionWord {
    pub text: String,
    #[serde(deserialize_with = "num::de_int")]
    pub start: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub end: i64,
}

type Ranges = [(u32, u32)];

fn within(c: char, ranges: &Ranges) -> bool {
    let c = c as u32;
    ranges.iter().any(|(a, b)| (*a..=*b).contains(&c))
}

fn is_space(c: char) -> bool {
    within(
        c,
        &[
            (9, 13),
            (32, 32),
            (0xa0, 0xa0),
            (0x1680, 0x1680),
            (0x2000, 0x200a),
            (0x2028, 0x2029),
            (0x202f, 0x202f),
            (0x205f, 0x205f),
            (0x3000, 0x3000),
        ],
    )
}

fn is_hiragana(c: char) -> bool {
    within(c, &[(0x3040, 0x309f)])
}

/// Chinese characters and katakana: with hiragana, what is written without spaces between words.
fn is_han(c: char) -> bool {
    within(
        c,
        &[
            (0x3005, 0x3007),
            (0x30a0, 0x30ff),
            (0x31f0, 0x31ff),
            (0x3400, 0x4dbf),
            (0x4e00, 0x9fff),
            (0xf900, 0xfaff),
            (0xff66, 0xff9f),
            (0x20000, 0x3ffff),
        ],
    )
}

fn is_mark(c: char) -> bool {
    within(
        c,
        &[
            (33, 47),
            (58, 64),
            (91, 96),
            (123, 126),
            (0xa1, 0xa1),
            (0xab, 0xab),
            (0xb7, 0xb7),
            (0xbb, 0xbb),
            (0xbf, 0xbf),
            (0x2010, 0x2027),
            (0x2030, 0x205e),
            (0x3001, 0x3003),
            (0x3008, 0x3011),
            (0x3014, 0x301f),
            (0xff01, 0xff0f),
            (0xff1a, 0xff20),
            (0xff3b, 0xff40),
            (0xff5b, 0xff65),
        ],
    )
}

fn opens(c: char) -> bool {
    "([{<¿¡«“‘‹「『（［｛〈《【〔".contains(c)
}

fn unspaced(c: char) -> bool {
    is_han(c) || is_hiragana(c)
}

fn is_letter(c: char) -> bool {
    !is_space(c) && !is_mark(c)
}

/// A capital as its small letter, one for one.
fn small(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

fn blank(s: &str) -> bool {
    s.chars().all(is_space)
}

fn pieces_of(cs: &[char]) -> Vec<Vec<char>> {
    let japanese = cs.iter().any(|c| is_hiragana(*c));
    let begins = |c: char, before: char, last: Option<char>| {
        let Some(last) = last else { return false };
        if is_space(before) {
            return !is_space(c);
        }
        if is_space(c) || opens(last) {
            return false;
        }
        if opens(c) {
            return unspaced(last) || is_mark(last);
        }
        if is_mark(c) {
            return false;
        }
        // Between a script without spaces and one with them; within one, where a phrase begins.
        if is_mark(last) {
            return unspaced(c);
        }
        if unspaced(c) != unspaced(last) {
            return true;
        }
        is_han(c) && (!japanese || is_hiragana(last))
    };
    let mut out: Vec<Vec<char>> = vec![];
    let mut now: Vec<char> = vec![];
    // The last character that is no space, of the piece being made.
    let mut last = None;
    for (i, &c) in cs.iter().enumerate() {
        if i > 0 && begins(c, cs[i - 1], last) {
            // The spaces before a word are its own.
            let keep = now
                .iter()
                .rposition(|c| !is_space(*c))
                .map_or(0, |at| at + 1);
            let rest = now.split_off(keep);
            out.push(std::mem::replace(&mut now, rest));
            last = None;
        }
        now.push(c);
        if !is_space(c) {
            last = Some(c);
        }
    }
    match out.last_mut() {
        Some(o) if last.is_none() => o.extend(now),
        _ if !now.is_empty() => out.push(now),
        _ => {}
    }
    out
}

/// `s` in pieces to give times to when no model says what its words are: at its spaces, and in Japanese and Chinese
/// where a phrase or a character begins. A piece has the spaces before it.
pub fn word_pieces(s: &str) -> Vec<String> {
    let cs: Vec<char> = s.chars().collect();
    let text = |p: Vec<char>| p.into_iter().collect();
    pieces_of(&cs).into_iter().map(text).collect()
}

/// Shares the frames from `from` to `to` out by how many letters each piece has.
fn spread(pieces: &[Vec<char>], from: i64, to: i64) -> Vec<(i64, i64)> {
    let letters = |p: &Vec<char>| (p.iter().filter(|c| is_letter(**c)).count() as i64).max(1);
    let all: i64 = pieces.iter().map(letters).sum();
    let len = (to - from).max(0);
    let at = |said: i64| from + (2 * len * said + all) / (2 * all);
    let mut said = 0;
    let time = |p| {
        let start = at(said);
        said += letters(p);
        (start, at(said))
    };
    pieces.iter().map(time).collect()
}

fn worded(pieces: Vec<Vec<char>>, times: Vec<(i64, i64)>) -> Vec<CaptionWord> {
    let word = |(p, (start, end)): (Vec<char>, _)| CaptionWord {
        text: p.into_iter().collect(),
        start,
        end,
    };
    pieces.into_iter().zip(times).map(word).collect()
}

/// Words for a caption nobody measured: its time shared out evenly. None for a text with nothing but spaces.
pub fn even_words(s: &str, duration: i64) -> Option<Vec<CaptionWord>> {
    if blank(s) {
        return None;
    }
    let cs: Vec<char> = s.chars().collect();
    let pieces = pieces_of(&cs);
    let times = spread(&pieces, 0, duration);
    Some(worded(pieces, times))
}

/// What a word is known by: its letters, small, without the marks and spaces around them.
fn core_of(s: &str) -> Vec<char> {
    let cs: Vec<char> = s.chars().collect();
    let Some(a) = cs.iter().position(|c| is_letter(*c)) else {
        return vec![];
    };
    let b = cs.iter().rposition(|c| is_letter(*c)).unwrap_or(a);
    cs[a..=b].iter().map(|c| small(*c)).collect()
}

/// Whether two characters side by side belong to one word of a script with spaces.
fn one_word(a: Option<&char>, b: Option<&char>) -> bool {
    let (Some(&a), Some(&b)) = (a, b) else {
        return false;
    };
    is_letter(a) && is_letter(b) && !unspaced(a) && !unspaced(b)
}

/// A word that is still there, and where in the new text.
#[derive(Clone, Copy)]
struct Found {
    word: usize,
    from: usize,
    to: usize,
}

/// More places than this to look at, and the text is taken as a new one.
const MOST_PLACES: usize = 4000;

/// The words that are still in the new text, in order, as many letters of them as there can be.
fn stay(words: &[CaptionWord], now: &[char]) -> Vec<Found> {
    let low: Vec<char> = now.iter().map(|c| small(*c)).collect();
    let mut places: Vec<Found> = vec![];
    for (word, w) in words.iter().enumerate() {
        let core = core_of(&w.text);
        if core.is_empty() {
            continue;
        }
        for (from, at) in low.windows(core.len()).enumerate() {
            let to = from + core.len();
            let before = from.checked_sub(1).and_then(|i| low.get(i));
            if at == core
                && !one_word(before, low.get(from))
                && !one_word(low.get(to - 1), low.get(to))
            {
                places.push(Found { word, from, to });
            }
        }
    }
    if places.len() > MOST_PLACES {
        return vec![];
    }
    let mut best: Vec<(usize, Option<usize>)> = vec![];
    let mut end = None;
    for (i, p) in places.iter().enumerate() {
        let (mut letters, mut before) = (0, None);
        for j in 0..i {
            let q = places[j];
            if q.word < p.word && q.to <= p.from && best[j].0 > letters {
                (letters, before) = (best[j].0, Some(j));
            }
        }
        best.push((letters + p.to - p.from, before));
        if end.is_none_or(|e: usize| best[i].0 > best[e].0) {
            end = Some(i);
        }
    }
    let mut out = vec![];
    while let Some(e) = end {
        out.push(places[e]);
        end = best[e].1;
    }
    out.reverse();
    out
}

/// The words of a caption whose text is now `now`: those that stay keep their times; what was written in place of
/// others gets theirs, one for one when there are as many, else shared out; what is new between two words gets the time
/// between them, or where there is none a part of the word beside it. `None` for a text with nothing but spaces.
pub fn retext(words: &[CaptionWord], now: &str, duration: i64) -> Option<Vec<CaptionWord>> {
    if blank(now) {
        return None;
    }
    if words.is_empty() {
        return even_words(now, duration);
    }
    let cs: Vec<char> = now.chars().collect();
    let kept = stay(words, &cs);
    let (mut out, mut times): (Vec<Vec<char>>, Vec<(i64, i64)>) = (vec![], vec![]);
    let time = |w: &CaptionWord| (w.start, w.end);
    let mut at = 0;
    for k in 0..=kept.len() {
        let here = kept.get(k);
        let to = here.map_or(cs.len(), |h| h.from);
        // The marks right after a word are its own, and those right before the next one, with its spaces, that one's.
        if let Some(last) = out.last_mut().filter(|_| k > 0) {
            while at < to && !is_space(cs[at]) && !unspaced(cs[at]) && !opens(cs[at]) {
                last.push(cs[at]);
                at += 1;
            }
        }
        let mut lead = to;
        if here.is_some() {
            while lead > at && is_mark(cs[lead - 1]) {
                lead -= 1;
            }
            while lead > at && is_space(cs[lead - 1]) {
                lead -= 1;
            }
        }
        let fresh = &cs[at..lead];
        let mut next = here.map(|h| time(&words[h.word]));
        if fresh.iter().any(|c| is_letter(*c)) {
            let first = k.checked_sub(1).map_or(0, |k| kept[k].word + 1);
            let gone = &words[first..here.map_or(words.len(), |h| h.word)];
            let mut pieces = pieces_of(fresh);
            let last = times.last().copied();
            let from = match (gone.first(), last, next) {
                (Some(g), ..) => g.start,
                (None, Some(l), _) => l.1,
                (None, None, n) => n.map_or(0, |n| n.0.min(0)),
            };
            let until = match (gone.last(), next) {
                (Some(g), _) => g.end,
                (None, Some(n)) => n.0,
                (None, None) => duration.max(from),
            };
            if gone.len() == pieces.len() {
                times.extend(gone.iter().map(time));
            } else if until - from >= pieces.len() as i64 || (last.is_none() && next.is_none()) {
                times.extend(spread(&pieces, from, until));
            } else if let (Some(l), Some(piece)) = (last, out.pop()) {
                pieces.insert(0, piece);
                times.pop();
                times.extend(spread(&pieces, l.0, until.max(l.1)));
            } else if let (Some(n), Some(h)) = (next, here) {
                pieces.push(cs[lead..h.to].to_vec());
                times.extend(spread(&pieces, from, n.1));
                pieces.pop();
                next = times.pop();
            }
            out.extend(pieces);
        } else if let Some(last) = out.last_mut() {
            last.extend(fresh);
        } else if here.is_some() {
            lead = at;
        } else {
            out.push(fresh.to_vec());
            times.push((words[0].start, words[words.len() - 1].end));
        }
        if let (Some(h), Some(n)) = (here, next) {
            out.push(cs[lead..h.to].to_vec());
            times.push(n);
            at = h.to;
        }
    }
    Some(worded(out, times))
}

/// The words `by` frames later in their caption (its start moved that much earlier).
pub fn shift_words(words: &[CaptionWord], by: i64) -> Vec<CaptionWord> {
    map_times(words, |t| t.saturating_add(by))
}

fn map_times(words: &[CaptionWord], at: impl Fn(i64) -> i64) -> Vec<CaptionWord> {
    let word = |w: &CaptionWord| CaptionWord {
        text: w.text.clone(),
        start: at(w.start),
        end: at(w.end),
    };
    words.iter().map(word).collect()
}

/// The words with the frames `from` to `to` (of the caption) taken out: what follows them comes that much sooner.
pub fn cut_words(words: &[CaptionWord], from: i64, to: i64) -> Vec<CaptionWord> {
    map_times(words, |t| match t {
        t if t <= from => t,
        t if t < to => from,
        t => t - (to - from),
    })
}

/// A piece of a caption cut in two: its text and its words.
pub type Piece = (String, Vec<CaptionWord>);

fn trimmed(mut words: Vec<CaptionWord>) -> Piece {
    if let Some(w) = words.first_mut() {
        w.text = w.text.trim_start_matches(is_space).to_string();
    }
    if let Some(w) = words.last_mut() {
        w.text = w.text.trim_end_matches(is_space).to_string();
    }
    (text_of(&words), words)
}

pub fn text_of(words: &[CaptionWord]) -> String {
    words.iter().map(|w| w.text.as_str()).collect()
}

/// A caption cut in two at frame `at`: each word goes with its middle. `None` when all of them are on one side: then
/// both pieces keep the whole text.
pub fn split_words(words: &[CaptionWord], at: i64) -> Option<(Piece, Piece)> {
    let late = |w: &CaptionWord| w.start.saturating_add(w.end) >= at.saturating_mul(2);
    let k = words.iter().position(late).filter(|k| *k > 0)?;
    let (left, right) = words.split_at(k);
    Some((trimmed(left.to_vec()), trimmed(shift_words(right, -at))))
}

/// Why these are no words of `s`; `None` when they are.
pub fn words_issue(words: &[CaptionWord], s: &str) -> Option<&'static str> {
    if text_of(words) != s {
        return Some("the words must make the caption's text exactly, spaces included");
    }
    if words.iter().any(|w| w.text.is_empty()) {
        return Some("a word has a text");
    }
    let turned = words.iter().any(|w| w.end < w.start);
    (turned || words.windows(2).any(|w| w[1].start < w[0].start))
        .then_some("words go in the order they are spoken, each from its start to its end")
}
