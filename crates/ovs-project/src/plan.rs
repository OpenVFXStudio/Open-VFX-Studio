//! Planning timeline edits: ripple, gaps, moving many items, duplicates and detached sound (port of
//! `packages/project/src/plan.ts`, which has the rest: trims, slips, paste, reorder). Pure: a plan is a list of JSON ops
//! that [`crate::apply_json`] takes as one batch, in an order in which no op meets an overlap on the way. It never
//! fails; [`Plan::stopped`] says why it does less than was asked.
//!
//! What holds for every plan:
//! - Items on a locked track are left out (`stopped` locked, with the track) and the rest is done.
//! - A Subject-on-top copy (`linkedTo`) comes along with its original; clips that share a `link` only when the caller
//!   passes them ([`with_linked`]).
//! - Nothing is overwritten and nothing is deleted but what was named, and what a ripple cuts out of the captions.
//! - Markers and review comments (resolved ones too) follow a ripple by one rule, and no other plan.
//! - A ripple takes the unlocked tracks along, but for those with `ripple` false ("Follow cuts" off): they neither move
//!   nor hold it up. The tracks the edit is made on always take part. What belongs to something that goes (a linked
//!   partner, a Subject-on-top copy or its original) goes along on such a track where there is room, else it stays and
//!   has `Drifted`.
//! - A ripple never pulls apart what belongs together: a clip that goes takes its sound along though that begins before
//!   the cut (a J cut), and one that stays keeps it. The picture decides ([`Board::leads_of`]).
//! - Captions never hold a ripple up: they are words over the picture, so the frames that close are cut out of them, and
//!   one of which next to nothing is left goes ([`CAPTION_MIN`]). The items the edit is made on are left as the edit makes
//!   them.
//! - The first op on an item carries `expect`, the version the plan was made for.
//!
//! Both languages are pinned by `conformance/plan/plan-cases.json`: a change here is a change there.
use std::collections::{HashMap, HashSet};

use indexmap::{IndexMap, IndexSet};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::caption_words::cut_words;
use crate::schema::{ClipItem, DEFAULT_TRANSFORM, Item, Sequence, TrackKind};

/// A caption that a ripple cuts shorter than this many frames goes: it would only flash (0.2 s at 30 fps).
pub const CAPTION_MIN: i64 = 6;

/// Why a plan does less than was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    /// Items on a locked track were left out.
    Locked,
    /// Frame 0 or the last track was reached.
    NoRoom,
    /// Another item is in the way.
    Collision,
    /// A partner of something that went (on a track that does not follow cuts, or before the place where room was made)
    /// had no room to go along and is out of step now.
    Drifted,
}

/// The first reason a plan stopped, and where. `why` and `track` are what both languages say; the rest is for the words
/// an agent gets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Stop {
    pub why: Why,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
    /// `Collision`: it held a ripple up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<Held>,
    /// `Collision`: the item in the way, or the one that is at frame 0 already.
    #[serde(skip)]
    pub item: Option<String>,
    /// `Collision`: the frame the item in the way ends at once the plan is done; none for one that is at frame 0.
    #[serde(skip)]
    pub until: Option<i64>,
    /// `Collision`: the frames it falls short of what was asked.
    #[serde(skip)]
    pub short: i64,
}

/// All the tracks that hold a ripple up, but for those it is made on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Held {
    /// Those that could stay out of it (`ripple` false).
    pub tracks: Vec<String>,
    /// Those where the item in the way belongs to one the edit is made on, so it should go along.
    pub linked: Vec<String>,
    /// What is in the way on them.
    #[serde(skip)]
    pub by: Vec<HeldBy>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldBy {
    pub track: String,
    pub item: String,
    /// The frame the item ends at once the plan is done.
    pub until: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub ops: Vec<Value>,
    pub stopped: Option<Stop>,
    /// The new items' ids ([`detach_audio`], [`duplicate_items`]).
    pub created: Vec<String>,
    /// A ripple: the frames by which everything after its last gap moved (negative: earlier).
    pub shifted: i64,
    /// A ripple: the items that had no room to go along with their partners (`Why::Drifted`), also when it stopped for
    /// another reason first.
    pub drifted: Vec<String>,
}

/// Makes the ids of new items ("i"), tracks ("t") and links ("l"): [`crate::new_id`], or a counter in the tests.
pub type IdMaker<'a> = &'a mut dyn FnMut(&str) -> String;

const KINDS: [TrackKind; 3] = [TrackKind::Video, TrackKind::Audio, TrackKind::Caption];

// The board: a sequence as the plan's ops leave it ---------------------------------------------------------------

struct Cell {
    id: String,
    version: i64,
    /// Index in [`Board::rows`].
    row: usize,
    start: i64,
    len: i64,
    /// Where a ripple is taking it; [`Board::settle`] makes it so.
    to: i64,
    /// An op names it already, so the next one carries no `expect`.
    named: bool,
    /// The ripple is made on it: it does not lead its partners.
    edited: bool,
    caption: bool,
    /// A caption: the frames a ripple is cutting out of it, how many and which (as the sequence has them, the last
    /// first).
    lost: i64,
    cuts: Vec<(i64, i64)>,
}

impl Cell {
    /// A caption makes way for a ripple, unless the ripple is made on it.
    fn gives_way(&self) -> bool {
        self.caption && !self.edited
    }
}

struct Row {
    id: String,
    kind: TrackKind,
    locked: bool,
    muted: bool,
    solo: bool,
    /// A ripple moves its items and is held up by them.
    ripples: bool,
    /// The ripple is made on it.
    own: bool,
    /// Indices in [`Board::cells`], by start.
    cells: Vec<usize>,
}

/// A marker or a review comment: its frame, and where a ripple is taking it.
struct Mark {
    comment: bool,
    id: String,
    at: i64,
    to: i64,
}

/// An item (the first) that begins on another frame than the partner it goes with.
type Uneven = (usize, usize);

/// How far a gap may close before a frame on one row, and what holds it to that.
struct Room {
    frames: i64,
    /// The item in the way; none when frame 0 is.
    by: Option<usize>,
    /// The first item that would go too far.
    of: usize,
}

/// The frames taken out of a row in one gap, and where they end.
struct Gone {
    row: usize,
    frames: i64,
    end: i64,
}

struct Board<'a> {
    seq: &'a Sequence,
    new_id: IdMaker<'a>,
    cells: Vec<Cell>,
    rows: Vec<Row>,
    /// The rows in the file's order (new ones may come between).
    order: Vec<usize>,
    marks: Vec<Mark>,
    ops: Vec<Value>,
    /// The first reason, with the cell in the way.
    stopped: Option<(Stop, Option<usize>)>,
    /// What held a ripple up: the row, the cell in the way there, and whether that belongs to an edited one.
    held: Vec<(usize, usize, bool)>,
    uneven: Option<Vec<Uneven>>,
    shifted: i64,
    drifted: Vec<String>,
}

