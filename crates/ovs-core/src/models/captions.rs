//! Speech as captions on the timeline: a model's lines (seconds of the file) put on the clips that play them.
//!
//! Captions follow what is heard: every clip of the file on the timeline (the one asked for, else the open one) whose
//! sound is on, or, when none is, every clip of it; of the clips asked for, when some are. So a picture and its detached sound are captioned once, and so is a Subject-on-top copy. Each clip gets
//! the words it plays, at the frames it plays them, whatever it is cut to or its speed is; a clip that plays backwards
//! gets none.
use std::ops::Range;
use std::path::Path;

use ovs_project::caption_words::{shift_words, words_issue};
use ovs_project::timemap::TimeMap;
use ovs_project::{Actor, CaptionWord, ClipItem, Item, Sequence, State};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::service::ProjectService;

/// One word (or a whole line, when the model gives no word times), in seconds of the file.
struct Word {
    start: f64,
    end: f64,
    text: String,
}

/// A line as the model heard it: its words in order, never none.
struct Line {
    words: Vec<Word>,
    /// Its words' own times are known, so it can be cut between them.
    split: bool,
}

/// The lines of a model's segments. A segment's `words` count only when they make its text.
fn heard_lines(segments: &Value) -> Vec<Line> {
    let word = |w: &Value| {
        let (start, end) = (w["start"].as_f64()?, w["end"].as_f64()?);
        Some(Word {
            start,
            end: end.max(start),
            text: w["text"].as_str()?.to_string(),
        })
    };
    let line = |s: &Value| {
        let mut whole = word(s)?;
        whole.text = whole.text.trim().to_string();
        if whole.text.is_empty() {
            return None;
        }
        let given = s["words"].as_array().map(Vec::as_slice).unwrap_or_default();
        let mut words: Vec<Word> = given.iter().filter_map(word).collect();
        let all = words.len() == given.len() && !words.is_empty();
        // Words come with their own spaces (` there`), or without any.
        if all && text_of(&words) != whole.text {
            for w in words.iter_mut().skip(1) {
                w.text.insert(0, ' ');
            }
        }
        let split = all
            && text_of(&words) == whole.text
            && words.windows(2).all(|w| w[0].start <= w[1].start);
        if split {
            let words = standing_together(words);
            Some(Line { words, split })
        } else {
            let words = vec![whole];
            Some(Line { words, split })
        }
    };
    let segments = segments.as_array().map(Vec::as_slice).unwrap_or_default();
    segments.iter().filter_map(line).collect()
}

/// Parts written together are one word (`6` and `.15.`), from where the first is said to where the last ends.
fn standing_together(words: Vec<Word>) -> Vec<Word> {
    let mut out: Vec<Word> = vec![];
    for w in words {
        let ends = out.last().and_then(|p| p.text.chars().last());
        let apart = |c: char| c.is_whitespace() || without_spaces(c);
        match (ends, w.text.chars().next()) {
            (Some(a), Some(b)) if !apart(a) && !apart(b) => {
                let before = out.last_mut().expect("it has an end");
                before.text.push_str(&w.text);
                before.end = before.end.max(w.end);
            }
            _ => out.push(w),
        }
    }
    out
}

/// A script that writes no spaces between words: Thai, Lao, Burmese, Khmer, Chinese, Japanese.
fn without_spaces(c: char) -> bool {
    matches!(c, '\u{0e00}'..='\u{0eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}'
        | '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}')
}

fn text_of(words: &[Word]) -> String {
    let all: String = words.iter().map(|w| w.text.as_str()).collect();
    all.trim().to_string()
}

/// A clip as the captions see it: source frames `[from, to)` shown from timeline frame `start`, `len` frames long.
pub(crate) struct Shown {
    start: i64,
    len: i64,
    from: i64,
    to: i64,
    speed: Option<TimeMap>,
}

impl Shown {
    /// `None` for a clip that plays backwards (its words cannot be followed).
    pub(crate) fn of(c: &ClipItem) -> Option<Shown> {
        let (start, len) = (c.start, c.len());
        let speed = match c.speed_map() {
            Some(m) => Some(m.try_prepare().ok()?),
            None => None,
        };
        let (from, to) = match &speed {
            Some(s) if s.reverse() => return None,
            Some(s) => s.shown_range(len),
            None => (c.r#in, c.out),
        };
        Some(Shown {
            start,
            len,
            from,
            to,
            speed,
        })
    }

    /// Whether it plays source frame `f`.
    pub(crate) fn shows(&self, f: i64) -> bool {
        (self.from..self.to).contains(&f)
    }

    fn end(&self) -> i64 {
        self.start + self.len
    }

    /// The timeline frame that plays source frame `f`; the clip's start or end for one before or after its part.
    pub(crate) fn at(&self, f: i64) -> i64 {
        let t = if f <= self.from {
            0
        } else if f >= self.to {
            self.len
        } else {
            match &self.speed {
                Some(s) => s.timeline_of_key(self.len, f).unwrap_or(self.len),
                None => f - self.from,
            }
        };
        self.start + t.clamp(0, self.len)
    }

    /// `next` goes on where this clip ends, on the timeline and in the file: a cut nobody sees.
    fn goes_on_in(&self, next: &Shown) -> bool {
        self.end() == next.start && self.to == next.from
    }
}

/// A line where it is said on the timeline (frames), and the part of the timeline its clip plays, where it is shown.
pub(super) struct Said {
    start: i64,
    end: i64,
    text: String,
    /// Its words where they are said (timeline frames), when the model gave their times.
    pub(super) words: Option<Vec<CaptionWord>>,
    from: i64,
    until: i64,
}

/// What a clip plays of a line: its words, and from when to when (timeline frames).
struct Piece<'a> {
    clip: &'a Shown,
    /// Where the first of its clips starts.
    from: i64,
    words: Range<usize>,
    /// When each of the line's words is said, of those it plays.
    times: Vec<Option<(i64, i64)>>,
    start: i64,
    end: i64,
}

