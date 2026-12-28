//! Edit history, agent runs and per-run undo: port of `packages/project/src/history.ts`.
//!
//! Recorded ops and inverses are kept as wire JSON (`serde_json::Value`) and applied through
//! [`apply_json`](crate::apply_json), so a history written by the TypeScript core replays with exactly the TS
//! semantics (the typed [`Op`](crate::Op) payloads are looser than the wire schema).
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::error::OpError;
use crate::ids::new_id;
use crate::ops::{Actor, ActorKind, ApplyOpts, ApplyResult, State, Touched, apply_json};
use crate::schema::Track;

/// The name OVS's own edits carry (an agent's, as actors go): a preview is ready, a comment was sent.
pub const OWN_NAME: &str = "ovs-core";

/// What an undo is about: a whole run or one entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UndoTarget {
    Run {
        #[serde(rename = "runId")]
        run_id: String,
    },
    Entry {
        #[serde(rename = "entryId")]
        entry_id: String,
    },
}

impl UndoTarget {
    pub fn run(id: impl Into<String>) -> Self {
        UndoTarget::Run { run_id: id.into() }
    }
    pub fn entry(id: impl Into<String>) -> Self {
        UndoTarget::Entry {
            entry_id: id.into(),
        }
    }
}

/// One recorded batch. `ops`/`inverse` are wire ops.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub actor: Actor,
    #[serde(default)]
    pub run_id: Option<String>,
    pub description: String,
    pub ops: Vec<Value>,
    pub inverse: Vec<Value>,
    /// itemId -> version after this entry.
    pub touched: Touched,
    pub at: String,
    pub undone: bool,
    /// Set on the entry that records an undo: what it undid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_of: Option<UndoTarget>,
}

/// An entry without its ops (I6): what lists and the UI need.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntrySummary {
    pub id: String,
    pub actor: Actor,
    pub run_id: Option<String>,
    pub description: String,
    pub at: String,
    pub undone: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_of: Option<UndoTarget>,
    /// The file names of the assets this entry added, in order (an import's files): a list, so a name with ", " in
    /// it is never read as two.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// The one file whose marked part is all this entry changed: nothing of the timeline, so Undo takes it back only
    /// where that file is on screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marks: Option<String>,
}

/// What [`History::record`] takes: an entry without `id`, `at` and `undone`.
#[derive(Debug, Clone, PartialEq)]
pub struct NewEntry {
    pub actor: Actor,
    pub run_id: Option<String>,
    pub description: String,
    pub ops: Vec<Value>,
    pub inverse: Vec<Value>,
    pub touched: Touched,
    pub undo_of: Option<UndoTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub actor: Actor,
    pub description: String,
    pub started_at: String,
    #[serde(default)]
    pub ended_at: Option<String>,
    /// Where the agent was; absent for people, and for runs from before it was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<RunSide>,
}

/// Where the agent of a run was: in the chat in OVS, or in its own app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunSide {
    InApp,
    External,
}

impl RunSide {
    pub fn parse(s: &str) -> Option<RunSide> {
        match s {
            "inApp" => Some(RunSide::InApp),
            "external" => Some(RunSide::External),
            _ => None,
        }
    }
}

/// One line of history/history.jsonl: a new entry, a run's current state (the latest line for a run id wins),
/// or entries marked undone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum HistoryRecord {
    Entry { entry: Entry },
    Run { run: Run },
    Undone { ids: Vec<String> },
}

/// `History.toJSON()`: also the legacy history/history.json format.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryJson {
    pub entries: Vec<Entry>,
    pub runs: Vec<Run>,
}

/// Undo ops (wire JSON, applied as one batch) and the conflicts left out of them.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UndoPlan {
    pub ops: Vec<Value>,
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum HistoryError {
    #[error("run {0} not found")]
    RunNotFound(String),
    #[error("entry {0} not found")]
    EntryNotFound(String),
    /// Applying an undo plan failed (e.g. a race made a version stale).
    #[error(transparent)]
    Op(#[from] OpError),
}

/// Result of [`History::undo`] (the core's undo).
#[derive(Debug, Clone, PartialEq)]
pub struct UndoOutcome {
    /// Number of `restoreItems` entries applied (0 when nothing was applied).
    pub undone: usize,
    pub conflicts: Vec<String>,
    /// The plan's ops (empty when not applied).
    pub ops: Vec<Value>,
    /// The apply result when ops were applied.
    pub result: Option<ApplyResult>,
    /// Entries changed or created: the `Undo: …` entry, then the entries newly marked undone.
    pub changed: Vec<EntrySummary>,
}

pub fn summarize(e: &Entry) -> EntrySummary {
    EntrySummary {
        id: e.id.clone(),
        actor: e.actor.clone(),
        run_id: e.run_id.clone(),
        description: e.description.clone(),
        at: e.at.clone(),
        undone: e.undone,
        undo_of: e.undo_of.clone(),
        files: e
            .ops
            .iter()
            .filter(|op| op["op"] == "addAsset")
            .filter_map(|op| op["asset"]["path"].as_str())
            .map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string())
            .collect(),
        marks: only_marks(&e.ops),
    }
}