impl<'a> Board<'a> {
    fn new(seq: &'a Sequence, new_id: IdMaker<'a>) -> Self {
        let mut cells = Vec::new();
        let mut rows = Vec::with_capacity(seq.tracks.len());
        for (row, t) in seq.tracks.iter().enumerate() {
            let first = cells.len();
            cells.extend(t.items.iter().map(|it| Cell {
                id: it.id().to_string(),
                version: it.version(),
                row,
                start: it.start(),
                len: it.end() - it.start(),
                to: it.start(),
                named: false,
                edited: false,
                caption: matches!(it, Item::Caption(_)),
                lost: 0,
                cuts: vec![],
            }));
            rows.push(Row {
                id: t.id.clone(),
                kind: t.kind,
                locked: t.locked,
                muted: t.muted,
                solo: t.solo,
                ripples: !t.locked && t.ripple,
                own: false,
                cells: (first..cells.len()).collect(),
            });
        }
        let mark = |comment: bool, id: &String, at: i64| Mark {
            comment,
            id: id.clone(),
            at,
            to: at,
        };
        let marks = seq
            .markers
            .iter()
            .map(|m| mark(false, &m.id, m.at))
            .chain(seq.comments.iter().map(|c| mark(true, &c.id, c.at)))
            .collect();
        Board {
            seq,
            new_id,
            order: (0..rows.len()).collect(),
            cells,
            rows,
            marks,
            ops: Vec::new(),
            stopped: None,
            held: Vec::new(),
            uneven: None,
            shifted: 0,
            drifted: Vec::new(),
        }
    }

    /// The first reason stays.
    fn stop(&mut self, why: Why, row: usize, short: i64, by: Option<usize>) {
        if self.stopped.is_none() {
            let stop = Stop {
                why,
                track: Some(self.rows[row].id.clone()),
                held: None,
                item: by.map(|c| self.cells[c].id.clone()),
                until: None,
                short,
            };
            self.stopped = Some((stop, by));
        }
    }

    fn plan(self) -> Plan {
        let cells = &self.cells;
        let of = |row: usize| self.held.iter().filter(move |h| h.0 == row);
        let ids = |linked: bool| -> Vec<String> {
            let rows = self.order.iter().filter(|&&r| of(r).next().is_some());
            rows.filter(|&&r| of(r).any(|h| h.2) == linked)
                .map(|&r| self.rows[r].id.clone())
                .collect()
        };
        let held = (!self.held.is_empty()).then(|| Held {
            tracks: ids(false),
            linked: ids(true),
            by: self
                .order
                .iter()
                .flat_map(|&r| of(r))
                .map(|&(row, c, _)| HeldBy {
                    track: self.rows[row].id.clone(),
                    item: cells[c].id.clone(),
                    until: cells[c].start + cells[c].len,
                })
                .collect(),
        });
        Plan {
            stopped: self.stopped.map(|(s, by)| Stop {
                until: by.map(|c| cells[c].start + cells[c].len),
                held: held.filter(|_| s.why == Why::Collision),
                ..s
            }),
            ops: self.ops,
            created: Vec::new(),
            shifted: self.shifted,
            drifted: self.drifted,
        }
    }

    fn end(&self, c: usize) -> i64 {
        self.cells[c].start + self.cells[c].len
    }

    /// The place in the row of its first cell that starts at or after `frame`.
    fn first_from(&self, row: usize, frame: i64) -> usize {
        self.rows[row]
            .cells
            .partition_point(|&c| self.cells[c].start < frame)
    }

    /// The first cell of the row overlapping `[start, start + len)` that `skip` does not pass over.
    fn in_the_way(
        &self,
        row: usize,
        start: i64,
        len: i64,
        skip: impl Fn(usize) -> bool,
    ) -> Option<usize> {
        let i = self.first_from(row, start);
        let cells = &self.rows[row].cells;
        let before = i.checked_sub(1).map(|p| cells[p]);
        before
            .filter(|&b| self.end(b) > start && !skip(b))
            .or_else(|| {
                cells[i..]
                    .iter()
                    .copied()
                    .take_while(|&c| self.cells[c].start < start + len)
                    .find(|&c| !skip(c))
            })
    }

    /// The cells of these ids that may be edited, in the sequence's order; locked ones stop the plan.
    fn pick(&mut self, ids: &[String]) -> Vec<usize> {
        let want: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let (mut out, mut locked) = (Vec::new(), None);
        for &row in &self.order {
            for &c in &self.rows[row].cells {
                if !want.contains(self.cells[c].id.as_str()) {
                    continue;
                }
                if self.rows[row].locked {
                    locked.get_or_insert(row);
                } else {
                    out.push(c);
                }
            }
        }
        if let Some(row) = locked {
            self.stop(Why::Locked, row, 0, None);
        }
        out
    }

    fn of_kind(&self, kind: TrackKind) -> Vec<usize> {
        self.order
            .iter()
            .copied()
            .filter(|&r| self.rows[r].kind == kind)
            .collect()
    }

    /// An op on a cell with `fields`; `expect` on its first op only (each op raises the version).
    fn push(&mut self, op: &str, c: usize, fields: Value) {
        let cell = &mut self.cells[c];
        let mut o = json!({ "op": op, "sequence": self.seq.id, "item": cell.id });
        if !cell.named {
            o["expect"] = json!(cell.version);
        }
        cell.named = true;
        if let (Some(o), Value::Object(f)) = (o.as_object_mut(), fields) {
            o.extend(f);
        }
        self.ops.push(o);
    }

    /// A new track, in front of the last one of its kind. A video track goes right after the last video track in the
    /// file, so it does not cover the captions; the others go to the end.
    fn add_row(&mut self, kind: TrackKind, solo: bool) -> usize {
        let n = self.of_kind(kind).len() + 1;
        let id = (self.new_id)("t");
        self.ops.push(json!({ "op": "addTrack", "sequence": self.seq.id, "kind": kind, "name": new_track_name(kind, n), "id": id }));
        if solo {
            self.ops.push(json!({ "op": "setTrack", "sequence": self.seq.id, "track": id, "patch": { "solo": true } }));
        }
        let mut at = self.order.len();
        if kind == TrackKind::Video {
            at = self
                .order
                .iter()
                .rposition(|&r| self.rows[r].kind == TrackKind::Video)
                .map_or(0, |i| i + 1);
            if at < self.order.len() {
                self.ops.push(
                    json!({ "op": "moveTrack", "sequence": self.seq.id, "track": id, "index": at }),
                );
            }
        }
        self.rows.push(Row {
            id,
            kind,
            locked: false,
            muted: false,
            solo,
            ripples: true,
            own: false,
            cells: Vec::new(),
        });
        self.order.insert(at, self.rows.len() - 1);
        self.rows.len() - 1
    }

    /// The row of `kind` with this index among its kind, made when it is not there.
    fn row_at(&mut self, kind: TrackKind, index: usize) -> usize {
        loop {
            if let Some(&row) = self.of_kind(kind).get(index) {
                return row;
            }
            self.add_row(kind, false);
        }
    }

