//! The ums in what is said: which words they are, language by language (a list the person can change, in the settings),
//! and where they stand among the words a speech model heard.
use std::collections::BTreeMap;

use axum::Json;
use axum::extract::State;
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::routes::{Body, Fields};
use crate::server::AppState;
use crate::settings::{Settings, load_settings, save_settings};

/// The words that are only a sound while one thinks. What is a word too ("like", "그", "este") is left to the person: a
/// list full of words that belong there helps nobody.
const LISTS: [(&str, &[&str]); 8] = [
    ("en", &["um", "uh", "uhm", "erm", "er", "hmm", "mm"]),
    ("ko", &["음", "어", "엄", "으음", "흠", "에"]),
    (
        "ja",
        &[
            "えー",
            "えーと",
            "えっと",
            "ええと",
            "あのー",
            "うーん",
            "んー",
        ],
    ),
    ("zh", &["嗯", "呃"]),
    ("es", &["eh", "em", "ehm", "mmm"]),
    ("pt", &["hum", "hm", "ahn", "hã"]),
    ("fr", &["euh", "heu", "hum", "hm"]),
    ("de", &["äh", "ähm", "öh", "öhm", "hm"]),
];

/// What Whisper is told was said just before, so that it writes the ums: a sentence with some in it (`{a}`, `{b}`, `{c}`: the
/// first of the list), each followed by dots. Tried in English and Korean against four other wordings.
const PROMPTS: [(&str, &str); 8] = [
    (
        "en",
        "{a}... so, {b}... I was, {a}... thinking, {b}... and then, {c}... yes.",
    ),
    (
        "ko",
        "{a}... 그러니까, {b}... 제가, {a}... 생각을 좀, {b}... 해 봤는데요, {c}... 네.",
    ),
    (
        "ja",
        "{a}… それで、{b}… 私は、{a}… 考えて、{b}… みたんですけど、{c}… はい。",
    ),
    (
        "zh",
        "{a}…… 那个，{b}…… 我，{a}…… 想了一下，{b}…… 然后，{c}…… 对。",
    ),
    (
        "es",
        "{a}... pues, {b}... yo estaba, {a}... pensando, {b}... y luego, {c}... sí.",
    ),
    (
        "pt",
        "{a}... então, {b}... eu estava, {a}... pensando, {b}... e depois, {c}... sim.",
    ),
    (
        "fr",
        "{a}... alors, {b}... j'étais, {a}... en train de penser, {b}... et puis, {c}... oui.",
    ),
    (
        "de",
        "{a}... also, {b}... ich habe, {a}... nachgedacht, {b}... und dann, {c}... ja.",
    ),
];

/// The commonest short words of the languages that share an alphabet, no word of one language's in another's, and none that
/// is another's um (Portuguese "um" is "a").
const COMMON: [(&str, &[&str]); 5] = [
    (
        "en",
        &[
            "the", "and", "is", "of", "to", "that", "you", "it", "this", "with", "are", "was",
        ],
    ),
    (
        "es",
        &[
            "el", "los", "y", "es", "pero", "una", "con", "muy", "lo", "del", "porque", "esto",
        ],
    ),
    (
        "pt",
        &[
            "não", "uma", "está", "os", "é", "com", "isso", "você", "mas", "eu", "do", "muito",
        ],
    ),
    (
        "fr",
        &[
            "le", "les", "et", "est", "je", "vous", "pas", "une", "dans", "ce", "qui", "des",
        ],
    ),
    (
        "de",
        &[
            "der", "und", "ist", "das", "ich", "nicht", "ein", "wir", "sie", "auf", "mit", "zu",
        ],
    ),
];

/// A place on the timeline where one of the list is said: the words `from..=to` of what was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    pub from: usize,
    pub to: usize,
}

