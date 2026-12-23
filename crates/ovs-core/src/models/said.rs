//! What is said in the project's files: the words a speech model heard, kept in `media/words/<asset>.json`, and the search
//! in them over every file (spec: search in speech). The words are the file's own, in seconds from its start; the file they
//! were heard in is known by its size and its two ends, so another one under the same id does not get them.
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Query, State as AxState};
use axum::{Json, Router, routing::get};
use ovs_project::{Asset, AssetKind, State};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::errors::{ApiError, ApiResult};
use crate::import::resolve;
use crate::server::AppState;

/// Where they are kept, in the project's folder.
pub const WORDS_DIR: &str = "media/words";
/// `wordsOf` with this instead of a caption track: only what the file says, for the search.
pub const OF_FILE: &str = "file";
/// The same, and the model listens a second time for the ums that it leaves out (`ovs_engine/runners/ums.py`).
pub const WITH_UMS: &str = "ums";

/// Whether a request only listens: nothing goes on the timeline.
pub fn only_listens(words_of: Option<&str>) -> bool {
    matches!(words_of, Some(OF_FILE | WITH_UMS))
}

const VERSION: u32 = 1;
/// How much of each end of a file is read to know it again.
const EDGE: u64 = 64 * 1024;
/// A sentence ends at a pause this long, or once it is this long itself (seconds).
const PAUSE: f64 = 1.0;
const SENTENCE_MAX: f64 = 15.0;
/// What a part has before its first word and after its last one (seconds), as far as no other word is there.
const BEFORE: f64 = 0.25;
const AFTER: f64 = 0.35;

/// One line as the model heard it, in seconds of the file; `words` empty when it gave no times for them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub start: f64,
    pub end: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<(f64, f64, String)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Kept {
    version: u32,
    size: u64,
    modified: u64,
    edges: String,
    model: String,
    /// It listened for the ums too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ums: bool,
    lines: Vec<Line>,
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/media/said", get(said))
}

// --- keeping ----------------------------------------------------------------------------------------------------------