/// The asset of `ops` when they do nothing but set the marks of that one.
fn only_marks(ops: &[Value]) -> Option<String> {
    let of = |op: &Value| {
        let patch = op["patch"].as_object()?;
        (op["op"] == "setAsset" && patch.len() == 1 && patch.contains_key("marks"))
            .then(|| op["asset"].as_str())
            .flatten()
            .map(str::to_string)
    };
    let first = of(ops.first()?)?;
    ops.iter()
        .all(|op| of(op).as_deref() == Some(first.as_str()))
        .then_some(first)
}

/// `new Date().toISOString()`: UTC with milliseconds, e.g. `2026-12-06T09:30:00.123Z`.
pub fn now_iso() -> String {
    iso_of(SystemTime::now())
}

/// A time as `Date.toISOString()` writes it (UTC with milliseconds).
pub fn iso_of(t: SystemTime) -> String {
    let d = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        d.subsec_millis()
    )
}

/// itemId -> version of every item in the state (the core's `currentVersions`).
pub fn current_versions(state: &State) -> HashMap<String, i64> {
    let mut m = HashMap::new();
    for s in state.sequences.values() {
        for t in &s.tracks {
            for it in &t.items {
                m.insert(it.id().to_string(), it.version());
            }
        }
    }
    m
}

// --- wire-op helpers --------------------------------------------------------------------------------------

fn op_name(op: &Value) -> &str {
    op.get("op").and_then(Value::as_str).unwrap_or("")
}

fn int(v: Option<&Value>) -> Option<i64> {
    let v = v?;
    v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))
}

/// A `restoreItems` op's entries (empty for any other op).
fn restore_entries(op: &Value) -> &[Value] {
    if op_name(op) != "restoreItems" {
        return &[];
    }
    op.get("items")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn str_at<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// A restore entry's `put`, or `None` when absent (or null).
fn put_of(r: &Value) -> Option<&Value> {
    r.get("put").filter(|p| !p.is_null())
}

fn put_version(r: &Value) -> Option<i64> {
    int(put_of(r)?.get("item")?.get("version"))
}

/// `inversePhase`: ops that take away context items run after the items are restored.
fn is_after_phase(op: &Value) -> bool {
    matches!(
        op_name(op),
        "removeTrack" | "removeAsset" | "removeSequence"
    )
}

/// What the target did to one item, merged over all its entries (oldest first).
struct ItemTrail {
    sequence: String,
    /// The `put` from before the target's first touch; None = the target created the item.
    first: Option<Value>,
    /// Version after the target's last touch; None = the target's last touch deleted it.
    last: Option<i64>,
    /// Highest version the item ever had inside the target (keeps re-created items monotonic, R14).
    max_version: i64,
    /// Index in the history of the target's first entry touching the item.
    first_index: usize,
    /// Someone outside the target wrote the item after the target first touched it.
    interfered: bool,
}

/// Item ids an entry wrote: its `touched` plus every id its inverse restores (covers deletes).
/// The version an entry found an item at (its inverse's `put`), or `None` when it made the item.
fn found_version(e: &Entry, id: &str) -> Option<i64> {
    e.inverse
        .iter()
        .flat_map(restore_entries)
        .find(|r| str_at(r, "id") == id)
        .and_then(put_version)
}

fn ids_written(e: &Entry) -> Vec<&str> {
    let mut ids: Vec<&str> = e.touched.keys().map(String::as_str).collect();
    for op in &e.inverse {
        for r in restore_entries(op) {
            ids.push(str_at(r, "id"));
        }
    }
    ids
}

// --- History ----------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct History {
    list: Vec<Entry>,
    run_list: Vec<Run>,
    by_id: HashMap<String, usize>,
    /// Changes not yet handed out by drain() (the persistence log).
    log: Vec<HistoryRecord>,
}

impl History {
    pub fn new(entries: Vec<Entry>, runs: Vec<Run>) -> Self {
        let mut h = History {
            run_list: runs,
            ..Default::default()
        };
        for e in entries {
            h.push(e);
        }
        h
    }

    fn push(&mut self, e: Entry) {
        // `new History(entries)` keeps duplicates in the list; the map points at the last one, like a JS Map.
        self.by_id.insert(e.id.clone(), self.list.len());
        self.list.push(e);
    }

    /// Rebuilds a history from its log lines (later lines win).
    pub fn from_records(records: impl IntoIterator<Item = HistoryRecord>) -> Self {
        let mut h = History::default();
        let mut runs: IndexMap<String, Run> = IndexMap::new();
        for r in records {
            match r {
                HistoryRecord::Entry { entry } => {
                    if !h.by_id.contains_key(&entry.id) {
                        h.push(entry);
                    }
                }
                HistoryRecord::Run { run } => {
                    runs.insert(run.id.clone(), run);
                }
                HistoryRecord::Undone { ids } => {
                    for id in ids {
                        if let Some(&i) = h.by_id.get(&id) {
                            h.list[i].undone = true;
                        }
                    }
                }
            }
        }
        h.run_list = runs.into_values().collect();
        h
    }