    fn take_out(&mut self, c: usize) {
        self.rows[self.cells[c].row].cells.retain(|&x| x != c);
    }

    fn put_in(&mut self, c: usize) {
        let i = self.first_from(self.cells[c].row, self.cells[c].start);
        self.rows[self.cells[c].row].cells.insert(i, c);
    }

    fn remove(&mut self, c: usize) {
        self.push("deleteItem", c, json!({}));
        self.take_out(c);
    }

    /// Adds `item` (a new item as JSON, with its id and start), `len` frames long.
    fn add(&mut self, row: usize, item: Value, len: i64) {
        let start = item["start"].as_i64().unwrap_or(0);
        self.cells.push(Cell {
            id: item["id"].as_str().unwrap_or_default().to_string(),
            version: 1,
            row,
            start,
            len,
            to: start,
            named: true,
            edited: false,
            caption: item["type"] == "caption",
            lost: 0,
            cuts: vec![],
        });
        let track = &self.rows[row].id;
        self.ops.push(
            json!({ "op": "addItem", "sequence": self.seq.id, "track": track, "item": item }),
        );
        self.put_in(self.cells.len() - 1);
    }

    fn move_to(&mut self, c: usize, row: usize, to: i64) {
        let mut fields = json!({ "start": to });
        if row != self.cells[c].row {
            fields["track"] = json!(self.rows[row].id);
        }
        self.push("moveItem", c, fields);
        self.take_out(c);
        let cell = &mut self.cells[c];
        (cell.row, cell.start, cell.to) = (row, to, to);
        self.put_in(c);
    }

    /// Moves cells to where they are to go (`cell -> (row, frame)`). The places must be free once all have moved; the
    /// order is such that each is free when its op comes: to the left from the first, to the right from the last, and
    /// what is still in a place goes first. In a ring (each waits for the next) one steps aside past the end and
    /// comes back.
    fn place(&mut self, targets: IndexMap<usize, (usize, i64)>) {
        let mut left = targets;
        left.retain(|&c, &mut (row, to)| row != self.cells[c].row || to != self.cells[c].start);
        let there = self.rows.iter().flat_map(|r| &r.cells);
        let mut aside = there.map(|&c| self.end(c)).max().unwrap_or(0);
        for (&c, &(_, to)) in &left {
            aside = aside.max(to + self.cells[c].len);
        }
        let (mut back, mut on): (Vec<usize>, Vec<usize>) = left
            .keys()
            .partition(|&&c| left[&c].1 <= self.cells[c].start);
        back.sort_by_key(|&c| self.cells[c].start);
        on.sort_by_key(|&c| std::cmp::Reverse(self.cells[c].start));
        let mut waiting = HashSet::new();
        for c in back.into_iter().chain(on) {
            if left.contains_key(&c) {
                self.go(c, &mut left, &mut waiting, &mut aside);
            }
        }
    }

    fn go(
        &mut self,
        c: usize,
        left: &mut IndexMap<usize, (usize, i64)>,
        waiting: &mut HashSet<usize>,
        aside: &mut i64,
    ) {
        let (row, to) = left[&c];
        waiting.insert(c);
        while let Some(other) = self.in_the_way(row, to, self.cells[c].len, |x| x == c) {
            if !left.contains_key(&other) {
                break;
            }
            if waiting.contains(&other) {
                let past = *aside;
                *aside += self.cells[other].len;
                self.move_to(other, self.cells[other].row, past);
            } else {
                self.go(other, left, waiting, aside);
            }
        }
        waiting.remove(&c);
        left.swap_remove(&c);
        if row != self.cells[c].row || to != self.cells[c].start {
            self.move_to(c, row, to);
        }
    }

    /// The items a ripple is made on: their tracks take part in it, whatever `ripple` says.
    fn edit(&mut self, cells: &[usize]) {
        for &c in cells {
            self.cells[c].edited = true;
            let row = &mut self.rows[self.cells[c].row];
            (row.ripples, row.own) = (true, true);
        }
    }

    /// Those on `rows` whose partner there begins on another frame. Of a group, the items on one track decide for the
    /// others, each for those nearest to it: on a track the ripple is made on, else on a video track, the first of these
    /// in the file. A group with an edited item has none: the edit is about where its other half stays.
    fn leads_of(&self, rows: &[usize]) -> Vec<Uneven> {
        let group_of = partners_of(self.seq);
        let all = self.cells.iter().enumerate();
        let edited: HashSet<usize> = all
            .filter(|(_, c)| c.edited)
            .filter_map(|(c, _)| group_of.get(&c).copied())
            .collect();
        let mut groups: IndexMap<usize, Vec<usize>> = IndexMap::new();
        for &c in rows.iter().flat_map(|&r| &self.rows[r].cells) {
            if let Some(&g) = group_of.get(&c).filter(|g| !edited.contains(g)) {
                groups.entry(g).or_default().push(c);
            }
        }
        let rank = |c: usize| {
            let r = &self.rows[self.cells[c].row];
            (r.own, r.kind == TrackKind::Video)
        };
        let mut out = Vec::new();
        for cells in groups.values() {
            let first = cells[1..]
                .iter()
                .fold(cells[0], |m, &c| if rank(c) > rank(m) { c } else { m });
            let row = self.cells[first].row;
            let (leads, others): (Vec<usize>, Vec<usize>) =
                cells.iter().partition(|&&c| self.cells[c].row == row);
            for c in others {
                let start = self.cells[c].start;
                let far = |&&x: &&usize| (self.cells[x].start - start).abs();
                if let Some(&lead) = leads.iter().min_by_key(far)
                    && self.cells[lead].start != start
                {
                    out.push((c, lead));
                }
            }
        }
        out
    }

    /// The items that do not go by their own place when a ripple takes along what starts at or after `from`: the partner
    /// they go with is on the other side of it.
    fn odd(&mut self, from: i64, rows: Option<&[usize]>) -> IndexSet<usize> {
        let named;
        let all = match rows {
            Some(rows) => {
                named = self.leads_of(rows);
                &named
            }
            None => {
                if self.uneven.is_none() {
                    let ripples = |r: &usize| self.rows[*r].ripples;
                    let rows: Vec<usize> = self.order.iter().copied().filter(ripples).collect();
                    self.uneven = Some(self.leads_of(&rows));
                }
                self.uneven.as_deref().unwrap_or_default()
            }
        };
        let goes = |c: usize| self.cells[c].start >= from;
        let odd = all.iter().filter(|&&(c, lead)| goes(c) != goes(lead));
        odd.map(|&(c, _)| c).collect()
    }