fn modified(m: &std::fs::Metadata) -> u64 {
    let since = |t: SystemTime| t.duration_since(UNIX_EPOCH).ok();
    m.modified()
        .ok()
        .and_then(since)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The hash of a file's first and last part.
fn edges(file: &Path, size: u64) -> std::io::Result<String> {
    let mut f = std::fs::File::open(file)?;
    let mut h = Sha256::new();
    let mut buf = Vec::new();
    f.by_ref().take(EDGE).read_to_end(&mut buf)?;
    h.update(&buf);
    if size > EDGE {
        buf.clear();
        f.seek(SeekFrom::Start(size - EDGE.min(size)))?;
        f.take(EDGE).read_to_end(&mut buf)?;
        h.update(&buf);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn words_file(dir: &Path, asset: &str) -> Option<PathBuf> {
    // An id is a name of its own, never a path.
    let plain = !asset.is_empty()
        && asset
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    plain.then(|| dir.join(WORDS_DIR).join(format!("{asset}.json")))
}

/// Keeps what a model heard in the file its request named (`inputs`), `ums` when it listened for those too. Blocking.
/// Words that cannot be kept are no reason to lose the captions they were heard for: it says so in the log.
pub fn keep(dir: &Path, inputs: &Map<String, Value>, lines: Vec<Line>, model: &str, ums: bool) {
    let named = |v: &Value| {
        Some((
            v["asset"].as_str()?.to_string(),
            v["path"].as_str()?.to_string(),
        ))
    };
    let Some((asset, path)) = inputs.values().find_map(named) else {
        return;
    };
    if let Err(e) = write(dir, &asset, &resolve(dir, &path), lines, model, ums) {
        eprintln!("warning: the words of {asset} are not kept for the search: {e}");
    }
}

fn write(
    dir: &Path,
    asset: &str,
    file: &Path,
    lines: Vec<Line>,
    model: &str,
    ums: bool,
) -> std::io::Result<()> {
    let to = words_file(dir, asset).ok_or_else(|| std::io::Error::other("no asset id"))?;
    let meta = std::fs::metadata(file)?;
    let kept = Kept {
        version: VERSION,
        size: meta.len(),
        modified: modified(&meta),
        edges: edges(file, meta.len())?,
        model: model.to_string(),
        ums,
        lines,
    };
    // Captions made afterwards by the same model, in the same language, know nothing new and lack the ums.
    let has_more = |old: &Kept| {
        let language = |k: &Kept| crate::fillers::language_of(&Flow::of(&k.lines).timed());
        (old.ums && !ums)
            && (old.version, old.size, &old.edges, &old.model)
                == (kept.version, kept.size, &kept.edges, &kept.model)
            && language(old) == language(&kept)
    };
    let old = std::fs::read(&to).ok();
    let old = old.and_then(|b| serde_json::from_slice::<Kept>(&b).ok());
    if old.as_ref().is_some_and(has_more) {
        return Ok(());
    }
    ovs_disk::write_whole(&to, serde_json::to_vec(&kept)?)
}

type Known = (SystemTime, u64, u64, Option<Arc<Flow>>);
/// The words files read already: each with when it was written, and the size and time of the file it is about then.
static READ: LazyLock<Mutex<HashMap<PathBuf, Known>>> = LazyLock::new(Mutex::default);

/// The words of `asset`, when they were heard in the file it is now. Blocking.
fn flow_of(dir: &Path, asset: &Asset) -> Option<Arc<Flow>> {
    let from = words_file(dir, &asset.id)?;
    let written = std::fs::metadata(&from).ok()?.modified().ok()?;
    let file = resolve(dir, &asset.path);
    let meta = std::fs::metadata(&file).ok()?;
    let (size, at) = (meta.len(), modified(&meta));
    if let Some((w, s, m, flow)) = READ.lock().unwrap().get(&from)
        && (*w, *s, *m) == (written, size, at)
    {
        return flow.clone();
    }
    let flow = std::fs::read(&from)
        .ok()
        .and_then(|b| serde_json::from_slice::<Kept>(&b).ok())
        .filter(|k| k.version == VERSION && k.size == size)
        // A copied project has other times, and the same files.
        .filter(|k| k.modified == at || edges(&file, size).is_ok_and(|e| e == k.edges))
        .map(|k| {
            Arc::new(Flow {
                ums: k.ums,
                ..Flow::of(&k.lines)
            })
        });
    let mut read = READ.lock().unwrap();
    // Only what is open now: files of projects closed long ago are read again if need be.
    if read.len() > 2000 {
        read.clear();
    }
    read.insert(from, (written, size, at, flow.clone()));
    flow
}

/// Words as `(start, end, text)`, in seconds of their file.
pub type Timed = Vec<(f64, f64, String)>;

/// Each word of `asset`, in order; lines whose words have no times are
/// left out. And whether it was listened to for its ums. None when nobody has listened to the file it is now. Blocking.
pub fn words_of(dir: &Path, asset: &Asset) -> Option<(Timed, bool)> {
    let flow = flow_of(dir, asset)?;
    Some((flow.timed(), flow.ums))
}

// --- finding ----------------------------------------------------------------------------------------------------------

/// A word, or a whole line whose words have no times.
#[derive(Debug, Clone)]
struct Unit {
    start: f64,
    end: f64,
    /// With the space before it, where there is one.
    text: String,
    first_of_line: bool,
    /// A whole line: its words have no times of their own.
    whole: bool,
}

/// One letter as the search sees it: which unit it is in, and where in its text (bytes).
#[derive(Debug, Clone, Copy)]
struct Letter {
    c: char,
    unit: usize,
    from: usize,
    to: usize,
    /// A word begins with it (or it may stand for one: Korean, Chinese, Japanese, Thai).
    begins: bool,
}

/// All a file says, in one line.
#[derive(Debug)]
pub struct Flow {
    units: Vec<Unit>,
    letters: Vec<Letter>,
    punctuated: bool,
    /// It was listened to for the ums too.
    ums: bool,
}

/// A place where the words are said: the sentence in three parts, and seconds of the file.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    /// When the found words are said.
    pub start_sec: f64,
    pub end_sec: f64,
    pub before: String,
    pub found: String,
    pub after: String,
    /// The part for the timeline: the sentence and a little room, cutting no word.
    pub in_sec: f64,
    pub out_sec: f64,
}

/// Scripts whose words are not set apart, or carry their endings with them (Korean).
fn runs_on(c: char) -> bool {
    matches!(u32::from(c), 0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1100..=0x11FF | 0x1780..=0x17FF
        | 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF)
}

/// The letters of a text that count, in small ones, each with its place in it.
fn letters(text: &str) -> impl Iterator<Item = (char, usize, usize)> + '_ {
    text.char_indices()
        .filter(|(_, c)| c.is_alphanumeric())
        .flat_map(|(i, c)| c.to_lowercase().map(move |l| (l, i, i + c.len_utf8())))
}

fn ends_sentence(text: &str) -> bool {
    text.trim_end()
        .trim_end_matches(['"', '\'', '”', '’', ')', '」', '』', '»'])
        .ends_with(['.', '!', '?', '…', '。', '！', '？', '؟', '।'])
}

impl Flow {
    pub fn of(lines: &[Line]) -> Flow {
        let mut units: Vec<Unit> = Vec::new();
        for l in lines {
            let whole = [(l.start, l.end, l.text.clone())];
            let words = if l.words.is_empty() {
                &whole[..]
            } else {
                &l.words[..]
            };
            for (i, (start, end, text)) in words.iter().enumerate() {
                let space = i == 0 && !units.is_empty() && !text.starts_with(' ');
                units.push(Unit {
                    start: *start,
                    end: end.max(*start),
                    text: format!("{}{text}", if space { " " } else { "" }),
                    first_of_line: i == 0,
                    whole: l.words.is_empty(),
                });
            }
        }
        let mut all = Vec::new();
        for (unit, u) in units.iter().enumerate() {
            // Where the last letter ended: one right after it goes on with its word.
            let mut last = usize::MAX;
            for (c, from, to) in letters(&u.text) {
                // Two small letters of one capital share a place.
                let goes_on = last == from || last == to;
                // `don't` is one word.
                let joined =
                    last != usize::MAX && last < from && matches!(&u.text[last..from], "'" | "’");
                // A model may break a word in two: the second has no space before it.
                let split = last == usize::MAX
                    && unit > 0
                    && from == 0
                    && units[unit - 1].text.ends_with(char::is_alphanumeric);
                let begins = runs_on(c) || !(goes_on || joined || split);
                all.push(Letter {
                    c,
                    unit,
                    from,
                    to,
                    begins,
                });
                last = to;
            }
        }
        let punctuated = units.iter().any(|u| ends_sentence(&u.text));
        Flow {
            units,
            letters: all,
            punctuated,
            ums: false,
        }
    }

    /// The words that have times of their own.
    fn timed(&self) -> Vec<(f64, f64, String)> {
        let timed = self.units.iter().filter(|u| !u.whole);
        timed.map(|u| (u.start, u.end, u.text.clone())).collect()
    }

    /// Every place the words are said, in order.
    pub fn find(&self, words: &str) -> Vec<Place> {
        let want: Vec<char> = letters(words).map(|(c, _, _)| c).collect();
        let mut out = Vec::new();
        let mut i = 0;
        while !want.is_empty() && i + want.len() <= self.letters.len() {
            let here = &self.letters[i..i + want.len()];
            if here[0].begins && here.iter().zip(&want).all(|(l, w)| l.c == *w) {
                out.push(self.place(here[0], here[want.len() - 1]));
                i += want.len();
            } else {
                i += 1;
            }
        }
        out
    }

    /// The units of the sentence round units `a..=b`.
    fn sentence(&self, mut a: usize, mut b: usize) -> (usize, usize) {
        let u = &self.units;
        // Whether a sentence goes on from one unit to the next.
        let on = |i: usize| {
            u[i + 1].start - u[i].end < PAUSE
                && if self.punctuated {
                    !ends_sentence(&u[i].text)
                } else {
                    !u[i + 1].first_of_line
                }
        };
        // A word more on each side in turn, so that of a long one the found words are in the middle.
        loop {
            let was = (a, b);
            if a > 0 && on(a - 1) && u[b].end - u[a - 1].start <= SENTENCE_MAX {
                a -= 1;
            }
            if b + 1 < u.len() && on(b) && u[b + 1].end - u[a].start <= SENTENCE_MAX {
                b += 1;
            }
            if was == (a, b) {
                return was;
            }
        }
    }

    fn place(&self, first: Letter, last: Letter) -> Place {
        let u = &self.units;
        let (a, b) = self.sentence(first.unit, last.unit);
        let mut text = String::new();
        let mut found = 0..0;
        for (i, unit) in u.iter().enumerate().take(b + 1).skip(a) {
            if i == first.unit {
                found.start = text.len() + first.from;
            }
            if i == last.unit {
                found.end = text.len() + last.to;
            }
            text.push_str(&unit.text);
        }
        // In a line without word times: by its letters.
        let timed = |l: Letter, at: usize| {
            let x = &u[l.unit];
            let part = at as f64 / x.text.len().max(1) as f64;
            x.whole.then_some(x.start + (x.end - x.start) * part)
        };
        let ms = |s: f64| (s * 1000.0).round() / 1000.0;
        // Another word may begin before the last one has ended: the part then holds to its own.
        let free_from = if a > 0 { u[a - 1].end } else { 0.0 };
        let free_to = u.get(b + 1).map_or(f64::INFINITY, |x| x.start);
        let end = u[a..=b].iter().map(|x| x.end).fold(0.0, f64::max);
        Place {
            start_sec: ms(timed(first, first.from).unwrap_or(u[first.unit].start)),
            end_sec: ms(timed(last, last.to).unwrap_or(u[last.unit].end)),
            before: text[..found.start].trim_start().to_string(),
            found: text[found.clone()].to_string(),
            after: text[found.end..].trim_end().to_string(),
            in_sec: ms((u[a].start - BEFORE)
                .max(free_from)
                .min(u[a].start)
                .max(0.0)),
            out_sec: ms((end + AFTER).min(free_to).max(end)),
        }
    }
}

// --- asking -----------------------------------------------------------------------------------------------------------

#[derive(Deserialize)]
struct Ask {
    #[serde(default)]
    q: String,
    limit: Option<usize>,
}

/// Whether the search counts it as a file somebody may speak in.
pub(crate) fn speaks(a: &Asset) -> bool {
    a.role.is_none() && (a.kind == AssetKind::Audio || a.has_audio)
}

/// The places in every file, by file name, at most `limit` of them; how many there are; the files that can be heard and
/// have no words. Blocking.
fn search(dir: &Path, state: &State, q: &str, limit: usize) -> Value {
    let name = |a: &Asset| {
        a.path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&a.path)
            .to_string()
    };
    let mut assets: Vec<&Asset> = state
        .project
        .assets
        .values()
        .filter(|a| speaks(a))
        .collect();
    assets.sort_by_cached_key(|a| (name(a).to_lowercase(), a.id.clone()));
    let (mut found, mut total, mut without) = (vec![], 0, vec![]);
    for a in assets {
        if !resolve(dir, &a.path).is_file() {
            continue;
        }
        let Some(flow) = flow_of(dir, a) else {
            without.push(json!(a.id));
            continue;
        };
        let length = a.duration_frames as f64 / state.project.fps;
        for mut p in flow.find(q) {
            total += 1;
            if found.len() < limit {
                if length > 0.0 {
                    p.out_sec = p.out_sec.min((length * 1000.0).floor() / 1000.0);
                }
                let mut v = json!(p);
                v["asset"] = json!(a.id);
                v["name"] = json!(name(a));
                found.push(v);
            }
        }
    }
    json!({ "found": found, "total": total, "withoutWords": without })
}

