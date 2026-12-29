//! What an agent saved about a model from its maker's documents (`set_model_guide`, or with `write_model` and
//! `write_family`), in one fixed shape, every field optional. `models/guides/<id>.md` holds how to prompt it, as ever
//! (also the whole of a note saved before the other fields were there); `<id>.json` beside it the rest.
use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{Paths, safe_file_name};

/// The most characters of the prompting text, and of the notes as a whole: agents get them in one answer.
const MAX_PROMPTING: usize = 8000;
const MAX_ALL: usize = 24000;

/// The fields and their shapes, as a refusal says them.
const SHAPE: &str = "notes: {prompting: text, examples: [{what?, inputs: {input id: value}, source?}], settings: \
     {input id or name: what it does}, weaknesses: [text], takes: text, leavesOut: [text], sources: [{title?, url, read?}]}, \
     every field optional";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notes {
    /// How to prompt it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompting: Option<String>,
    /// The maker's own examples, whole, as inputs of this model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<Example>,
    /// What each setting does.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, String>,
    /// What it is known to be bad at.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weaknesses: Vec<String>,
    /// How to pick a take, and what to change when none is good.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takes: Option<String>,
    /// What the maker's model can do and OVS's adapter does not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leaves_out: Vec<String>,
    /// The documents that were read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Source>,
    /// What OVS knows of the reading behind them (never from the agent). None: saved before OVS gave the documents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<super::documents::Checked>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Example {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
    pub inputs: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub url: String,
    /// The day it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<String>,
}

/// What a new connection is refused with when nobody said what it leaves out ([`says_what_it_leaves_out`]).
pub const SAY_LEAVES_OUT: &str = "notes.leavesOut is missing: what the makers' model can take or do and this connection does \
     not offer, each with why ([\"Reference clips: out of memory on 32 GB\"]), [] when it offers everything. Look at the model \
     card and at the inputs of the makers' own code once more first, and offer what can be offered: first and last \
     picture, reference pictures, clips and sounds, a negative prompt, length, size, seed. The user sees this list.";

/// Whether `given` (the notes a model is written with) says what the connection leaves out: a list, an empty one too.
pub fn says_what_it_leaves_out(given: &Value) -> bool {
    match given {
        Value::String(s) => {
            serde_json::from_str::<Value>(s).is_ok_and(|v| v["leavesOut"].is_array())
        }
        v => v["leavesOut"].is_array(),
    }
}

fn files(paths: &Paths, id: &str) -> (PathBuf, PathBuf) {
    let name = safe_file_name(id);
    let dir = paths.guides();
    (
        dir.join(format!("{name}.md")),
        dir.join(format!("{name}.json")),
    )
}

/// The notes saved for model `id`, if any. A file that cannot be read counts as not there.
pub fn read(paths: &Paths, id: &str) -> Option<Notes> {
    let (md, rest) = files(paths, id);
    let mut n: Notes = std::fs::read(rest)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    n.prompting = std::fs::read_to_string(md)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    (n != Notes::default()).then_some(n)
}