    /// Every line needed to rebuild this history from scratch (runs first).
    pub fn snapshot_records(&self) -> Vec<HistoryRecord> {
        let runs = self
            .run_list
            .iter()
            .map(|run| HistoryRecord::Run { run: run.clone() });
        let entries = self.list.iter().map(|entry| HistoryRecord::Entry {
            entry: entry.clone(),
        });
        runs.chain(entries).collect()
    }

    /// The changes since the last drain, oldest first, for an append-only log.
    pub fn drain(&mut self) -> Vec<HistoryRecord> {
        std::mem::take(&mut self.log)
    }

    pub fn begin_run(&mut self, actor: &Actor, description: &str) -> Run {
        self.begin_run_of(actor, description, None)
    }

    pub fn begin_run_of(&mut self, actor: &Actor, description: &str, side: Option<RunSide>) -> Run {
        let run = Run {
            id: new_id("r"),
            actor: actor.clone(),
            description: description.to_string(),
            started_at: now_iso(),
            ended_at: None,
            side,
        };
        self.run_list.push(run.clone());
        self.log.push(HistoryRecord::Run { run: run.clone() });
        run
    }

    pub fn end_run(&mut self, run_id: &str) -> Result<(), HistoryError> {
        let run = self
            .run_list
            .iter_mut()
            .find(|r| r.id == run_id)
            .ok_or_else(|| HistoryError::RunNotFound(run_id.to_string()))?;
        if run.ended_at.is_none() {
            run.ended_at = Some(now_iso());
            let run = run.clone();
            self.log.push(HistoryRecord::Run { run });
        }
        Ok(())
    }

    /// Records an applied batch. An undo is recorded like any other edit (description `Undo: …`, `undo_of` set).
    pub fn record(&mut self, entry: NewEntry) -> Result<Entry, HistoryError> {
        if let Some(run_id) = &entry.run_id
            && !self.run_list.iter().any(|r| &r.id == run_id)
        {
            return Err(HistoryError::RunNotFound(run_id.clone()));
        }
        let e = Entry {
            id: new_id("h"),
            actor: entry.actor,
            run_id: entry.run_id,
            description: entry.description,
            ops: entry.ops,
            inverse: entry.inverse,
            touched: entry.touched,
            at: now_iso(),
            undone: false,
            undo_of: entry.undo_of,
        };
        self.push(e.clone());
        self.log.push(HistoryRecord::Entry { entry: e.clone() });
        Ok(e)
    }

    pub fn entries(&self) -> &[Entry] {
        &self.list
    }

    /// All entries without their ops (cheap; I6).
    pub fn summaries(&self) -> Vec<EntrySummary> {
        self.list.iter().map(summarize).collect()
    }

