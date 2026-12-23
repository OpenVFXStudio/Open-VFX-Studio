//! What a model's makers wrote about using it, whole: the model card, the prompting and usage guides beside it, and
//! those of the GitHub repository the card links to. An agent's own web reader often answers with a summary, and notes
//! written from one were thin; here a document comes as it stands, in numbered parts, and OVS knows which were given:
//! notes saved before the last part carry what is missing ([`Checked`]). Only huggingface.co and GitHub are read.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use super::hub::{self, HF, HUB_TIMEOUT};
use super::notes::Notes;
use crate::agent_install::Fetch;

const GITHUB_RAW: &str = "https://raw.githubusercontent.com";
/// The most characters of one part (an agent's client cuts a longer answer), and of one document.
const PART: usize = 16_000;
const MOST: usize = 480_000;
/// The most documents of one repository, and documents kept in memory.
const LISTED: usize = 12;
const HELD: usize = 200;
/// A card shorter than this says to look elsewhere: the GitHub page is then needed too.
const SHORT_CARD: usize = 1_500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Doc {
    pub url: String,
    pub title: String,
    /// Notes are whole only when it was read to its end.
    pub needed: bool,
}

/// Which of the needed documents were given whole when the notes were saved. OVS writes it, never the agent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checked {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub whole: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<Missing>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Missing {
    pub url: String,
    /// The parts that were not given; empty: it was never opened.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<usize>,
}

struct Held {
    parts: Vec<String>,
    given: BTreeSet<usize>,
}

/// The documents read since OVS started, and what each repository has.
#[derive(Default)]
pub struct Shelf {
    held: Mutex<HashMap<String, Held>>,
    lists: Mutex<HashMap<String, Vec<Doc>>>,
}

/// One part of a document as it is given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Given {
    pub url: String,
    pub part: usize,
    pub parts: usize,
    pub text: String,
    /// The parts of it not given yet.
    pub left: Vec<usize>,
}

/// Whether OVS reads `url`: a text file of a repository on Hugging Face or GitHub.
fn allowed(url: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(url) else {
        return false;
    };
    let plain = u.scheme() == "https"
        && u.port().is_none()
        && u.username().is_empty()
        && u.password().is_none()
        && u.query().is_none();
    let path: Vec<&str> = u.path().trim_start_matches('/').split('/').collect();
    let there = match u.host_str() {
        Some("huggingface.co") => path.len() > 4 && path[2] == "raw",
        Some("raw.githubusercontent.com") => path.len() > 3,
        _ => false,
    };
    plain && there && is_text(u.path())
}

fn is_text(path: &str) -> bool {
    let p = path.to_lowercase();
    [".md", ".markdown", ".txt", ".rst"]
        .iter()
        .any(|e| p.ends_with(e))
}

/// A page as a person links to it, as the address of its text.
fn raw_of(url: &str) -> String {
    let url = url.split(['#', '?']).next().unwrap_or(url);
    if let Some(rest) = url.strip_prefix("https://github.com/") {
        return format!("{GITHUB_RAW}/{}", rest.replacen("/blob/", "/", 1));
    }
    if url.starts_with(HF) {
        return url
            .replacen("/blob/", "/raw/", 1)
            .replacen("/resolve/", "/raw/", 1);
    }
    url.to_string()
}

const LANGUAGES: [&str; 12] = [
    "zh", "cn", "chs", "ja", "jp", "ko", "kr", "es", "fr", "de", "ru", "pt",
];

