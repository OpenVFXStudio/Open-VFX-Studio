//! Captions shown at the same time stand over each other instead of being drawn into each other. Where each goes is
//! decided once for as long as it shows, over the whole timeline, so none jumps while it is read and the preview, a
//! frame and every part of a render agree. Lengths are project pixels. The TS twin is `packages/project/src/
//! caption-stack.ts`; `conformance/captions/stack.json` pins both.
use std::collections::HashMap;

use ovs_project::{CaptionLook, CaptionPlace, Keyed, State, TrackKind};
use serde::{Deserialize, Serialize};

use crate::caption_plain::{plain_look, wrap_plain};
use crate::captions::{CaptionFile, CaptionSizes, key_of};
use crate::compose::resolve::resolve_timeline;
use crate::compose::resolve::{Layer, LayerKind, LayerSource, Range, ResolveError};
use crate::preflight::sequence_length;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackBox {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

impl StackBox {
    fn bottom(&self) -> i64 {
        self.y + self.h
    }
    fn meets(&self, o: &StackBox) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.bottom() && o.y < self.bottom()
    }
}

/// A caption as the stack sees it, in the order they are drawn (the first caption track first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct StackLine {
    pub start: i64,
    pub end: i64,
    pub place: CaptionPlace,
    /// Put where it is by hand (its look has a `dx` or `dy`): it stays there and the others step around it.
    pub fixed: bool,
}

impl StackLine {
    /// `size`: the project's picture; where a new track's words stand in it is nobody's own choice.
    fn of(l: &Layer, look: Option<&CaptionLook>, size: (i64, i64)) -> StackLine {
        let place = look.and_then(|k| k.place).unwrap_or(CaptionPlace::Bottom);
        let moved = |v: Option<i64>| v.unwrap_or(0) != 0;
        let fresh = CaptionLook::fresh_dy(place, size.0, size.1);
        StackLine {
            start: l.start,
            end: l.end,
            place,
            fixed: look.is_some_and(|k| moved(k.dx) || (moved(k.dy) && k.dy != Some(fresh))),
        }
    }
}

/// For each line, those that keep their place before it does: the ones shown at some moment with it that are put by
/// hand, and those drawn before it. Empty for a line that is put by hand, and for one nobody shares a moment with.
pub fn stack_under(lines: &[StackLine]) -> Vec<Vec<usize>> {
    let mut out = vec![vec![]; lines.len()];
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|&i| (lines[i].start, i));
    let mut open: Vec<usize> = vec![];
    for i in order {
        open.retain(|&j| lines[j].end > lines[i].start);
        for &j in &open {
            // `later` waits for `first`: a hand-put one is first, then the one drawn first.
            let (first, later) = match (lines[i].fixed, lines[j].fixed) {
                (true, false) => (i, j),
                (false, true) => (j, i),
                _ => (i.min(j), i.max(j)),
            };
            if !lines[later].fixed {
                out[later].push(first);
            }
        }
        open.push(i);
    }
    for u in &mut out {
        u.sort_unstable();
    }
    out
}

/// How far down (up below 0) `b` goes to be clear of `taken`: away from its edge of the frame, else the other way where
/// that fits, else as far as the frame lets it. 0 when it is clear where it is.
fn clear_shift(b: StackBox, place: CaptionPlace, taken: &[StackBox], height: i64) -> i64 {
    // Between two captions that stand over each other.
    let gap = ((height as f64 * 0.008).round() as i64).max(2);
    let run = |up: bool| {
        let mut at = b;
        while let Some(t) = taken.iter().find(|t| at.meets(t)) {
            at.y = if up {
                t.y - gap - b.h
            } else {
                t.bottom() + gap
            };
        }
        at.y
    };
    let fits = |y: i64| y >= 0 && y + b.h <= height;
    if !taken.iter().any(|t| b.meets(t)) {
        return 0;
    }
    let up = place == CaptionPlace::Bottom;
    let first = run(up);
    if fits(first) {
        return first - b.y;
    }
    let other = run(!up);
    if fits(other) {
        return other - b.y;
    }
    first.min(height - b.h).max(0) - b.y
}

/// The shift of each line; `boxes`: where each stands alone, `None` when there is nothing to see of it.
pub fn stack_shifts(lines: &[StackLine], boxes: &[Option<StackBox>], height: i64) -> Vec<i64> {
    let under = stack_under(lines);
    let mut out = vec![0; lines.len()];
    // Those put by hand wait for nobody, and every other line only for them and for lines before it.
    for i in 0..lines.len() {
        let Some(b) = boxes[i].filter(|_| !under[i].is_empty()) else {
            continue;
        };
        let at = |&j: &usize| {
            let o = boxes[j]?;
            Some(StackBox {
                y: o.y + out[j],
                ..o
            })
        };
        let taken: Vec<StackBox> = under[i].iter().filter_map(at).collect();
        out[i] = clear_shift(b, lines[i].place, &taken, height);
    }
    out
}

/// Where a caption without a look is written (`drawtext`, compose/graph.rs), near enough to stack it: 56 px, never
/// wrapped, its last line 12 % above the bottom, as wide as the frame.
pub fn plain_box(text: &str, width: i64, height: i64) -> Option<StackBox> {
    if text.trim().is_empty() {
        return None;
    }
    let h = text.split('\n').count() as i64 * 74;
    let y = (height as f64 * 0.88).round() as i64 - h + 9;
    Some(StackBox {
        x: 0,
        y,
        w: width,
        h: h - 18,
    })
}

