//! The times of the words of captions that are there already, taken from what a speech model hears again: the captions
//! keep their texts, places and looks, only `words` changes. What was heard and what is written need not be the same:
//! the words found in both have the time they are said at, the others share the time between them
//! ([`ovs_project::caption_words::retext`]).
use std::sync::Arc;

use ovs_project::caption_words::{retext, shift_words};
use ovs_project::{CaptionWord, Item, TrackKind};
use serde_json::{Value, json};

use super::captions::Said;
use super::generate::{Request, pin_ops};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::JobError;
use crate::service::ProjectService;

/// Before the job starts: a speech model, and a caption track that may be written on.
pub(super) fn check(svc: &ProjectService, req: &Request, track: &str) -> ApiResult<()> {
    if req.recipe.kind != "captions" {
        return Err(ApiError::invalid(format!(
            "wordsOf: {} does not hear speech; it needs a captions model",
            req.recipe.name
        )));
    }
    let (_, state) = svc.require()?;
    let seq = state.sequences.get(&state.project.main_sequence);
    let found = seq.and_then(|s| s.tracks.iter().find(|t| t.id == track));
    match found {
        Some(t) if t.kind != TrackKind::Caption => Err(ApiError::invalid(format!(
            "wordsOf: {track} is no caption track"
        ))),
        Some(t) if t.locked => Err(ApiError::invalid(format!(
            "wordsOf: the caption track {track} is locked"
        ))),
        Some(_) => Ok(()),
        None => Err(ApiError::invalid(format!(
            "wordsOf: there is no caption track {track} on the main sequence"
        ))),
    }
}

/// The new words of each caption during which something is heard: `heard` (timeline frames, in order) by its middle.
fn align(items: &[Item], heard: &[CaptionWord]) -> Vec<(String, Vec<CaptionWord>)> {
    let mut out = vec![];
    for it in items {
        let Item::Caption(c) = it else { continue };
        let end = c.start + c.duration;
        let during = |w: &&CaptionWord| (c.start * 2..end * 2).contains(&(w.start + w.end));
        let said: Vec<CaptionWord> = heard.iter().filter(during).cloned().collect();
        if said.is_empty() {
            continue;
        }
        if let Some(words) = retext(&shift_words(&said, -c.start), &c.text, c.duration) {
            out.push((c.id.clone(), words));
        }
    }
    out
}

/// Gives the captions of `track` the times of their words from what was heard, as one edit.
pub(super) fn set(
    svc: &Arc<ProjectService>,
    req: &Request,
    said: &[Said],
    track: &str,
) -> Result<Value, JobError> {
    let (_, state) = svc.require().map_err(|e| JobError::failed(e.message))?;
    let seq_id = &state.project.main_sequence;
    let tracks = state.sequences.get(seq_id).map(|s| &s.tracks);
    let Some(t) = tracks.and_then(|t| t.iter().find(|t| t.id == track)) else {
        return Err(JobError::failed("the caption track is not there any more"));
    };
    let mut heard: Vec<CaptionWord> = said
        .iter()
        .filter_map(|l| l.words.as_deref())
        .flatten()
        .cloned()
        .collect();
    heard.sort_by_key(|w| (w.start, w.end));
    if heard.is_empty() {
        return Err(JobError::failed(format!(
            "{} gives no times of single words",
            req.recipe.name
        )));
    }
    let all = t.items.iter().filter(|i| matches!(i, Item::Caption(_)));
    let all = all.count();
    let timed = align(&t.items, &heard);
    let op = |(id, words): &(String, Vec<CaptionWord>)| json!({ "op": "setItem", "sequence": seq_id, "item": id, "patch": { "words": words } });
    let mut ops: Vec<Value> = timed.iter().map(op).collect();
    let mut done = json!({ "captions": 0, "timed": timed.len(), "track": track });
    if timed.len() < all {
        done["note"] = json!(format!(
            "{} of {all} captions of the track have no speech of this file during them: their words are as they were.",
            all - timed.len()
        ));
    }
    if ops.is_empty() {
        return Ok(done);
    }
    ops.extend(pin_ops(svc, req));
    let run = svc.open_run(req.run_id.as_deref());
    let label = format!("Word times from {}", req.recipe.name);
    svc.apply(&ops, &req.actor, run.as_deref(), Some(&label), None)
        .map_err(|e| JobError::failed(e.message))?;
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::align;
    use ovs_project::{CaptionWord, Item};
    use serde_json::json;

    fn caption(id: &str, start: i64, duration: i64, text: &str) -> Item {
        serde_json::from_value(json!({
            "id": id, "type": "caption", "version": 1, "start": start, "duration": duration, "text": text, "style": "default"
        }))
        .unwrap()
    }

    #[test]
    fn captions_there_already_get_the_times_of_what_is_heard() {
        let said = |text: &str, start: i64, end: i64| CaptionWord {
            text: text.into(),
            start,
            end,
        };
        let heard = [
            said("Hello", 100, 110),
            said(" wold", 112, 130),
            said("bye", 150, 160),
        ];
        let items = [
            caption("a", 95, 40, "Hello, world!"),
            caption("b", 140, 30, "Bye now"),
            caption("c", 300, 30, "Nobody"),
        ];
        let got: Vec<_> = align(&items, &heard)
            .into_iter()
            .map(|(id, w)| {
                let w: Vec<_> = w.into_iter().map(|w| (w.text, w.start, w.end)).collect();
                (id, w)
            })
            .collect();
        let w = |t: &str, a: i64, b: i64| (t.to_string(), a, b);
        assert_eq!(
            got,
            [
                ("a".into(), vec![w("Hello,", 5, 15), w(" world!", 17, 35)]),
                ("b".into(), vec![w("Bye", 10, 20), w(" now", 20, 30)])
            ]
        );
    }
}