/// The words of a line as a caption keeps them: in order, together its text exactly. None where they are not.
fn timed(words: &[Word], times: &[Option<(i64, i64)>], text: &str) -> Option<Vec<CaptionWord>> {
    let mut out: Vec<CaptionWord> = Vec::new();
    for (w, time) in words.iter().zip(times) {
        let (start, end) = (*time)?;
        let text = if out.is_empty() {
            w.text.trim_start()
        } else {
            &w.text
        };
        if !text.is_empty() {
            let start = out.last().map_or(start, |l| start.max(l.start));
            let (text, end) = (text.to_string(), end.max(start));
            out.push(CaptionWord { text, start, end });
        }
    }
    // The spaces after the last one.
    while let Some(l) = out.last_mut() {
        l.text.truncate(l.text.trim_end().len());
        if !l.text.is_empty() {
            break;
        }
        out.pop();
    }
    (!out.is_empty() && words_issue(&out, text).is_none()).then_some(out)
}

/// Where `clips` play each line. A line is cut between its words where a clip
/// cuts it (a word goes to the clip that plays its middle), or stays whole when its words' times are not known. Pieces
/// of one line at the same time (the file twice, one over the other), and at a cut nobody sees, are one.
fn on_clips(lines: &[Line], clips: &[Shown], fps: f64) -> Vec<Said> {
    let mut clips: Vec<&Shown> = clips.iter().collect();
    clips.sort_by_key(|c| (c.start, c.end()));
    let frame = |sec: f64| (sec * fps).round() as i64;
    let mut said = Vec::new();
    for line in lines {
        let mut pieces: Vec<Piece> = Vec::new();
        for &clip in &clips {
            let (from, to) = (clip.from as f64, clip.to as f64);
            let plays = |w: &Word| {
                let (a, b) = (w.start * fps, w.end * fps);
                if line.split {
                    (from..to).contains(&((a + b) / 2.0))
                } else {
                    (from..to).contains(&a) || (a < from && b > from)
                }
            };
            let Some(first) = line.words.iter().position(plays) else {
                continue;
            };
            let last = line.words.iter().rposition(plays).unwrap_or(first);
            let time = |(i, w): (usize, &Word)| {
                (first..=last)
                    .contains(&i)
                    .then(|| (clip.at(frame(w.start)), clip.at(frame(w.end))))
            };
            let piece = Piece {
                clip,
                from: clip.start,
                words: first..last + 1,
                times: line.words.iter().enumerate().map(time).collect(),
                start: clip.at(frame(line.words[first].start)),
                end: clip.at(frame(line.words[last].end)),
            };
            match pieces.last_mut() {
                Some(p)
                    if piece.start < p.end
                        || piece.start == p.start
                        || p.clip.goes_on_in(piece.clip) =>
                {
                    p.words =
                        p.words.start.min(piece.words.start)..p.words.end.max(piece.words.end);
                    for (have, more) in p.times.iter_mut().zip(piece.times) {
                        *have = have.or(more);
                    }
                    if piece.end > p.end {
                        (p.end, p.clip) = (piece.end, piece.clip);
                    }
                }
                _ => pieces.push(piece),
            }
        }
        said.extend(pieces.into_iter().map(|p| {
            let words = &line.words[p.words.clone()];
            let text = text_of(words);
            Said {
                start: p.start,
                end: p.end,
                words: line
                    .split
                    .then(|| timed(words, &p.times[p.words], &text))
                    .flatten(),
                text,
                from: p.from,
                until: p.clip.end(),
            }
        }));
    }
    said
}

/// A caption to add: its words count from its start.
struct Placed {
    start: i64,
    len: i64,
    text: String,
    words: Option<Vec<CaptionWord>>,
}

/// The caption items to add for lines on the timeline, in order, none over another. The lines
/// may come out of order, start together or have no length (whisper hears long audio in windows): every line is kept,
/// and a line another cuts short stays long enough to read, the next one starting that much later. None runs past its
/// clip's end (it would lengthen the video, or stand over the next clip): it starts earlier instead, and the lines
/// before it make room.
fn caption_lines(mut said: Vec<Said>, fps: f64) -> Vec<Placed> {
    said.sort_by_key(|l| (l.start, l.end));
    // Each line, and how long it has to stay.
    let mut placed: Vec<(Said, i64)> = Vec::new();
    for mut line in said {
        let own = line.end - line.start;
        if let Some((last, stay)) = placed.last_mut()
            && line.start < last.end
        {
            line.start = line.start.max(last.start + *stay);
            last.end = line.start;
        }
        // Twenty letters a second, at least half a second; but most of a shorter line's own time is enough.
        let read = ((line.text.chars().count() as f64 / 20.0).clamp(0.5, 2.0) * fps).round() as i64;
        let stay = if own > 0 { read.min(own * 3 / 4) } else { read }.max(1);
        line.end = line.end.max(line.start + stay).min(line.until);
        line.start = line.start.min(line.end - stay).max(line.from);
        placed.push((line, stay));
    }
    // From the last back: each before the line after it, still within its clip.
    let mut out: Vec<Placed> = Vec::new();
    for (line, stay) in placed.into_iter().rev() {
        let next = out.last().map_or(i64::MAX, |l| l.start);
        let end = line.end.min(next);
        let start = line.start.min(end - stay).max(line.from);
        match out.last_mut() {
            // Its clip has no frame left for it: it shares the next line's.
            Some(l) if start >= end => {
                l.text = format!("{} {}", line.text, l.text);
                l.words = line.words.zip(l.words.take()).map(|(mut words, mut next)| {
                    next[0].text.insert(0, ' ');
                    let from = words[words.len() - 1].start;
                    for w in &mut next {
                        (w.start, w.end) = (w.start.max(from), w.end.max(from));
                    }
                    words.append(&mut next);
                    words
                });
            }
            _ => out.push(Placed {
                start,
                len: end - start,
                text: line.text,
                words: line.words,
            }),
        }
    }
    out.reverse();
    for l in &mut out {
        l.words = l.words.as_deref().map(|w| shift_words(w, -l.start));
    }
    out
}