pub fn save(paths: &Paths, id: &str, notes: &Notes) -> std::io::Result<()> {
    let (md, rest) = files(paths, id);
    let put = |f: PathBuf, text: Option<String>| match text {
        Some(t) => ovs_disk::write_whole(&f, t),
        None => match std::fs::remove_file(f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    };
    let others = Notes {
        prompting: None,
        ..notes.clone()
    };
    let others = (others != Notes::default())
        .then(|| serde_json::to_string_pretty(&others))
        .transpose()?;
    put(rest, others)?;
    put(md, notes.prompting.clone())
}

/// `now` with `given` laid over it: an object's fields replace those (null or empty clears one, a field not named
/// stays); a text is how to prompt it, an empty one clears everything. `inputs`: the model's input ids, which an example
/// may use.
pub fn patched(now: Option<Notes>, given: &Value, inputs: &[&str]) -> Result<Notes, String> {
    let now = now.unwrap_or_default();
    // An object some clients send as its text.
    let parsed = given
        .as_str()
        .filter(|s| s.trim_start().starts_with('{'))
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .filter(Value::is_object);
    let given = match parsed.as_ref().unwrap_or(given) {
        Value::String(s) if s.trim().is_empty() => return Ok(Notes::default()),
        Value::String(s) => Map::from_iter([("prompting".to_string(), json!(s))]),
        Value::Object(o) => o.clone(),
        _ => return Err(format!("notes: a text or an object. {SHAPE}")),
    };
    const FIELDS: [&str; 7] = [
        "prompting",
        "examples",
        "settings",
        "weaknesses",
        "takes",
        "leavesOut",
        "sources",
    ];
    // Saved ones stay when the model's inputs change: only new examples are held to them.
    let new_examples = given.contains_key("examples");
    let mut all = match serde_json::to_value(now) {
        Ok(Value::Object(o)) => o,
        _ => Map::new(),
    };
    for (k, v) in given {
        if !FIELDS.contains(&k.as_str()) {
            return Err(format!("notes: there is no field {k:?}. {SHAPE}"));
        }
        let empty = match &v {
            Value::Null => true,
            Value::String(s) => s.trim().is_empty(),
            Value::Array(a) => a.is_empty(),
            Value::Object(o) => o.is_empty(),
            _ => false,
        };
        if empty {
            all.remove(&k);
        } else {
            all.insert(k, v);
        }
    }
    let mut n: Notes =
        serde_json::from_value(Value::Object(all)).map_err(|e| format!("notes: {e}. {SHAPE}"))?;
    n.prompting = n.prompting.map(|p| p.trim().to_string());
    if n.prompting
        .as_ref()
        .is_some_and(|p| p.chars().count() > MAX_PROMPTING)
    {
        return Err(format!(
            "notes: at most {MAX_PROMPTING} characters of prompting"
        ));
    }
    for (i, e) in n.examples.iter().enumerate().filter(|_| new_examples) {
        if let Some(k) = e.inputs.keys().find(|k| !inputs.contains(&k.as_str())) {
            return Err(format!(
                "notes: examples[{i}].inputs: this model has no input {k:?} (it has {}). Write the maker's example with \
                 this model's inputs, and what they cannot say under leavesOut",
                inputs.join(", ")
            ));
        }
    }
    if let Some(s) = n
        .sources
        .iter()
        .find(|s| !(s.url.starts_with("https://") || s.url.starts_with("http://")))
    {
        return Err(format!("notes: sources: {:?} is not a link", s.url));
    }
    let size = serde_json::to_string(&n).map_or(0, |s| s.chars().count());
    if size > MAX_ALL {
        return Err(format!(
            "notes: {size} characters; at most {MAX_ALL} in all, so an agent gets them in one answer"
        ));
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INPUTS: [&str; 3] = ["text", "seed", "temperature"];

    fn full() -> Value {
        json!({
            "prompting": "Tags in brackets.",
            "examples": [{"what": "A calm line", "inputs": {"text": "[calm] Fine.", "temperature": 0.7},
                "source": "https://example.com/card"}],
            "settings": {"temperature": "Lower is steadier."},
            "weaknesses": ["Can cut the last word."],
            "takes": "Make three; keep the one with every word.",
            "leavesOut": ["A second speaker's voice."],
            "sources": [{"title": "Model card", "url": "https://example.com/card", "read": "2026-12-22"}],
        })
    }

    #[test]
    fn fields_replace_their_own_and_leave_the_others() {
        let n = patched(None, &full(), &INPUTS).unwrap();
        assert_eq!(serde_json::to_value(&n).unwrap(), full(), "kept as given");
        let n = patched(
            Some(n),
            &json!({"takes": "Two are enough.", "weaknesses": [], "settings": null}),
            &INPUTS,
        )
        .unwrap();
        assert_eq!(n.takes.as_deref(), Some("Two are enough."));
        assert!(n.weaknesses.is_empty() && n.settings.is_empty());
        assert_eq!(n.prompting.as_deref(), Some("Tags in brackets."));
        // Today's call: a text is how to prompt it.
        let n = patched(Some(n), &json!(" Short lines. "), &INPUTS).unwrap();
        assert_eq!(n.prompting.as_deref(), Some("Short lines."));
        assert_eq!(n.examples.len(), 1);
        assert_eq!(
            patched(Some(n), &json!(" "), &INPUTS).unwrap(),
            Notes::default()
        );
        // An object sent as its text is that object.
        let n = patched(None, &json!(full().to_string()), &INPUTS).unwrap();
        assert_eq!(n.leaves_out.len(), 1);
    }

    #[test]
    fn a_wrong_shape_is_refused_with_the_right_one() {
        for (given, says) in [
            (json!({"prompt": "x"}), "no field \"prompt\""),
            (json!({"weaknesses": "one"}), "weaknesses: [text]"),
            (json!(7), "a text or an object"),
            (
                json!({"examples": [{"inputs": {"voice": "x"}}]}),
                "no input \"voice\"",
            ),
            (json!({"sources": [{"url": "the card"}]}), "not a link"),
            (json!("x".repeat(8001)), "8000"),
            (json!({"takes": "x".repeat(24001)}), "24000"),
        ] {
            let e = patched(None, &given, &INPUTS).unwrap_err();
            assert!(e.contains(says), "{e}");
        }
    }

    #[test]
    fn notes_come_back_as_saved_and_a_text_from_before_is_enough() {
        let home = std::env::temp_dir().join(format!("ovs-notes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let paths = Paths { home: home.clone() };
        assert_eq!(read(&paths, "voice"), None);
        std::fs::create_dir_all(paths.guides()).unwrap();
        std::fs::write(paths.guides().join("voice.md"), "From the card.\n").unwrap();
        let old = read(&paths, "voice").unwrap();
        assert_eq!(
            serde_json::to_value(&old).unwrap(),
            json!({"prompting": "From the card."})
        );
        let n = patched(Some(old), &full(), &INPUTS).unwrap();
        save(&paths, "voice", &n).unwrap();
        assert_eq!(read(&paths, "voice"), Some(n));
        // An OVS from before the other fields still reads the prompting text.
        let md = std::fs::read_to_string(paths.guides().join("voice.md")).unwrap();
        assert_eq!(md, "Tags in brackets.");
        save(&paths, "voice", &Notes::default()).unwrap();
        assert_eq!(std::fs::read_dir(paths.guides()).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&home);
    }
}
