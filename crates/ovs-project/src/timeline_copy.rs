//! A copy of a sequence in the same project: everything in it gets an id of its own, since item ids are unique in a
//! project, and what points at another part of the sequence (a link, a Subject-on-top copy, a transition, what a track
//! ducks under) points at that part's copy. Comments stay with the original: they are requests about it.
use std::collections::HashMap;

use indexmap::IndexMap;
use serde_json::{Value, json};

use crate::ids::new_id;
use crate::schema::{Item, Sequence, Track, TrackKind};

/// `from` as a new sequence called `name`.
pub fn copy_sequence(from: &Sequence, name: &str) -> Sequence {
    let mut ids: HashMap<String, String> = HashMap::new();
    let mut fresh = |old: &str, prefix: &str| {
        let id = ids.entry(old.to_string());
        id.or_insert_with(|| new_id(prefix)).clone()
    };
    let mut to = from.clone();
    to.id = new_id("q");
    to.name = name.to_string();
    to.comments.clear();
    for m in &mut to.markers {
        m.id = new_id("m");
    }
    for t in &mut to.tracks {
        t.id = fresh(&t.id, "t");
    }
    for t in &mut to.tracks {
        if let Some(under) = t.duck.as_mut().and_then(|d| d.under.as_mut()) {
            for u in under {
                *u = fresh(u, "t");
            }
        }
        for it in &mut t.items {
            let Ok(mut v) = serde_json::to_value(&*it) else {
                continue;
            };
            v["version"] = json!(1);
            let mut set = |at: &str, prefix: &str| {
                if let Some(Value::String(id)) = v.pointer_mut(at) {
                    *id = fresh(id, prefix);
                }
            };
            set("/id", "i");
            set("/linkedTo", "i");
            set("/transition/to", "i");
            set("/link", "l");
            if let Ok(new) = serde_json::from_value(v) {
                *it = new;
            }
        }
    }
    to
}

/// Sequence `id` as a new one called `name`, with copies of all that lie in it, so that none of it is another's too: what
/// a version in another shape needs. The inner ones come first, each called its name and then `mark`.
pub fn copy_with_nested(
    all: &IndexMap<String, Sequence>,
    id: &str,
    name: &str,
    mark: &str,
) -> Vec<Sequence> {
    fn copy(
        all: &IndexMap<String, Sequence>,
        id: &str,
        name: Option<&str>,
        mark: &str,
        made: &mut IndexMap<String, Sequence>,
    ) {
        let Some(from) = all.get(id).filter(|_| !made.contains_key(id)) else {
            return;
        };
        let called = name.map_or_else(|| format!("{} {mark}", from.name), str::to_string);
        let mut to = copy_sequence(from, &called);
        for it in to.tracks.iter_mut().flat_map(|t| &mut t.items) {
            if let Item::Sequence(s) = it {
                copy(all, &s.sequence, None, mark, made);
                if let Some(inner) = made.get(&s.sequence) {
                    s.sequence = inner.id.clone();
                }
            }
        }
        made.insert(id.to_string(), to);
    }
    let mut made = IndexMap::new();
    copy(all, id, Some(name), mark, &mut made);
    made.into_values().collect()
}

/// An empty sequence called `name`, with the tracks a new project has.
pub fn empty_sequence(name: &str) -> Sequence {
    let track = |kind, name: &str| Track {
        id: new_id("t"),
        kind,
        name: name.to_string(),
        muted: false,
        locked: false,
        solo: false,
        ripple: true,
        height: None,
        color: None,
        group: None,
        volume_db: None,
        pan: None,
        duck: None,
        look: None,
        items: vec![],
    };
    Sequence {
        id: new_id("q"),
        name: name.to_string(),
        tracks: vec![
            track(TrackKind::Video, "V1"),
            track(TrackKind::Audio, "A1"),
            track(TrackKind::Caption, "CC"),
        ],
        markers: vec![],
        comments: vec![],
        master_db: None,
        size: None,
    }
}