/// Where what is heard goes, as the request says.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CaptionsAt {
    /// Only the times of the words, for the captions there are on this track ([`super::caption_times`]); or
    /// [`super::said::OF_FILE`]: only the file's words, for the search.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words_of: Option<String>,
    /// The timeline it goes on: set when it is asked for, so opening another meanwhile changes nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence: Option<String>,
    /// Only on these clips of the file; empty: on every one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<String>,
    /// What to do with the captions somebody typed or changed that lie over that part; none: they stay.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typed: Option<Typed>,
}

/// The two answers to "there are captions somebody typed there".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Typed {
    /// The new captions take their place.
    Replace,
    /// Nothing is taken away: the new ones get a track of their own.
    NewTrack,
}

impl Typed {
    /// `replace` or `newTrack`; anything else is refused.
    pub(super) fn of(word: Option<String>) -> ApiResult<Option<Typed>> {
        match word.as_deref() {
            None => Ok(None),
            Some("replace") => Ok(Some(Typed::Replace)),
            Some("newTrack") => Ok(Some(Typed::NewTrack)),
            Some(_) => Err(ApiError::invalid("typed: Expected replace or newTrack")),
        }
    }
}

/// Before the job starts: a speech model, a sequence that is there, with the clips and the caption track named.
pub(super) fn check(svc: &ProjectService, req: &mut super::generate::Request) -> ApiResult<()> {
    let at = &req.captions;
    let named = if at.words_of.is_some() {
        "wordsOf"
    } else if !at.clips.is_empty() {
        "clips"
    } else if at.typed.is_some() {
        "typed"
    } else {
        "sequence"
    };
    if req.recipe.kind != "captions" {
        // A timeline alone asks nothing of a model that puts nothing on one.
        if at.words_of.is_none() && at.clips.is_empty() && at.typed.is_none() {
            return Ok(());
        }
        return Err(ApiError::invalid(format!(
            "{named}: {} does not hear speech; it needs a captions model",
            req.recipe.name
        )));
    }
    if at.words_of.is_some() && at.typed.is_some() {
        return Err(ApiError::invalid(
            "typed: wordsOf adds no captions, so there is nothing to replace",
        ));
    }
    // Only listened to, for the search: nothing goes on a sequence.
    if at.words_of.as_deref() == Some(super::said::OF_FILE) {
        return Ok(());
    }
    let (_, state) = svc.require()?;
    let id = match &at.sequence {
        Some(id) => id.clone(),
        None => home(svc, &state, at)?,
    };
    let Some(seq) = state.sequences.get(&id) else {
        return Err(ApiError::invalid(format!(
            "sequence: there is no sequence {id}"
        )));
    };
    let on_it = |id: &String| {
        let mut items = seq.tracks.iter().flat_map(|t| &t.items);
        items.any(|i| matches!(i, Item::Clip(c) if &c.id == id))
    };
    if let Some(gone) = at.clips.iter().find(|c| !on_it(c)) {
        return Err(ApiError::invalid(format!(
            "clips: there is no clip {gone} on the sequence"
        )));
    }
    if let Some(track) = &at.words_of {
        super::caption_times::check(seq, track)?;
    }
    req.captions.sequence = Some(id);
    Ok(())
}

/// The timeline of a request that names none: the one its caption track or its first clip lies in, else the open one.
fn home(svc: &ProjectService, state: &State, at: &CaptionsAt) -> ApiResult<String> {
    let has = |s: &&Sequence| s.tracks.iter().any(|t| Some(&t.id) == at.words_of.as_ref());
    match (state.sequences.values().find(has), at.clips.first()) {
        (Some(s), _) => Ok(s.id.clone()),
        (None, Some(clip)) => svc.sequence_of(clip),
        (None, None) => svc.open_sequence(),
    }
}

/// The clips of `asset` in `seq` that captions follow, of those in `only` (empty: of all): those whose sound is heard,
/// or all when none is.
fn clips_of<'a>(seq: &'a Sequence, asset: &str, only: &[String]) -> Vec<&'a ClipItem> {
    let mut all: Vec<(bool, &ClipItem)> = Vec::new();
    for t in &seq.tracks {
        for i in &t.items {
            if let Item::Clip(c) = i
                && c.asset == asset
                && (only.is_empty() || only.contains(&c.id))
            {
                all.push((seq.heard(t) && c.audio != Some(false), c));
            }
        }
    }
    let any = all.iter().any(|(heard, _)| *heard);
    all.into_iter()
        .filter(|(heard, _)| *heard || !any)
        .map(|(_, c)| c)
        .collect()
}

