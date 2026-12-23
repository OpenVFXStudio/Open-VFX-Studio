//! Putting a new clip where the playhead is, among what lies there: `Insert` pushes what follows on, `Overwrite` takes the
//! place of what is there (port of `packages/project/src/place.ts`, where the rules are written down; both are pinned by
//! `conformance/plan/plan-cases.json`). One plan of ops, made step by step on the sequence as the steps before leave it.
use std::collections::HashSet;

use serde_json::{Value, json};

use crate::ops::{Actor, ActorKind, ApplyOpts, State, apply_json};
use crate::plan::{IdMaker, Plan, Stop, Why, detach_audio, insert_gap_on, with_copies};
use crate::schema::{AssetKind, ClipItem, Item, Sequence, Track, TrackKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceMode {
    Insert,
    Overwrite,
}

fn stop(why: Why, track: &str) -> Stop {
    Stop {
        why,
        track: Some(track.to_string()),
        held: None,
        item: None,
        until: None,
        short: 0,
    }
}

fn clip_of(i: &Item) -> Option<&ClipItem> {
    match i {
        Item::Clip(c) => Some(c),
        _ => None,
    }
}

fn link_of(i: &Item) -> Option<&str> {
    clip_of(i)?.link.as_deref()
}

fn inside(i: &Item, at: i64) -> bool {
    at > i.start() && at < i.end()
}

fn all(seq: &Sequence) -> impl Iterator<Item = (&Track, &Item)> {
    seq.tracks
        .iter()
        .flat_map(|t| t.items.iter().map(move |i| (t, i)))
}

/// A Subject-on-top copy is split and deleted with its original, by the ops themselves.
fn is_copy(seq: &Sequence, i: &Item) -> bool {
    let of = clip_of(i).and_then(|c| c.linked_to.as_deref());
    of.is_some_and(|o| o != i.id() && all(seq).any(|(_, x)| x.id() == o))
}

/// The steps so far, and the sequence as they leave it.
struct Steps<'a> {
    state: State,
    id: &'a str,
    /// The track the clip goes on.
    track: &'a str,
    ops: Vec<Value>,
    stopped: Option<Stop>,
    drifted: Vec<String>,
    shifted: i64,
}