/// The words of a path in lower case, without its ending.
fn words(path: &str) -> Vec<String> {
    let p = path.to_lowercase();
    let stem = p.rsplit_once('.').map_or(p.as_str(), |(s, _)| s);
    stem.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether a file beside the card speaks of using the model, and whether it is needed.
fn speaks_of_use(path: &str) -> Option<bool> {
    let w = words(path);
    let has = |list: &[&str]| w.iter().any(|w| list.iter().any(|l| w.starts_with(l)));
    if !is_text(path)
        || has(&[
            "train",
            "finetun",
            "contribut",
            "deploy",
            "install",
            "licen",
            "changelog",
            "test",
            "thirdparty",
            "requirement",
            "vendor",
        ])
    {
        return None;
    }
    if has(&["prompt", "guide", "usage", "cookbook"]) {
        Some(true)
    } else if has(&["example", "tutorial", "howto", "quickstart"]) {
        Some(false)
    } else {
        None
    }
}

/// The files of a repository worth reading, a translation left out where the same stands in English or without a
/// language.
fn chosen(files: &[(String, u64)]) -> Vec<(String, bool)> {
    let mut by: BTreeMap<Vec<String>, Vec<(u8, &str, bool)>> = BTreeMap::new();
    for (path, size) in files {
        let Some(needed) = speaks_of_use(path) else {
            continue;
        };
        if *size > 4 * MOST as u64 {
            continue;
        }
        let w = words(path);
        let foreign = w.iter().any(|w| LANGUAGES.contains(&w.as_str()));
        let english = w.iter().any(|w| w == "en");
        let same = w
            .into_iter()
            .filter(|w| w != "en" && !LANGUAGES.contains(&w.as_str()))
            .collect();
        let rank = if english { 0 } else { 1 + u8::from(foreign) };
        by.entry(same).or_default().push((rank, path, needed));
    }
    let mut out: Vec<(String, bool)> = by
        .into_values()
        .filter_map(|v| v.into_iter().min())
        .map(|(_, p, needed)| (p.to_string(), needed))
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.truncate(LISTED);
    out
}

/// The GitHub repository a card is about: the first it links to that is not a library's.
fn github_of(card: &str) -> Option<(String, String)> {
    card.match_indices("github.com/").find_map(|(i, m)| {
        let rest = &card[i + m.len()..];
        let ok = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        let mut it = rest.split('/');
        let owner = it.next().filter(|o| !o.is_empty() && o.chars().all(ok))?;
        let name = it.next()?;
        let name: String = name.chars().take_while(|c| ok(*c)).collect();
        let name = name.trim_end_matches('.').trim_end_matches(".git");
        let library = ["huggingface", "comfyanonymous", "comfy-org", "ggml-org"];
        (!name.is_empty() && !library.contains(&owner.to_lowercase().as_str()))
            .then(|| (owner.to_string(), name.to_string()))
    })
}

/// `text` in pieces of at most [`PART`] characters, cut between lines where it can be: put together they are `text`.
fn parts_of(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut n = 0;
    for line in text.split_inclusive('\n') {
        let len = line.chars().count();
        if n > 0 && n + len > PART {
            out.push(String::new());
            n = 0;
        }
        if len <= PART {
            out.last_mut().unwrap().push_str(line);
            n += len;
            continue;
        }
        for c in line.chars() {
            if n == PART {
                out.push(String::new());
                n = 0;
            }
            out.last_mut().unwrap().push(c);
            n += 1;
        }
    }
    out
}

/// Letters and digits only: a quotation is the same whatever its spaces, line ends and escapes.
fn bare(s: &str) -> String {
    s.replace("\\n", " ")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl Shelf {
    fn has(&self, url: &str) -> bool {
        self.held.lock().unwrap().contains_key(url)
    }

    fn put(&self, url: &str, text: &str) {
        let mut cut: String = text.chars().take(MOST).collect();
        if cut.len() < text.len() {
            cut.push_str("\n[OVS stops here: the document goes on at its address.]\n");
        }
        let text = cut;
        let mut held = self.held.lock().unwrap();
        if held.len() >= HELD {
            held.clear();
        }
        held.entry(url.to_string()).or_insert_with(|| Held {
            parts: parts_of(&text),
            given: BTreeSet::new(),
        });
    }

    fn give(&self, url: &str, part: usize) -> Result<Given, String> {
        let mut held = self.held.lock().unwrap();
        let h = held.get_mut(url).ok_or("it is not here any more")?;
        let n = h.parts.len();
        let text = (part.checked_sub(1).and_then(|i| h.parts.get(i)))
            .ok_or_else(|| format!("it has parts 1 to {n}, no part {part}"))?
            .clone();
        h.given.insert(part);
        let left = (1..=n).filter(|p| !h.given.contains(p)).collect();
        Ok(Given {
            url: url.to_string(),
            part,
            parts: n,
            text,
            left,
        })
    }

    fn length(&self, url: &str) -> usize {
        let held = self.held.lock().unwrap();
        held.get(url)
            .map_or(0, |h| h.parts.iter().map(|p| p.chars().count()).sum())
    }

    /// The parts of `url` not given yet; None: never opened.
    fn left(&self, url: &str) -> Option<Vec<usize>> {
        let held = self.held.lock().unwrap();
        let h = held.get(url).filter(|h| !h.given.is_empty())?;
        Some(
            (1..=h.parts.len())
                .filter(|p| !h.given.contains(p))
                .collect(),
        )
    }

    /// What of `docs` was read whole, with what the notes had before.
    fn checked(&self, docs: &[Doc], before: Option<&Checked>) -> Checked {
        let mut out = Checked::default();
        for d in docs.iter().filter(|d| d.needed) {
            let was = before.is_some_and(|b| b.whole.contains(&d.url));
            match self.left(&d.url) {
                Some(left) if left.is_empty() => out.whole.push(d.url.clone()),
                _ if was => out.whole.push(d.url.clone()),
                left => out.missing.push(Missing {
                    url: d.url.clone(),
                    parts: left.unwrap_or_default(),
                }),
            }
        }
        out
    }

    /// The examples (from 0) with a longer text that stands in none of the documents given.
    fn not_quoted(&self, notes: &Notes) -> Vec<usize> {
        let held = self.held.lock().unwrap();
        let all: Vec<String> = held
            .values()
            .filter(|h| !h.given.is_empty())
            .map(|h| bare(&h.parts.concat()))
            .collect();
        let longest = |e: &super::notes::Example| {
            let texts = e.inputs.values().filter_map(serde_json::Value::as_str);
            texts.map(bare).max_by_key(String::len).unwrap_or_default()
        };
        (notes.examples.iter().enumerate())
            .filter(|(_, e)| {
                let t = longest(e);
                let own =
                    (e.source.as_deref()).is_some_and(|s| s.to_lowercase().contains("tried here"));
                !own && t.chars().count() >= 30 && !all.iter().any(|d| d.contains(&t))
            })
            .map(|(i, _)| i)
            .collect()
    }
}

/// `url` as text, with the user's Hugging Face account for a repository that asks for one.
async fn text(m: &super::Models, url: &str) -> Result<String, String> {
    if !allowed(url) {
        return Err(format!(
            "OVS reads text files on huggingface.co and GitHub only, not {url}. Read another page yourself: ask for its \
             whole text, never a summary."
        ));
    }
    let (fetch, secrets, at) = (m.fetch.clone(), m.secrets(), url.to_string());
    let got = tokio::task::spawn_blocking(move || {
        fetch.get(&at).or_else(|e| {
            // The token goes to Hugging Face only.
            let token = (secrets.filter(|_| at.starts_with(&format!("{HF}/"))))
                .and_then(|s| {
                    crate::accounts::oauth::fresh_hf_token_result(s.as_ref(), fetch.as_ref()).ok()
                })
                .flatten();
            match token {
                Some(t) => fetch.get_bearer(&at, &t),
                None => Err(e),
            }
        })
    });
    let got = tokio::time::timeout(HUB_TIMEOUT, got)
        .await
        .map_err(|_| format!("{url} did not answer in time"))?
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{url} could not be read: {e}"))?;
    Ok(String::from_utf8_lossy(&got).into_owned())
}

async fn github_files(
    fetch: Arc<dyn Fetch>,
    owner: &str,
    name: &str,
) -> Option<Vec<(String, u64)>> {
    let url = format!("https://api.github.com/repos/{owner}/{name}/git/trees/HEAD?recursive=1");
    let got = tokio::task::spawn_blocking(move || fetch.get(&url));
    let got = match tokio::time::timeout(HUB_TIMEOUT, got).await {
        Ok(Ok(Ok(b))) => serde_json::from_slice(&b).unwrap_or(serde_json::Value::Null),
        _ => serde_json::Value::Null,
    };
    let files = got["tree"].as_array()?.iter();
    let files = files
        .filter(|f| f["type"] == "blob")
        .filter_map(|f| {
            Some((
                f["path"].as_str()?.to_string(),
                f["size"].as_u64().unwrap_or(0),
            ))
        })
        .collect();
    Some(files)
}

impl super::Models {
    /// What the makers of `repo` wrote: its own card and guides, those of the model it was made from, and those on the
    /// GitHub page the card links to.
    pub async fn documents(&self, repo: &str) -> Result<Vec<Doc>, String> {
        if let Some(d) = self.shelf.lists.lock().unwrap().get(repo) {
            return Ok(d.clone());
        }
        let mut docs: Vec<Doc> = Vec::new();
        let mut card = String::new();
        let mut at = repo.to_string();
        // A smaller version, then the one it was made from.
        for _ in 0..3 {
            let r = match hub::repo(self.fetch.clone(), &at).await {
                Ok(r) => r,
                Err(e) if docs.is_empty() => return Err(e),
                Err(_) => break,
            };
            if r.files.iter().any(|(p, _)| p == "README.md") {
                let url = format!("{HF}/{at}/raw/main/README.md");
                if !self.shelf.has(&url)
                    && let Ok(t) = text(self, &url).await
                {
                    self.shelf.put(&url, &t);
                }
                card = self.whole_text(&url);
                docs.push(Doc {
                    url,
                    title: format!("{at}: model card"),
                    needed: true,
                });
            }
            for (path, needed) in chosen(&r.files) {
                docs.push(Doc {
                    url: format!("{HF}/{at}/raw/main/{path}"),
                    title: format!("{at}: {path}"),
                    needed,
                });
            }
            match r.model.base_model.as_slice() {
                [base] if *base != at && super::store::plain_repo(base) => at = base.clone(),
                _ => break,
            }
        }
        // Asked again next time when GitHub did not answer.
        let mut all = true;
        if let Some((owner, name)) = github_of(&card) {
            let files = github_files(self.fetch.clone(), &owner, &name).await;
            all = files.is_some();
            let files = files.unwrap_or_default();
            let raw = |p: &str| format!("{GITHUB_RAW}/{owner}/{name}/HEAD/{p}");
            if let Some((p, _)) = files
                .iter()
                .find(|(p, _)| p.eq_ignore_ascii_case("readme.md"))
            {
                docs.push(Doc {
                    url: raw(p),
                    title: format!("GitHub {owner}/{name}: {p}"),
                    needed: card.chars().count() < SHORT_CARD,
                });
            }
            for (path, needed) in chosen(&files) {
                // The same guide stands beside the weights often.
                let file = path.rsplit('/').next().unwrap_or(&path);
                if !docs.iter().any(|d| d.url.ends_with(&format!("/{file}"))) {
                    docs.push(Doc {
                        url: raw(&path),
                        title: format!("GitHub {owner}/{name}: {path}"),
                        needed,
                    });
                }
            }
        }
        if all {
            let mut lists = self.shelf.lists.lock().unwrap();
            lists.insert(repo.to_string(), docs.clone());
        }
        Ok(docs)
    }

    fn whole_text(&self, url: &str) -> String {
        let held = self.shelf.held.lock().unwrap();
        held.get(url).map_or(String::new(), |h| h.parts.concat())
    }

    /// Part `part` (from 1) of the document at `url`, as it stands.
    pub async fn document(&self, url: &str, part: usize) -> Result<Given, String> {
        let url = raw_of(url);
        if !self.shelf.has(&url) {
            let t = text(self, &url).await?;
            self.shelf.put(&url, &t);
        }
        self.shelf.give(&url, part)
    }

    /// How a list of documents goes to an agent: with each one's length where it is known and the parts left.
    pub fn shown(&self, docs: &[Doc]) -> Vec<serde_json::Value> {
        docs.iter()
            .map(|d| {
                let mut v = serde_json::json!(d);
                if self.shelf.has(&d.url) {
                    v["characters"] = self.shelf.length(&d.url).into();
                }
                if let Some(left) = self.shelf.left(&d.url) {
                    v["left"] = serde_json::json!(left);
                }
                v
            })
            .collect()
    }

    /// `notes` with what OVS knows of the reading behind them, and the examples that stand in no document given.
    /// `repo`: the makers' repository; None for a model that comes from none. When Hugging Face cannot be asked the notes
    /// are kept as unchecked.
    pub async fn check_notes(&self, repo: Option<&str>, mut notes: Notes) -> (Notes, Vec<usize>) {
        let before = notes.checked.take();
        if notes == Notes::default() {
            return (notes, vec![]);
        }
        notes.checked = match repo {
            None => Some(Checked::default()),
            Some(r) => match self.documents(r).await {
                Ok(docs) => Some(self.shelf.checked(&docs, before.as_ref())),
                Err(_) => before,
            },
        };
        // Judged once all was read: it may stand in the part that was not.
        let whole =
            (notes.checked.as_ref()).is_some_and(|c| !c.whole.is_empty() && c.missing.is_empty());
        let odd = if whole {
            self.shelf.not_quoted(&notes)
        } else {
            vec![]
        };
        (notes, odd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(url: &str, needed: bool) -> Doc {
        Doc {
            url: url.into(),
            title: url.into(),
            needed,
        }
    }

    #[test]
    fn parts_put_together_are_the_document() {
        let long = format!("{}\n", "가".repeat(PART + 5));
        let text = format!("# Card\r\n\n{}{long}end", "A line of it.\n".repeat(3000));
        let parts = parts_of(&text);
        assert!(parts.len() > 3);
        assert!(parts.iter().all(|p| p.chars().count() <= PART));
        assert_eq!(parts.concat(), text);
        assert_eq!(parts_of(""), [""]);
    }

    #[test]
    fn only_text_on_the_two_hosts_is_read() {
        for ok in [
            "https://huggingface.co/a/b/raw/main/README.md",
            "https://raw.githubusercontent.com/a/b/HEAD/docs/PROMPT.md",
        ] {
            assert!(allowed(ok), "{ok}");
        }
        for no in [
            "http://huggingface.co/a/b/raw/main/README.md",
            "https://huggingface.co.evil.com/a/b/raw/main/README.md",
            "https://user@huggingface.co/a/b/raw/main/README.md",
            "https://huggingface.co:444/a/b/raw/main/README.md",
            "https://huggingface.co/api/whoami.txt",
            "https://huggingface.co/a/b/raw/main/model.py",
            "https://localhost/a/b/raw/main/README.md",
            "file:///c:/a/b/raw/main/README.md",
        ] {
            assert!(!allowed(no), "{no}");
        }
        assert_eq!(
            raw_of("https://github.com/a/b/blob/main/docs/PROMPT.md#top"),
            "https://raw.githubusercontent.com/a/b/main/docs/PROMPT.md"
        );
        assert_eq!(
            raw_of("https://huggingface.co/a/b/blob/main/docs/G.md"),
            "https://huggingface.co/a/b/raw/main/docs/G.md"
        );
    }

    #[test]
    fn the_files_that_speak_of_use_are_found_once_in_english() {
        let files = [
            "docs/VIDEO_PROMPT_WRITING_GUIDE_ref_en.md",
            "docs/VIDEO_PROMPT_WRITING_GUIDE_ref_zh.md",
            "docs/PROMPT_ja.md",
            "docs/training_guide.md",
            "CONTRIBUTING.md",
            "examples/README.md",
            "prompt_encoder/model.safetensors",
        ];
        let files: Vec<(String, u64)> = files.iter().map(|f| (f.to_string(), 10)).collect();
        assert_eq!(
            chosen(&files),
            [
                ("docs/PROMPT_ja.md".to_string(), true),
                ("docs/VIDEO_PROMPT_WRITING_GUIDE_ref_en.md".into(), true),
                ("examples/README.md".into(), false),
            ]
        );
    }

    #[test]
    fn the_card_names_its_github_page() {
        let card = "Runs in [diffusers](https://github.com/huggingface/diffusers). Code: https://github.com/Org/Model-2.git.";
        assert_eq!(github_of(card), Some(("Org".into(), "Model-2".into())));
        assert_eq!(github_of("no link; github.com/"), None);
    }

    #[test]
    fn notes_say_which_parts_nobody_read() {
        let s = Shelf::default();
        let docs = [doc("card", true), doc("guide", true), doc("more", false)];
        s.put("card", &"A line of it.\n".repeat(3000));
        s.put("guide", "Short.");
        // Fetched is not given.
        assert_eq!(s.checked(&docs, None).missing.len(), 2);
        let first = s.give("card", 1).unwrap();
        assert_eq!((first.parts, first.left.clone()), (3, vec![2, 3]));
        assert!(s.give("card", 4).is_err() && s.give("card", 0).is_err());
        s.give("guide", 1).unwrap();
        let c = s.checked(&docs, None);
        assert_eq!(c.whole, ["guide"]);
        assert_eq!(c.missing[0].parts, [2, 3]);
        s.give("card", 2).unwrap();
        s.give("card", 3).unwrap();
        let c = s.checked(&docs, None);
        assert!(c.missing.is_empty());
        // Read in an earlier run of OVS.
        assert_eq!(Shelf::default().checked(&docs, Some(&c)), c);
    }

    #[test]
    fn an_example_the_makers_never_wrote_is_seen() {
        let s = Shelf::default();
        s.put(
            "card",
            "```json\n{\"prompt\": \"A red fox runs\\nacross the deep snow at dawn.\"}\n```",
        );
        let notes = |p: &str| Notes {
            examples: vec![super::super::notes::Example {
                what: None,
                inputs: json!({ "prompt": p, "steps": 30 })
                    .as_object()
                    .unwrap()
                    .clone(),
                source: None,
            }],
            ..Notes::default()
        };
        let own = notes("A red fox runs\nacross the deep snow at dawn.");
        assert_eq!(s.not_quoted(&own), [0], "not given yet");
        s.give("card", 1).unwrap();
        assert!(s.not_quoted(&own).is_empty());
        assert_eq!(
            s.not_quoted(&notes("A blue whale sings under the ice at night.")),
            [0]
        );
        assert!(
            s.not_quoted(&notes("a fox")).is_empty(),
            "too short to tell"
        );
    }
}