/// The captions on `tracks` over `part` that new ones of `asset` meet: those a model wrote for it (or for a file nobody
/// hears there any more), and those somebody typed or changed. What it wrote for another file that speaks there too is
/// in neither.
fn lines_there<'a>(
    seq: &Sequence,
    tracks: impl Iterator<Item = &'a ovs_project::Track>,
    part: &[(i64, i64)],
    asset: Option<&str>,
) -> (Vec<&'a str>, Vec<&'a str>) {
    let heard_at = |file: &str, start: i64, end: i64| {
        let heard = seq.tracks.iter().filter(|t| seq.heard(t));
        heard.flat_map(|t| &t.items).any(|i| {
            matches!(i, Item::Clip(c) if c.asset == file && c.audio != Some(false))
                && i.start() < end
                && i.end() > start
        })
    };
    let (mut written, mut typed) = (vec![], vec![]);
    for i in tracks.flat_map(|t| &t.items) {
        let (start, end) = (i.start(), i.end());
        let Item::Caption(c) = i else { continue };
        if !part.iter().any(|(from, to)| start < *to && end > *from) {
            continue;
        }
        match c.heard.as_deref() {
            None => typed.push(i.id()),
            file if file == asset => written.push(i.id()),
            Some(file) if !heard_at(file, start, end) => written.push(i.id()),
            Some(_) => {}
        }
    }
    (written, typed)
}

/// What a model heard: its request's `inputs` (they name the file), its `segments`, and what its step is called.
pub(crate) struct Heard<'a> {
    pub inputs: &'a Map<String, Value>,
    pub segments: &'a Value,
    pub label: &'a str,
    pub at: &'a CaptionsAt,
}

/// What the file says: `{startSec, endSec, text}` a line, in seconds from its start.
pub(crate) fn lines_of(segments: &Value) -> Value {
    let ms = |s: f64| (s * 1000.0).round() / 1000.0;
    heard_lines(segments)
        .iter()
        .map(|l| {
            let (first, last) = (&l.words[0], &l.words[l.words.len() - 1]);
            json!({ "startSec": ms(first.start), "endSec": ms(last.end), "text": text_of(&l.words) })
        })
        .collect()
}

/// The same with each word's time, as [`super::said`] keeps them.
pub(super) fn for_search(segments: &Value) -> Vec<super::said::Line> {
    let timed = |w: &Word| (w.start, w.end, w.text.clone());
    heard_lines(segments)
        .iter()
        .map(|l| super::said::Line {
            start: l.words[0].start,
            end: l.words[l.words.len() - 1].end,
            text: text_of(&l.words),
            words: match l.split {
                true => l.words.iter().map(timed).collect(),
                false => vec![],
            },
        })
        .collect()
}