impl Steps<'_> {
    fn seq(&self) -> &Sequence {
        &self.state.sequences[self.id]
    }

    fn row(&self) -> &Track {
        let row = self.seq().tracks.iter().find(|t| t.id == self.track);
        row.expect("the clip's track")
    }

    fn sounds(&self, asset: &str) -> bool {
        let a = self.state.project.assets.get(asset);
        a.is_some_and(|a| a.kind == AssetKind::Video && a.has_audio)
    }

    fn stop(&mut self, s: Option<Stop>) {
        if self.stopped.is_none() {
            self.stopped = s;
        }
    }

    /// `Err`: nothing at all can be done.
    fn run(&mut self, ops: Vec<Value>) -> Result<(), Box<Stop>> {
        if ops.is_empty() {
            return Ok(());
        }
        let planner = Actor {
            kind: ActorKind::Human,
            name: "plan".into(),
        };
        apply_json(&mut self.state, &planner, &ops, ApplyOpts::default())
            .map_err(|_| Box::new(stop(Why::Collision, self.track)))?;
        self.ops.extend(ops);
        Ok(())
    }

    /// Splits at `at` the items `want` picks. One with a copy on a locked track stays whole; on the clip's own track nothing
    /// can be done then. What is linked to one that is split and begins later belongs to its second half.
    fn split_at(
        &mut self,
        at: i64,
        want: impl Fn(&Track, &Item) -> bool,
        new_id: IdMaker,
    ) -> Result<(), Box<Stop>> {
        let seq = self.seq().clone();
        for (t, i) in all(&seq) {
            if !inside(i, at) || t.locked || is_copy(&seq, i) || !want(t, i) {
                continue;
            }
            let copy = |c: &Item| {
                c.id() != i.id()
                    && c.end() > at
                    && clip_of(c).is_some_and(|c| c.linked_to.as_deref() == Some(i.id()))
            };
            let held = seq
                .tracks
                .iter()
                .find(|x| x.locked && x.items.iter().any(copy));
            if let Some(held) = held {
                let stop = stop(Why::Locked, &held.id);
                if t.id == self.track {
                    return Err(Box::new(stop));
                }
                self.stop(Some(stop));
                continue;
            }
            let right = new_id("i");
            self.run(vec![json!({
                "op": "splitItem", "sequence": self.id, "item": i.id(), "at": at, "rightId": right,
                "expect": i.version(),
            })])?;
            let Some(link) = link_of(i).filter(|_| t.kind == TrackKind::Video) else {
                continue;
            };
            let to = all(self.seq())
                .find(|(_, x)| x.id() == right)
                .and_then(|(_, x)| link_of(x));
            let Some(to) = to else { continue };
            let ops = all(self.seq())
                .filter(|(u, c)| link_of(c) == Some(link) && c.start() >= at && !u.locked)
                .map(|(_, c)| self.set_link(c, json!(to)))
                .collect();
            self.run(ops)?;
        }
        Ok(())
    }

    fn set_link(&self, c: &Item, link: Value) -> Value {
        json!({
            "op": "setItem", "sequence": self.id, "item": c.id(), "patch": { "link": link },
            "expect": c.version(),
        })
    }

    fn insert(&mut self, start: i64, len: i64, new_id: IdMaker) -> Result<(), Box<Stop>> {
        let seq = self.seq().clone();
        let track = self.track;
        let goes = |t: &Track| !t.locked && (t.id == track || t.ripple);
        let rank = |t: &Track| 2 * u8::from(t.id == track) + u8::from(t.kind == TrackKind::Video);
        // Of what is linked together, the item that decides: on the clip's own track, else a picture; the nearest of several.
        let lead_of = |i: &Item, link: &str| {
            let group: Vec<(&Track, &Item)> = all(&seq)
                .filter(|(t, x)| link_of(x) == Some(link) && goes(t))
                .collect();
            let best = group.iter().map(|(t, _)| rank(t)).max()?;
            let first = &group.iter().find(|(t, _)| rank(t) == best)?.0.id;
            group
                .iter()
                .filter(|(t, _)| t.id == *first)
                .map(|(_, x)| *x)
                .min_by_key(|x| (x.start() - i.start()).abs())
        };
        let want = |t: &Track, i: &Item| {
            if matches!(i, Item::Caption(_)) {
                return false;
            }
            match link_of(i) {
                None => goes(t),
                Some(link) => lead_of(i, link).is_some_and(|l| inside(l, start)),
            }
        };
        self.split_at(start, want, new_id)?;
        let gap = insert_gap_on(self.seq(), start, len, None, Some(track));
        self.stop(gap.stopped);
        self.drifted = gap.drifted;
        self.shifted = gap.shifted;
        self.run(gap.ops)
    }

    /// The items on the clip's track between the two frames.
    fn hits(&self, from: i64, to: i64) -> Vec<Item> {
        let at = |i: &&Item| i.start() < to && i.end() > from;
        self.row().items.iter().filter(at).cloned().collect()
    }

    fn overwrite(
        &mut self,
        (from, to): (i64, i64),
        clip: &Value,
        linked: bool,
        new_id: IdMaker,
    ) -> Result<(), Box<Stop>> {
        let track = self.track;
        let picture = self.row().kind == TrackKind::Video;
        let sounds = picture
            && clip["audio"] != false
            && self.sounds(clip["asset"].as_str().unwrap_or_default());
        let links_of = |items: &[Item]| -> HashSet<String> {
            let named = items.iter().filter(|_| picture && linked);
            named.filter_map(link_of).map(str::to_string).collect()
        };
        for at in [from, to] {
            // The sound of a picture is cut where it is, also when it stays: each piece keeps its own.
            let cut: Vec<Item> = self
                .hits(from, to)
                .into_iter()
                .filter(|i| inside(i, at))
                .collect();
            let links = links_of(&cut);
            let want = |t: &Track, i: &Item| {
                t.id == track || link_of(i).is_some_and(|l| links.contains(l))
            };
            self.split_at(at, want, new_id)?;
        }
        let gone = self.hits(from, to);
        if gone.is_empty() {
            return Ok(());
        }
        let links = links_of(&gone);
        let mut ids: Vec<String> = gone.iter().map(|i| i.id().to_string()).collect();
        let (mut free, mut locked) = (Vec::new(), None);
        for (t, i) in all(self.seq()) {
            let mine = t.id != track && link_of(i).is_some_and(|l| links.contains(l));
            if !mine || i.start() < from || i.end() > to {
                continue;
            }
            if t.locked {
                locked.get_or_insert_with(|| t.id.clone());
            } else {
                free.push(i.id().to_string());
            }
        }
        let mut alone = HashSet::new();
        if sounds {
            self.stop(locked.map(|t| stop(Why::Locked, &t)));
            ids.extend(free);
        } else if picture {
            let out = detach_audio(self.seq(), &ids, |a| self.sounds(a), new_id);
            self.stop(out.stopped);
            self.run(out.ops)?;
            alone.extend(out.created.into_iter().chain(free));
        }
        let goes: HashSet<String> = with_copies(self.seq(), &ids).into_iter().collect();
        let mut ops = Vec::new();
        let mut held = None;
        for (t, i) in all(self.seq()).filter(|(_, i)| goes.contains(i.id())) {
            if t.locked {
                held.get_or_insert_with(|| stop(Why::Locked, &t.id));
            } else {
                ops.push(json!({
                    "op": "deleteItem", "sequence": self.id, "item": i.id(), "expect": i.version(),
                }));
            }
        }
        self.stop(held);
        self.run(ops)?;
        // Sound whose picture is gone belongs to nothing any more.
        let ops = all(self.seq())
            .filter(|(_, i)| alone.contains(i.id()))
            .map(|(_, i)| self.set_link(i, Value::Null))
            .collect();
        self.run(ops)
    }
}