    /// On the tracks a ripple leaves alone, what belongs to an item that goes (of several to the one that starts
    /// nearest) goes by the same frames, so the two stay in step. Where it would land on something that stays, it stays
    /// itself.
    fn take_partners(&mut self) {
        let alone = |r: &&usize| !self.rows[**r].locked && !self.rows[**r].ripples;
        let rows: Vec<usize> = self.order.iter().filter(alone).copied().collect();
        if rows.is_empty() {
            return;
        }
        let group_of = partners_of(self.seq);
        let mut leads: HashMap<usize, Vec<usize>> = HashMap::new();
        for &row in self.order.iter().filter(|&&r| self.rows[r].ripples) {
            for &c in &self.rows[row].cells {
                if let Some(&g) = group_of.get(&c).filter(|_| !self.cells[c].edited) {
                    leads.entry(g).or_default().push(c);
                }
            }
        }
        for row in rows {
            let mut amounts = IndexSet::from([0]);
            let (mut back, mut on) = (Vec::new(), Vec::new());
            for c in self.rows[row].cells.clone() {
                let start = self.cells[c].start;
                let far = |&&x: &&usize| (self.cells[x].start - start).abs();
                let of = group_of.get(&c).and_then(|g| leads.get(g));
                let Some(&lead) = of.and_then(|l| l.iter().min_by_key(far)) else {
                    continue;
                };
                let by = self.cells[lead].to - self.cells[lead].start;
                if by == 0 {
                    continue;
                }
                self.cells[c].to += by;
                amounts.insert(by);
                if by < 0 {
                    back.push(c);
                } else {
                    on.push(c);
                }
            }
            on.reverse();
            back.extend(on);
            // From the one that goes first, so that what stays for it is known; again when one stayed that others were
            // clear of.
            let mut stayed = true;
            while stayed {
                stayed = false;
                for &c in &back {
                    let Cell { start, len, to, .. } = self.cells[c];
                    let hit = |by: i64| {
                        let clear =
                            |x: usize| x == c || self.cells[x].to - self.cells[x].start != by;
                        self.in_the_way(row, to - by, len, clear)
                    };
                    let by = amounts.iter().find_map(|&by| hit(by));
                    if to == start || (to >= 0 && by.is_none()) {
                        continue;
                    }
                    self.cells[c].to = start;
                    stayed = true;
                    self.drifted.push(self.cells[c].id.clone());
                    self.stop(Why::Drifted, row, (to - start).abs(), by);
                }
            }
        }
    }

    /// Makes the ripple so far (`to`) real. `alone`: it was made on some rows only, and the others keep still.
    fn settle(&mut self, alone: bool) {
        if !alone {
            self.take_partners();
        }
        for row in self.order.clone() {
            for c in self.rows[row].cells.clone().into_iter().rev() {
                if self.cells[c].gives_way() {
                    self.shorten(c);
                }
            }
        }
        let mut targets = IndexMap::new();
        for &row in &self.order {
            for &c in &self.rows[row].cells {
                if self.cells[c].to != self.cells[c].start {
                    targets.insert(c, (row, self.cells[c].to));
                }
            }
        }
        self.place(targets);
        for m in self.marks.iter().filter(|m| m.to != m.at) {
            let (op, key) = if m.comment {
                ("setComment", "comment")
            } else {
                ("setMarker", "marker")
            };
            self.ops.push(
                json!({ "op": op, "sequence": self.seq.id, key: m.id, "patch": { "at": m.to } }),
            );
        }
    }

    /// Makes what a ripple cut out of a caption real, where it is; it moves after that.
    fn shorten(&mut self, c: usize) {
        let Cell {
            row,
            start,
            len,
            to,
            lost,
            ..
        } = self.cells[c];
        // Gaps that lie over each other can take what follows it further than its own end.
        let cells = &self.rows[row].cells;
        let next = cells.iter().skip_while(|&&x| x != c).nth(1);
        let room = next.map_or(i64::MAX, |&n| self.cells[n].to - to);
        let left = (len - lost).min(room);
        if left >= len {
            return;
        }
        if left < CAPTION_MIN {
            self.remove(c);
        } else {
            self.push("trimItem", c, json!({ "edge": "end", "to": start + left }));
            self.cells[c].len = left;
            self.words(c);
        }
    }

    /// Takes the frames cut out of a caption out of its words' times.
    fn words(&mut self, c: usize) {
        let (id, start) = (&self.cells[c].id, self.cells[c].start);
        let mut items = self.seq.tracks.iter().flat_map(|t| &t.items);
        let Some(Item::Caption(caption)) = items.find(|i| i.id() == id) else {
            return;
        };
        let (Some(words), false) = (&caption.words, self.cells[c].cuts.is_empty()) else {
            return;
        };
        let mut words = words.clone();
        for (from, to) in std::mem::take(&mut self.cells[c].cuts) {
            words = cut_words(&words, (from - start).max(0), to - start);
        }
        self.push("setItem", c, json!({ "patch": { "words": words } }));
    }

    /// Takes everything that starts at or after `from` along by `by` frames on the rows that ripple, and the markers and
    /// comments from there on; or on the unlocked ones of the rows named, and those stay. What belongs together goes, or
    /// stays, together; to the right only where nothing that stays is in its way.
    fn shift(&mut self, from: i64, by: i64, only: Option<&[usize]>) {
        let takes_part = |r: &usize| {
            let r = &self.rows[*r];
            !r.locked && (only.is_some() || r.ripples)
        };
        let rows = only.unwrap_or(&self.order).iter().copied();
        let rows: Vec<usize> = rows.filter(takes_part).collect();
        let mut odd = self.odd(from, only.is_some().then_some(&rows));
        for &row in &rows {
            for i in self.first_from(row, from)..self.rows[row].cells.len() {
                let c = self.rows[row].cells[i];
                self.cells[c].to += by;
            }
        }
        for &c in &odd {
            let goes = self.cells[c].start >= from;
            self.cells[c].to += if goes { -by } else { by };
        }
        if by > 0 {
            let touched: IndexSet<usize> = odd.iter().map(|&c| self.cells[c].row).collect();
            for row in touched {
                self.keep_clear(row, from, by, &mut odd);
            }
        }
        if only.is_none() {
            for m in self.marks.iter_mut().filter(|m| m.at >= from) {
                m.to += by;
            }
        }
        self.shifted += by;
    }

    /// Room was made on a row: those of `odd` that would lie on another item now go by their own place after all.
    fn keep_clear(&mut self, row: usize, from: i64, by: i64, odd: &mut IndexSet<usize>) {
        let cells = self.rows[row].cells.clone();
        loop {
            // The first that stays after each that goes, from the last on.
            let mut next: Option<usize> = None;
            let mut hit = None;
            for &c in cells.iter().rev() {
                let cell = &self.cells[c];
                if (cell.start >= from) == odd.contains(&c) {
                    next = Some(c);
                } else if let Some(n) = next.filter(|&n| cell.to + cell.len > self.cells[n].to) {
                    hit = Some(if odd.contains(&c) { (c, n) } else { (n, c) });
                    break;
                }
            }
            let Some((c, other)) = hit else { return };
            odd.shift_remove(&c);
            let cell = &mut self.cells[c];
            cell.to += if cell.start >= from { by } else { -by };
            self.drifted.push(self.cells[c].id.clone());
            self.stop(Why::Drifted, row, by, Some(other));
        }
    }