/// Every language's list, the person's in place of ours.
pub fn lists(s: &Settings) -> BTreeMap<String, Vec<String>> {
    let ours = LISTS.iter().map(|(l, w)| {
        let w: Vec<String> = w.iter().map(|w| w.to_string()).collect();
        (l.to_string(), w)
    });
    ours.map(|(l, w)| match s.fillers.get(&l) {
        Some(own) => (l, own.clone()),
        None => (l, w),
    })
    .collect()
}

/// For each language what the model listens for: `{language: {words, prompt}}`. None for a language whose list is empty.
pub fn for_model(s: &Settings) -> Value {
    let lists = lists(s);
    let with = |(l, prompt): &(&str, &str)| {
        let words = lists.get(*l).filter(|w| !w.is_empty())?;
        let nth = |i: usize| words[i % words.len()].as_str();
        let mut said = prompt
            .replace("{a}", nth(0))
            .replace("{b}", nth(1))
            .replace("{c}", nth(2));
        if let Some(first) = said.chars().next() {
            said.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
        }
        Some((l.to_string(), json!({ "words": words, "prompt": said })))
    };
    Value::Object(PROMPTS.iter().filter_map(with).collect())
}

/// A word as it is compared: its letters in small ones, a drawn-out one once ("Ummm," is "um", "えーーと" is "えーと").
fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().filter(|c| c.is_alphanumeric()) {
        for c in c.to_lowercase() {
            if !out.ends_with(c) {
                out.push(c);
            }
        }
    }
    out
}

/// Where the words of `list` are said in `words` (in order; each with when it is said, in seconds). One of several words
/// ("you know") is said in one go; one that the model broke in parts ("え", "ー") is put together.
pub fn find(words: &[(f64, f64, String)], list: &[String]) -> Vec<Found> {
    let mut list: Vec<String> = list.iter().map(|w| plain(w)).collect();
    list.retain(|w| !w.is_empty());
    let longest = list.iter().map(String::len).max().unwrap_or(0);
    let said: Vec<String> = words.iter().map(|w| plain(&w.2)).collect();
    let mut out = vec![];
    let mut from = 0;
    while from < words.len() {
        let mut have = String::new();
        let mut hit = None;
        for to in from..words.len() {
            let goes_on = to == from || words[to].0 - words[to - 1].1 < 0.5;
            if !goes_on || (to == from && said[to].is_empty()) {
                break;
            }
            for c in said[to].chars() {
                if !have.ends_with(c) {
                    have.push(c);
                }
            }
            if have.len() > longest {
                break;
            }
            // Not the first part of a word: the next one has no space before it.
            let part = words
                .get(to + 1)
                .is_some_and(|n| goes_with(&words[to].2, &n.2));
            if !said[to].is_empty() && !part && list.contains(&have) {
                hit = Some(to);
            }
        }
        // Nor a later part of one.
        let part = from > 0 && goes_with(&words[from - 1].2, &words[from].2);
        match hit {
            Some(to) if !part => {
                out.push(Found { from, to });
                from = to + 1;
            }
            _ => from += 1,
        }
    }
    out
}

/// Whether the model broke one word in two there. In a script without spaces nobody can tell.
fn goes_with(one: &str, next: &str) -> bool {
    let (Some(a), Some(b)) = (one.chars().last(), next.chars().next()) else {
        return false;
    };
    a.is_alphanumeric() && b.is_alphanumeric() && !unspaced(a) && !unspaced(b)
}

fn kana(c: char) -> bool {
    matches!(u32::from(c), 0x3040..=0x30FF)
}
fn unspaced(c: char) -> bool {
    kana(c) || matches!(u32::from(c), 0x3400..=0x9FFF)
}

