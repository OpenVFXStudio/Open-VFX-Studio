//! Port of packages/project/test/history.test.ts (17 cases).
use crate::common;

use common::to_wire;
use ovs_project::{
    Actor, ActorKind, ApplyOpts, ApplyResult, CreateProjectOpts, Entry, History, HistoryJson,
    HistoryRecord, Item, NewEntry, OpError, State, Touched, UndoPlan, UndoTarget, apply_json,
    create_project, parse_json,
};
use serde_json::{Value, json};

fn human() -> Actor {
    Actor {
        kind: ActorKind::Human,
        name: "josh".into(),
    }
}
fn agent() -> Actor {
    Actor {
        kind: ActorKind::Agent,
        name: "claude".into(),
    }
}

fn asset(id: &str, duration_frames: i64) -> Value {
    json!({
        "id": id, "path": format!("media/{id}.mp4"), "kind": "video", "durationFrames": duration_frames,
        "srcFps": 30, "width": 1920, "height": 1080, "hasAudio": true, "vfr": false, "proxy": null, "meta": {},
    })
}

fn clip(id: &str, start: i64, in_f: i64, out: i64) -> Value {
    json!({ "id": id, "type": "clip", "asset": "a1", "start": start, "in": in_f, "out": out, "volumeDb": 0,
            "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 } })
}

fn find(state: &State, seq: &str, id: &str) -> Option<Item> {
    state.sequences[seq]
        .tracks
        .iter()
        .flat_map(|t| &t.items)
        .find(|i| i.id() == id)
        .cloned()
}

fn item_json(state: &State, seq: &str, id: &str) -> Value {
    find(state, seq, id).map_or(Value::Null, |i| serde_json::to_value(i).unwrap())
}

/// `toMatchObject` on an item: every key of `want` equals.
fn matches(state: &State, seq: &str, id: &str, want: Value) -> bool {
    let got = item_json(state, seq, id);
    want.as_object()
        .unwrap()
        .iter()
        .all(|(k, v)| got.get(k).and_then(Value::as_f64) == v.as_f64() || got.get(k) == Some(v))
}

fn without_versions(s: &State) -> Value {
    let mut w = to_wire(s);
    for q in w["sequences"].as_array_mut().unwrap() {
        for t in q["tracks"].as_array_mut().unwrap() {
            for it in t["items"].as_array_mut().unwrap() {
                it.as_object_mut().unwrap().remove("version");
            }
        }
    }
    w
}

/// A live editing session: state + history, with every applied batch recorded.
struct Session {
    state: State,
    seq: String,
    v1: String,
    cc: String,
    history: History,
}

impl Session {
    fn new() -> Self {
        let (mut project, sequence) = create_project("Demo", CreateProjectOpts::default());
        project
            .assets
            .insert("a1".into(), parse_json(asset("a1", 300)).unwrap());
        let seq = sequence.id.clone();
        let v1 = sequence.tracks[0].id.clone();
        let cc = sequence.tracks[2].id.clone();
        let mut s = Session {
            state: State::new(project, vec![sequence]),
            seq,
            v1,
            cc,
            history: History::default(),
        };
        // c1 [0,30), c2 [30,60), c3 [60,90) on V1 (all version 1), made by the human
        let (seq, v1) = (s.seq.clone(), s.v1.clone());
        s.edit(
            &human(),
            "add clips",
            vec![
                json!({ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c1", 0, 0, 30) }),
                json!({ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c2", 30, 30, 60) }),
                json!({ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c3", 60, 60, 90) }),
            ],
            None,
        );
        s
    }

    fn edit(
        &mut self,
        actor: &Actor,
        description: &str,
        ops: Vec<Value>,
        run: Option<&str>,
    ) -> Entry {
        let r = apply_json(&mut self.state, actor, &ops, ApplyOpts::default())
            .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        self.history
            .record(NewEntry {
                actor: actor.clone(),
                run_id: run.map(str::to_string),
                description: description.into(),
                ops,
                inverse: inverse_json(&r),
                touched: r.touched,
                undo_of: None,
            })
            .unwrap()
    }

    fn current(&self, id: &str) -> Option<i64> {
        find(&self.state, &self.seq, id).map(|i| i.version())
    }

    fn plan(&self, target: &UndoTarget) -> UndoPlan {
        self.history
            .undo_plan(target, |id| self.current(id), None)
            .unwrap()
    }

    fn apply(&mut self, ops: &[Value]) -> ApplyResult {
        apply_json(&mut self.state, &human(), ops, ApplyOpts::default())
            .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message))
    }

    fn try_apply(&mut self, ops: &[Value]) -> Result<ApplyResult, OpError> {
        apply_json(&mut self.state, &human(), ops, ApplyOpts::default())
    }

    fn mv(&self, id: &str, start: i64) -> Value {
        json!({ "op": "moveItem", "sequence": self.seq, "item": id, "start": start })
    }
}

fn inverse_json(r: &ApplyResult) -> Vec<Value> {
    r.inverse
        .iter()
        .map(|o| serde_json::to_value(o).unwrap())
        .collect()
}

/// The agent run used by several tests: 3 entries touching c1, c2 and c3.
fn agent_run(s: &mut Session) -> String {
    let run = s.history.begin_run(&agent(), "tighten the intro").id;
    let seq = s.seq.clone();
    let m = s.mv("c1", 100);
    s.edit(&agent(), "move c1", vec![m], Some(&run));
    s.edit(
        &agent(),
        "trim c2",
        vec![json!({ "op": "trimItem", "sequence": seq, "item": "c2", "edge": "end", "to": 50 })],
        Some(&run),
    );
    let m = s.mv("c3", 200);
    s.edit(
        &agent(),
        "move c3 and c1 again",
        vec![
            m,
            json!({ "op": "setItem", "sequence": seq, "item": "c1", "patch": { "volumeDb": -6 } }),
        ],
        Some(&run),
    );
    s.history.end_run(&run).unwrap();
    run
}

// --- runs ---------------------------------------------------------------------------------------------------

#[test]
fn begin_run_end_run_record_the_run_and_its_timing() {
    let mut h = History::default();
    let run = h.begin_run(&agent(), "make a rough cut");
    assert_eq!(run.actor, agent());
    assert_eq!(run.description, "make a rough cut");
    assert_eq!(run.ended_at, None);
    assert!(!run.id.is_empty());
    // ISO 8601 with milliseconds, like Date.toISOString()
    let at = &run.started_at;
    assert_eq!(at.len(), 24, "{at}");
    assert!(
        at.ends_with('Z') && &at[4..5] == "-" && &at[10..11] == "T",
        "{at}"
    );
    h.end_run(&run.id).unwrap();
    assert!(h.runs()[0].ended_at.is_some());
    assert!(h.end_run("nope").is_err());
    let rec = h.record(NewEntry {
        actor: agent(),
        run_id: Some("nope".into()),
        description: "x".into(),
        ops: vec![],
        inverse: vec![],
        touched: Touched::new(),
        undo_of: None,
    });
    assert!(rec.is_err());
}

// --- undoPlan -----------------------------------------------------------------------------------------------

#[test]
fn undoes_an_agent_run_of_3_entries_as_one_plan_restoring_the_pre_run_state() {
    let mut s = Session::new();
    let before = s.state.clone();
    let run = agent_run(&mut s);
    assert_eq!(
        s.history
            .entries()
            .iter()
            .filter(|e| e.run_id.as_deref() == Some(&run))
            .count(),
        3
    );
    let plan = s.plan(&UndoTarget::run(&run));
    assert!(plan.conflicts.is_empty());
    let undo = s.apply(&plan.ops);
    assert_eq!(without_versions(&s.state), without_versions(&before));
    // versions only climb (R14): every restored item is newer than the run left it
    assert_eq!(json!(undo.touched), json!({ "c1": 4, "c2": 3, "c3": 3 }));
}

#[test]
fn reports_a_clip_the_human_edited_after_the_run_as_a_conflict_and_leaves_their_edit_in_place() {
    let mut s = Session::new();
    let before = s.state.clone();
    let run = agent_run(&mut s);
    let m = s.mv("c3", 250);
    s.edit(&human(), "nudge c3", vec![m], None);
    let plan = s.plan(&UndoTarget::run(&run));
    assert_eq!(plan.conflicts, vec!["c3"]);
    s.apply(&plan.ops);
    for id in ["c1", "c2"] {
        let mut a = item_json(&s.state, &s.seq, id);
        let mut b = item_json(&before, &s.seq, id);
        a["version"] = json!(0);
        b["version"] = json!(0);
        assert_eq!(a, b);
    }
    assert!(matches(&s.state, &s.seq, "c3", json!({ "start": 250 })));
}

#[test]
fn merges_per_item_expect_is_the_newest_version_the_run_left_so_a_later_race_still_fails_safely() {
    let mut s = Session::new();
    let run = agent_run(&mut s);
    let plan = s.plan(&UndoTarget::run(&run));
    let restore = plan
        .ops
        .iter()
        .find(|o| o["op"] == "restoreItems")
        .expect("a restoreItems op");
    let ids: Vec<(String, i64)> = restore["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["id"].as_str().unwrap().into(),
                e["expect"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        ids,
        vec![("c1".into(), 3), ("c2".into(), 2), ("c3".into(), 2)]
    );
    // c1's put is the snapshot from before the run, not the one between the run's entries
    let put = &restore["items"][0]["put"]["item"];
    assert_eq!(
        (put["start"].as_i64(), put["volumeDb"].as_f64()),
        (Some(0), Some(0.0))
    );
    // a race between planning and applying makes the whole plan fail instead of clobbering
    let m = s.mv("c2", 400);
    s.apply(&[m]);
    let r = s.try_apply(&plan.ops);
    assert_eq!(r.unwrap_err().code, "StaleVersion");
}

#[test]
fn removes_items_the_run_created_and_re_creates_items_it_deleted_at_a_version_above_any_it_had() {
    let mut s = Session::new();
    let before = s.state.clone();
    let run = s.history.begin_run(&agent(), "restructure").id;
    let (seq, v1) = (s.seq.clone(), s.v1.clone());
    s.edit(
        &agent(),
        "add c4",
        vec![json!({ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c4", 120, 0, 10) })],
        Some(&run),
    );
    let m = s.mv("c2", 300);
    s.edit(&agent(), "move c2", vec![m], Some(&run));
    let m = s.mv("c4", 130);
    s.edit(
        &agent(),
        "delete c2, move c4",
        vec![
            json!({ "op": "deleteItem", "sequence": seq, "item": "c2" }),
            m,
        ],
        Some(&run),
    );
    let plan = s.plan(&UndoTarget::run(&run));
    assert!(plan.conflicts.is_empty());
    s.apply(&plan.ops);
    assert_eq!(without_versions(&s.state), without_versions(&before));
    // c2 reached version 2 inside the run; its restored copy must be newer than that
    assert_eq!(s.current("c2"), Some(3));
}

#[test]
fn treats_an_item_the_run_deleted_but_someone_re_created_or_that_someone_deleted_after_the_run_as_a_conflict()
 {
    let mut s = Session::new();
    let run = s.history.begin_run(&agent(), "cleanup").id;
    let (seq, v1) = (s.seq.clone(), s.v1.clone());
    s.edit(
        &agent(),
        "delete c1",
        vec![json!({ "op": "deleteItem", "sequence": seq, "item": "c1" })],
        Some(&run),
    );
    let m = s.mv("c2", 300);
    s.edit(&agent(), "move c2", vec![m], Some(&run));
    let m = s.mv("c3", 400);
    s.edit(&agent(), "move c3", vec![m], Some(&run));
    s.edit(
        &human(),
        "my own c1",
        vec![json!({ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c1", 500, 0, 10) })],
        None,
    );
    s.edit(
        &human(),
        "drop c2",
        vec![json!({ "op": "deleteItem", "sequence": seq, "item": "c2" })],
        None,
    );
    let plan = s.plan(&UndoTarget::run(&run));
    let mut c = plan.conflicts.clone();
    c.sort();
    assert_eq!(c, vec!["c1", "c2"]);
    s.apply(&plan.ops);
    assert!(matches(
        &s.state,
        &seq,
        "c1",
        json!({ "start": 500, "version": 1 })
    ));
    assert!(find(&s.state, &seq, "c2").is_none());
    assert!(matches(&s.state, &seq, "c3", json!({ "start": 60 })));
}

#[test]
fn undoes_track_removal_and_addition_across_entries_in_reverse_order_remove_t_then_add_u() {
    let mut s = Session::new();
    let before = s.state.clone();
    let run = s.history.begin_run(&agent(), "retrack").id;
    let (seq, cc) = (s.seq.clone(), s.cc.clone());
    s.edit(
        &agent(),
        "remove CC",
        vec![json!({ "op": "removeTrack", "sequence": seq, "track": cc })],
        Some(&run),
    );
    s.edit(
        &agent(),
        "add V2",
        vec![
            json!({ "op": "addTrack", "sequence": seq, "kind": "video", "name": "V2", "id": "tU" }),
        ],
        Some(&run),
    );
    s.edit(
        &agent(),
        "c1 onto V2",
        vec![json!({ "op": "moveItem", "sequence": seq, "item": "c1", "start": 0, "track": "tU" })],
        Some(&run),
    );
    let plan = s.plan(&UndoTarget::run(&run));
    s.apply(&plan.ops);
    assert_eq!(without_versions(&s.state), without_versions(&before));
}

#[test]
fn undoes_a_single_entry_by_id_undoing_the_rest_of_its_run_later_counts_that_undo_as_part_of_the_run()
 {
    let mut s = Session::new();
    let before = s.state.clone();
    let run = agent_run(&mut s);
    let last = s.history.entries().last().unwrap().clone();
    let target = UndoTarget::entry(&last.id);
    let one = s.plan(&target);
    assert!(one.conflicts.is_empty());
    let r = s.apply(&one.ops);
    s.history
        .record(NewEntry {
            actor: human(),
            run_id: None,
            description: format!("Undo: {}", last.description),
            ops: one.ops.clone(),
            inverse: inverse_json(&r),
            touched: r.touched.clone(),
            undo_of: Some(target.clone()),
        })
        .unwrap();
    s.history.mark_undone(&target).unwrap();
    assert!(matches(&s.state, &s.seq, "c3", json!({ "start": 60 })));
    assert!(matches(
        &s.state,
        &s.seq,
        "c1",
        json!({ "start": 100, "volumeDb": 0 })
    ));
    assert_eq!(s.plan(&target), UndoPlan::default());

    // c1 and c3 now carry versions written by that undo; they are still "ours", not conflicts
    let rest = s.plan(&UndoTarget::run(&run));
    assert!(rest.conflicts.is_empty());
    s.apply(&rest.ops);
    assert_eq!(without_versions(&s.state), without_versions(&before));
}

#[test]
fn treats_an_id_the_human_deleted_re_added_and_edited_back_to_the_same_version_as_a_conflict_aba_via_id_reuse()
 {
    let mut s = Session::new();
    let run = s.history.begin_run(&agent(), "shuffle").id;
    let (seq, v1) = (s.seq.clone(), s.v1.clone());
    let m = s.mv("c1", 100);
    s.edit(&agent(), "move c1", vec![m], Some(&run));
    let m = s.mv("c1", 110);
    s.edit(&agent(), "move c1 again", vec![m], Some(&run));
    let m = s.mv("c2", 300);
    s.edit(&agent(), "move c2", vec![m], Some(&run));
    assert_eq!(s.current("c1"), Some(3));
    s.edit(
        &human(),
        "delete c1",
        vec![json!({ "op": "deleteItem", "sequence": seq, "item": "c1" })],
        None,
    );
    s.edit(
        &human(),
        "my c1",
        vec![json!({ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c1", 500, 0, 10) })],
        None,
    );
    s.edit(
        &human(),
        "edit c1",
        vec![
            json!({ "op": "setItem", "sequence": seq, "item": "c1", "patch": { "volumeDb": -1 } }),
        ],
        None,
    );
    s.edit(
        &human(),
        "edit c1 again",
        vec![
            json!({ "op": "setItem", "sequence": seq, "item": "c1", "patch": { "volumeDb": -2 } }),
        ],
        None,
    );
    assert_eq!(s.current("c1"), Some(3));
    let mine = find(&s.state, &seq, "c1");

    let plan = s.plan(&UndoTarget::run(&run));
    assert_eq!(plan.conflicts, vec!["c1"]);
    s.apply(&plan.ops);
    assert_eq!(find(&s.state, &seq, "c1"), mine);
    assert!(matches(&s.state, &seq, "c2", json!({ "start": 30 })));
}

#[test]
fn lists_an_item_whose_current_version_is_below_the_recorded_one_as_a_conflict_instead_of_failing_the_plan()
 {
    let mut s = Session::new();
    let run = s.history.begin_run(&agent(), "shuffle").id;
    let (seq, v1) = (s.seq.clone(), s.v1.clone());
    let m = s.mv("c1", 100);
    s.edit(&agent(), "move c1 twice", vec![m], Some(&run));
    let m = s.mv("c1", 110);
    s.edit(&agent(), "move c1 again", vec![m], Some(&run));
    s.edit(
        &human(),
        "delete c1",
        vec![json!({ "op": "deleteItem", "sequence": seq, "item": "c1" })],
        None,
    );
    s.edit(
        &human(),
        "my c1",
        vec![json!({ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c1", 500, 0, 10) })],
        None,
    );
    let plan = s.plan(&UndoTarget::run(&run));
    assert_eq!(plan.conflicts, vec!["c1"]);
    s.apply(&plan.ops);
    assert!(matches(
        &s.state,
        &seq,
        "c1",
        json!({ "start": 500, "version": 1 })
    ));
}

#[test]
fn treats_a_human_edit_sandwiched_between_two_of_the_run_entries_as_a_conflict() {
    let mut s = Session::new();
    let run = s.history.begin_run(&agent(), "shuffle").id;
    let seq = s.seq.clone();
    let m = s.mv("c1", 100);
    s.edit(&agent(), "move c1", vec![m], Some(&run));
    s.edit(
        &human(),
        "quieter c1",
        vec![
            json!({ "op": "setItem", "sequence": seq, "item": "c1", "patch": { "volumeDb": -9 } }),
        ],
        None,
    );
    let m = s.mv("c1", 110);
    s.edit(&agent(), "move c1 again", vec![m], Some(&run));
    let m = s.mv("c2", 300);
    s.edit(&agent(), "move c2", vec![m], Some(&run));
    let plan = s.plan(&UndoTarget::run(&run));
    assert_eq!(plan.conflicts, vec!["c1"]);
    s.apply(&plan.ops);
    assert!(matches(
        &s.state,
        &seq,
        "c1",
        json!({ "start": 110, "volumeDb": -9 })
    ));
    assert!(matches(&s.state, &seq, "c2", json!({ "start": 30 })));
}

#[test]
fn detects_a_sandwiched_edit_from_versions_alone_when_the_history_lacks_the_other_entry() {
    let mut s = Session::new();
    let run = s.history.begin_run(&agent(), "shuffle").id;
    let seq = s.seq.clone();
    let m = s.mv("c1", 100);
    s.edit(&agent(), "move c1", vec![m], Some(&run));
    // an edit applied without being recorded (e.g. history from another session)
    s.apply(&[
        json!({ "op": "setItem", "sequence": seq, "item": "c1", "patch": { "volumeDb": -9 } }),
    ]);
    let m = s.mv("c1", 110);
    s.edit(&agent(), "move c1 again", vec![m], Some(&run));
    let plan = s.plan(&UndoTarget::run(&run));
    assert_eq!(plan.conflicts, vec!["c1"]);
}

#[test]
fn throws_for_an_unknown_target() {
    let h = History::default();
    assert!(
        h.undo_plan(&UndoTarget::entry("nope"), |_| None, None)
            .is_err()
    );
    assert!(
        h.undo_plan(&UndoTarget::run("nope"), |_| None, None)
            .is_err()
    );
}

// --- markUndone ---------------------------------------------------------------------------------------------

#[test]
fn mark_undone_on_a_run_marks_every_entry_of_the_run_and_returns_the_changed_summaries() {
    let mut s = Session::new();
    let run = agent_run(&mut s);
    let target = UndoTarget::run(&run);
    let changed = s.history.mark_undone(&target).unwrap();
    let run_ids: Vec<String> = s
        .history
        .entries()
        .iter()
        .filter(|e| e.run_id.as_deref() == Some(&run))
        .map(|e| e.id.clone())
        .collect();
    assert_eq!(
        changed.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
        run_ids
    );
    for e in &changed {
        assert!(e.undone);
        assert!(serde_json::to_value(e).unwrap().get("ops").is_none());
    }
    assert!(s.history.mark_undone(&target).unwrap().is_empty());
    assert!(
        s.history
            .entries()
            .iter()
            .filter(|e| e.run_id.as_deref() == Some(&run))
            .all(|e| e.undone)
    );
    assert!(!s.history.entries()[0].undone);
    assert_eq!(s.plan(&target), UndoPlan::default());
}

// --- append-only log (I6) -----------------------------------------------------------------------------------

#[test]
fn drain_hands_out_each_change_once_from_records_rebuilds_the_same_history() {
    let mut s = Session::new();
    let run = agent_run(&mut s);
    let second = s.history.entries()[1].id.clone();
    s.history.mark_undone(&UndoTarget::entry(second)).unwrap();
    let records = s.history.drain();
    assert!(s.history.drain().is_empty());
    assert_eq!(
        records
            .iter()
            .filter(|r| matches!(r, HistoryRecord::Run { .. }))
            .count(),
        2
    ); // begin + end
    let roundtrip: Vec<HistoryRecord> =
        serde_json::from_str(&serde_json::to_string(&records).unwrap()).unwrap();
    let copy = History::from_records(roundtrip);
    assert_eq!(copy.to_json(), s.history.to_json());
    let target = UndoTarget::run(&run);
    let cur = |id: &str| find(&s.state, &s.seq, id).map(|i| i.version());
    assert_eq!(
        copy.undo_plan(&target, cur, None).unwrap(),
        s.history.undo_plan(&target, cur, None).unwrap()
    );
    assert_eq!(
        History::from_records(s.history.snapshot_records()).to_json(),
        s.history.to_json()
    );
}

#[test]
fn summaries_leave_out_ops_inverse_and_touched() {
    let s = Session::new();
    let first = serde_json::to_value(&s.history.summaries()[0]).unwrap();
    let mut keys: Vec<&String> = first.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        vec!["actor", "at", "description", "id", "runId", "undone"]
    );
}

/// An import's files travel as a list, so a file name with ", " in it is not read as two files.
#[test]
fn a_summary_lists_the_file_names_of_the_assets_its_entry_added() {
    let mut s = Session::new();
    let (mut a, mut b) = (asset("i1", 30), asset("i2", 30));
    a["path"] = json!("C:/내 사진/a, b.png");
    b["path"] = json!("media/clip 2.mp4");
    s.edit(
        &human(),
        "Import a, b.png, clip 2.mp4",
        vec![
            json!({ "op": "addAsset", "asset": a }),
            json!({ "op": "addAsset", "asset": b }),
        ],
        None,
    );
    let last = serde_json::to_value(s.history.summaries().last().unwrap()).unwrap();
    assert_eq!(last["files"], json!(["a, b.png", "clip 2.mp4"]));
}

/// An edit that only marks a part of a file changes nothing on the timeline: whoever undoes must know that, and which file.
#[test]
fn a_summary_names_the_file_whose_marks_are_all_its_entry_changed() {
    let mut s = Session::new();
    s.edit(
        &human(),
        "Import",
        vec![json!({ "op": "addAsset", "asset": asset("i1", 30) })],
        None,
    );
    let marks =
        json!({ "op": "setAsset", "asset": "i1", "patch": { "marks": { "in": 0.2, "out": 0.5 } } });
    let named = json!({ "op": "setAsset", "asset": "i1", "patch": { "name": "A" } });
    s.edit(&human(), "Mark part of a file", vec![marks.clone()], None);
    s.edit(&human(), "Rename", vec![named.clone()], None);
    s.edit(&human(), "Both", vec![marks, named], None);
    let all = serde_json::to_value(s.history.summaries()).unwrap();
    let said: Vec<_> = (all.as_array().unwrap().iter())
        .map(|e| e["marks"].as_str())
        .collect();
    // (The first is the session's own.)
    assert_eq!(said, [None, None, Some("i1"), None, None]);
}

// --- toJSON -------------------------------------------------------------------------------------------------

#[test]
fn round_trips_through_new_history() {
    let mut s = Session::new();
    let run = agent_run(&mut s);
    let second = s.history.entries()[1].id.clone();
    s.history.mark_undone(&UndoTarget::entry(second)).unwrap();
    let json: HistoryJson =
        serde_json::from_str(&serde_json::to_string(&s.history.to_json()).unwrap()).unwrap();
    let mut copy = History::new(json.entries, json.runs);
    assert_eq!(copy.to_json(), s.history.to_json());
    let target = UndoTarget::run(&run);
    let cur = |id: &str| find(&s.state, &s.seq, id).map(|i| i.version());
    assert_eq!(
        copy.undo_plan(&target, cur, None).unwrap(),
        s.history.undo_plan(&target, cur, None).unwrap()
    );
    // the copy is independent of the original
    copy.mark_undone(&target).unwrap();
    assert_eq!(s.history.entries().iter().filter(|e| e.undone).count(), 1);
}

// --- Rust-only: the core's undo (ProjectService.undo) --------------------------------------------------------

#[test]
fn undo_records_an_undo_entry_and_marks_the_run_undone() {
    let mut s = Session::new();
    let before = s.state.clone();
    let run = agent_run(&mut s);
    let m = s.mv("c3", 250);
    s.edit(&human(), "nudge c3", vec![m], None);
    let target = UndoTarget::run(&run);
    // conflicts without force: nothing applied, nothing marked
    let o = s
        .history
        .undo(&mut s.state, &target, false, &human(), ApplyOpts::default())
        .unwrap();
    assert_eq!(
        (o.undone, o.conflicts.clone(), o.result.is_none()),
        (0, vec!["c3".to_string()], true)
    );
    assert!(s.history.entries().iter().all(|e| !e.undone));
    // with force: the rest is undone and recorded
    let o = s
        .history
        .undo(&mut s.state, &target, true, &human(), ApplyOpts::default())
        .unwrap();
    assert_eq!(o.undone, 2);
    assert_eq!(o.changed[0].description, "Undo: tighten the intro");
    assert_eq!(o.changed[0].undo_of, Some(target.clone()));
    assert_eq!(o.changed.len(), 4); // the undo entry + 3 run entries
    assert!(matches(&s.state, &s.seq, "c3", json!({ "start": 250 })));
    let mut c1 = item_json(&s.state, &s.seq, "c1");
    let mut b1 = item_json(&before, &s.seq, "c1");
    c1["version"] = json!(0);
    b1["version"] = json!(0);
    assert_eq!(c1, b1);
    assert!(matches!(
        s.history.undo(
            &mut s.state,
            &UndoTarget::run("nope"),
            false,
            &human(),
            ApplyOpts::default()
        ),
        Err(ovs_project::HistoryError::RunNotFound(_))
    ));
}

fn undo(s: &mut Session, target: &UndoTarget) -> ovs_project::UndoOutcome {
    let o = s
        .history
        .undo(&mut s.state, target, false, &human(), ApplyOpts::default())
        .unwrap();
    assert!(o.conflicts.is_empty(), "{:?}", o.conflicts);
    o
}

/// History's Undo on what a Redo brought back did nothing (seen on 0.2.0, 2026-12-27): an entry stays marked undone
/// after its undo was undone, and the plan stopped at the mark.
#[test]
fn what_a_redo_brought_back_can_be_undone_again() {
    let mut s = Session::new();
    let before = without_versions(&s.state);
    let run = UndoTarget::run(&agent_run(&mut s));
    let made = without_versions(&s.state);
    for round in 0..3 {
        let undone = undo(&mut s, &run).changed[0].id.clone();
        assert_eq!(without_versions(&s.state), before, "undone, round {round}");
        assert_eq!(undo(&mut s, &run).undone, 0, "nothing of it is left");
        undo(&mut s, &UndoTarget::entry(&undone));
        assert_eq!(without_versions(&s.state), made, "redone, round {round}");
    }
    // One edit of a person, the same way.
    let m = s.mv("c2", 400);
    let e = UndoTarget::entry(&s.edit(&human(), "move c2", vec![m], None).id);
    let u = undo(&mut s, &e).changed[0].id.clone();
    undo(&mut s, &UndoTarget::entry(&u));
    undo(&mut s, &e);
    assert_eq!(without_versions(&s.state), made);
}

/// Ctrl+Z and Ctrl+Shift+Z go edit by edit: then each of the run's edits has a redo of its own, or only some have.
#[test]
fn a_run_redone_edit_by_edit_is_undone_as_one() {
    for steps in 1..=3 {
        let mut s = Session::new();
        let before = without_versions(&s.state);
        let run = agent_run(&mut s);
        let made = without_versions(&s.state);
        let of_run = |e: &&Entry| e.run_id.as_ref() == Some(&run);
        let mut mine: Vec<String> = Vec::new();
        mine.extend(
            s.history
                .entries()
                .iter()
                .filter(of_run)
                .map(|e| e.id.clone()),
        );
        let undos: Vec<String> = mine
            .iter()
            .rev()
            .take(steps)
            .map(|id| undo(&mut s, &UndoTarget::entry(id)).changed[0].id.clone())
            .collect();
        for id in undos.iter().rev() {
            undo(&mut s, &UndoTarget::entry(id));
        }
        assert_eq!(without_versions(&s.state), made);
        let o = undo(&mut s, &UndoTarget::run(&run));
        assert_eq!(without_versions(&s.state), before, "{steps} redone");
        let r = o.result.unwrap();
        assert_eq!(r.dirty_sequences, vec![s.seq.clone()]);
        assert!(
            ["c1", "c2", "c3"]
                .iter()
                .all(|c| r.touched.contains_key(*c))
        );
        assert_eq!(undo(&mut s, &UndoTarget::run(&run)).undone, 0);
    }
}

/// Someone's later edit on it is still asked about, and then nothing at all has changed.
#[test]
fn a_redone_run_someone_edited_since_is_a_conflict_and_left_whole() {
    let mut s = Session::new();
    let run = agent_run(&mut s);
    let last = s.history.entries().last().unwrap().id.clone();
    let u = undo(&mut s, &UndoTarget::entry(&last)).changed[0]
        .id
        .clone();
    undo(&mut s, &UndoTarget::entry(&u));
    let m = s.mv("c2", 400);
    s.edit(&human(), "move c2", vec![m], None);
    let (now, entries) = (to_wire(&s.state), s.history.entries().len());
    let target = UndoTarget::run(&run);
    let o = s
        .history
        .undo(&mut s.state, &target, false, &human(), ApplyOpts::default())
        .unwrap();
    assert_eq!((o.undone, o.conflicts), (0, vec!["c2".to_string()]));
    assert!(o.changed.is_empty() && o.result.is_none());
    assert_eq!(
        (to_wire(&s.state), s.history.entries().len()),
        (now, entries)
    );
    // The rest, when they say so.
    let o = s
        .history
        .undo(&mut s.state, &target, true, &human(), ApplyOpts::default())
        .unwrap();
    assert_eq!(o.conflicts, vec!["c2".to_string()]);
    assert!(matches(&s.state, &s.seq, "c2", json!({ "start": 400 })));
    assert!(matches(&s.state, &s.seq, "c1", json!({ "start": 0 })));
    assert!(matches(&s.state, &s.seq, "c3", json!({ "start": 60 })));
}

/// Live check (2026-12-07): undoing an added track reported `undone: 0`, which reads as "nothing was undone" to an
/// agent. Effects that are not items (tracks, markers, comments…) count too, one each.
#[test]
fn undo_counts_track_and_marker_effects_not_only_items() {
    let mut s = Session::new();
    let seq = s.seq.clone();
    let run = s.history.begin_run(&agent(), "add a track and a marker").id;
    s.edit(
        &agent(),
        "add V2",
        vec![json!({ "op": "addTrack", "sequence": seq, "kind": "video", "name": "V2", "id": "tV2" })],
        Some(&run),
    );
    s.edit(
        &agent(),
        "mark",
        vec![json!({ "op": "addMarker", "sequence": seq, "marker": { "id": "m1", "at": 10, "label": "x", "kind": "marker" } })],
        Some(&run),
    );
    let o = s
        .history
        .undo(
            &mut s.state,
            &UndoTarget::run(&run),
            false,
            &human(),
            ApplyOpts::default(),
        )
        .unwrap();
    assert_eq!(o.undone, 2);
}