    /// How many frames may close before `end` on a row (`None`: all), and what holds it to that. `odd`: see there.
    fn room_at(&self, row: usize, end: i64, odd: &IndexSet<usize>) -> Option<Room> {
        let all = &self.rows[row].cells;
        if !odd.is_empty() && all.iter().any(|c| odd.contains(c)) {
            let mut out: Option<Room> = None;
            let mut by = None;
            for &c in all {
                let cell = &self.cells[c];
                if (cell.start >= end) == odd.contains(&c) {
                    by = Some(c);
                    continue;
                }
                let before = by.map_or(0, |b: usize| self.cells[b].to + self.cells[b].len);
                let frames = cell.to - before;
                if out.as_ref().is_none_or(|r| frames < r.frames) {
                    out = Some(Room { frames, by, of: c });
                }
            }
            return out;
        }
        let i = self.first_from(row, end);
        let cells = &self.rows[row].cells;
        let first = cells.get(i).copied();
        let mut next = first;
        for &c in cells[..i].iter().rev() {
            if !self.cells[c].gives_way() {
                let of = next?;
                let next = &self.cells[of];
                let edge = if next.start < end { end } else { next.to };
                return Some(Room {
                    frames: edge - self.cells[c].to - self.cells[c].len,
                    by: Some(c),
                    of,
                });
            }
            next = Some(c);
        }
        first.map(|of| Room {
            frames: self.cells[of].to,
            by: None,
            of,
        })
    }

    /// Cuts the `by` frames before `end` out of the captions of the rows that ripple: both ends go where a marker there
    /// goes.
    fn cut_captions(&mut self, end: i64, by: i64) {
        for row in 0..self.rows.len() {
            if !self.rows[row].ripples {
                continue;
            }
            for i in (0..self.first_from(row, end)).rev() {
                let c = &mut self.cells[self.rows[row].cells[i]];
                if c.start + c.len <= end - by {
                    break;
                }
                if !c.gives_way() {
                    continue;
                }
                let until = c.to + c.len - c.lost;
                let to = if c.start + c.len >= end {
                    until - by
                } else {
                    until.min(end - by)
                };
                c.to = c.to.min(end - by);
                c.lost = c.len - (to - c.to);
                c.cuts.push((end - by, end));
            }
        }
    }

    /// Notes every row that has less than `want` frames of room before `end`.
    fn hold(&mut self, end: i64, want: i64, odd: &IndexSet<usize>) {
        let mut group_of = None;
        for row in self.order.clone() {
            if !self.rows[row].ripples || self.rows[row].own {
                continue;
            }
            let Some(Room {
                frames,
                by: Some(by),
                ..
            }) = self.room_at(row, end, odd)
            else {
                continue;
            };
            if frames >= want {
                continue;
            }
            let group_of = group_of.get_or_insert_with(|| partners_of(self.seq));
            let mine = group_of.get(&by).is_some_and(|g| {
                let edited = |(c, _): &(usize, &Cell)| self.cells[*c].edited;
                let all = self.cells.iter().enumerate();
                all.filter(edited).any(|(c, _)| group_of.get(&c) == Some(g))
            });
            if !self.held.iter().any(|h| (h.0, h.1) == (row, by)) {
                self.held.push((row, by, mine));
            }
        }
    }

    /// Closes the gap from `start` to one of `ends` (one, unless what leaves the gap ends on different frames).
    /// Everything from the end on moves left by one amount, at most as far as every row that ripples has room; of several
    /// ends one that parts no pair is taken where anything closes, of these the one that closes most, the earliest on a
    /// tie. Markers and comments in the frames that go (those right before the end) go to where they began, and captions
    /// lose those frames. Close the last gap first. `gone`: what was taken out of the rows in this gap; frames of a
    /// picture that stay open there are told.
    fn close(&mut self, start: i64, ends: &[i64], gone: &[Gone]) {
        /// An end, how much closes before it, the row that holds it back with what is in the way there, and what does not
        /// go by its own place then.
        struct Try {
            end: i64,
            by: i64,
            at: Option<(usize, Room)>,
            odd: IndexSet<usize>,
        }
        let mut ends = ends.to_vec();
        ends.sort_unstable();
        ends.dedup();
        let mut tries: Vec<Try> = Vec::new();
        for end in ends {
            let odd = self.odd(end, None);
            let (mut by, mut at) = (end - start, None);
            for &row in self.order.iter().filter(|&&r| self.rows[r].ripples) {
                if let Some(room) = self.room_at(row, end, &odd).filter(|r| r.frames < by) {
                    by = room.frames;
                    at = Some((row, room));
                }
            }
            tries.push(Try { end, by, at, odd });
        }
        let rank = |t: &Try| (t.by > 0 && t.odd.is_empty(), t.by);
        let better = |m: usize, t: usize| {
            if rank(&tries[t]) > rank(&tries[m]) {
                t
            } else {
                m
            }
        };
        let Some(best) = (0..tries.len()).reduce(better) else {
            return;
        };
        let Try { end, by, .. } = tries[best];
        let open = |g: &&Gone| {
            let row = &self.rows[g.row];
            row.kind == TrackKind::Video
                && by < g.frames
                && self.first_from(g.row, g.end) < row.cells.len()
        };
        let short = match &tries[best].at {
            Some(_) => Some((best, end - start - by.max(0))),
            None => gone.iter().find(open).and_then(|g| {
                let at = tries.iter().position(|t| t.end == g.end)?;
                Some((at, g.frames - by))
            }),
        };
        if let Some((i, frames)) = short {
            let t = &tries[i];
            let at = t.at.as_ref().map(|(row, r)| (*row, r.by, r.of));
            let apart = || t.odd.first().map(|&c| (self.cells[c].row, None, c));
            if let Some((row, before, of)) = at.or_else(apart) {
                self.stop(Why::Collision, row, frames, before);
                if let Some((s, None)) = &mut self.stopped {
                    s.item.get_or_insert_with(|| self.cells[of].id.clone());
                }
            }
            self.hold(t.end, t.end - start, &t.odd);
        }
        if by <= 0 {
            return;
        }
        self.cut_captions(end, by);
        for m in self.marks.iter_mut().filter(|m| m.at < end) {
            m.to = m.to.min(end - by);
        }
        self.shift(end, -by, None);
    }

    /// The smallest number of tracks to go on (towards the front, or down) so that nothing is hit: every entry
    /// (index among `rows`, start, length) moved that far is free, on an unlocked track or on one that is not there yet.
    /// The entries keep their shape.
    fn free_shift(
        &self,
        rows: &[usize],
        entries: &[(usize, i64, i64)],
        skip: impl Fn(usize) -> bool,
    ) -> usize {
        // Past the last track everything is free.
        (0..rows.len())
            .find(|up| {
                entries.iter().all(|&(index, start, len)| {
                    rows.get(index + up).is_none_or(|&row| {
                        !self.rows[row].locked && self.in_the_way(row, start, len, &skip).is_none()
                    })
                })
            })
            .unwrap_or(rows.len())
    }
}

