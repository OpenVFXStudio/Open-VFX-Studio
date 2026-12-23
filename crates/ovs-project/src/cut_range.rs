//! Cutting frames out of the video: what lies in them goes, what reaches over an edge is trimmed to it, what lies across
//! is cut in two (a caption only gets shorter: its words are one line), and the gap closes. The closing is
//! [`ripple_delete`], so links, copies, markers, comments and "Follow cuts" follow its rules. Mirrors
//! `packages/project/src/cut-range.ts`; `conformance/plan/cut-cases.json` pins both.
use std::collections::HashSet;

use serde_json::{Map, Value, json};

use crate::caption_words::cut_words;
use crate::error::OpError;
use crate::ops::{Actor, ActorKind, ApplyOpts, State, apply_json};
use crate::plan::{IdMaker, Plan, Stop, Why, ripple_delete};
use crate::schema::{CaptionItem, Item, Sequence, Track, TrackKind};

/// The ranges (`[start, end)`, in frames) in order, those that overlap or touch made one, empty ones left out.
pub fn merge_ranges(ranges: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut list: Vec<(i64, i64)> = ranges.iter().map(|&(s, e)| (s.max(0), e)).collect();
    list.retain(|(s, e)| e > s);
    list.sort_by_key(|r| r.0);
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (s, e) in list {
        match out.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

/// Whether a cut goes through the track: it is named, or none are and it follows cuts. A locked one never is cut.
pub fn cut_through(track: &Track, tracks: Option<&[String]>) -> bool {
    !track.locked && tracks.map_or(track.ripple, |ids| ids.contains(&track.id))
}

/// The fade of a sound at a soft join, in frames.
const SOFT: i64 = 1;
/// How far a cut by the words moves an edge away from the words' own times, in seconds (ovs-render `cut_edges.rs`).
pub const REACH: f64 = 0.15;

/// Whether a cut by the words takes a caption: every word of it by its middle, or with no times of its words all but the
/// bit that an edge moved by. TS `lineGoes`.
fn line_goes(c: &CaptionItem, start: i64, end: i64, reach: i64) -> bool {
    let in_it = |a: i64, b: i64| (2 * start..2 * end).contains(&(a + b));
    let to = c.start + c.duration;
    match c.words.as_deref() {
        Some(w) if !w.is_empty() => w.iter().all(|w| in_it(c.start + w.start, c.start + w.end)),
        _ => in_it(c.start, to) && start - c.start <= reach && to - end <= reach,
    }
}

const VIRTUAL: &str = "ovs:cut";

struct Work {
    now: State,
    sequence: String,
    through: HashSet<String>,
    ops: Vec<Value>,
}

impl Work {
    fn seq(&self) -> &Sequence {
        &self.now.sequences[&self.sequence]
    }

    /// The items on the tracks the cut goes through.
    fn items(&self) -> impl Iterator<Item = &Item> {
        let tracks = self.seq().tracks.iter();
        tracks
            .filter(|t| self.through.contains(&t.id))
            .flat_map(|t| &t.items)
    }

    fn apply(&mut self, ops: Vec<Value>) -> Result<(), OpError> {
        if !ops.is_empty() {
            let planner = Actor {
                kind: ActorKind::Agent,
                name: "plan".into(),
            };
            apply_json(&mut self.now, &planner, &ops, ApplyOpts::default())?;
            self.ops.extend(ops);
        }
        Ok(())
    }

    fn trim(&self, it: &Item, edge: &str, to: i64) -> Value {
        json!({ "op": "trimItem", "sequence": self.sequence, "item": it.id(), "edge": edge, "to": to, "expect": it.version() })
    }
}

/// Cuts the ranges out of every track the cut goes through ([`cut_through`]). The other tracks stay as they are, as
/// "Follow cuts" off keeps them; only what belongs to something that moves goes along with it. All or nothing: a clip
/// whose Subject-on-top copy is on a locked track cannot be cut in two, and stops the whole plan ([`Why::Locked`]).
/// `soft`, for a cut by the words: the sound goes out and comes in over a frame on each side of the join, and a caption
/// whose words all go goes whole, though the edges lie a little off its own. `created`: the second halves of what was
/// cut in two.
pub fn cut_ranges(
    state: &State,
    sequence: &str,
    ranges: &[(i64, i64)],
    tracks: Option<&[String]>,
    soft: bool,
    new_id: IdMaker,
) -> Result<Plan, OpError> {
    let Some(first) = state
        .sequences
        .get(sequence)
        .filter(|s| !s.tracks.is_empty())
    else {
        return Ok(Plan::default());
    };
    let on = first.tracks.iter().filter(|t| cut_through(t, tracks));
    let mut w = Work {
        through: on.map(|t| t.id.clone()).collect(),
        now: state.clone(),
        sequence: sequence.to_string(),
        ops: Vec::new(),
    };
    let reach = (REACH * state.project.fps).round() as i64;
    let mut out = Plan::default();
    // From the last to the first, so that the frames of the ones before stay true.
    for &(start, end) in merge_ranges(ranges).iter().rev() {
        // In two at the start: what lies across the whole range. Splitting a clip splits its copies.
        let across: Vec<&Item> = w
            .items()
            .filter(|it| !matches!(it, Item::Caption(_)) && it.start() < start && it.end() > end)
            .collect();
        let copy_of = |it: &Item| match it {
            Item::Clip(c) => c.linked_to.clone().filter(|o| *o != c.id),
            _ => None,
        };
        // What loses its end here, and what loses its beginning.
        let mut out_at: HashSet<String> = across.iter().map(|i| i.id().to_string()).collect();
        let mut into_at: HashSet<String> = HashSet::new();
        let mut splits = Vec::new();
        for it in &across {
            if copy_of(it).is_some_and(|o| across.iter().any(|a| a.id() == o)) {
                continue;
            }
            let held = w.seq().tracks.iter().find(|t| {
                t.locked
                    && t.items
                        .iter()
                        .any(|c| c.end() > start && copy_of(c).as_deref() == Some(it.id()))
            });
            if let Some(t) = held {
                return Ok(Plan {
                    stopped: Some(Stop {
                        why: Why::Locked,
                        track: Some(t.id.clone()),
                        held: None,
                        item: None,
                        until: None,
                        short: 0,
                    }),
                    ..Plan::default()
                });
            }
            let right = new_id("i");
            splits.push(json!({ "op": "splitItem", "sequence": sequence, "item": it.id(), "at": start, "rightId": right, "expect": it.version() }));
            out.created.push(right);
        }
        w.apply(splits)?;

        let (mut inside, mut trims) = (Vec::new(), Vec::new());
        // The captions across: shorter by the frames that go, once what follows has moved.
        let mut shorter = Vec::new();
        for it in w.items() {
            if it.end() <= start || it.start() >= end {
                continue;
            }
            if let (true, Item::Caption(c)) = (soft, it)
                && line_goes(c, start, end, reach)
            {
                trims.push(json!({ "op": "deleteItem", "sequence": sequence, "item": c.id, "expect": c.version }));
                continue;
            }
            if it.start() < start {
                trims.push(w.trim(it, "end", start));
                if it.end() > end {
                    shorter.push(json!({ "op": "trimItem", "sequence": sequence, "item": it.id(), "edge": "end", "to": it.end() - (end - start) }));
                    if let Item::Caption(CaptionItem {
                        words: Some(words), ..
                    }) = it
                    {
                        let words = cut_words(words, start - it.start(), end - it.start());
                        shorter.push(json!({ "op": "setItem", "sequence": sequence, "item": it.id(), "patch": { "words": words } }));
                    }
                }
            } else if it.end() > end {
                trims.push(w.trim(it, "start", end));
            } else {
                inside.push(it.id().to_string());
            }
        }
        for t in &trims {
            let of = if t["edge"] == "end" {
                &mut out_at
            } else {
                &mut into_at
            };
            of.extend(t["item"].as_str().map(str::to_string));
        }
        w.apply(trims)?;
        if soft {
            let assets = &w.now.project.assets;
            let mut fades = Vec::new();
            for it in w.items() {
                let Item::Clip(c) = it else { continue };
                let heard = assets.get(&c.asset).is_some_and(|a| a.has_audio);
                if c.audio == Some(false) || !heard {
                    continue;
                }
                let mut patch = Map::new();
                if into_at.contains(&c.id) {
                    patch.insert("soundFadeIn".into(), json!(SOFT));
                }
                if out_at.contains(&c.id) {
                    patch.insert("soundFadeOut".into(), json!(SOFT));
                }
                if !patch.is_empty() {
                    fades.push(json!({ "op": "setItem", "sequence": sequence, "item": c.id, "patch": patch }));
                }
            }
            w.apply(fades)?;
        }

        // A caption that is not there stands in for the range, so the gap is exactly it even where nothing ends at its
        // edges.
        let mut seq = w.seq().clone();
        for t in seq.tracks.iter_mut().filter(|t| !t.locked) {
            t.ripple = w.through.contains(&t.id);
        }
        let cut = Item::Caption(CaptionItem {
            id: VIRTUAL.into(),
            start,
            version: 1,
            duration: end - start,
            text: String::new(),
            style: "default".into(),
            look: None,
            words: None,
            heard: None,
        });
        let mut virt = seq.tracks[0].with_items(vec![cut]);
        virt.id = VIRTUAL.into();
        virt.kind = TrackKind::Caption;
        virt.locked = false;
        virt.ripple = true;
        seq.tracks.push(virt);
        inside.push(VIRTUAL.into());
        let mut plan = ripple_delete(&seq, &inside);
        plan.ops.retain(|o| o["item"] != VIRTUAL);
        w.apply(plan.ops)?;
        w.apply(shorter)?;
        out.shifted -= end - start;
        out.stopped = out.stopped.or(plan.stopped);
        out.drifted.extend(plan.drifted);
    }
    out.ops = w.ops;
    Ok(out)
}