/// Caption items for the segments, on the clips of the source asset on the sequence asked for (see the module), on the
/// first caption track that is free there (not a locked or a hidden one), in `project` only (409 `ProjectChanged` when
/// another is open). `pins`: the ops that go with them (a look's pin).
///
/// Made again for the same part, they take the place of the lines a model wrote there ([`lines_there`]), in the same
/// edit. Lines somebody typed or changed go only when the request says so (`typed`); an agent that did not say gets the
/// lines and is told to ask.
///
/// A person who asks for a file that is not on the sequence gets its captions from 0, and on a new track when none is
/// free. An agent asks mostly to hear what a file says (every voice take it makes), so then nothing goes on the
/// timeline and the lines are the answer; otherwise each take adds a caption track at 0 (projects had 91 of them).
/// When the clips play none of the words, the lines are the answer to both.
pub(crate) fn place(
    svc: &ProjectService,
    project: &Path,
    heard: Heard<'_>,
    actor: &Actor,
    run_id: Option<&str>,
    pins: Vec<Value>,
) -> ApiResult<Value> {
    let (_, state) = svc.require_in(project)?;
    let fps = state.project.fps;
    let at = heard.at;
    let main = &state.project.main_sequence;
    let seq_id = at.sequence.as_ref().unwrap_or(main).clone();
    let lines = heard_lines(heard.segments);
    let only_lines = |why: &str| {
        let lines = lines_of(heard.segments);
        let note = format!(
            "Nothing went on the timeline: {why} lines is what the file says, in seconds from its start."
        );
        Ok(json!({ "captions": 0, "lines": lines, "note": note }))
    };
    let Some(seq) = state.sequences.get(&seq_id) else {
        return only_lines("the timeline it was for is not there any more.");
    };
    if lines.is_empty() {
        return only_lines("no words were heard in the file.");
    }
    let asset = heard
        .inputs
        .values()
        .find_map(|v| v.get("asset").and_then(Value::as_str));
    let clips = asset
        .map(|asset| clips_of(seq, asset, &at.clips))
        .unwrap_or_default();
    let by_agent = actor.kind == ovs_project::ActorKind::Agent;
    if clips.is_empty() && !at.clips.is_empty() {
        return only_lines("the clips it was asked for are not on the timeline any more.");
    }
    if by_agent && clips.is_empty() {
        return only_lines(
            "the file is not on the timeline. To caption it, put its clip there first and generate again.",
        );
    }
    let mut shown: Vec<Shown> = clips.iter().filter_map(|c| Shown::of(c)).collect();
    let backwards = clips.len() - shown.len();
    if clips.is_empty() {
        // The whole file, from 0.
        shown.push(Shown {
            start: 0,
            len: i64::MAX,
            from: 0,
            to: i64::MAX,
            speed: None,
        });
    }
    if shown.is_empty() {
        return only_lines(
            "every clip of the file there plays backwards, and captions cannot follow that.",
        );
    }
    let said = on_clips(&lines, &shown, fps);
    if let Some(track) = &at.words_of {
        if clips.is_empty() {
            return only_lines("the file is not on the timeline.");
        }
        let (mut ops, done) = super::caption_times::ops(&seq_id, seq, &said, track)?;
        if !ops.is_empty() {
            ops.extend(pins);
            let run = svc.open_run(run_id);
            svc.apply_in(project, &ops, actor, run.as_deref(), Some(heard.label))?;
        }
        return Ok(done);
    }
    let wanted = caption_lines(said, fps);
    if wanted.is_empty() {
        return only_lines(match backwards {
            0 => "the file's clips there play none of its words.",
            _ => {
                "the file's clips there play none of its words, or play backwards, and captions cannot follow that."
            }
        });
    }
    // What the clips play, or, of a file that is on none, where its lines go.
    let part: Vec<(i64, i64)> = match (&clips[..], &wanted[..]) {
        ([], [first, .., last]) => vec![(first.start, last.start + last.len)],
        ([], [only]) => vec![(only.start, only.start + only.len)],
        _ => shown.iter().map(|s| (s.start, s.end())).collect(),
    };
    let usable = |t: &&ovs_project::Track| {
        t.kind == ovs_project::TrackKind::Caption && !t.locked && !t.muted
    };
    let (written, typed) = match at.typed {
        Some(Typed::NewTrack) => (vec![], vec![]),
        _ => lines_there(seq, seq.tracks.iter().filter(usable), &part, asset),
    };
    let mut gone = written;
    if at.typed == Some(Typed::Replace) {
        gone.extend(&typed);
    }
    // The caption track in use where every line fits between what stays there: the one the old lines stood on, else the
    // first; else a new one.
    let free = |t: &&ovs_project::Track| {
        wanted.iter().all(|l| {
            t.items
                .iter()
                .filter(|i| !gone.contains(&i.id()))
                .all(|i| l.start + l.len <= i.start() || l.start >= i.end())
        })
    };
    let had = |t: &&ovs_project::Track| t.items.iter().any(|i| gone.contains(&i.id()));
    let found = match at.typed {
        Some(Typed::NewTrack) => None,
        _ => {
            let open = || seq.tracks.iter().filter(usable).filter(free);
            open().find(had).or_else(|| open().next())
        }
    };
    let meets = |i: &Item| {
        let over = |l: &Placed| l.start < i.end() && l.start + l.len > i.start();
        typed.contains(&i.id()) && wanted.iter().any(over)
    };
    let mut there = seq.tracks.iter().flat_map(|t| &t.items);
    if by_agent && at.typed.is_none() && there.any(meets) {
        return only_lines(&format!(
            "{} there that somebody typed or changed. Ask the user, then generate again with typed: \"replace\" (the new captions take their place) or \"newTrack\" (both stay).",
            match typed.len() {
                1 => "1 caption stands".to_string(),
                n => format!("{n} captions stand"),
            }
        ));
    }
    let mut ops: Vec<Value> = gone
        .iter()
        .map(|id| json!({ "op": "deleteItem", "sequence": seq_id, "item": id }))
        .collect();
    let track = match found {
        Some(t) => t.id.clone(),
        None => {
            let id = ovs_project::new_id("t");
            let picture = state.frame_of(&seq_id);
            let look = ovs_project::CaptionLook::fresh(picture.width, picture.height);
            let of_captions = |t: &&ovs_project::Track| t.kind == ovs_project::TrackKind::Caption;
            let name = match seq.tracks.iter().filter(of_captions).count() {
                0 => "Captions".to_string(),
                n => format!("Captions {}", n + 1),
            };
            ops.push(json!({ "op": "addTrack", "sequence": seq_id, "kind": "caption", "name": name, "id": id, "patch": { "look": look } }));
            id
        }
    };
    for l in &wanted {
        let mut item = json!({ "type": "caption", "start": l.start, "duration": l.len, "text": l.text, "style": "default" });
        if let Some(words) = &l.words {
            item["words"] = json!(words);
        }
        if let Some(asset) = asset {
            item["heard"] = json!(asset);
        }
        ops.push(json!({ "op": "addItem", "sequence": seq_id, "track": track, "item": item }));
    }
    ops.extend(pins);
    let run = svc.open_run(run_id);
    svc.apply_in(project, &ops, actor, run.as_deref(), Some(heard.label))?;
    let mut done = json!({ "captions": wanted.len(), "track": track });
    if !gone.is_empty() {
        done["replaced"] = json!(gone.len());
    }
    if backwards > 0 {
        let (clips, play) = match backwards {
            1 => ("1 clip".to_string(), "plays"),
            n => (format!("{n} clips"), "play"),
        };
        done["note"] = json!(format!(
            "{clips} of the file {play} backwards: captions cannot follow that, so there are none there."
        ));
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::{Placed, Shown, caption_lines, heard_lines, on_clips};
    use ovs_project::caption_words::words_issue;
    use ovs_project::{CaptionWord, ClipItem, Keyed};
    use serde_json::{Value, json};

    fn clip(start: i64, from: i64, to: i64) -> ClipItem {
        serde_json::from_value(json!({
            "id": "c", "start": start, "version": 1, "asset": "a", "in": from, "out": to, "volumeDb": 0,
            "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}
        }))
        .unwrap()
    }

    fn at_speed(c: ClipItem, speed: Value) -> ClipItem {
        let speed: Keyed = serde_json::from_value(speed).unwrap();
        c.try_with_speed(speed, None).unwrap()
    }

    /// Two lines of four and two words, at 30 fps on source frames 15–90 and 120–150.
    fn segments() -> Value {
        json!([
            {"start": 0.5, "end": 3.0, "text": "One two three four.", "words": [
                {"start": 0.5, "end": 1.0, "text": " One"}, {"start": 1.0, "end": 1.5, "text": " two"},
                {"start": 2.0, "end": 2.5, "text": " three"}, {"start": 2.5, "end": 3.0, "text": " four."}]},
            {"start": 4.0, "end": 5.0, "text": "Five six.", "words": [
                {"start": 4.0, "end": 4.5, "text": " Five"}, {"start": 4.5, "end": 5.0, "text": " six."}]}
        ])
    }

    fn placed(segments: &Value, clips: &[ClipItem]) -> Vec<(i64, i64, String)> {
        let got = with_words(segments, clips).into_iter();
        let got: Vec<_> = got.map(|l| (l.start, l.len, l.text)).collect();
        assert!(got.iter().all(|(s, d, _)| *s >= 0 && *d >= 1), "{got:?}");
        assert!(got.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0), "{got:?}");
        got
    }

    fn with_words(segments: &Value, clips: &[ClipItem]) -> Vec<Placed> {
        let shown: Vec<Shown> = clips.iter().filter_map(Shown::of).collect();
        let got = caption_lines(on_clips(&heard_lines(segments), &shown, 30.0), 30.0);
        for l in &got {
            let why = l.words.as_ref().and_then(|w| words_issue(w, &l.text));
            assert_eq!(why, None, "{}", l.text);
        }
        got
    }

    /// The words of each line with the frames they start and end at, counted from the line's start.
    fn times(segments: &Value, clips: &[ClipItem]) -> Vec<Vec<(String, i64, i64)>> {
        let word = |w: CaptionWord| (w.text, w.start, w.end);
        let line = |l: Placed| l.words.unwrap_or_default().into_iter().map(word).collect();
        with_words(segments, clips).into_iter().map(line).collect()
    }

    /// Whisper gives `6.15.` as two words with their own times; who reads along sees one.
    #[test]
    fn parts_that_stand_together_are_one_word() {
        let w = |t: &str, a: i64, b: i64| (t.to_string(), a, b);
        let line = |text: &str, words: Value| json!([{"start": 0.0, "end": 2.0, "text": text, "words": words}]);
        let said = line(
            "at 6.15. Go",
            json!([
                {"start": 0.0, "end": 0.5, "text": " at"}, {"start": 0.5, "end": 1.0, "text": " 6"},
                {"start": 1.0, "end": 1.5, "text": ".15."}, {"start": 1.5, "end": 2.0, "text": " Go"}]),
        );
        assert_eq!(
            times(&said, &[clip(0, 0, 200)]),
            [[w("at", 0, 15), w(" 6.15.", 15, 45), w(" Go", 45, 60)]]
        );
        // What is written without spaces keeps its words.
        let said = line(
            "我们走吧",
            json!([
                {"start": 0.0, "end": 1.0, "text": "我们"}, {"start": 1.0, "end": 2.0, "text": "走吧"}]),
        );
        assert_eq!(
            times(&said, &[clip(0, 0, 200)]),
            [[w("我们", 0, 30), w("走吧", 30, 60)]]
        );
    }

    #[test]
    fn each_word_keeps_the_time_it_is_said_at() {
        let w = |t: &str, a: i64, b: i64| (t.to_string(), a, b);
        assert_eq!(
            times(&segments(), &[clip(300, 0, 200)]),
            [
                vec![
                    w("One", 0, 15),
                    w(" two", 15, 30),
                    w(" three", 45, 60),
                    w(" four.", 60, 75)
                ],
                vec![w("Five", 0, 15), w(" six.", 15, 30)]
            ]
        );
        // Each half of a line cut apart has its own; a cut nobody sees takes none; twice the speed, half the time.
        assert_eq!(
            times(&segments(), &[clip(0, 0, 50), clip(150, 50, 100)]),
            [
                vec![w("One", 0, 15), w(" two", 15, 30)],
                vec![w("three", 0, 15), w(" four.", 15, 30)]
            ]
        );
        assert_eq!(
            times(&segments(), &[clip(0, 0, 50), clip(50, 50, 100)]),
            [vec![
                w("One", 0, 15),
                w(" two", 15, 30),
                w(" three", 45, 60),
                w(" four.", 60, 75)
            ]]
        );
        let fast = at_speed(clip(0, 0, 200), json!(2));
        assert_eq!(
            times(&segments(), &[fast])[1],
            [w("Five", 0, 8), w(" six.", 8, 15)]
        );
        // No spaces of their own; and a model that gives none.
        let ko = json!([{"start": 0.0, "end": 2.0, "text": "안녕 하세요", "words": [
            {"start": 0.0, "end": 1.0, "text": "안녕"}, {"start": 1.0, "end": 2.0, "text": "하세요"}]}]);
        assert_eq!(
            times(&ko, &[clip(0, 0, 100)]),
            [vec![w("안녕", 0, 30), w(" 하세요", 30, 60)]]
        );
        let none = json!([{"start": 0.0, "end": 2.0, "text": "Hi there"}]);
        assert_eq!(times(&none, &[clip(0, 0, 100)]), [vec![]]);
        // Lines that share a caption for want of frames keep the words of both.
        let word = |t: &str| json!({"start": 0.01, "end": 0.01, "text": t, "words": [{"start": 0.01, "end": 0.01, "text": t}]});
        let many = times(&json!([word("a"), word("b"), word("c")]), &[clip(10, 0, 2)]);
        assert_eq!(many.iter().map(Vec::len).sum::<usize>(), 3, "{many:?}");
    }

    fn want(lines: &[(i64, i64, &str)]) -> Vec<(i64, i64, String)> {
        lines
            .iter()
            .map(|(s, d, t)| (*s, *d, t.to_string()))
            .collect()
    }

    #[test]
    fn a_trimmed_clip_gets_the_words_it_plays() {
        // Its end cut off after "two", its start before "four.".
        assert_eq!(
            placed(&segments(), &[clip(300, 0, 50)]),
            want(&[(315, 30, "One two")])
        );
        assert_eq!(
            placed(&segments(), &[clip(300, 70, 200)]),
            want(&[(305, 15, "four."), (350, 30, "Five six.")])
        );
        // A word goes with its middle: cut at 65, "three" (60–75) is mostly in the second clip.
        assert_eq!(
            placed(&segments(), &[clip(300, 0, 65)]),
            want(&[(315, 30, "One two")])
        );
        assert_eq!(
            placed(&segments(), &[clip(300, 65, 100)]),
            want(&[(300, 25, "three four.")])
        );
    }

    #[test]
    fn a_line_is_split_where_the_clip_is_cut_and_moved_apart() {
        let apart = [clip(0, 0, 50), clip(150, 50, 200)];
        assert_eq!(
            placed(&segments(), &apart),
            want(&[
                (15, 30, "One two"),
                (160, 30, "three four."),
                (220, 30, "Five six.")
            ])
        );
        // Cut but not moved: the line stays whole.
        let cut = [clip(0, 0, 50), clip(50, 50, 200)];
        assert_eq!(
            placed(&segments(), &cut),
            want(&[(15, 75, "One two three four."), (120, 30, "Five six.")])
        );
        // The pause between the words taken out (45–60): two halves that follow each other.
        let tight = [clip(0, 0, 45), clip(45, 60, 200)];
        assert_eq!(
            placed(&segments(), &tight),
            want(&[
                (15, 30, "One two"),
                (45, 30, "three four."),
                (105, 30, "Five six.")
            ])
        );
    }

    #[test]
    fn a_file_used_twice_is_captioned_twice() {
        let twice = [clip(1000, 0, 100), clip(0, 100, 200)];
        assert_eq!(
            placed(&segments(), &twice),
            want(&[(20, 30, "Five six."), (1015, 75, "One two three four.")])
        );
        // One over the other (a picture and its sound, moved 5 frames): once.
        let over = [clip(0, 0, 100), clip(5, 0, 100)];
        assert_eq!(
            placed(&segments(), &over),
            want(&[(15, 80, "One two three four.")])
        );
        let halves_and_whole = [clip(0, 0, 50), clip(50, 50, 200), clip(0, 0, 200)];
        assert_eq!(placed(&segments(), &halves_and_whole).len(), 2);
    }

    #[test]
    fn a_faster_or_slower_clip_moves_its_words() {
        // Twice as fast from source frame 10: a word at f is at (f - 10) / 2.
        let fast = at_speed(clip(100, 10, 210), json!(2));
        assert_eq!(
            placed(&segments(), &[fast]),
            want(&[(103, 37, "One two three four."), (155, 15, "Five six.")])
        );
        // Half as fast; the frame before a word's own shows half of it (`timeline_of_key` rounds).
        let slow = at_speed(clip(0, 60, 150), json!(0.5));
        assert_eq!(
            placed(&segments(), &[slow]),
            want(&[(0, 59, "three four."), (119, 61, "Five six.")])
        );
    }

    /// A ramp from 1x to 3x: each word lies where the clip shows its frame.
    #[test]
    fn words_follow_a_ramp() {
        let ramp = at_speed(
            clip(50, 0, 200),
            json!({"keys": [{"f": 20, "v": 1, "ease": "linear"}, {"f": 60, "v": 3, "ease": "linear"}]}),
        );
        let got = placed(&segments(), std::slice::from_ref(&ramp));
        assert_eq!(got.len(), 2);
        for ((start, len, _), (a, b)) in got.iter().zip([(15, 90), (120, 150)]) {
            for (t, f) in [(*start, a), (start + len, b)] {
                let near = ramp.shown_frame_at(t - 50);
                assert!(
                    (near - f).abs() <= 3,
                    "source {f} at {t}, which shows {near}"
                );
            }
        }
        assert_eq!(got[0].0, 65, "1x until its first key");
        assert!(got[1].1 <= 11, "about 3x: {got:?}");
    }

    #[test]
    fn a_reversed_clip_gets_none() {
        let back = at_speed(clip(0, 0, 200), json!(-1));
        assert!(Shown::of(&back).is_none());
        assert!(placed(&segments(), &[back]).is_empty());
    }

    /// A model without word times: a line stays whole on every clip that plays some of it.
    #[test]
    fn a_line_without_word_times_is_not_cut() {
        let s = json!([
            {"start": 1.0, "end": 2.0, "text": "Cut"},
            {"start": 9.0, "end": 11.0, "text": "Half"},
            {"start": 12.0, "end": 13.0, "text": "Whole"}
        ]);
        // Starts at 0 with its first 10 s cut off.
        assert_eq!(
            placed(&s, &[clip(0, 300, 1000)]),
            want(&[(0, 30, "Half"), (60, 30, "Whole")])
        );
        // Words that do not make the text are not used; words without spaces are.
        let words = json!([{"start": 0.0, "end": 1.0, "text": "안녕"}, {"start": 1.0, "end": 2.0, "text": "하세요"}]);
        let other = json!([{"start": 0.0, "end": 2.0, "text": "다른 말", "words": words}]);
        assert_eq!(
            placed(&other, &[clip(0, 0, 30)]),
            want(&[(0, 30, "다른 말")])
        );
        let same = json!([{"start": 0.0, "end": 2.0, "text": "안녕 하세요", "words": words}]);
        assert_eq!(placed(&same, &[clip(0, 0, 30)]), want(&[(0, 30, "안녕")]));
    }

    /// The lines of `(start, end, text)` in seconds, on a clip that plays them all from 0.
    fn lines(segments: &[(f64, f64, &str)]) -> Vec<(i64, i64, String)> {
        let v: Vec<Value> = segments
            .iter()
            .map(|(a, b, t)| json!({"start": a, "end": b, "text": t}))
            .collect();
        placed(&json!(v), &[clip(0, 0, 10_000)])
    }

    fn texts(l: &[(i64, i64, String)]) -> Vec<&str> {
        l.iter().map(|(_, _, t)| t.as_str()).collect()
    }

    #[test]
    fn lines_that_touch_after_rounding_end_where_the_next_starts() {
        let l = lines(&[(0.0, 1.0, "One"), (0.97, 2.0, "Two")]);
        assert_eq!(l, want(&[(0, 29, "One"), (29, 31, "Two")]));
    }

    /// Whisper hears long audio in 30 s windows: a window's lines may come back out of order.
    #[test]
    fn lines_out_of_order_are_put_in_order() {
        let l = lines(&[
            (25.0, 29.0, "Late"),
            (20.0, 24.0, "Early"),
            (30.0, 31.0, "Last"),
        ]);
        assert_eq!(texts(&l), ["Early", "Late", "Last"]);
        assert_eq!((l[1].0, l[1].1), (750, 120));
    }

    #[test]
    fn lines_that_start_together_are_shown_one_after_the_other_long_enough_to_read() {
        let l = lines(&[
            (10.0, 13.0, "First of them"),
            (10.0, 14.0, "Second"),
            (10.1, 14.0, "Third"),
        ]);
        assert_eq!(texts(&l), ["First of them", "Second", "Third"]);
        assert!(
            l.iter().all(|(_, d, _)| *d >= 15),
            "half a second each: {l:?}"
        );
        assert_eq!(l[0].0, 300);
        assert_eq!(l[2].0 + l[2].1, 420, "the last ends when it was said");
    }

    /// A caption never runs past the clip it is said in: it would lengthen the video, or stand over the next clip.
    #[test]
    fn a_line_at_a_clips_end_starts_earlier_instead_of_running_on() {
        let end = |s: Value| {
            let got = placed(&s, &[clip(0, 0, 300)]);
            assert_eq!(got.last().map(|l| l.0 + l.1), Some(300), "{got:?}");
            got
        };
        // No length, at the very end.
        let l = end(
            json!([{"start": 1, "end": 3, "text": "Hello."}, {"start": 9.95, "end": 9.95, "text": "Thank you for watching."}]),
        );
        assert!(l[1].1 >= 34, "long enough to read: {l:?}");
        // Its first word starts on the clip's last frame.
        let l = end(json!([{"start": 9.99, "end": 10.4, "text": "고맙습니다."}]));
        assert!(l[0].1 >= 15, "{l:?}");
        // The lines before make room, each staying long enough to read itself.
        let l = end(json!([
            {"start": 9.5, "end": 9.9, "text": "One of them."}, {"start": 9.5, "end": 9.9, "text": "Two."},
            {"start": 9.9, "end": 9.9, "text": "Thank you."}]));
        assert_eq!(texts(&l), ["One of them.", "Two.", "Thank you."]);
        assert!(l.iter().all(|(_, d, _)| *d >= 9), "{l:?}");
        // Another clip follows: its own line stays where it is.
        let two = [clip(0, 0, 150), clip(150, 600, 900)];
        let s = json!([{"start": 4.99, "end": 4.99, "text": "Bye."}, {"start": 20.1, "end": 21, "text": "Next."}]);
        assert_eq!(
            placed(&s, &two),
            want(&[(135, 15, "Bye."), (153, 27, "Next.")])
        );
    }

    /// More lines than a clip has frames for: they share captions, none is lost.
    #[test]
    fn lines_a_clip_has_no_room_for_are_shown_together() {
        let many: Vec<Value> = (0..5)
            .map(|i| json!({"start": 0.1, "end": 0.1, "text": format!("w{i}")}))
            .collect();
        let got = placed(&json!(many), &[clip(10, 0, 4)]);
        assert!(
            got[0].0 >= 10 && got.last().is_some_and(|l| l.0 + l.1 == 14),
            "{got:?}"
        );
        assert_eq!(texts(&got).join(" "), "w0 w1 w2 w3 w4");
    }

    #[test]
    fn a_line_with_no_length_is_kept() {
        let l = lines(&[(1.0, 1.0, "Hi"), (3.0, 4.0, "There")]);
        assert_eq!(texts(&l), ["Hi", "There"]);
        assert!(l[0].1 >= 15, "{l:?}");
    }
}