/// The name a new track gets when nothing else is known; `n` of its kind there are then.
pub fn new_track_name(kind: TrackKind, n: usize) -> String {
    match kind {
        TrackKind::Video => format!("V{n}"),
        TrackKind::Audio => format!("A{n}"),
        TrackKind::Caption if n == 1 => "Captions".into(),
        TrackKind::Caption => format!("Captions {n}"),
    }
}

// Links ----------------------------------------------------------------------------------------------------------

/// `ids` (those in the sequence, once each) followed by what belongs to them.
fn together(seq: &Sequence, ids: &[String], link: bool) -> Vec<String> {
    let mut items: HashMap<&str, Option<&ClipItem>> = HashMap::new();
    let mut by_link: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut copies: HashMap<&str, Vec<&str>> = HashMap::new();
    for it in seq.tracks.iter().flat_map(|t| &t.items) {
        let clip = clip_of(it);
        items.insert(it.id(), clip);
        if let Some(l) = clip.and_then(|c| c.link.as_deref()) {
            by_link.entry(l).or_default().push(it.id());
        }
        if let Some(o) = clip.and_then(|c| c.linked_to.as_deref()) {
            copies.entry(o).or_default().push(it.id());
        }
    }
    let mut out: IndexSet<&str> = ids
        .iter()
        .map(String::as_str)
        .filter(|id| items.contains_key(id))
        .collect();
    // It grows while it is walked: what is added brings its own along.
    let mut i = 0;
    while let Some(&id) = out.get_index(i) {
        i += 1;
        let Some(clip) = items[id] else { continue };
        if let Some(l) = clip.link.as_deref().filter(|_| link) {
            out.extend(&by_link[l]);
        }
        out.extend(copies.get(id).into_iter().flatten());
    }
    out.into_iter().map(str::to_string).collect()
}

/// Which items belong together, over any number of links and Subject-on-top copies: for each item that belongs to
/// something (by its place among all of the sequence, as in [`Board::cells`]) the group it is in.
fn partners_of(seq: &Sequence) -> HashMap<usize, usize> {
    let items = || seq.tracks.iter().flat_map(|t| &t.items).enumerate();
    let places: HashMap<&str, usize> = items().map(|(i, it)| (it.id(), i)).collect();
    fn root(up: &HashMap<usize, usize>, mut i: usize) -> usize {
        while let Some(&n) = up.get(&i).filter(|&&n| n != i) {
            i = n;
        }
        i
    }
    let mut up: HashMap<usize, usize> = HashMap::new();
    let mut links: HashMap<&str, usize> = HashMap::new();
    let mut originals: HashMap<&str, usize> = HashMap::new();
    for (i, clip) in items().filter_map(|(i, it)| Some((i, clip_of(it)?))) {
        let linked = clip.link.as_deref().map(|l| *links.entry(l).or_insert(i));
        // Copies whose original is gone still belong together.
        let original = clip.linked_to.as_deref().map(|o| {
            let place = places.get(o).copied();
            *originals.entry(o).or_insert(place.unwrap_or(i))
        });
        for other in linked.into_iter().chain(original) {
            let (a, b) = (root(&up, i), root(&up, other));
            up.insert(a, b);
            up.entry(b).or_insert(b);
        }
    }
    up.keys().map(|&i| (i, root(&up, i))).collect()
}

fn clip_of(it: &Item) -> Option<&ClipItem> {
    match it {
        Item::Clip(c) => Some(c),
        _ => None,
    }
}

/// `ids` with the clips linked to them (`link`) and the Subject-on-top copies of all of these. A copy does not bring its
/// original. The given ids come first; ids that are not in the sequence are dropped.
pub fn with_linked(seq: &Sequence, ids: &[String]) -> Vec<String> {
    together(seq, ids, true)
}

/// `ids` with their Subject-on-top copies only: what every plan takes along by itself.
pub fn with_copies(seq: &Sequence, ids: &[String]) -> Vec<String> {
    together(seq, ids, false)
}

// Moving ---------------------------------------------------------------------------------------------------------

/// What [`move_items`] does: `delta` frames and `track_delta` tracks, counting the tracks of an item's own kind in the
/// file's order (positive: towards the front for video, down for sound and captions).
#[derive(Debug, Clone, Copy, Default)]
pub struct MoveBy {
    pub delta: i64,
    pub track_delta: i64,
    /// Only items on tracks of this kind change tracks.
    pub kind: Option<TrackKind>,
    /// They stay on their tracks and go as far as their neighbours let them (a nudge).
    pub keep_tracks: bool,
}

/// Moves items, all by one amount; they stop together at frame 0 and at the last track. Where one would land on an item
/// that stays, the moved items of its kind go on together to the next tracks where all of them are free (locked ones are
/// not), and to new tracks when there are none, so what lies over what stays the same.
pub fn move_items(seq: &Sequence, ids: &[String], o: MoveBy, new_id: IdMaker) -> Plan {
    let mut b = Board::new(seq, new_id);
    let cells = b.pick(&with_copies(seq, ids));
    let Some(first) = cells.iter().copied().min_by_key(|&c| b.cells[c].start) else {
        return b.plan();
    };
    let moved: HashSet<usize> = cells.iter().copied().collect();
    let mut delta = o.delta.max(-b.cells[first].start);
    if delta != o.delta {
        b.stop(Why::NoRoom, b.cells[first].row, 0, None);
    }
    let mut targets = IndexMap::new();
    if o.keep_tracks {
        let asked = delta;
        let mut held = None;
        for &row in &b.order {
            let mut list = b.rows[row].cells.clone();
            if asked > 0 {
                list.reverse();
            }
            let mut stays = None;
            for c in list {
                if !moved.contains(&c) {
                    stays = Some(c);
                } else if let Some(s) = stays {
                    let room = if asked > 0 {
                        b.cells[s].start - b.end(c)
                    } else {
                        b.cells[c].start - b.end(s)
                    };
                    if room < delta.abs() {
                        delta = delta.signum() * room;
                        held = Some((row, s));
                    }
                }
            }
        }
        if let Some((row, s)) = held {
            b.stop(Why::Collision, row, (asked - delta).abs(), Some(s));
        }
        for c in cells {
            targets.insert(c, (b.cells[c].row, b.cells[c].start + delta));
        }
        b.place(targets);
        return b.plan();
    }
    for kind in KINDS {
        let rows = b.of_kind(kind);
        let mine: Vec<(usize, usize)> = cells
            .iter()
            .filter_map(|&c| Some((c, rows.iter().position(|&r| r == b.cells[c].row)?)))
            .collect();
        let indices = || mine.iter().map(|m| m.1);
        let (Some(low), Some(high)) = (indices().min(), indices().max()) else {
            continue;
        };
        let want = match o.kind {
            Some(k) if k != kind => 0,
            _ => o.track_delta,
        };
        let by = want.clamp(-(low as i64), (rows.len() - 1 - high) as i64);
        if by != want {
            b.stop(
                Why::NoRoom,
                rows[if want < 0 { low } else { high }],
                0,
                None,
            );
        }
        let entries: Vec<(usize, i64, i64)> = mine
            .iter()
            .map(|&(c, i)| {
                let cell = &b.cells[c];
                ((i as i64 + by) as usize, cell.start + delta, cell.len)
            })
            .collect();
        let up = b.free_shift(&rows, &entries, |c| moved.contains(&c));
        for (&(c, _), &(index, start, _)) in mine.iter().zip(&entries) {
            targets.insert(c, (b.row_at(kind, index + up), start));
        }
    }
    b.place(targets);
    b.plan()
}