/// The language of what is said: by its letters, else by its commonest words. `None` when nothing tells.
pub fn language_of(words: &[(f64, f64, String)]) -> Option<&'static str> {
    let letters = || words.iter().flat_map(|w| w.2.chars());
    let count = |of: fn(char) -> bool| letters().filter(|c| of(*c)).count();
    let all = letters().filter(|c| c.is_alphabetic()).count();
    let (kana, han) = (count(kana), count(unspaced));
    let hangul = count(|c| matches!(u32::from(c), 0xAC00..=0xD7AF));
    // A name in another alphabet does not make another language of it.
    if hangul * 4 > all {
        return Some("ko");
    }
    if han * 4 > all && han > 0 {
        return Some(if kana * 10 > han { "ja" } else { "zh" });
    }
    let mut hits: Vec<(usize, &'static str)> = COMMON.iter().map(|(l, _)| (0, *l)).collect();
    for (_, _, w) in words {
        let w: String = w.chars().filter(|c| c.is_alphanumeric()).collect();
        let w = w.to_lowercase();
        for (i, (_, common)) in COMMON.iter().enumerate() {
            hits[i].0 += usize::from(common.contains(&w.as_str()));
        }
    }
    let best = hits.iter().max_by_key(|(n, _)| *n)?;
    (best.0 > 0).then_some(best.1)
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

/// `GET /api/audio/fillers` → `{lists: {language: [word]}, changed: [language]}`.
pub(crate) async fn get(State(app): State<AppState>) -> ApiResult<Json<Value>> {
    let home = app.home.clone();
    let s = blocking(move || load_settings(&home)).await?;
    Ok(Json(told(&s)))
}

fn told(s: &Settings) -> Value {
    json!({ "lists": lists(s), "changed": s.fillers.keys().collect::<Vec<_>>() })
}

/// `PUT /api/audio/fillers {language, words, actor?}` → the same; `words: null` puts ours back. The person's alone.
pub(crate) async fn put(State(app): State<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let by = f.opt_actor("actor")?;
    if by.is_some_and(|a| a.kind == ovs_project::ActorKind::Agent) {
        return Err(ApiError::forbidden(
            "Only the user changes this list. Name other words in the call.",
        ));
    }
    let language = f.str("language")?;
    if !LISTS.iter().any(|(l, _)| *l == language) {
        return Err(ApiError::invalid(format!(
            "language: {language} has no list"
        )));
    }
    let words = match f.raw("words") {
        None | Some(Value::Null) => None,
        Some(w) => {
            let bad = |_| ApiError::invalid("words: a list of words is required.");
            let w: Vec<String> = serde_json::from_value(w.clone()).map_err(bad)?;
            Some(tidy(w))
        }
    };
    let home = app.home.clone();
    let saved = blocking(move || -> std::io::Result<Settings> {
        let mut s = load_settings(&home);
        match words {
            Some(w) => s.fillers.insert(language, w),
            None => s.fillers.remove(&language),
        };
        save_settings(&home, &s)?;
        Ok(s)
    })
    .await?
    .map_err(|e| ApiError::internal(format!("could not save the words: {e}")))?;
    Ok(Json(told(&saved)))
}

/// As typed, each once, without what has no letter in it; two hundred at most.
pub(crate) fn tidy(words: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for w in words {
        let w = w.split_whitespace().collect::<Vec<_>>().join(" ");
        if !plain(&w).is_empty() && !out.contains(&w) && w.chars().count() <= 60 {
            out.push(w);
        }
    }
    out.truncate(200);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words as Whisper gives them, a space before each but the first; half a second apart, `|` a second more.
    fn said(text: &str) -> Vec<(f64, f64, String)> {
        let mut at = 0.0;
        let mut out: Vec<(f64, f64, String)> = vec![];
        for w in text.split(' ') {
            if w == "|" {
                at += 1.0;
                continue;
            }
            let space = if out.is_empty() { "" } else { " " };
            out.push((at, at + 0.4, format!("{space}{w}")));
            at += 0.5;
        }
        out
    }
    fn hits(words: &[(f64, f64, String)], list: &[&str]) -> Vec<(usize, usize)> {
        let list: Vec<String> = list.iter().map(|w| w.to_string()).collect();
        find(words, &list).iter().map(|f| (f.from, f.to)).collect()
    }
    fn ours(l: &str) -> Vec<&'static str> {
        LISTS.iter().find(|x| x.0 == l).unwrap().1.to_vec()
    }

    #[test]
    fn whole_words_only_however_they_are_written() {
        let w = said("Um, I went to the summer uh UHHH... museum, Ummm yes");
        assert_eq!(hits(&w, &ours("en")), [(0, 0), (6, 6), (7, 7), (9, 9)]);
        // "uh-huh" is a yes.
        assert_eq!(hits(&said("uh-huh I'm here"), &ours("en")), []);
        assert_eq!(
            hits(&said("음, 어 어제 으음 그거"), &ours("ko")),
            [(0, 0), (1, 1), (3, 3)]
        );
    }

    #[test]
    fn several_words_are_one_and_the_longest_wins() {
        let w = said("so you know what I | you | know");
        assert_eq!(hits(&w, &["you know"]), [(1, 2)]);
        assert_eq!(hits(&w, &["you", "you know"]), [(1, 2), (5, 5)]);
    }

    #[test]
    fn a_word_in_parts_is_put_together() {
        let parts = |p: &[&str]| -> Vec<(f64, f64, String)> {
            let at = |i: usize| i as f64 * 0.2;
            let part = |(i, w): (usize, &&str)| (at(i), at(i + 1), w.to_string());
            p.iter().enumerate().map(part).collect()
        };
        assert_eq!(
            hits(&parts(&["え", "ー", "と", "、", "今日", "は"]), &ours("ja")),
            [(0, 2)]
        );
        // The first half of "umbrella", and the last one of "hum".
        assert_eq!(hits(&parts(&[" um", "brella"]), &ours("en")), []);
        assert_eq!(hits(&parts(&[" alb", "um"]), &ours("en")), []);
    }

    #[test]
    fn the_language_is_guessed_from_what_is_said() {
        let is = |t: &str| language_of(&said(t));
        assert_eq!(is("um so the thing is that you see it"), Some("en"));
        assert_eq!(is("음 오늘은 YouTube 영상을 만들어요"), Some("ko"));
        assert_eq!(is("えーと 今日 は 映画 を 作ります"), Some("ja"));
        assert_eq!(is("嗯 今天 我们 做 一个 视频"), Some("zh"));
        assert_eq!(is("äh das ist nicht um die Ecke und ich"), Some("de"));
        assert_eq!(is("euh je ne sais pas vous est-ce"), Some("fr"));
        assert_eq!(is("eh pero es muy bueno y lo del coche"), Some("es"));
        assert_eq!(is("hum eu não sei mas você é um"), Some("pt"));
        // What is said while one thinks tells nothing.
        assert_eq!(is("um so um yeah uh"), None);
        assert_eq!(is("12 34"), None);
    }

    #[test]
    fn the_persons_list_takes_the_place_of_ours() {
        let mut s = Settings::default();
        assert_eq!(lists(&s)["en"][0], "um");
        s.fillers.insert(
            "en".into(),
            tidy(vec![
                " you  know ".into(),
                "um".into(),
                "um".into(),
                " , ".into(),
            ]),
        );
        assert_eq!(lists(&s)["en"], ["you know", "um"]);
        assert_eq!(lists(&s)["ko"][0], "음");
        // And in what the model is told.
        let told = for_model(&s);
        assert_eq!(
            told["en"]["prompt"],
            "You know... so, um... I was, you know... thinking, um... and then, you know... yes."
        );
        assert_eq!(told["en"]["words"], json!(["you know", "um"]));
        assert_eq!(told.as_object().unwrap().len(), LISTS.len());
        s.fillers.insert("ko".into(), vec![]);
        assert!(for_model(&s).get("ko").is_none());
    }
}