    /// One entry by id.
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.by_id.get(id).map(|&i| &self.list[i])
    }

    pub fn runs(&self) -> &[Run] {
        &self.run_list
    }

    pub fn to_json(&self) -> HistoryJson {
        HistoryJson {
            entries: self.list.clone(),
            runs: self.run_list.clone(),
        }
    }

    /// Ops that undo the target as one unit, merged per item over all the target's entries: each item goes back
    /// to the state before the target first touched it (`put`, absent = delete), guarded by `expect` = the newest
    /// version the target left it at, in ONE atomic restoreItems. See `history.ts` for the full rules; with
    /// `state` (the current project) non-item effects are guarded too (R35).
    pub fn undo_plan(
        &self,
        target: &UndoTarget,
        current_versions: impl Fn(&str) -> Option<i64>,
        state: Option<&State>,
    ) -> Result<UndoPlan, HistoryError> {
        let own = self.target_entries(target)?;
        if own.iter().all(|&i| self.list[i].undone) {
            return Ok(UndoPlan::default());
        }
        let undone_ids: HashSet<&str> = own
            .iter()
            .filter(|&&i| self.list[i].undone)
            .map(|&i| self.list[i].id.as_str())
            .collect();
        let mut chain: Vec<usize> = own.clone();
        chain.extend((0..self.list.len()).filter(|&i| {
            self.list[i]
                .undo_of
                .as_ref()
                .is_some_and(|u| self.undoes_any(u, &undone_ids))
        }));
        chain.sort(); // stable; the history index is the position in the list

        // Items, oldest first.
        let mut trails: IndexMap<String, ItemTrail> = IndexMap::new();
        for &index in &chain {
            let e = &self.list[index];
            for op in &e.inverse {
                for r in restore_entries(op) {
                    let id = str_at(r, "id");
                    let last = e.touched.get(id).copied();
                    let put = put_of(r);
                    let pv = put_version(r);
                    let t = match trails.get_mut(id) {
                        None => {
                            trails.insert(
                                id.to_string(),
                                ItemTrail {
                                    sequence: str_at(r, "sequence").to_string(),
                                    first: put.cloned(),
                                    last,
                                    max_version: 0,
                                    first_index: index,
                                    interfered: false,
                                },
                            );
                            trails.get_mut(id).expect("just inserted")
                        }
                        Some(t) => {
                            let found_elsewhere = match t.last {
                                None => put.is_some(),
                                Some(l) => pv != Some(l),
                            };
                            // This entry found the item in a state the target's previous entry did not leave it
                            // in: someone else wrote it in between (even if that write is not in this history).
                            if found_elsewhere {
                                t.interfered = true;
                            }
                            t
                        }
                    };
                    t.last = last;
                    t.max_version = t.max_version.max(pv.unwrap_or(0)).max(last.unwrap_or(0));
                }
            }
        }

        // Any other entry that wrote the item after the target first touched it is someone else's edit, even if
        // versions happen to line up again (an id deleted and re-added restarts at version 1). Except a cancelled
        // pair: an edit E that is undone together with the entry U that undid it (Ctrl+Z twice on one clip), when E
        // found the item where we expect it and U put it back at the version E left (or, when E deleted it, brought it
        // back). Pairs nest (E2, E3, U3, U2); the version we expect moves on to the version U left. An undo that was
        // undone (a redo) has closed its pair; the redo is a pair with what undid it, or an edit in effect. See
        // `history.ts`.
        let in_chain: HashSet<usize> = chain.iter().copied().collect();
        // Per item: the version expected now, and the undoers of the open pairs (innermost last).
        let mut pairs: IndexMap<String, (Option<i64>, Vec<usize>)> = IndexMap::new();
        if let Some(from) = trails.values().map(|t| t.first_index).min() {
            for (i, e) in self.list.iter().enumerate().skip(from + 1) {
                if in_chain.contains(&i) {
                    continue;
                }
                let mut seen: HashSet<&str> = HashSet::new();
                for id in ids_written(e) {
                    if !seen.insert(id) {
                        continue;
                    }
                    let Some(t) = trails.get_mut(id) else {
                        continue;
                    };
                    if i <= t.first_index || t.interfered {
                        continue;
                    }
                    let (cur, open) = pairs
                        .entry(id.to_string())
                        .or_insert_with(|| (t.last, Vec::new()));
                    let left = e.touched.get(id).copied();
                    let ok = found_version(e, id) == *cur;
                    t.max_version = t.max_version.max(left.unwrap_or(0));
                    let undoer = if e.undone { self.undoer_of(e, i) } else { None };
                    if ok && open.last() == Some(&i) {
                        while open.last() == Some(&i) {
                            open.pop();
                        }
                        if open.contains(&i) {
                            t.interfered = true;
                        }
                        *cur = left;
                    } else if ok && let Some(u) = undoer {
                        open.push(u);
                        *cur = left;
                    } else {
                        t.interfered = true;
                    }
                }
            }
        }
        for (id, (cur, open)) in pairs {
            let t = trails.get_mut(&id).expect("pairs are of trailed items");
            if !open.is_empty() {
                t.interfered = true;
            }
            if t.interfered {
                continue;
            }
            t.last = cur;
            t.max_version = t.max_version.max(cur.unwrap_or(0));
        }

        let mut items: Vec<Value> = Vec::new();
        let mut conflicts: Vec<String> = Vec::new();
        for (id, t) in &trails {
            let now = current_versions(id);
            if t.interfered {
                conflicts.push(id.clone());
                continue;
            }
            if let Some(last) = t.last {
                if now != Some(last) {
                    conflicts.push(id.clone());
                    continue;
                }
                let mut e = Map::new();
                e.insert("sequence".into(), json!(t.sequence));
                e.insert("id".into(), json!(id));
                e.insert("expect".into(), json!(last));
                if let Some(first) = &t.first {
                    e.insert("put".into(), first.clone());
                }
                items.push(Value::Object(e));
            } else if let Some(first) = &t.first {
                if now.is_some() {
                    conflicts.push(id.clone());
                    continue;
                }
                // Re-created at maxVersion + 1, above any version the id had before (R14, R17).
                let mut item = first.get("item").cloned().unwrap_or(Value::Null);
                if let Value::Object(m) = &mut item {
                    m.insert("version".into(), json!(t.max_version));
                }
                let track = first.get("track").cloned().unwrap_or(Value::Null);
                items.push(json!({ "sequence": t.sequence, "id": id, "put": { "track": track, "item": item } }));
            }
            // else: created and deleted inside the target; nothing to undo.
        }

        // Non-item ops of entries still in effect, newest entry first (each inverse is already reversed).
        let mut before: Vec<Value> = Vec::new();
        let mut after: Vec<Value> = Vec::new();
        for &i in own.iter().rev() {
            let e = &self.list[i];
            if e.undone {
                continue;
            }
            for op in &e.inverse {
                if op_name(op) == "restoreItems" {
                    continue;
                }
                if is_after_phase(op) {
                    after.push(op.clone());
                } else {
                    before.push(op.clone());
                }
            }
        }
        let restore = (!items.is_empty()).then(|| json!({ "op": "restoreItems", "items": items }));
        let Some(state) = state else {
            let mut ops = before;
            ops.extend(restore);
            ops.extend(after);
            return Ok(UndoPlan { ops, conflicts });
        };
        Ok(self.guard_non_item(&own, &in_chain, before, restore, after, conflicts, state))
    }

    /// R35: a non-item inverse whose target changed since the target's entries is a conflict, listed as
    /// `<kind>:<id>` and left out of the plan (so `force` skips it instead of failing the whole undo). See
    /// `history.ts` `guardNonItem`.
    #[allow(clippy::too_many_arguments)]
    fn guard_non_item(
        &self,
        own: &[usize],
        in_chain: &HashSet<usize>,
        before: Vec<Value>,
        restore: Option<Value>,
        after: Vec<Value>,
        mut conflicts: Vec<String>,
        state: &State,
    ) -> UndoPlan {
        let from = own
            .iter()
            .copied()
            .filter(|&i| !self.list[i].undone)
            .min()
            .unwrap_or(self.list.len());
        // What those entries wrote: `<kind>:<id>`, and `<kind>:<id>:<field>` for the fields of tracks, markers and
        // comments.
        let mut foreign: HashSet<String> = HashSet::new();
        for i in self.foreign_entries(from, in_chain) {
            for op in &self.list[i].ops {
                match op_name(op) {
                    "removeComment" | "addComment" => {
                        foreign.insert(label(op));
                    }
                    "setMaster" | "setLoudness" => {
                        foreign.insert(label(op));
                    }
                    "moveTrack" => {
                        foreign.insert(format!("{}:index", label(op)));
                    }
                    // What OVS notes of a file by itself (its preview is ready, it is missing) is nobody's edit.
                    "setAsset" if self.list[i].actor.name != OWN_NAME => {
                        let id = label(op);
                        foreign.extend(patch_keys(op).map(|k| format!("{id}:{k}")));
                        foreign.insert(id);
                    }
                    "setLookPin" | "removeLookPin" | "setTechniquePin" | "removeTechniquePin"
                    | "setStylePin" | "removeStylePin" => {
                        foreign.insert(pin(op));
                    }
                    // Its inverse names the files that were in a folder it removed.
                    "editBins" => {
                        let back = self.list[i].inverse.iter();
                        let back = back.filter(|o| op_name(o) == "editBins");
                        foreign.extend(std::iter::once(op).chain(back).flat_map(filed));
                    }
                    "setProject" | "setSequence" => {
                        let id = label(op);
                        foreign.extend(patch_keys(op).map(|k| format!("{id}:{k}")));
                        // A frame rate counts the files' lengths again.
                        foreign.extend(self.list[i].inverse.iter().flat_map(lengths));
                        // A size takes the looks of caption tracks along, and that of nested sequences: its inverse
                        // says which.
                        for back in &self.list[i].inverse {
                            if matches!(op_name(back), "setTrack" | "setSequence") {
                                let id = label(back);
                                foreign.extend(patch_keys(back).map(|k| format!("{id}:{k}")));
                            }
                        }
                    }
                    "setTrack" | "setMarker" | "setComment" => {
                        let id = label(op);
                        for k in patch_keys(op) {
                            foreign.insert(format!("{id}:{k}"));
                            if k != "height" {
                                foreign.insert(id.clone());
                            }
                        }
                    }
                    _ => {}
                }
                if op_name(op) == "restoreItems" {
                    for r in restore_entries(op) {
                        foreign.insert(format!("sequence:{}", str_at(r, "sequence")));
                    }
                } else if let Some(s) = op.get("sequence").and_then(Value::as_str) {
                    foreign.insert(format!("sequence:{s}"));
                }
            }
        }
        let changed_since = |op: &Value| -> bool {
            match op_name(op) {
                "removeComment" | "removeSequence" | "removeTrack" | "removeMarker"
                | "removeAsset" | "setMaster" | "setLoudness" => foreign.contains(&label(op)),
                "setProject" | "setSequence" | "setTrack" | "setMarker" | "setComment"
                | "setAsset" => {
                    let id = label(op);
                    patch_keys(op).any(|k| foreign.contains(&format!("{id}:{k}")))
                        || lengths(op).any(|k| foreign.contains(&k))
                }
                "setLookPin" | "removeLookPin" | "setTechniquePin" | "removeTechniquePin"
                | "setStylePin" | "removeStylePin" => foreign.contains(&pin(op)),
                "editBins" => {
                    // A folder that goes takes along what was put in it since.
                    let gone = op["removed"].as_array().into_iter().flatten();
                    let held = gone
                        .filter_map(|id| state.project.bins.iter().find(|b| *id == b.id[..]))
                        .flat_map(|b| b.assets.iter().map(|a| format!("filed:{a}")));
                    filed(op).chain(held).any(|k| foreign.contains(&k))
                }
                "moveTrack" => foreign.contains(&format!("{}:index", label(op))),
                _ => false,
            }
        };

        // Nothing to simulate without non-item ops: skip cloning the state.
        if before.is_empty() && after.is_empty() {
            let restore = on_tracks_there(restore, state, &mut conflicts);
            return UndoPlan {
                ops: restore.into_iter().collect(),
                conflicts,
            };
        }
        let sim = Actor {
            kind: ActorKind::Human,
            name: String::new(),
        };
        let mut cur = state.clone();
        let mut simulate = true;
        let keep = |list: Vec<Value>,
                    cur: &mut State,
                    simulate: bool,
                    conflicts: &mut Vec<String>|
         -> Vec<Value> {
            list.into_iter()
                .filter(|op| {
                    let mut ok = !changed_since(op);
                    // An added track that has items now: they are someone's, and removing it would delete them.
                    if ok && simulate && op_name(op) == "removeTrack" {
                        ok = track_at(cur, op).is_none_or(|t| t.items.is_empty());
                    }
                    if ok && simulate {
                        ok = apply_json(cur, &sim, std::slice::from_ref(op), ApplyOpts::default())
                            .is_ok();
                    }
                    if !ok {
                        conflicts.push(label(op));
                    }
                    ok
                })
                .collect()
        };
        let b = keep(before, &mut cur, simulate, &mut conflicts);
        let restore = on_tracks_there(restore, &cur, &mut conflicts);
        if let Some(r) = &restore {
            // If the items cannot be restored the real apply reports that; the after-phase cannot be judged then.
            if apply_json(
                &mut cur,
                &sim,
                std::slice::from_ref(r),
                ApplyOpts::default(),
            )
            .is_err()
            {
                simulate = false;
            }
        }
        let a = keep(after, &mut cur, simulate, &mut conflicts);
        let mut ops = b;
        ops.extend(restore);
        ops.extend(a);
        UndoPlan { ops, conflicts }
    }

    /// Marks the target's entries undone; returns the summaries of the entries that changed.
    pub fn mark_undone(&mut self, target: &UndoTarget) -> Result<Vec<EntrySummary>, HistoryError> {
        let changed: Vec<usize> = self
            .target_entries(target)?
            .into_iter()
            .filter(|&i| !self.list[i].undone)
            .collect();
        for &i in &changed {
            self.list[i].undone = true;
        }
        if !changed.is_empty() {
            let ids = changed.iter().map(|&i| self.list[i].id.clone()).collect();
            self.log.push(HistoryRecord::Undone { ids });
        }
        Ok(changed.iter().map(|&i| summarize(&self.list[i])).collect())
    }

    /// The core's undo (`ProjectService.undo`): plans with the R35 guards; with conflicts and no `force` nothing
    /// is applied. Otherwise the plan is applied to `state` as one batch, recorded as `Undo: <description>` with
    /// `undo_of` set, and the target's entries are marked undone.
    ///
    /// What a redo brought back is taken back by undoing that redo ([`History::redos_of`]). When the target needs more
    /// than one such step, all of them are taken or, with a conflict and no `force`, none.
    pub fn undo(
        &mut self,
        state: &mut State,
        target: &UndoTarget,
        force: bool,
        actor: &Actor,
        opts: ApplyOpts,
    ) -> Result<UndoOutcome, HistoryError> {
        let own = self.target_entries(target)?;
        let mut steps: Vec<UndoTarget> = self
            .redos_of(&own)
            .into_iter()
            .map(|i| UndoTarget::entry(self.list[i].id.clone()))
            .collect();
        if steps.is_empty() || own.iter().any(|&i| !self.list[i].undone) {
            steps.push(target.clone());
        }
        if let [one] = &steps[..] {
            return self.undo_step(state, one, force, actor, opts);
        }
        let (mut history, mut after) = (self.clone(), state.clone());
        let mut all = UndoOutcome {
            undone: 0,
            conflicts: vec![],
            ops: vec![],
            result: None,
            changed: vec![],
        };
        for step in &steps {
            // Each step's conflicts are gathered, so that the person sees all of them at once.
            let o = history.undo_step(&mut after, step, true, actor, opts)?;
            all.undone += o.undone;
            for c in o.conflicts {
                if !all.conflicts.contains(&c) {
                    all.conflicts.push(c);
                }
            }
            all.ops.extend(o.ops);
            all.changed.extend(o.changed);
            match (&mut all.result, o.result) {
                (Some(sum), Some(r)) => {
                    // The way back is the last step's first.
                    sum.inverse.splice(0..0, r.inverse);
                    sum.touched.extend(r.touched);
                    for s in r.dirty_sequences {
                        if !sum.dirty_sequences.contains(&s) {
                            sum.dirty_sequences.push(s);
                        }
                    }
                }
                (sum @ None, r) => *sum = r,
                (Some(_), None) => {}
            }
        }
        if !all.conflicts.is_empty() && !force {
            return Ok(UndoOutcome {
                undone: 0,
                conflicts: all.conflicts,
                ops: vec![],
                result: None,
                changed: vec![],
            });
        }
        (*self, *state) = (history, after);
        Ok(all)
    }

    fn undo_step(
        &mut self,
        state: &mut State,
        target: &UndoTarget,
        force: bool,
        actor: &Actor,
        opts: ApplyOpts,
    ) -> Result<UndoOutcome, HistoryError> {
        let original = self.target_description(target)?;
        let versions = current_versions(state);
        let plan = self.undo_plan(target, |id| versions.get(id).copied(), Some(state))?;
        if !plan.conflicts.is_empty() && !force {
            return Ok(UndoOutcome {
                undone: 0,
                conflicts: plan.conflicts,
                ops: vec![],
                result: None,
                changed: vec![],
            });
        }
        // Items restored, plus one for each other effect undone (a track, marker, comment…).
        let undone = plan
            .ops
            .iter()
            .map(|o| match op_name(o) {
                "restoreItems" => restore_entries(o).len(),
                _ => 1,
            })
            .sum();
        let mut changed = Vec::new();
        let mut result = None;
        if !plan.ops.is_empty() {
            let r = apply_json(state, actor, &plan.ops, opts)?;
            let entry = self.record(NewEntry {
                actor: actor.clone(),
                run_id: None,
                description: format!("Undo: {original}"),
                ops: plan.ops.clone(),
                inverse: r
                    .inverse
                    .iter()
                    .map(|o| serde_json::to_value(o).unwrap_or(Value::Null))
                    .collect(),
                touched: r.touched.clone(),
                undo_of: Some(target.clone()),
            })?;
            changed.push(summarize(&entry));
            result = Some(r);
        }
        changed.extend(self.mark_undone(target)?);
        Ok(UndoOutcome {
            undone,
            conflicts: plan.conflicts,
            ops: plan.ops,
            result,
            changed,
        })
    }

    /// The description of a run or entry (what `Undo: …` names).
    pub fn target_description(&self, target: &UndoTarget) -> Result<String, HistoryError> {
        match target {
            UndoTarget::Run { run_id } => self
                .run_list
                .iter()
                .find(|r| &r.id == run_id)
                .map(|r| r.description.clone())
                .ok_or_else(|| HistoryError::RunNotFound(run_id.clone())),
            UndoTarget::Entry { entry_id } => self
                .entry(entry_id)
                .map(|e| e.description.clone())
                .ok_or_else(|| HistoryError::EntryNotFound(entry_id.clone())),
        }
    }

    /// The entries of a target (indices into the list), oldest first.
    fn target_entries(&self, target: &UndoTarget) -> Result<Vec<usize>, HistoryError> {
        match target {
            UndoTarget::Run { run_id } => {
                if !self.run_list.iter().any(|r| &r.id == run_id) {
                    return Err(HistoryError::RunNotFound(run_id.clone()));
                }
                Ok((0..self.list.len())
                    .filter(|&i| self.list[i].run_id.as_ref() == Some(run_id))
                    .collect())
            }
            UndoTarget::Entry { entry_id } => self
                .by_id
                .get(entry_id)
                .map(|&i| vec![i])
                .ok_or_else(|| HistoryError::EntryNotFound(entry_id.clone())),
        }
    }

    /// The redos through which entries marked undone are in effect again, newest first. The mark stays for good: an undo
    /// that was itself undone leaves both marked.
    fn redos_of(&self, own: &[usize]) -> Vec<usize> {
        let mut redos: Vec<usize> = own
            .iter()
            .filter_map(|&i| {
                let (last, effect) = self.last_word_on(i);
                (effect && last != i).then_some(last)
            })
            .collect();
        redos.sort_unstable_by(|a, b| b.cmp(a));
        redos.dedup();
        redos
    }

    /// Follows the undos of undos from an entry: the last of them, and whether the entry is in effect.
    fn last_word_on(&self, mut i: usize) -> (usize, bool) {
        let mut effect = true;
        while self.list[i].undone {
            let Some(u) = self.undoer_of(&self.list[i], i) else {
                break;
            };
            effect = !effect;
            i = u;
        }
        (i, effect)
    }

    /// The entry that undid `e` (at `index`): the first later entry whose `undo_of` covers it.
    fn undoer_of(&self, e: &Entry, index: usize) -> Option<usize> {
        (index + 1..self.list.len()).find(|&i| match &self.list[i].undo_of {
            Some(UndoTarget::Entry { entry_id }) => *entry_id == e.id,
            Some(UndoTarget::Run { run_id }) => e.run_id.as_ref() == Some(run_id),
            None => false,
        })
    }

    /// The entries after index `from`, outside the target's chain, whose edits are in effect: an edit undone since and
    /// the undo that took it back cancel out (Ctrl+Z twice on one track is not someone else's edit), unless that undo
    /// was itself undone. TS `foreignEntries`.
    fn foreign_entries(&self, from: usize, in_chain: &HashSet<usize>) -> Vec<usize> {
        let in_effect = |i: usize| self.last_word_on(i).1;
        let later = |i: &usize| *i > from && !in_chain.contains(i);
        (from + 1..self.list.len())
            .filter(later)
            .filter(|&i| {
                let undid_later = self.list[i]
                    .undo_of
                    .as_ref()
                    .is_some_and(|u| self.target_entries(u).is_ok_and(|t| t.iter().all(later)));
                in_effect(i) && !undid_later
            })
            .collect()
    }

    fn undoes_any(&self, undo_of: &UndoTarget, ids: &HashSet<&str>) -> bool {
        match undo_of {
            UndoTarget::Entry { entry_id } => ids.contains(entry_id.as_str()),
            UndoTarget::Run { run_id } => self
                .list
                .iter()
                .any(|e| e.run_id.as_ref() == Some(run_id) && ids.contains(e.id.as_str())),
        }
    }
}