// Ripple ---------------------------------------------------------------------------------------------------------

/// Deletes items (with their copies) and closes the gaps: everything at or after a gap's end moves left on every track
/// that follows cuts by one amount. Deleted items that overlap or touch in time leave one gap, others one each. An item spanning a
/// gap stays, and when the rest would run into it, that closes up as far as it can (`Collision`, with all that holds it up
/// in `held`); captions lose the frames that close instead. Items that end on different frames (a drifted pair, a J cut)
/// leave a gap that can be taken to end at any of them: at one where no pair that stays is cut in two, of these where most
/// closes, the earliest on a tie. Markers and comments from the gap's end on move by the same amount, whatever is locked;
/// one in the closed part goes to its start.
pub fn ripple_delete(seq: &Sequence, ids: &[String]) -> Plan {
    let mut new_id = crate::new_id;
    let mut b = Board::new(seq, &mut new_id);
    let cells = b.pick(&with_copies(seq, ids));
    struct Gap {
        start: i64,
        /// Where it is over, and the ends in it.
        over: i64,
        ends: Vec<i64>,
        gone: Vec<Gone>,
    }
    let mut spans: Vec<(i64, i64, usize)> = cells
        .iter()
        .map(|&c| (b.cells[c].start, b.end(c), b.cells[c].row))
        .collect();
    spans.sort_by_key(|s| s.0);
    let mut gaps: Vec<Gap> = Vec::new();
    for (start, end, row) in spans {
        if gaps.last().is_none_or(|g| start > g.over) {
            gaps.push(Gap {
                start,
                over: end,
                ends: Vec::new(),
                gone: Vec::new(),
            });
        }
        let Some(gap) = gaps.last_mut() else { continue };
        gap.over = gap.over.max(end);
        gap.ends.push(end);
        match gap.gone.iter_mut().find(|g| g.row == row) {
            Some(g) => (g.frames, g.end) = (g.frames + end - start, end),
            None => gap.gone.push(Gone {
                row,
                frames: end - start,
                end,
            }),
        }
    }
    b.edit(&cells);
    for c in cells {
        b.remove(c);
    }
    for g in gaps.iter().rev() {
        b.close(g.start, &g.ends, &g.gone);
    }
    b.settle(false);
    b.plan()
}

/// Closes the empty place at frame `at` of a track (its id), as a ripple over it and every track that follows cuts,
/// markers and comments too. No ops when an item is there or none follows.
pub fn close_gap(seq: &Sequence, track: &str, at: i64) -> Plan {
    let mut new_id = crate::new_id;
    let mut b = Board::new(seq, &mut new_id);
    let Some(row) = b.rows.iter().position(|r| r.id == track) else {
        return b.plan();
    };
    if b.rows[row].locked {
        b.stop(Why::Locked, row, 0, None);
        return b.plan();
    }
    let i = b.first_from(row, at + 1);
    let cells = &b.rows[row].cells;
    let start = i.checked_sub(1).map_or(0, |p| b.end(cells[p]));
    let Some(&next) = cells.get(i).filter(|_| start <= at) else {
        return b.plan();
    };
    (b.rows[row].ripples, b.rows[row].own) = (true, true);
    b.close(start, &[b.cells[next].start], &[]);
    b.settle(false);
    b.plan()
}

/// Opens `length` empty frames at `at`: everything that starts there or later moves right on every track that follows
/// cuts, and the markers and comments with it; or on `tracks` (ids) only, and those stay. An item spanning `at` stays whole
/// where it is.
pub fn insert_gap(seq: &Sequence, at: i64, length: i64, tracks: Option<&[String]>) -> Plan {
    insert_gap_on(seq, at, length, tracks, None)
}

/// The same, also on the track `on` when it does not follow cuts: the edit is made on it.
pub(crate) fn insert_gap_on(
    seq: &Sequence,
    at: i64,
    length: i64,
    tracks: Option<&[String]>,
    on: Option<&str>,
) -> Plan {
    let mut new_id = crate::new_id;
    let mut b = Board::new(seq, &mut new_id);
    if length <= 0 {
        return b.plan();
    }
    if let Some(r) = b.rows.iter_mut().find(|r| Some(r.id.as_str()) == on)
        && !r.locked
    {
        (r.ripples, r.own) = (true, true);
    }
    let rows: Option<Vec<usize>> = tracks.map(|t| {
        let named = |r: &usize| t.contains(&b.rows[*r].id);
        b.order.iter().copied().filter(named).collect()
    });
    for &r in rows.iter().flatten() {
        if b.rows[r].locked {
            b.stop(Why::Locked, r, 0, None);
        }
    }
    b.shift(at, length, rows.as_deref());
    b.settle(rows.is_some());
    b.plan()
}

/// [`insert_gap`] on every track that follows cuts and on `own` whether they do or not: room for something put there
/// (a held picture).
pub fn make_room(seq: &Sequence, at: i64, length: i64, own: &[String]) -> Plan {
    let mut new_id = crate::new_id;
    let mut b = Board::new(seq, &mut new_id);
    for r in &mut b.rows {
        if own.contains(&r.id) && !r.locked {
            (r.ripples, r.own) = (true, true);
        }
    }
    b.shift(at, length, None);
    b.settle(false);
    b.plan()
}

// Copies ---------------------------------------------------------------------------------------------------------