/// `GET /api/media/said?q=&limit=` → `{found: [{asset, name, startSec, endSec, before, found, after, inSec, outSec}],
/// total, withoutWords: [asset]}`. Without `q`: only which files have no words.
async fn said(AxState(app): AxState<AppState>, Query(ask): Query<Ask>) -> ApiResult<Json<Value>> {
    let (dir, state) = app.svc.require()?;
    let limit = ask.limit.unwrap_or(100).clamp(1, 500);
    tokio::task::spawn_blocking(move || Json(search(&dir, &state, &ask.q, limit)))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line of words, each half a second long, from `at`; `|` between words is a pause of two seconds.
    fn line(at: f64, text: &str) -> Line {
        let mut t = at;
        let mut words = vec![];
        for w in text.split(' ') {
            if w == "|" {
                t += 2.0;
                continue;
            }
            let space = if words.is_empty() { "" } else { " " };
            words.push((t, t + 0.4, format!("{space}{w}")));
            t += 0.5;
        }
        Line {
            start: at,
            end: words.last().map_or(at, |w| w.1),
            text: words.iter().map(|w| w.2.as_str()).collect(),
            words,
        }
    }

    fn said(p: &Place) -> (&str, &str, &str) {
        (&p.before, &p.found, &p.after)
    }

    #[test]
    fn finds_a_phrase_with_its_sentence_and_the_part_that_cuts_no_word() {
        let f = Flow::of(&[line(1.0, "Hello there. We don't open the door. Not today.")]);
        let p = f.find("OPEN the, doo");
        assert_eq!(p.len(), 1);
        assert_eq!(said(&p[0]), ("We don't ", "open the doo", "r."));
        // Words of half a second from 1 s: `open` is the fifth, `door.` the seventh.
        assert_eq!((p[0].start_sec, p[0].end_sec), (3.0, 4.4));
        // `there.` ends at 1.9 and `Not` begins at 4.5: the part stays between them.
        assert_eq!((p[0].in_sec, p[0].out_sec), (1.9, 4.5));
    }

    #[test]
    fn begins_at_a_word_and_may_stop_inside_one() {
        let f = Flow::of(&[line(0.0, "The therapist said other things.")]);
        assert_eq!(f.find("the").len(), 2);
        assert_eq!(f.find("rapist").len(), 0);
        assert_eq!(f.find("").len(), 0);
        assert_eq!(f.find(" ,. ").len(), 0);
        // One word, whatever joins it.
        let d = Flow::of(&[line(0.0, "I can't re-open it")]);
        assert_eq!((d.find("cant").len(), d.find("open").len()), (1, 1));
        assert_eq!(d.find("t re").len(), 0);
    }

    #[test]
    fn korean_and_japanese_are_found_inside_a_word_and_with_other_spaces() {
        let f = Flow::of(&[line(0.0, "오늘은 문을 열어 주세요")]);
        assert_eq!(
            said(&f.find("열어주세요")[0]),
            ("오늘은 문을 ", "열어 주세요", "")
        );
        assert_eq!(
            said(&f.find("늘은")[0]),
            ("오", "늘은", " 문을 열어 주세요")
        );
        // Words that come without spaces.
        let mut l = line(0.0, "x");
        l.words = vec![(0.0, 0.5, "扉を".into()), (0.5, 1.0, "開けて。".into())];
        l.text = "扉を開けて。".into();
        assert_eq!(
            said(&Flow::of(&[l]).find("を開")[0]),
            ("扉", "を開", "けて。")
        );
    }

    #[test]
    fn a_phrase_runs_over_the_models_line_and_a_sentence_ends_at_a_pause() {
        let f = Flow::of(&[line(0.0, "Open the"), line(1.0, "door now. | Then go")]);
        let p = &f.find("the door")[0];
        assert_eq!(said(p), ("Open ", "the door", " now."));
        assert_eq!((p.in_sec, p.out_sec), (0.0, 2.25));
        assert_eq!(said(&f.find("then")[0]), ("", "Then", " go"));
    }

    #[test]
    fn without_punctuation_a_line_is_the_sentence() {
        let f = Flow::of(&[
            line(0.0, "open the door"),
            line(1.5, "and go in"),
            line(3.0, "at once"),
        ]);
        assert_eq!(said(&f.find("go")[0]), ("and ", "go", " in"));
        assert_eq!(
            said(&f.find("door and")[0]),
            ("open the ", "door and", " go in")
        );
    }

    #[test]
    fn a_line_without_word_times_is_whole_and_the_place_is_by_its_letters() {
        let l = Line {
            start: 10.0,
            end: 20.0,
            text: "abcd efghi".into(),
            words: vec![],
        };
        let p = &Flow::of(&[l]).find("efghi")[0];
        assert_eq!(said(p), ("abcd ", "efghi", ""));
        assert_eq!((p.start_sec, p.end_sec), (15.0, 20.0));
        assert_eq!((p.in_sec, p.out_sec), (9.75, 20.35));
    }

    #[test]
    fn a_long_talk_without_a_pause_gives_a_short_part() {
        let text = vec!["word"; 200].join(" ") + ".";
        let f = Flow::of(&[line(0.0, &text)]);
        let p = &f.find("word")[100];
        assert!(p.out_sec - p.in_sec < SENTENCE_MAX + 1.0, "{p:?}");
        // With what is said before and after it.
        assert!(p.in_sec < p.start_sec - 5.0, "{p:?}");
        assert!(p.end_sec + 5.0 < p.out_sec, "{p:?}");
    }

    fn asset(id: &str, path: &str) -> Asset {
        serde_json::from_value(json!({
            "id": id, "path": path, "kind": "audio", "durationFrames": 300, "srcFps": null, "width": null,
            "height": null, "hasAudio": true, "vfr": false, "proxy": null, "meta": {}
        }))
        .unwrap()
    }

    #[test]
    fn words_belong_to_the_file_they_were_heard_in() {
        let name = format!("ovs-said-{}", crate::jobs::random_uuid());
        let temp = ovs_media::TempDir::at(std::env::temp_dir().join(name)).unwrap();
        let dir = temp.path();
        std::fs::create_dir_all(dir.join("media")).unwrap();
        let file = dir.join("media/한 글.wav");
        std::fs::write(&file, vec![7u8; 200_000]).unwrap();
        let a = asset("a-1", "media/한 글.wav");
        assert!(flow_of(dir, &a).is_none());
        let inputs = json!({ "audio": { "asset": "a-1", "path": file } });
        let lines = vec![line(0.0, "Hello there.")];
        keep(dir, inputs.as_object().unwrap(), lines, "Whisper", false);
        assert_eq!(flow_of(dir, &a).unwrap().find("there").len(), 1);
        let words = vec![
            (0.0, 0.4, "Hello".to_string()),
            (0.5, 0.9, " there.".into()),
        ];
        assert_eq!(words_of(dir, &a), Some((words, false)));
        // Once it was heard for the ums, captions by the same model take them away no more; another model's words, or
        // another language's, do.
        let say = |text: &str, model: &str, ums: bool| {
            let lines = vec![line(0.0, text)];
            keep(dir, inputs.as_object().unwrap(), lines, model, ums);
            let (words, ums) = words_of(dir, &a).unwrap();
            (words.len(), ums)
        };
        assert_eq!(say("Um this is the one.", "Whisper", true), (5, true));
        assert_eq!(say("This is the one.", "Whisper", false), (5, true));
        assert_eq!(say("이것은 하나예요.", "Whisper", false), (2, false));
        assert_eq!(say("음 이것은 하나예요.", "Whisper", true), (3, true));
        assert_eq!(say("이것은 하나예요.", "Other", false), (2, false));
        // The same file at another time (a copied project).
        std::fs::write(&file, vec![7u8; 200_000]).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1_000_000))
            .unwrap();
        assert!(flow_of(dir, &a).is_some());
        // Another one of the same size.
        std::fs::write(&file, vec![8u8; 200_000]).unwrap();
        assert!(flow_of(dir, &a).is_none());
        // Never outside the folder.
        assert!(words_file(dir, "../x").is_none());
        // A damaged one counts as none.
        std::fs::write(dir.join(WORDS_DIR).join("a-1.json"), "{").unwrap();
        assert!(flow_of(dir, &a).is_none());
    }
}