/// The fields a setTrack, setMarker or setComment sets.
fn patch_keys(op: &Value) -> impl Iterator<Item = &str> {
    op.get("patch")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|p| p.keys().map(String::as_str))
}

/// The file lengths a `setProject` puts back with a frame rate, as `asset:<id>:durationFrames`.
fn lengths(op: &Value) -> impl Iterator<Item = String> {
    let of = op.get("durations").and_then(Value::as_object);
    of.into_iter()
        .flat_map(|d| d.keys().map(|id| format!("asset:{id}:durationFrames")))
}

/// What an `editBins` changes: folders as `bin:<id>`, the files whose folder it sets as `filed:<asset>`.
fn filed(op: &Value) -> impl Iterator<Item = String> {
    let list = |k: &str| op.get(k).and_then(Value::as_array).into_iter().flatten();
    let removed = (list("removed").filter_map(Value::as_str)).map(|id| format!("bin:{id}"));
    let bins = list("bins").map(|b| format!("bin:{}", str_at(b, "id")));
    let put = list("put").map(|p| format!("filed:{}", str_at(p, "asset")));
    removed.chain(bins).chain(put)
}

/// The pin an op sets or removes; a project has one style.
fn pin(op: &Value) -> String {
    match op_name(op) {
        "setStylePin" | "removeStylePin" => "style".into(),
        _ => label(op),
    }
}