/// Copies items, with their Subject-on-top copies, to right after the last of them ends, on their own tracks. Where they
/// would land on others, those of a kind go on together to the next tracks where all are free, or to new ones: nothing
/// makes way. Links and `linkedTo` among the copied items are tied anew between the new ones, transitions too; one whose
/// other end was not copied is dropped. Items on locked tracks can be copied. `created` holds the new ids in the sequence's order. The
/// ids are made in this order: items, links, tracks.
pub fn duplicate_items(seq: &Sequence, ids: &[String], new_id: IdMaker) -> Plan {
    struct Copied<'s> {
        item: &'s Item,
        kind: TrackKind,
        /// The track's index among those of its kind.
        row: usize,
        id: String,
    }
    let mut b = Board::new(seq, new_id);
    let want: HashSet<String> = with_copies(seq, ids).into_iter().collect();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut copied: Vec<Copied> = Vec::new();
    for t in &seq.tracks {
        let n = seen.entry(t.kind.as_str()).or_default();
        for item in t.items.iter().filter(|it| want.contains(it.id())) {
            copied.push(Copied {
                item,
                kind: t.kind,
                row: *n,
                id: (b.new_id)("i"),
            });
        }
        *n += 1;
    }
    let (Some(first), Some(end)) = (
        copied.iter().map(|c| c.item.start()).min(),
        copied.iter().map(|c| c.item.end()).max(),
    ) else {
        return b.plan();
    };
    let by = end - first;
    let new_ids: HashMap<&str, String> =
        copied.iter().map(|c| (c.item.id(), c.id.clone())).collect();
    let mut members: IndexMap<&str, usize> = IndexMap::new();
    for l in copied
        .iter()
        .filter_map(|c| clip_of(c.item)?.link.as_deref())
    {
        *members.entry(l).or_default() += 1;
    }
    let links: HashMap<&str, String> = members
        .into_iter()
        .filter(|&(_, n)| n > 1)
        .map(|(l, _)| (l, (b.new_id)("l")))
        .collect();
    let mut rows: HashMap<&str, usize> = HashMap::new();
    for kind in KINDS {
        let mine: Vec<&Copied> = copied.iter().filter(|c| c.kind == kind).collect();
        let entries: Vec<(usize, i64, i64)> = mine
            .iter()
            .map(|c| (c.row, c.item.start() + by, c.item.end() - c.item.start()))
            .collect();
        let up = b.free_shift(&b.of_kind(kind), &entries, |_| false);
        for c in mine {
            rows.insert(c.item.id(), b.row_at(kind, c.row + up));
        }
    }
    for c in &copied {
        let Ok(Value::Object(mut item)) = serde_json::to_value(c.item) else {
            continue;
        };
        item.shift_remove("version");
        item.insert("id".into(), json!(c.id));
        item.insert("start".into(), json!(c.item.start() + by));
        if let Some(clip) = clip_of(c.item) {
            tie(&mut item, "link", clip.link.as_deref(), &links);
            tie(&mut item, "linkedTo", clip.linked_to.as_deref(), &new_ids);
        }
        if let Some(t) = c.item.transition() {
            match new_ids.get(t.to.as_str()) {
                Some(to) => item["transition"]["to"] = json!(to),
                None => {
                    item.shift_remove("transition");
                }
            }
        }
        let len = c.item.end() - c.item.start();
        b.add(rows[c.item.id()], Value::Object(item), len);
    }
    let mut p = b.plan();
    p.created = copied.into_iter().map(|c| c.id).collect();
    p
}

/// `item[key]` as the new thing that stands for `old`, or without it.
fn tie(item: &mut Map<String, Value>, key: &str, old: Option<&str>, new: &HashMap<&str, String>) {
    match old.and_then(|o| new.get(o)) {
        Some(n) => {
            item.insert(key.into(), json!(n));
        }
        None => {
            item.shift_remove(key);
        }
    }
}

/// Takes the sound of clips on video tracks out onto sound tracks: the clip gets `audio: false`, and a clip of its own
/// with the same source range, speed, volume, sound settings, marked beats and fades (and crossfade, when both clips of a
/// cut are taken) goes on the first sound track that is free there (not a locked or a muted one, where it would fall
/// silent, and one on solo only if the picture's is), else on a new one. Both get one new `link`. `has_audio` says whether
/// an asset is a
/// video with sound; clips without, and those whose sound is out already, are passed over. `created` holds the new clips
/// in the sequence's order. The ids are made in this order, clip by clip: link, item, track.
pub fn detach_audio(
    seq: &Sequence,
    ids: &[String],
    has_audio: impl Fn(&str) -> bool,
    new_id: IdMaker,
) -> Plan {
    let mut b = Board::new(seq, new_id);
    let clips: HashMap<&str, &ClipItem> = seq
        .tracks
        .iter()
        .flat_map(|t| &t.items)
        .filter_map(|it| Some((it.id(), clip_of(it)?)))
        .collect();
    let mut created = Vec::new();
    // The clips taken, each with its sound's cell.
    let mut sounds: IndexMap<&str, usize> = IndexMap::new();
    for c in b.pick(ids) {
        let Some(&clip) = clips.get(b.cells[c].id.as_str()) else {
            continue;
        };
        let from = &b.rows[b.cells[c].row];
        let (video, solo) = (from.kind == TrackKind::Video, from.solo);
        if !video || clip.audio == Some(false) || !has_audio(&clip.asset) {
            continue;
        }
        let link = (b.new_id)("l");
        let id = (b.new_id)("i");
        let patch = json!({ "patch": { "audio": false, "link": link } });
        b.push("setItem", c, patch);
        let (start, len) = (b.cells[c].start, b.cells[c].len);
        let free = b.of_kind(TrackKind::Audio).into_iter().find(|&r| {
            let row = &b.rows[r];
            !row.locked
                && !row.muted
                && row.solo == solo
                && b.in_the_way(r, start, len, |_| false).is_none()
        });
        let row = free.unwrap_or_else(|| b.add_row(TrackKind::Audio, solo));
        let mut sound = json!({
            "id": id, "type": "clip", "start": start, "asset": clip.asset, "in": clip.r#in, "out": clip.out,
            "volumeDb": clip.volume_db, "transform": DEFAULT_TRANSFORM, "link": link,
        });
        if let Some(speed) = &clip.speed {
            sound["speed"] = json!(speed);
            for (k, v) in [
                ("speedFrom", clip.speed_from),
                ("speedCut", clip.speed_cut),
                ("duration", clip.duration),
            ] {
                if let Some(v) = v {
                    sound[k] = json!(v);
                }
            }
        }
        if let Some(s) = &clip.sound {
            sound["sound"] = json!(s);
        }
        if clip.beats.is_some() {
            sound["beats"] = json!(true);
        }
        for (k, v) in [
            ("fadeIn", clip.fade_in),
            ("fadeOut", clip.fade_out),
            ("soundFadeIn", clip.sound_fade_in),
            ("soundFadeOut", clip.sound_fade_out),
        ] {
            if let Some(v) = v {
                sound[k] = json!(v);
            }
        }
        b.add(row, sound, len);
        sounds.insert(&clip.id, b.cells.len() - 1);
        created.push(id);
    }
    for (id, &from) in &sounds {
        let Some(t) = &clips[id].transition else {
            continue;
        };
        let Some(&to) = sounds.get(t.to.as_str()).filter(|_| t.sound != Some(false)) else {
            continue;
        };
        let (a, z) = (&b.cells[from], &b.cells[to]);
        if a.row == z.row && z.start == a.start + a.len {
            let mut cross = json!({ "to": z.id, "kind": "dissolve", "length": t.length });
            if let Some(align) = t.align {
                cross["align"] = json!(align);
            }
            b.push("setItem", from, json!({ "patch": { "transition": cross } }));
        }
    }
    let mut p = b.plan();
    p.created = created;
    p
}