/// Puts `clip` (a new clip item, with its `start`) on the track of `sequence` with the id `track`, which must be there.
/// `linked`: overwriting a picture takes its linked sound along. Nothing at all is done when the track is locked, or when
/// something that cannot be split there is in the way. `created` holds the clip's id. The ids are made in this order: the
/// second halves in the sequence's order, sounds taken out, the clip.
pub fn place_clip(
    state: &State,
    sequence: &str,
    track: &str,
    clip: &Value,
    mode: PlaceMode,
    linked: bool,
    new_id: IdMaker,
) -> Plan {
    let none = |s: Stop| Plan {
        stopped: Some(s),
        ..Plan::default()
    };
    let mut s = Steps {
        state: State {
            project: state.project.clone(),
            sequences: [(sequence.to_string(), state.sequences[sequence].clone())]
                .into_iter()
                .collect(),
        },
        id: sequence,
        track,
        ops: Vec::new(),
        stopped: None,
        drifted: Vec::new(),
        shifted: 0,
    };
    if s.row().locked {
        return none(stop(Why::Locked, track));
    }
    // How long it is, as an item says it.
    let mut whole = clip.clone();
    (whole["id"], whole["version"]) = (json!("new"), json!(1));
    let Ok(whole) = serde_json::from_value::<Item>(whole) else {
        return none(stop(Why::Collision, track));
    };
    let (from, to) = (whole.start(), whole.end());
    let made = match mode {
        PlaceMode::Insert => s.insert(from, to - from, new_id),
        PlaceMode::Overwrite => s.overwrite((from, to), clip, linked, new_id),
    };
    let id = new_id("i");
    let mut item = clip.clone();
    item["id"] = json!(id);
    let add = json!({ "op": "addItem", "sequence": sequence, "track": track, "item": item });
    match made.and_then(|()| s.run(vec![add])) {
        Err(why) => none(*why),
        Ok(()) => Plan {
            ops: s.ops,
            stopped: s.stopped,
            created: vec![id],
            shifted: s.shifted,
            drifted: s.drifted,
        },
    }
}