/// The track a track op names, in `state`.
fn track_at<'s>(state: &'s State, op: &Value) -> Option<&'s Track> {
    let tracks = &state.sequences.get(str_at(op, "sequence"))?.tracks;
    tracks.iter().find(|t| t.id == str_at(op, "track"))
}

/// The restore without the items whose track is gone from `state`: each is a conflict (its id).
fn on_tracks_there(
    restore: Option<Value>,
    state: &State,
    conflicts: &mut Vec<String>,
) -> Option<Value> {
    let mut restore = restore?;
    let items = restore.get_mut("items").and_then(Value::as_array_mut)?;
    items.retain(|r| {
        let there = put_of(r).is_none_or(|put| {
            state
                .sequences
                .get(str_at(r, "sequence"))
                .is_some_and(|s| s.tracks.iter().any(|t| t.id == str_at(put, "track")))
        });
        if !there {
            conflicts.push(str_at(r, "id").to_string());
        }
        there
    });
    (!items.is_empty()).then_some(restore)
}

/// R35 conflict label of a non-item op: `<kind>:<id>`, or the op name.
fn label(op: &Value) -> String {
    let s = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("?").to_string();
    let name = op_name(op);
    match name {
        "setComment" | "removeComment" => format!("comment:{}", s(op.get("comment"))),
        "addComment" => format!("comment:{}", s(op.get("comment").and_then(|c| c.get("id")))),
        "addTrack" => format!("track:{}", s(op.get("id"))),
        "removeTrack" | "setTrack" | "moveTrack" => format!("track:{}", s(op.get("track"))),
        "setMaster" => format!("master:{}", s(op.get("sequence"))),
        "setLoudness" => "loudness".into(),
        "addMarker" => format!("marker:{}", s(op.get("marker").and_then(|m| m.get("id")))),
        "removeMarker" | "setMarker" => format!("marker:{}", s(op.get("marker"))),
        "addSequence" => format!(
            "sequence:{}",
            s(op.get("sequence").and_then(|q| q.get("id")))
        ),
        "removeSequence" | "setSequence" => format!("sequence:{}", s(op.get("sequence"))),
        "addAsset" => format!("asset:{}", s(op.get("asset").and_then(|a| a.get("id")))),
        "removeAsset" | "setAsset" => format!("asset:{}", s(op.get("asset"))),
        "setLookPin" | "removeLookPin" => format!("look:{}", s(op.get("look"))),
        "setTechniquePin" | "removeTechniquePin" => format!("technique:{}", s(op.get("technique"))),
        "setStylePin" => format!("style:{}", s(op.get("style"))),
        "removeStylePin" => "style".into(),
        "editBins" => "folders".into(),
        "setProject" => "project".into(),
        _ => name.to_string(),
    }
}