/// The captions of a whole sequence that share a moment with another one.
#[derive(Default)]
pub struct CaptionStack {
    lines: Vec<Layer>,
    under: Vec<Vec<usize>>,
    size: (i64, i64),
}

fn text_of(l: &Layer) -> Option<(&str, Option<&CaptionLook>)> {
    match &l.source {
        LayerSource::Text { text, look, .. } => Some((text, look.as_ref())),
        _ => None,
    }
}

impl CaptionStack {
    /// Nothing for a project whose captions cannot meet: with fewer than two caption tracks in use the timeline is not
    /// even looked at.
    pub fn of(
        state: &State,
        seq_id: &str,
        sizes: CaptionSizes,
    ) -> Result<CaptionStack, ResolveError> {
        let tracks = state.sequences.values().flat_map(|s| &s.tracks);
        let used = |t: &&ovs_project::Track| {
            t.kind == TrackKind::Caption && !t.muted && !t.items.is_empty()
        };
        if tracks.filter(used).nth(1).is_none() {
            return Ok(CaptionStack::default());
        }
        let whole = Range {
            start: 0,
            end: sequence_length(state, seq_id),
        };
        let mut lines = resolve_timeline(state, seq_id, whole, "")?;
        lines.retain(|l| l.kind == LayerKind::Caption);
        wrap_plain(&mut lines, sizes);
        let frame = state.frame_of(seq_id);
        let size = (frame.width, frame.height);
        let under = stack_under(&Self::seen(&lines, size));
        Ok(CaptionStack { lines, under, size })
    }

    fn seen(lines: &[Layer], size: (i64, i64)) -> Vec<StackLine> {
        // The look a wide caption without one is wrapped with has its place from us, not from a person.
        let plain = plain_look(size.1 as u32);
        let look = |l| text_of(l).and_then(|(_, k)| k).filter(|k| **k != plain);
        lines
            .iter()
            .map(|l| StackLine::of(l, look(l), size))
            .collect()
    }

    fn at(&self, l: &Layer) -> Option<usize> {
        self.lines
            .iter()
            .position(|o| o.item_id == l.item_id && o.start <= l.start && l.start < o.end)
    }

    /// The captions to measure for `shown`: what they wait for, and what those wait for.
    pub fn needed<'a>(&'a self, shown: impl IntoIterator<Item = &'a Layer>) -> Vec<&'a Layer> {
        let mut found = vec![false; self.lines.len()];
        let captions = shown.into_iter().filter(|l| l.kind == LayerKind::Caption);
        let mut left: Vec<usize> = match self.under.iter().all(Vec::is_empty) {
            true => vec![],
            false => captions.filter_map(|l| self.at(l)).collect(),
        };
        while let Some(i) = left.pop() {
            for &j in &self.under[i] {
                if !std::mem::replace(&mut found[j], true) {
                    left.push(j);
                }
            }
        }
        let used = self.lines.iter().zip(&found);
        used.filter(|(_, f)| **f).map(|(l, _)| l).collect()
    }

    /// Each caption's shift, by its place in the whole timeline. A caption that was not drawn (not `needed`) counts as
    /// one with nothing to see.
    pub fn shifts(&self, files: &HashMap<String, CaptionFile>) -> Shifts<'_> {
        if self.under.iter().all(Vec::is_empty) {
            return Shifts {
                stack: self,
                by: vec![],
            };
        }
        let measured = |l: &Layer| {
            let (text, look) = text_of(l)?;
            match look {
                Some(_) => files.get(&key_of(&l.source)?)?.area,
                None => plain_box(text, self.size.0, self.size.1),
            }
        };
        let boxes: Vec<_> = self.lines.iter().map(measured).collect();
        Shifts {
            stack: self,
            by: stack_shifts(&Self::seen(&self.lines, self.size), &boxes, self.size.1),
        }
    }
}

pub struct Shifts<'a> {
    stack: &'a CaptionStack,
    by: Vec<i64>,
}

impl Shifts<'_> {
    /// Moves the captions among `layers`: a caption's own transform is its shift, in project pixels. Every caption's
    /// shift, for what is kept from an earlier render; nothing when none moved.
    pub fn apply(&self, layers: &mut [Layer]) -> Vec<i64> {
        let mut made = vec![];
        for l in layers.iter_mut().filter(|l| l.kind == LayerKind::Caption) {
            if self.by.iter().all(|v| *v == 0) {
                break;
            }
            let by = self.stack.at(l).map_or(0, |i| self.by[i]);
            if by != 0 {
                l.transform.y = Keyed::Num(by as f64);
            }
            made.push(by);
        }
        if made.iter().all(|v| *v == 0) {
            made.clear();
        }
        made
    }
}

/// How far a caption is moved, in whole even pixels of an output `scale` times the project (the picture is 4:2:0).
pub(crate) fn shift_of(l: &Layer, scale: f64) -> i64 {
    match l.transform.y {
        Keyed::Num(y) if y != 0.0 => ((y * scale / 2.0).round() * 2.0) as i64,
        _ => 0,
    }
}
