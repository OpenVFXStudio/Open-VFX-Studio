//! Port of packages/project/test/ops.test.ts. TS `applyOps` returns a new state; the Rust `apply` commits into
//! `&mut State` on success only, so `run` applies to a clone to keep the TS "state in, state out" shape.
use std::collections::HashMap;
use std::time::Instant;

use ovs_project::{
    Actor, ActorKind, ApplyOpts, ApplyResult, CreateProjectOpts, Item, Locks, OpError, State,
    apply, apply_json, create_project, parse_json, with_ids,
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

const T: fn() -> Value = || json!({ "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 });

fn clip(id: &str, start: i64, in_f: i64, out: i64) -> Value {
    clip_of(id, start, in_f, out, "a1")
}
fn clip_of(id: &str, start: i64, in_f: i64, out: i64, asset_id: &str) -> Value {
    json!({ "id": id, "type": "clip", "asset": asset_id, "start": start, "in": in_f, "out": out, "volumeDb": 0, "transform": T() })
}

#[derive(Clone)]
struct Setup {
    state: State,
    seq: String,
    v1: String,
    cc: String,
}

fn setup() -> Setup {
    let (mut project, sequence) = create_project("Demo", CreateProjectOpts::default());
    project
        .assets
        .insert("a1".into(), parse_json(asset("a1", 300)).unwrap());
    let seq = sequence.id.clone();
    let v1 = sequence.tracks[0].id.clone();
    let cc = sequence.tracks[2].id.clone();
    Setup {
        state: State::new(project, vec![sequence]),
        seq,
        v1,
        cc,
    }
}

/// Applies to a copy and returns the new state (the TS shape).
fn run_with(
    state: &State,
    ops: Value,
    actor: &Actor,
    locks: Option<&Locks>,
) -> Result<(State, ApplyResult), OpError> {
    let mut s = state.clone();
    let ops = ops.as_array().expect("ops array").clone();
    let r = apply_json(&mut s, actor, &ops, ApplyOpts { locks })?;
    Ok((s, r))
}
fn run(state: &State, ops: Value, actor: &Actor) -> Result<(State, ApplyResult), OpError> {
    run_with(state, ops, actor, None)
}
fn ok(r: Result<(State, ApplyResult), OpError>) -> (State, ApplyResult) {
    match r {
        Ok(x) => x,
        Err(e) => panic!("expected ok, got {}: {}", e.code, e.message),
    }
}
fn err(r: Result<(State, ApplyResult), OpError>) -> OpError {
    match r {
        Ok(_) => panic!("expected an error"),
        Err(e) => e,
    }
}

/// setup() plus two clips: c1 [0,30) and c2 [30,60) on V1, both version 1.
fn with_two_clips() -> Setup {
    let s = setup();
    let ops = json!([
        { "op": "addItem", "sequence": s.seq, "track": s.v1, "item": clip("c1", 0, 0, 30) },
        { "op": "addItem", "sequence": s.seq, "track": s.v1, "item": clip("c2", 30, 30, 60) },
    ]);
    let (state, _) = ok(run(&s.state, ops, &human()));
    Setup { state, ..s }
}

fn items<'a>(state: &'a State, seq: &str, track: &str) -> &'a Vec<Item> {
    &state.sequences[seq]
        .tracks
        .iter()
        .find(|t| t.id == track)
        .unwrap()
        .items
}
fn ids(items: &[Item]) -> Vec<&str> {
    items.iter().map(|i| i.id()).collect()
}
fn find<'a>(state: &'a State, seq: &str, id: &str) -> Option<&'a Item> {
    state.sequences[seq]
        .tracks
        .iter()
        .flat_map(|t| t.items.iter())
        .find(|i| i.id() == id)
}
/// toMatchObject: every key of `want` equals the item's value (numbers compared as numbers).
fn assert_match(item: Option<&Item>, want: Value) {
    let got = serde_json::to_value(item.expect("item exists")).unwrap();
    for (k, v) in want.as_object().unwrap() {
        let g = &got[k];
        let same = match (g.as_f64(), v.as_f64()) {
            (Some(a), Some(b)) => a == b,
            _ => g == v,
        };
        assert!(same, "{k}: got {g}, want {v} in {got}");
    }
}
fn version(state: &State, seq: &str, id: &str) -> i64 {
    find(state, seq, id).unwrap().version()
}

// --- versions ------------------------------------------------------------------------------------------

#[test]
fn move_item_with_the_current_version_succeeds_and_bumps_the_version_a_stale_expect_is_rejected() {
    let Setup { state, seq, .. } = with_two_clips();
    assert_eq!(version(&state, &seq, "c1"), 1);
    assert_eq!(version(&state, &seq, "c2"), 1);
    let mv =
        json!([{ "op": "moveItem", "sequence": seq, "item": "c1", "start": 100, "expect": 1 }]);
    let (s1, r1) = ok(run(&state, mv.clone(), &human()));
    assert_eq!(find(&s1, &seq, "c1").unwrap().start(), 100);
    assert_eq!(version(&s1, &seq, "c1"), 2);
    assert_eq!(
        serde_json::to_value(&r1.touched).unwrap(),
        json!({ "c1": 2 })
    );
    assert_eq!(r1.dirty_sequences, vec![seq.clone()]);
    let e = err(run(&s1, mv, &agent()));
    assert_eq!(e.code, "StaleVersion");
    assert_eq!(e.item.as_deref(), Some("c1"));
}

#[test]
fn never_mutates_the_input_state() {
    // Rust: `apply` commits only on success; a failed batch leaves `&mut State` exactly as it was and a
    // successful one never reaches other copies.
    let Setup { state, seq, .. } = with_two_clips();
    let before = state.clone();
    ok(run(
        &state,
        json!([{ "op": "moveItem", "sequence": seq, "item": "c1", "start": 200 }]),
        &human(),
    ));
    assert_eq!(state, before);
    let mut s = state.clone();
    let ops = vec![
        json!({ "op": "moveItem", "sequence": seq, "item": "c1", "start": 200 }),
        json!({ "op": "moveItem", "sequence": seq, "item": "nope", "start": 0 }),
    ];
    assert!(apply_json(&mut s, &human(), &ops, ApplyOpts::default()).is_err());
    assert_eq!(s, before);
}

// --- locks ---------------------------------------------------------------------------------------------

#[test]
fn a_human_lock_rejects_an_agent_edit_but_allows_the_same_human() {
    let Setup { state, seq, .. } = with_two_clips();
    let locks: Locks = HashMap::from([("c1".to_string(), human())]);
    let set =
        json!([{ "op": "setItem", "sequence": seq, "item": "c1", "patch": { "volumeDb": -6 } }]);
    let e = err(run_with(&state, set.clone(), &agent(), Some(&locks)));
    assert_eq!(e.code, "Locked");
    assert_eq!(e.item.as_deref(), Some("c1"));
    let other = Actor {
        kind: ActorKind::Human,
        name: "someone-else".into(),
    };
    err(run_with(&state, set.clone(), &other, Some(&locks)));
    let (s, _) = ok(run_with(&state, set, &human(), Some(&locks)));
    assert_match(
        find(&s, &seq, "c1"),
        json!({ "volumeDb": -6, "version": 2 }),
    );
}

// --- overlap -------------------------------------------------------------------------------------------

#[test]
fn moving_onto_an_occupied_range_is_rejected() {
    let Setup { state, seq, .. } = with_two_clips();
    let e = err(run(
        &state,
        json!([{ "op": "moveItem", "sequence": seq, "item": "c1", "start": 45 }]),
        &human(),
    ));
    assert_eq!(e.code, "Overlap");
}

#[test]
fn adding_an_item_over_an_existing_one_is_rejected_touching_edges_are_fine() {
    let Setup { state, seq, v1, .. } = with_two_clips();
    let e = err(run(
        &state,
        json!([{ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c3", 59, 0, 10) }]),
        &human(),
    ));
    assert_eq!(e.code, "Overlap");
    let (good, _) = ok(run(
        &state,
        json!([{ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c3", 60, 0, 10) }]),
        &human(),
    ));
    assert_eq!(ids(items(&good, &seq, &v1)), vec!["c1", "c2", "c3"]);
}

#[test]
fn keeps_track_items_sorted_by_start() {
    let Setup { state, seq, v1, .. } = setup();
    let ops = json!([
        { "op": "addItem", "sequence": seq, "track": v1, "item": clip("x", 100, 0, 10) },
        { "op": "addItem", "sequence": seq, "track": v1, "item": clip("y", 0, 0, 10) },
        { "op": "addItem", "sequence": seq, "track": v1, "item": clip("z", 50, 0, 10) },
        { "op": "moveItem", "sequence": seq, "item": "x", "start": 20 },
    ]);
    let (s, _) = ok(run(&state, ops, &human()));
    assert_eq!(ids(items(&s, &seq, &v1)), vec!["y", "x", "z"]);
}

// --- split ---------------------------------------------------------------------------------------------

#[test]
fn splits_a_clip_into_aligned_halves() {
    let Setup { state, seq, v1, .. } = setup();
    let (s1, _) = ok(run(
        &state,
        json!([{ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c1", 0, 0, 30) }]),
        &human(),
    ));
    let (s, r) = ok(run(
        &s1,
        json!([{ "op": "splitItem", "sequence": seq, "item": "c1", "at": 15 }]),
        &human(),
    ));
    let its = items(&s, &seq, &v1);
    assert_match(
        Some(&its[0]),
        json!({ "id": "c1", "start": 0, "in": 0, "out": 15, "version": 2 }),
    );
    assert_match(
        Some(&its[1]),
        json!({ "start": 15, "in": 15, "out": 30, "version": 1 }),
    );
    let right = its[1].id().to_string();
    assert_ne!(right, "c1");
    assert_eq!(
        serde_json::to_value(&r.touched).unwrap(),
        json!({ "c1": 2, right: 1 })
    );
}

#[test]
fn rejects_a_split_not_strictly_inside_the_item() {
    let Setup { state, seq, .. } = with_two_clips();
    for at in [0, 30, 31] {
        let e = err(run(
            &state,
            json!([{ "op": "splitItem", "sequence": seq, "item": "c1", "at": at }]),
            &human(),
        ));
        assert_eq!(e.code, "Invalid");
    }
}

#[test]
fn splits_a_caption_by_duration_and_honours_a_caller_chosen_right_id() {
    let Setup { state, seq, cc, .. } = setup();
    let k = json!({ "id": "k", "type": "caption", "start": 10, "duration": 20, "text": "hi", "style": "default" });
    let (s1, _) = ok(run(
        &state,
        json!([{ "op": "addItem", "sequence": seq, "track": cc, "item": k }]),
        &human(),
    ));
    let (s, _) = ok(run(
        &s1,
        json!([{ "op": "splitItem", "sequence": seq, "item": "k", "at": 18, "rightId": "k2" }]),
        &human(),
    ));
    let its = items(&s, &seq, &cc);
    assert_eq!(its.len(), 2);
    assert_match(
        Some(&its[0]),
        json!({ "id": "k", "start": 10, "duration": 8 }),
    );
    assert_match(
        Some(&its[1]),
        json!({ "id": "k2", "start": 18, "duration": 12, "text": "hi" }),
    );
}

// --- trim ----------------------------------------------------------------------------------------------

#[test]
fn rejects_trimming_a_clip_start_before_the_source() {
    let Setup { state, seq, .. } = with_two_clips();
    let e = err(run(
        &state,
        json!([{ "op": "trimItem", "sequence": seq, "item": "c1", "edge": "start", "to": -5 }]),
        &human(),
    ));
    assert_eq!(e.code, "Invalid");
}

#[test]
fn rejects_trimming_a_clip_end_past_the_asset_duration() {
    let Setup { state, seq, v1, .. } = setup();
    let (s1, _) = ok(run(
        &state,
        json!([{ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c", 0, 250, 290) }]),
        &human(),
    ));
    let e = err(run(
        &s1,
        json!([{ "op": "trimItem", "sequence": seq, "item": "c", "edge": "end", "to": 51 }]),
        &human(),
    ));
    assert_eq!(e.code, "Invalid");
    let (edge, _) = ok(run(
        &s1,
        json!([{ "op": "trimItem", "sequence": seq, "item": "c", "edge": "end", "to": 50 }]),
        &human(),
    ));
    assert_match(
        find(&edge, &seq, "c"),
        json!({ "start": 0, "in": 250, "out": 300, "version": 2 }),
    );
}

#[test]
fn keeps_media_aligned_when_trimming_a_clip_start() {
    let Setup { state, seq, v1, .. } = setup();
    let (s1, _) = ok(run(
        &state,
        json!([{ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c", 100, 40, 80) }]),
        &human(),
    ));
    let (later, _) = ok(run(
        &s1,
        json!([{ "op": "trimItem", "sequence": seq, "item": "c", "edge": "start", "to": 110 }]),
        &human(),
    ));
    assert_match(
        find(&later, &seq, "c"),
        json!({ "start": 110, "in": 50, "out": 80 }),
    );
    let (earlier, _) = ok(run(
        &s1,
        json!([{ "op": "trimItem", "sequence": seq, "item": "c", "edge": "start", "to": 70 }]),
        &human(),
    ));
    assert_match(
        find(&earlier, &seq, "c"),
        json!({ "start": 70, "in": 10, "out": 80 }),
    );
}

#[test]
fn trims_scenes_and_captions_by_duration_r2() {
    let Setup { state, seq, v1, .. } = setup();
    let scene = json!({ "id": "s", "type": "scene", "src": "scenes/a.tsx", "start": 10, "duration": 20, "props": {}, "transform": T() });
    let (s1, _) = ok(run(
        &state,
        json!([{ "op": "addItem", "sequence": seq, "track": v1, "item": scene }]),
        &human(),
    ));
    let (end, _) = ok(run(
        &s1,
        json!([{ "op": "trimItem", "sequence": seq, "item": "s", "edge": "end", "to": 50 }]),
        &human(),
    ));
    assert_match(
        find(&end, &seq, "s"),
        json!({ "start": 10, "duration": 40 }),
    );
    let (start, _) = ok(run(
        &s1,
        json!([{ "op": "trimItem", "sequence": seq, "item": "s", "edge": "start", "to": 5 }]),
        &human(),
    ));
    assert_match(
        find(&start, &seq, "s"),
        json!({ "start": 5, "duration": 25 }),
    );
    let e = err(run(
        &s1,
        json!([{ "op": "trimItem", "sequence": seq, "item": "s", "edge": "start", "to": 30 }]),
        &human(),
    ));
    assert_eq!(e.code, "Invalid");
}

// --- track kinds (R16) ---------------------------------------------------------------------------------

#[test]
fn rejects_items_on_tracks_of_the_wrong_kind_on_add_and_on_a_track_changing_move() {
    let Setup { state, seq, v1, cc } = with_two_clips();
    let a1 = state.sequences[&seq].tracks[1].id.clone();
    let caption = json!({ "id": "k", "type": "caption", "start": 0, "duration": 10, "text": "x", "style": "default" });
    let mut caption500 = caption.clone();
    caption500["start"] = json!(500);
    let scene = json!({ "id": "s", "type": "scene", "src": "a.tsx", "start": 500, "duration": 10, "props": {}, "transform": T() });
    let bad = [
        json!({ "op": "addItem", "sequence": seq, "track": cc, "item": clip("c9", 0, 0, 10) }),
        json!({ "op": "addItem", "sequence": seq, "track": v1, "item": caption500 }),
        json!({ "op": "addItem", "sequence": seq, "track": a1, "item": scene }),
        json!({ "op": "moveItem", "sequence": seq, "item": "c1", "start": 0, "track": cc }),
    ];
    for op in bad {
        let e = err(run(&state, json!([op.clone()]), &human()));
        assert_eq!(e.code, "Invalid", "{op}");
    }
    ok(run(
        &state,
        json!([{ "op": "addItem", "sequence": seq, "track": cc, "item": caption }]),
        &human(),
    ));
    ok(run(
        &state,
        json!([{ "op": "addItem", "sequence": seq, "track": v1, "item": scene }]),
        &human(),
    ));
    ok(run(
        &state,
        json!([{ "op": "addItem", "sequence": seq, "track": a1, "item": clip("c9", 0, 0, 10) }]),
        &human(),
    ));
    ok(run(
        &state,
        json!([{ "op": "moveItem", "sequence": seq, "item": "c1", "start": 0, "track": a1 }]),
        &human(),
    ));
}

// --- errors --------------------------------------------------------------------------------------------

#[test]
fn reports_not_found_for_a_missing_item_track_or_sequence() {
    let Setup { state, seq, v1, .. } = with_two_clips();
    let cases = [
        json!({ "op": "moveItem", "sequence": seq, "item": "nope", "start": 0 }),
        json!({ "op": "addItem", "sequence": seq, "track": "nope", "item": clip("c9", 500, 0, 10) }),
        json!({ "op": "addItem", "sequence": "nope", "track": v1, "item": clip("c9", 500, 0, 10) }),
        json!({ "op": "addItem", "sequence": seq, "track": v1, "item": clip_of("c9", 500, 0, 10, "missing-asset") }),
    ];
    for op in cases {
        let e = err(run(&state, json!([op.clone()]), &human()));
        assert_eq!(e.code, "NotFound", "{op}");
    }
}

#[test]
fn a_failing_op_in_a_batch_of_three_leaves_state_unchanged() {
    let Setup { state, seq, v1, .. } = with_two_clips();
    let before = state.clone();
    let mut s = state.clone();
    let ops = vec![
        json!({ "op": "moveItem", "sequence": seq, "item": "c1", "start": 100, "expect": 1 }),
        json!({ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c3", 200, 0, 10) }),
        json!({ "op": "moveItem", "sequence": seq, "item": "c2", "start": 105 }),
    ];
    let e = apply_json(&mut s, &human(), &ops, ApplyOpts::default()).unwrap_err();
    assert_eq!(e.code, "Overlap");
    assert_eq!(s, before);
}

/// The Rust engine edits in place and rolls a journal back: every track and marker op, then one that fails.
#[test]
fn a_failing_batch_puts_tracks_and_markers_back() {
    let Setup { state, seq, v1, .. } = with_two_clips();
    let (state, _) = ok(run(
        &state,
        json!([
            { "op": "addTrack", "sequence": seq, "kind": "video", "name": "V2", "id": "t2", "patch": { "color": "#112233", "group": "G" } },
            { "op": "addMarker", "sequence": seq, "marker": { "id": "m1", "at": 5, "label": "a", "kind": "marker", "color": "#00ff00" } },
        ]),
        &human(),
    ));
    let mut s = state.clone();
    let ops = vec![
        json!({ "op": "setTrack", "sequence": seq, "track": v1, "patch": { "name": "Host", "solo": true, "height": 40 } }),
        json!({ "op": "moveTrack", "sequence": seq, "track": v1, "index": 9 }),
        json!({ "op": "moveTrack", "sequence": seq, "track": "t2", "index": 0 }),
        json!({ "op": "setMarker", "sequence": seq, "marker": "m1", "patch": { "at": 9, "color": null } }),
        json!({ "op": "removeMarker", "sequence": seq, "marker": "m1" }),
        json!({ "op": "moveItem", "sequence": seq, "item": "c1", "start": 200 }),
        json!({ "op": "removeTrack", "sequence": seq, "track": v1 }),
        json!({ "op": "addTrack", "sequence": seq, "kind": "audio", "name": "A9", "patch": { "locked": true } }),
        json!({ "op": "removeTrack", "sequence": seq, "track": "nope" }),
    ];
    let e = apply_json(&mut s, &human(), &ops, ApplyOpts::default()).unwrap_err();
    assert_eq!(e.code, "NotFound");
    assert_eq!(s, state);
}

#[test]
fn a_locked_track_says_which_and_how_to_unlock_it() {
    let Setup { state, seq, v1, .. } = with_two_clips();
    let (state, _) = ok(run(
        &state,
        json!([{ "op": "setTrack", "sequence": seq, "track": v1, "patch": { "locked": true } }]),
        &human(),
    ));
    let e = err(run(
        &state,
        json!([{ "op": "deleteItem", "sequence": seq, "item": "c1" }]),
        &human(),
    ));
    assert_eq!((e.code.as_str(), e.item), ("Locked", None));
    assert_eq!(
        e.message,
        format!(
            "op 0 (deleteItem): track V1 ({v1}) is locked: unlock it with setTrack {{locked: false}} first"
        )
    );
}

#[test]
fn rejects_malformed_ops_as_invalid_instead_of_throwing() {
    let Setup { state, seq, .. } = with_two_clips();
    let bad = [
        json!({ "op": "moveItem", "sequence": seq, "item": "c1", "start": "soon" }),
        json!({ "op": "moveItem", "sequence": seq, "item": "c1", "start": 1.5 }),
        json!({ "op": "setItem", "sequence": seq, "item": "c1", "patch": { "text": "clips have no text" } }),
        json!({ "op": "setItem", "sequence": seq, "item": "c1", "patch": { "transform": { "opacity": 2 } } }),
        json!({ "op": "explode" }),
    ];
    for op in bad {
        let e = err(run(&state, json!([op.clone()]), &human()));
        assert_eq!(e.code, "Invalid", "{op}");
    }
}

// --- inverse -------------------------------------------------------------------------------------------

fn comment(id: &str) -> Value {
    json!({
        "id": id, "at": 10, "region": null, "drawing": null, "itemIds": ["c1"], "text": "tighten this",
        "screenshot": null, "author": "josh", "status": "pending", "resolution": null, "createdAt": "2026-12-06T00:00:00.000Z",
    })
}

fn base() -> Setup {
    let s = with_two_clips();
    let ops = json!([
        { "op": "addComment", "sequence": s.seq, "comment": comment("m1") },
        { "op": "addItem", "sequence": s.seq, "track": s.cc, "item": { "id": "k", "type": "caption", "start": 0, "duration": 30, "text": "hello", "style": "default" } },
    ]);
    let (state, _) = ok(run(&s.state, ops, &human()));
    Setup { state, ..s }
}

/// Deep copy with every item's `version` removed: versions are monotonic, so undo bumps them (R14).
/// Sequences are keyed by id: like vitest's Map equality, the sequence map's order is not compared.
fn without_versions(s: &State) -> Value {
    let mut v = json!({ "project": s.project, "sequences": s.sequences });
    for q in v["sequences"].as_object_mut().unwrap().values_mut() {
        for t in q["tracks"].as_array_mut().unwrap() {
            for it in t["items"].as_array_mut().unwrap() {
                it.as_object_mut().unwrap().remove("version");
            }
        }
    }
    v
}

fn check_inverse(make_ops: impl Fn(&Setup) -> Value) {
    let b = base();
    let before = b.state.clone();
    let (fwd_state, fwd) = ok(run(&b.state, make_ops(&b), &human()));
    assert_ne!(without_versions(&fwd_state), without_versions(&before));
    // apply the typed inverse through the typed API
    let mut back_state = fwd_state.clone();
    let back = apply(
        &mut back_state,
        &human(),
        &fwd.inverse,
        ApplyOpts::default(),
    )
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert_eq!(without_versions(&back_state), without_versions(&before));
    assert_eq!(b.state, before);
    // every item the undo touched moved to a higher version than it had after the batch
    for (id, v) in &back.touched {
        let prev = fwd
            .touched
            .get(id)
            .copied()
            .or_else(|| find(&before, &b.seq, id).map(|i| i.version()))
            .unwrap_or(0);
        assert!(*v > prev, "{id}: {v} <= {prev}");
    }
}

macro_rules! inverse_cases {
    ($($name:ident => $ops:expr;)*) => {$(
        #[test]
        fn $name() {
            check_inverse($ops);
        }
    )*};
}

inverse_cases! {
    inverse_of_add_track_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([{ "op": "addTrack", "sequence": b.seq, "kind": "video", "name": "V2" }]);
    inverse_of_add_item_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([{ "op": "addItem", "sequence": b.seq, "track": b.v1, "item": clip("c3", 60, 0, 10) }]);
    inverse_of_move_item_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([{ "op": "moveItem", "sequence": b.seq, "item": "c1", "start": 100, "expect": 1 }]);
    inverse_of_move_item_across_tracks_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([{ "op": "moveItem", "sequence": b.seq, "item": "c2", "start": 0, "track": b.state.sequences[&b.seq].tracks[1].id }]);
    inverse_of_trim_item_start_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([{ "op": "trimItem", "sequence": b.seq, "item": "c2", "edge": "start", "to": 40 }]);
    inverse_of_trim_item_end_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([{ "op": "trimItem", "sequence": b.seq, "item": "k", "edge": "end", "to": 10 }]);
    inverse_of_split_item_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([{ "op": "splitItem", "sequence": b.seq, "item": "c1", "at": 15 }]);
    inverse_of_delete_item_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([{ "op": "deleteItem", "sequence": b.seq, "item": "c1", "expect": 1 }]);
    inverse_of_set_item_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([{ "op": "setItem", "sequence": b.seq, "item": "c1", "patch": { "volumeDb": -3, "transform": { "x": 50 } } }]);
    inverse_of_set_item_caption_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([{ "op": "setItem", "sequence": b.seq, "item": "k", "patch": { "text": "bye", "style": "bold" } }]);
    inverse_of_add_marker_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([{ "op": "addMarker", "sequence": b.seq, "marker": { "at": 5, "label": "intro", "kind": "chapter" } }]);
    inverse_of_add_comment_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([{ "op": "addComment", "sequence": b.seq, "comment": comment("m2") }]);
    inverse_of_set_comment_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([{ "op": "setComment", "sequence": b.seq, "comment": "m1", "patch": { "status": "resolved", "resolution": "done" } }]);
    inverse_of_add_asset_restores_a_deep_equal_state_versions_aside => |_: &Setup| json!([{ "op": "addAsset", "asset": asset("a2", 90) }]);
    inverse_of_set_asset_restores_a_deep_equal_state_versions_aside => |_: &Setup| json!([{ "op": "setAsset", "asset": "a1", "patch": { "proxy": "cache/a1.mp4" } }]);
    inverse_of_add_sequence_restores_a_deep_equal_state_versions_aside => |_: &Setup| json!([{ "op": "addSequence", "sequence": { "id": "q-nested", "name": "B-roll", "tracks": [], "markers": [], "comments": [] } }]);
    inverse_of_a_mixed_batch_touching_one_item_repeatedly_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([
        { "op": "moveItem", "sequence": b.seq, "item": "c1", "start": 100 },
        { "op": "splitItem", "sequence": b.seq, "item": "c1", "at": 110, "rightId": "r" },
        { "op": "trimItem", "sequence": b.seq, "item": "r", "edge": "end", "to": 125 },
        { "op": "deleteItem", "sequence": b.seq, "item": "c2" },
        { "op": "addItem", "sequence": b.seq, "track": b.v1, "item": clip("c4", 30, 0, 20) },
        { "op": "setItem", "sequence": b.seq, "item": "c1", "patch": { "volumeDb": 2 } },
    ]);
    inverse_of_a_swap_whose_undo_needs_an_atomic_restore_restores_a_deep_equal_state_versions_aside => |b: &Setup| json!([
        { "op": "moveItem", "sequence": b.seq, "item": "c1", "start": 100 },
        { "op": "moveItem", "sequence": b.seq, "item": "c2", "start": 0 },
        { "op": "moveItem", "sequence": b.seq, "item": "c1", "start": 30 },
    ]);
}

/// TS patches `{ proxy, missing: true }`; its in-memory inverse carries `missing: undefined` (delete the key),
/// which JSON cannot hold. Rust follows the JSON form (see the report), so this checks the round trip of a key
/// the asset already has, plus that `missing` is not reported as restored.
#[test]
fn inverse_of_set_asset_with_a_key_the_asset_lacks_drops_that_key_like_the_json_history() {
    let b = base();
    let (s, fwd) = ok(run(
        &b.state,
        json!([{ "op": "setAsset", "asset": "a1", "patch": { "proxy": "cache/a1.mp4", "missing": true } }]),
        &human(),
    ));
    assert_eq!(
        serde_json::to_value(&fwd.inverse).unwrap(),
        json!([{ "op": "setAsset", "asset": "a1", "patch": { "proxy": null } }])
    );
    let mut back = s.clone();
    apply(&mut back, &human(), &fwd.inverse, ApplyOpts::default()).unwrap();
    assert_eq!(back.project.assets["a1"].proxy, None);
}

#[test]
fn undo_bumps_versions_instead_of_restoring_them_so_a_stale_expect_is_still_rejected_aba_r14() {
    let Setup { state, seq, .. } = with_two_clips();
    let (fs, fwd) = ok(run(
        &state,
        json!([{ "op": "moveItem", "sequence": seq, "item": "c1", "start": 100 }]),
        &human(),
    ));
    assert_eq!(version(&fs, &seq, "c1"), 2);
    let mut us = fs.clone();
    let undo = apply(&mut us, &human(), &fwd.inverse, ApplyOpts::default()).unwrap();
    assert_match(find(&us, &seq, "c1"), json!({ "start": 0, "version": 3 }));
    assert_eq!(
        serde_json::to_value(&undo.touched).unwrap(),
        json!({ "c1": 3 })
    );
    for old in [1, 2] {
        let e = err(run(
            &us,
            json!([{ "op": "moveItem", "sequence": seq, "item": "c1", "start": 500, "expect": old }]),
            &agent(),
        ));
        assert_eq!(e.code, "StaleVersion");
    }
    // redo (inverse of the undo) works too and keeps climbing
    let mut rs = us.clone();
    apply(&mut rs, &human(), &undo.inverse, ApplyOpts::default()).unwrap();
    assert_match(find(&rs, &seq, "c1"), json!({ "start": 100, "version": 4 }));
}

#[test]
fn undo_of_a_delete_re_creates_the_item_at_snapshot_version_plus_1_r17() {
    let Setup { state, seq, .. } = with_two_clips();
    let (mut fs, fwd) = ok(run(
        &state,
        json!([{ "op": "deleteItem", "sequence": seq, "item": "c1" }]),
        &human(),
    ));
    apply(&mut fs, &human(), &fwd.inverse, ApplyOpts::default()).unwrap();
    assert_match(find(&fs, &seq, "c1"), json!({ "start": 0, "version": 2 }));
}

#[test]
fn coalesces_the_inverse_to_one_entry_per_item_with_expect_equal_to_its_final_version() {
    let Setup { state, seq, .. } = with_two_clips();
    let ops = json!([
        { "op": "moveItem", "sequence": seq, "item": "c1", "start": 100 },
        { "op": "setItem", "sequence": seq, "item": "c1", "patch": { "volumeDb": -2 } },
        { "op": "splitItem", "sequence": seq, "item": "c1", "at": 110, "rightId": "r" },
    ]);
    let (_, fwd) = ok(run(&state, ops, &human()));
    assert_eq!(
        serde_json::to_value(&fwd.touched).unwrap(),
        json!({ "c1": 4, "r": 1 })
    );
    let inv = serde_json::to_value(&fwd.inverse).unwrap();
    let track = inv[0]["items"][0]["put"]["track"].clone();
    assert!(track.is_string());
    let want = json!([{
        "op": "restoreItems",
        "items": [
            { "sequence": seq, "id": "c1", "expect": 4, "put": { "track": track, "item": find(&state, &seq, "c1") } },
            { "sequence": seq, "id": "r", "expect": 1 },
        ],
    }]);
    assert_eq!(inv, want);
}

#[test]
fn inverse_item_ops_carry_the_version_they_expect_to_undo() {
    let Setup { state, seq, .. } = with_two_clips();
    let (fs, fwd) = ok(run(
        &state,
        json!([{ "op": "moveItem", "sequence": seq, "item": "c1", "start": 100 }]),
        &human(),
    ));
    assert_eq!(fwd.inverse.len(), 1);
    let inv = serde_json::to_value(&fwd.inverse[0]).unwrap();
    assert_eq!(inv["op"], "restoreItems");
    assert_eq!(inv["items"][0]["id"], "c1");
    assert_eq!(inv["items"][0]["expect"], 2);
    // someone else edits c1 afterwards: the inverse must fail rather than clobber their edit
    let (mut later, _) = ok(run(
        &fs,
        json!([{ "op": "moveItem", "sequence": seq, "item": "c1", "start": 200 }]),
        &agent(),
    ));
    let e = apply(&mut later, &human(), &fwd.inverse, ApplyOpts::default()).unwrap_err();
    assert_eq!(e.code, "StaleVersion");
}

// --- performance ---------------------------------------------------------------------------------------
// Thresholds are the TS ones, for release builds; debug builds (plain `cargo test`) get 10x slack.

fn budget_ms(release: f64) -> f64 {
    if cfg!(debug_assertions) {
        release * 10.0
    } else {
        release
    }
}

fn add_ops(seq: &str, track: &str, n: i64) -> Vec<Value> {
    (0..n).map(|i| json!({ "op": "addItem", "sequence": seq, "track": track, "item": clip(&format!("p{i}"), i * 10, 0, 10) })).collect()
}

#[test]
fn perf_applies_5000_add_item_ops_on_one_track_in_one_call_in_under_1500_ms() {
    let Setup {
        mut state, seq, v1, ..
    } = setup();
    let ops = add_ops(&seq, &v1, 5000);
    let t0 = Instant::now();
    apply_json(&mut state, &human(), &ops, ApplyOpts::default()).unwrap();
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(items(&state, &seq, &v1).len(), 5000);
    assert!(ms < budget_ms(1500.0), "{ms} ms");
}

#[test]
fn perf_averages_under_5_ms_per_call_for_500_separate_calls_on_a_5000_item_track() {
    let Setup {
        mut state, seq, v1, ..
    } = setup();
    apply_json(
        &mut state,
        &human(),
        &add_ops(&seq, &v1, 5000),
        ApplyOpts::default(),
    )
    .unwrap();
    let t0 = Instant::now();
    for i in 0..500 {
        let id = format!("p{}", (i * 7919) % 5000);
        let op = json!({ "op": "setItem", "sequence": seq, "item": id, "patch": { "volumeDb": -(i % 10) } });
        apply_json(&mut state, &human(), &[op], ApplyOpts::default()).unwrap();
    }
    let avg = t0.elapsed().as_secs_f64() * 1000.0 / 500.0;
    assert!(avg < budget_ms(5.0), "{avg} ms");
}

/// Brief step 4: the corpus 5,000-item batch (scale.json) applies in under 100 ms in release.
#[test]
fn perf_scale_case_5000_item_mixed_batch_under_100_ms() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../conformance/ops/scale.json"
    );
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let case = &cases[0];
    let project = parse_json(case["state"]["project"].clone()).unwrap();
    let seqs = case["state"]["sequences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| parse_json(s.clone()).unwrap())
        .collect();
    let mut state = State::new(project, seqs);
    let actor: Actor = serde_json::from_value(case["actor"].clone()).unwrap();
    let ops = case["ops"].as_array().unwrap().clone();
    let t0 = Instant::now();
    apply_json(&mut state, &actor, &ops, ApplyOpts::default()).unwrap();
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!("scale.json batch: {ms:.3} ms");
    assert!(ms < budget_ms(100.0), "{ms} ms");
}

// --- restoreItems safety -------------------------------------------------------------------------------

#[test]
fn a_put_without_expect_re_creating_a_deleted_item_fails_with_stale_version_if_the_id_exists_again()
{
    let Setup { state, seq, v1, .. } = with_two_clips();
    let (ds, del) = ok(run(
        &state,
        json!([{ "op": "deleteItem", "sequence": seq, "item": "c1" }]),
        &human(),
    ));
    let (again, _) = ok(run(
        &ds,
        json!([{ "op": "addItem", "sequence": seq, "track": v1, "item": clip("c1", 200, 0, 10) }]),
        &agent(),
    ));
    let mut s = again.clone();
    let e = apply(&mut s, &human(), &del.inverse, ApplyOpts::default()).unwrap_err();
    assert_eq!(e.code, "StaleVersion");
    assert_eq!(e.item.as_deref(), Some("c1"));
    assert_match(
        find(&again, &seq, "c1"),
        json!({ "start": 200, "version": 1 }),
    );
}

// --- context inverses ----------------------------------------------------------------------------------

fn undoes(state: &State, ops: Value) {
    let (fs, fwd) = ok(run(state, ops, &human()));
    let mut back = fs.clone();
    apply(&mut back, &human(), &fwd.inverse, ApplyOpts::default())
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert_eq!(without_versions(&back), without_versions(state));
}

#[test]
fn undoes_remove_track_t_then_add_track_u_in_one_batch() {
    let b = with_two_clips();
    undoes(
        &b.state,
        json!([
            { "op": "removeTrack", "sequence": b.seq, "track": b.cc },
            { "op": "addTrack", "sequence": b.seq, "kind": "video", "name": "V2", "id": "tU" },
        ]),
    );
}

#[test]
fn undoes_deleting_from_t_removing_t_adding_u_and_filling_u_in_one_batch() {
    let b = with_two_clips();
    let k = json!({ "id": "k", "type": "caption", "start": 0, "duration": 30, "text": "hi", "style": "default" });
    let (s, _) = ok(run(
        &b.state,
        json!([{ "op": "addItem", "sequence": b.seq, "track": b.cc, "item": k }]),
        &human(),
    ));
    undoes(
        &s,
        json!([
            { "op": "deleteItem", "sequence": b.seq, "item": "k" },
            { "op": "removeTrack", "sequence": b.seq, "track": b.cc },
            { "op": "addTrack", "sequence": b.seq, "kind": "video", "name": "V2", "id": "tU" },
            { "op": "moveItem", "sequence": b.seq, "item": "c1", "start": 0, "track": "tU" },
            { "op": "addItem", "sequence": b.seq, "track": "tU", "item": clip("c9", 50, 0, 10) },
        ]),
    );
}

#[test]
fn removes_a_track_that_is_not_the_last_one_and_puts_it_back_in_its_place() {
    let b = with_two_clips();
    let a1 = b.state.sequences[&b.seq].tracks[1].id.clone();
    undoes(
        &b.state,
        json!([{ "op": "removeTrack", "sequence": b.seq, "track": a1 }]),
    );
    // and the inverse of addTrack still works when someone added a track after it
    let (add_s, add) = ok(run(
        &b.state,
        json!([{ "op": "addTrack", "sequence": b.seq, "kind": "audio", "name": "A2", "id": "tA2" }]),
        &agent(),
    ));
    let (mut later, _) = ok(run(
        &add_s,
        json!([{ "op": "addTrack", "sequence": b.seq, "kind": "audio", "name": "A3", "id": "tA3" }]),
        &human(),
    ));
    apply(&mut later, &agent(), &add.inverse, ApplyOpts::default()).unwrap();
    let mut want: Vec<String> = b.state.sequences[&b.seq]
        .tracks
        .iter()
        .map(|t| t.id.clone())
        .collect();
    want.push("tA3".into());
    let got: Vec<String> = later.sequences[&b.seq]
        .tracks
        .iter()
        .map(|t| t.id.clone())
        .collect();
    assert_eq!(got, want);
}

#[test]
fn removes_markers_comments_and_sequences_that_are_not_the_last_one_and_restores_their_order() {
    let b = with_two_clips();
    let seq = b.seq.clone();
    let empty = |id: &str, name: &str| json!({ "id": id, "name": name, "tracks": [], "markers": [], "comments": [] });
    let marker = |id: &str, at: i64, label: &str| json!({ "id": id, "at": at, "label": label, "kind": "chapter" });
    let (s, _) = ok(run(
        &b.state,
        json!([
            { "op": "addMarker", "sequence": seq, "marker": marker("m1", 1, "a") },
            { "op": "addMarker", "sequence": seq, "marker": marker("m2", 2, "b") },
            { "op": "addSequence", "sequence": empty("qA", "A") },
            { "op": "addSequence", "sequence": empty("qB", "B") },
        ]),
        &human(),
    ));
    // agent adds marker m3 / sequence qC, then a human adds m4 / qD: undoing the agent's batch must still work
    let (agent_state, agent_batch) = ok(run(
        &s,
        json!([
            { "op": "addMarker", "sequence": seq, "marker": marker("m3", 3, "c") },
            { "op": "addSequence", "sequence": empty("qC", "C") },
        ]),
        &agent(),
    ));
    let (mut human_state, _) = ok(run(
        &agent_state,
        json!([
            { "op": "addMarker", "sequence": seq, "marker": marker("m4", 4, "d") },
            { "op": "addSequence", "sequence": empty("qD", "D") },
        ]),
        &human(),
    ));
    apply(
        &mut human_state,
        &agent(),
        &agent_batch.inverse,
        ApplyOpts::default(),
    )
    .unwrap();
    let markers: Vec<&str> = human_state.sequences[&seq]
        .markers
        .iter()
        .map(|m| m.id.as_str())
        .collect();
    assert_eq!(markers, vec!["m1", "m2", "m4"]);
    assert_eq!(
        human_state.project.sequence_ids,
        vec![seq.clone(), "qA".into(), "qB".into(), "qD".into()]
    );
    assert!(!human_state.sequences.contains_key("qC"));
    // direct removal of a middle marker / sequence is exactly reversible
    undoes(
        &s,
        json!([
            { "op": "removeMarker", "sequence": seq, "marker": "m1" },
            { "op": "removeSequence", "sequence": "qA" },
        ]),
    );
}

// --- I5: ids are plain tokens --------------------------------------------------------------------------

#[test]
fn rejects_path_like_or_odd_ids_on_every_kind_of_new_thing() {
    let s = setup();
    let two = with_two_clips();
    let long = "x".repeat(65);
    let bad = [
        "..\\..\\x",
        "../x",
        "a/b",
        "a b",
        "",
        ".",
        "..",
        long.as_str(),
        "a:b",
        "é",
    ];
    for id in bad {
        let mut item = clip("ok", 0, 0, 10);
        item["id"] = json!(id);
        let cases = [
            json!({ "op": "addSequence", "sequence": { "id": id, "name": "x", "tracks": [], "markers": [], "comments": [] } }),
            json!({ "op": "addTrack", "sequence": s.seq, "kind": "video", "name": "x", "id": id }),
            json!({ "op": "addItem", "sequence": s.seq, "track": s.v1, "item": item }),
            json!({ "op": "addMarker", "sequence": s.seq, "marker": { "id": id, "at": 0, "label": "x", "kind": "marker" } }),
            json!({ "op": "addAsset", "asset": asset(id, 10) }),
            json!({ "op": "splitItem", "sequence": two.seq, "item": "c1", "at": 10, "rightId": id }),
        ];
        for op in cases {
            let state = if op["op"] == "splitItem" {
                &two.state
            } else {
                &s.state
            };
            let e = err(run(state, json!([op.clone()]), &human()));
            assert_eq!(e.code, "Invalid", "{op} {}", e.message);
        }
    }
}

#[test]
fn accepts_generated_ids() {
    let s = setup();
    let mut item = clip("x", 0, 0, 10);
    item.as_object_mut().unwrap().remove("id");
    let (st, r) = ok(run(
        &s.state,
        json!([{ "op": "addItem", "sequence": s.seq, "track": s.v1, "item": item }]),
        &human(),
    ));
    let id = items(&st, &s.seq, &s.v1)[0].id().to_string();
    assert!(
        ovs_project::validate_id(&id) && id.starts_with('i') && id.len() == 9,
        "{id}"
    );
    assert_eq!(r.touched.get(&id), Some(&1));
}

// --- Rust-side extras ----------------------------------------------------------------------------------

#[test]
fn internal_ops_are_flagged_r15() {
    let internal = [
        "restoreItems",
        "removeComment",
        "removeAsset",
        "removeSequence",
    ];
    assert_eq!(ovs_project::INTERNAL_OPS, internal);
    let b = base();
    let (_, fwd) = ok(run(
        &b.state,
        json!([{ "op": "addSequence", "sequence": { "id": "qz", "name": "Z", "tracks": [], "markers": [], "comments": [] } }, { "op": "moveItem", "sequence": b.seq, "item": "c1", "start": 300 }]),
        &human(),
    ));
    assert_eq!(fwd.inverse.len(), 2);
    for op in &fwd.inverse {
        let name = serde_json::to_value(op).unwrap()["op"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(internal.contains(&name.as_str()));
        assert!(ovs_project::is_internal_op(op), "{name}");
    }
    for public in [
        json!({ "op": "moveItem", "sequence": "q", "item": "c", "start": 1 }),
        json!({ "op": "removeTrack", "sequence": "q", "track": "t" }),
        json!({ "op": "moveTrack", "sequence": "q", "track": "t", "index": 0 }),
        json!({ "op": "setMarker", "sequence": "q", "marker": "m", "patch": { "at": 0 } }),
        json!({ "op": "removeMarker", "sequence": "q", "marker": "m" }),
    ] {
        let op: ovs_project::Op = serde_json::from_value(public).unwrap();
        assert!(!ovs_project::is_internal_op(&op));
    }
}

#[test]
fn typed_ops_round_trip_through_json() {
    let b = base();
    let ops = json!([
        { "op": "addTrack", "sequence": b.seq, "kind": "video", "name": "V2", "id": "tq", "index": 0 },
        { "op": "addItem", "sequence": b.seq, "track": b.v1, "item": clip("c3", 60, 0, 10) },
        { "op": "moveItem", "sequence": b.seq, "item": "c1", "start": 100, "track": b.v1, "expect": 1 },
        { "op": "trimItem", "sequence": b.seq, "item": "c3", "edge": "end", "to": 65 },
        { "op": "splitItem", "sequence": b.seq, "item": "c3", "at": 62, "rightId": "c3b" },
        { "op": "setItem", "sequence": b.seq, "item": "c1", "patch": { "volumeDb": -2.5, "transform": { "x": 3 } } },
        { "op": "deleteItem", "sequence": b.seq, "item": "c3b" },
        { "op": "addMarker", "sequence": b.seq, "marker": { "id": "mk", "at": 1, "label": "a", "kind": "marker" } },
        { "op": "setComment", "sequence": b.seq, "comment": "m1", "patch": { "resolution": null } },
        { "op": "setAsset", "asset": "a1", "patch": { "proxy": "p.mp4" } },
    ]);
    let typed: Vec<ovs_project::Op> = serde_json::from_value(ops.clone()).unwrap();
    assert_eq!(serde_json::to_value(&typed).unwrap(), ops);
    let mut a = b.state.clone();
    let mut c = b.state.clone();
    let ra = apply(&mut a, &human(), &typed, ApplyOpts::default()).unwrap();
    let rc = apply_json(
        &mut c,
        &human(),
        ops.as_array().unwrap(),
        ApplyOpts::default(),
    )
    .unwrap();
    assert_eq!(a, c);
    assert_eq!(ra, rc);
}

#[test]
fn set_asset_and_add_asset_with_a_null_missing_are_invalid() {
    let b = base();
    let e = err(run(
        &b.state,
        json!([{ "op": "setAsset", "asset": "a1", "patch": { "missing": null } }]),
        &human(),
    ));
    assert_eq!(e.code, "Invalid");
    assert_eq!(e.item, None);
    let mut a = asset("a2", 90);
    a["missing"] = Value::Null;
    let e = err(run(
        &b.state,
        json!([{ "op": "addAsset", "asset": a }]),
        &human(),
    ));
    assert_eq!(e.code, "Invalid");
}

// --- masks, silent clips, links (VFX spec) ----------------------------------------------------------------

fn mask_asset(id: &str, of: &str) -> Value {
    let mut a = asset(id, 300);
    a["path"] = json!(format!("generated/{id}/mask.mkv"));
    a["hasAudio"] = json!(false);
    a["role"] = json!("mask");
    a["of"] = json!(of);
    a["maskFromSec"] = json!(0);
    a["maskToSec"] = json!(10);
    a
}

/// with_two_clips() plus mask asset m1 (of a1) and a second source a2.
fn with_mask_asset() -> Setup {
    let s = with_two_clips();
    let ops = json!([{ "op": "addAsset", "asset": mask_asset("m1", "a1") }, { "op": "addAsset", "asset": asset("a2", 90) }]);
    let (state, _) = ok(run(&s.state, ops, &human()));
    Setup { state, ..s }
}

const M: fn() -> Value = || json!({ "asset": "m1", "invert": false, "feather": 2, "grow": 0 });

#[test]
fn set_item_sets_and_removes_mask() {
    let b = with_mask_asset();
    let (s1, fwd) = ok(run(
        &b.state,
        json!([{ "op": "setItem", "sequence": b.seq, "item": "c1", "patch": { "mask": M() } }]),
        &human(),
    ));
    assert_match(find(&s1, &b.seq, "c1"), json!({ "mask": M() }));
    let (s2, _) = ok(run(
        &s1,
        json!([{ "op": "setItem", "sequence": b.seq, "item": "c1", "patch": { "mask": null } }]),
        &human(),
    ));
    assert!(
        serde_json::to_value(find(&s2, &b.seq, "c1").unwrap())
            .unwrap()
            .get("mask")
            .is_none()
    );
    let mut back = s1.clone();
    apply(&mut back, &human(), &fwd.inverse, ApplyOpts::default()).unwrap();
    assert!(
        serde_json::to_value(find(&back, &b.seq, "c1").unwrap())
            .unwrap()
            .get("mask")
            .is_none()
    );
}

#[test]
fn set_item_swaps_asset_with_range() {
    let b = with_mask_asset();
    let e = err(run(
        &b.state,
        json!([{ "op": "setItem", "sequence": b.seq, "item": "c1", "patch": { "asset": "a2" } }]),
        &human(),
    ));
    assert_eq!(e.code, "Invalid", "{}", e.message);
    let (s, _) = ok(run(
        &b.state,
        json!([{ "op": "setItem", "sequence": b.seq, "item": "c1", "patch": { "asset": "a2", "in": 10, "out": 40 } }]),
        &human(),
    ));
    assert_match(
        find(&s, &b.seq, "c1"),
        json!({ "asset": "a2", "in": 10, "out": 40 }),
    );
}

#[test]
fn set_item_sets_audio_and_link() {
    let b = with_mask_asset();
    let (s, _) = ok(run(
        &b.state,
        json!([{ "op": "setItem", "sequence": b.seq, "item": "c2", "patch": { "audio": false, "linkedTo": "c1" } }]),
        &human(),
    ));
    assert_match(
        find(&s, &b.seq, "c2"),
        json!({ "audio": false, "linkedTo": "c1" }),
    );
    let (s, _) = ok(run(
        &s,
        json!([{ "op": "setItem", "sequence": b.seq, "item": "c2", "patch": { "linkedTo": null } }]),
        &human(),
    ));
    assert!(
        serde_json::to_value(find(&s, &b.seq, "c2").unwrap())
            .unwrap()
            .get("linkedTo")
            .is_none()
    );
}

#[test]
fn split_copies_mask_and_link() {
    let b = with_mask_asset();
    let (s, _) = ok(run(
        &b.state,
        json!([
            { "op": "setItem", "sequence": b.seq, "item": "c1", "patch": { "mask": M(), "linkedTo": "c2", "audio": false } },
            { "op": "splitItem", "sequence": b.seq, "item": "c1", "at": 10, "rightId": "r" },
        ]),
        &human(),
    ));
    assert_match(
        find(&s, &b.seq, "r"),
        json!({ "mask": M(), "linkedTo": "c2", "audio": false }),
    );
}

#[test]
fn mask_values_are_checked() {
    let b = with_mask_asset();
    for bad in [
        json!({ "asset": "m1", "invert": false, "feather": 51, "grow": 0 }),
        json!({ "asset": "m1", "invert": false, "feather": 2, "grow": -21 }),
    ] {
        let e = err(run(
            &b.state,
            json!([{ "op": "setItem", "sequence": b.seq, "item": "c1", "patch": { "mask": bad } }]),
            &human(),
        ));
        assert_eq!(e.code, "Invalid", "{}", e.message);
    }
}

#[test]
fn mask_asset_must_exist_and_be_a_mask_of_the_source() {
    let b = with_mask_asset();
    let set = |m: &str| json!([{ "op": "setItem", "sequence": b.seq, "item": "c1", "patch": { "mask": { "asset": m, "invert": false, "feather": 2, "grow": 0 } } }]);
    assert_eq!(err(run(&b.state, set("nope"), &human())).code, "NotFound");
    assert_eq!(err(run(&b.state, set("a2"), &human())).code, "Invalid");
    let (s, _) = ok(run(
        &b.state,
        json!([{ "op": "addAsset", "asset": mask_asset("m2", "a2") }]),
        &human(),
    ));
    assert_eq!(err(run(&s, set("m2"), &human())).code, "Invalid");
}

/// Final review I6: a mask a clip uses cannot be removed (resolve would fail for the whole sequence).
#[test]
fn remove_asset_used_as_a_mask_is_refused() {
    let b = with_mask_asset();
    let (s, _) = ok(run(
        &b.state,
        json!([{ "op": "setItem", "sequence": b.seq, "item": "c1", "patch": { "mask": M() } }]),
        &human(),
    ));
    let e = err(run(
        &s,
        json!([{ "op": "removeAsset", "asset": "m1" }]),
        &human(),
    ));
    assert_eq!(
        (e.code.as_str(), e.item.as_deref()),
        ("Invalid", Some("c1")),
        "{}",
        e.message
    );
}

/// Live check L3: ops sent without ids get them filled once, so every copy that replays the batch (the studio, a
/// redo) makes the same items. Given ids and malformed ops are left as they are.
#[test]
fn with_ids_fills_missing_ids_once() {
    let s = setup();
    let no_id = clip("x", 0, 0, 30);
    let mut no_id = no_id.as_object().unwrap().clone();
    no_id.remove("id");
    let ops = json!([
        { "op": "addTrack", "sequence": s.seq, "kind": "video", "name": "V2" },
        { "op": "addItem", "sequence": s.seq, "track": s.v1, "item": no_id },
        { "op": "addItem", "sequence": s.seq, "track": s.v1, "item": clip("given", 40, 0, 30) },
        { "op": "splitItem", "sequence": s.seq, "item": "given", "at": 50 },
        { "op": "addMarker", "sequence": s.seq, "marker": { "at": 3, "label": "m", "id": null } },
        { "op": "addComment", "sequence": s.seq, "comment": { "at": 3, "text": "hi" } },
        { "op": "addItem", "sequence": s.seq, "track": s.v1, "item": 5 },
    ]);
    let filled = with_ids(ops.as_array().unwrap());
    let id = |v: &Value| v.as_str().map(str::to_string).expect("an id");
    let track = id(&filled[0]["id"]);
    let item = id(&filled[1]["item"]["id"]);
    let right = id(&filled[3]["rightId"]);
    let marker = id(&filled[4]["marker"]["id"]);
    let comment = id(&filled[5]["comment"]["id"]);
    assert!(track.starts_with('t') && item.starts_with('i') && right.starts_with('i'));
    assert!(marker.starts_with('m') && comment.starts_with('c'));
    assert_eq!(filled[2]["item"]["id"], "given");
    assert_eq!(
        filled[6]["item"], 5,
        "a malformed op is left for the engine to refuse"
    );
    // Filling again changes nothing, and two copies replaying the filled batch agree.
    assert_eq!(with_ids(&filled), filled);
    let batch = Value::Array(filled[..4].to_vec());
    let (a, _) = ok(run(&s.state, batch.clone(), &human()));
    let (b, _) = ok(run(&s.state, batch, &human()));
    assert_eq!(items(&a, &s.seq, &s.v1), items(&b, &s.seq, &s.v1));
    assert!(items(&a, &s.seq, &s.v1).iter().any(|i| i.id() == item));
    assert!(items(&a, &s.seq, &s.v1).iter().any(|i| i.id() == right));
}

// --- look pins (3b) ---------------------------------------------------------------------------------------

fn pin(version: i64) -> Value {
    json!({ "version": version, "familyVersion": "1.0.0", "variants": { "unet": "fp8" } })
}

#[test]
fn set_look_pin_adds_a_pin_and_undo_removes_it_so_the_project_is_as_before() {
    let b = setup();
    let (s, fwd) = ok(run(
        &b.state,
        json!([{ "op": "setLookPin", "look": "neon", "pin": pin(2) }]),
        &human(),
    ));
    let v = serde_json::to_value(&s.project).unwrap();
    assert_eq!(v["lookPins"]["neon"], pin(2));
    assert_eq!(
        serde_json::to_value(&fwd.inverse).unwrap(),
        json!([{ "op": "removeLookPin", "look": "neon" }])
    );
    let mut back = s.clone();
    apply(&mut back, &human(), &fwd.inverse, ApplyOpts::default()).unwrap();
    assert_eq!(back.project, b.state.project);
    assert!(
        serde_json::to_value(&back.project)
            .unwrap()
            .get("lookPins")
            .is_none()
    );
}

#[test]
fn set_look_pin_over_a_pin_is_undone_to_the_old_pin_and_redo_applies_again() {
    let b = setup();
    let (s1, _) = ok(run(
        &b.state,
        json!([{ "op": "setLookPin", "look": "neon", "pin": pin(1) }]),
        &human(),
    ));
    let (s2, fwd) = ok(run(
        &s1,
        json!([{ "op": "setLookPin", "look": "neon", "pin": { "version": 3 } }]),
        &human(),
    ));
    assert_eq!(
        serde_json::to_value(&fwd.inverse).unwrap(),
        json!([{ "op": "setLookPin", "look": "neon", "pin": pin(1) }])
    );
    let mut undone = s2.clone();
    let inv = apply(&mut undone, &human(), &fwd.inverse, ApplyOpts::default()).unwrap();
    assert_eq!(undone.project, s1.project);
    let mut redone = undone.clone();
    apply(&mut redone, &human(), &inv.inverse, ApplyOpts::default()).unwrap();
    assert_eq!(redone.project, s2.project);
    assert_eq!(
        serde_json::to_value(&s2.project).unwrap()["lookPins"]["neon"],
        json!({ "version": 3 })
    );
}

#[test]
fn remove_look_pin_is_undone_by_set_look_pin_and_an_unknown_look_is_a_no_op() {
    let b = setup();
    let (s1, _) = ok(run(
        &b.state,
        json!([{ "op": "setLookPin", "look": "neon", "pin": pin(1) }]),
        &human(),
    ));
    let (s2, fwd) = ok(run(
        &s1,
        json!([{ "op": "removeLookPin", "look": "neon" }]),
        &human(),
    ));
    assert!(
        serde_json::to_value(&s2.project)
            .unwrap()
            .get("lookPins")
            .is_none()
    );
    assert_eq!(
        serde_json::to_value(&fwd.inverse).unwrap(),
        json!([{ "op": "setLookPin", "look": "neon", "pin": pin(1) }])
    );
    let mut back = s2.clone();
    apply(&mut back, &human(), &fwd.inverse, ApplyOpts::default()).unwrap();
    assert_eq!(back.project, s1.project);
    // Unknown look: nothing changes, nothing to undo.
    let (s3, r) = ok(run(
        &b.state,
        json!([{ "op": "removeLookPin", "look": "nope" }]),
        &human(),
    ));
    assert_eq!(s3.project, b.state.project);
    assert!(r.inverse.is_empty());
}

#[test]
fn look_pin_ops_are_validated_and_roll_back_with_their_batch() {
    let b = setup();
    for bad in [
        json!({ "op": "setLookPin", "look": "", "pin": pin(1) }),
        json!({ "op": "setLookPin", "look": "neon" }),
        json!({ "op": "setLookPin", "look": "neon", "pin": { "version": 0 } }),
        json!({ "op": "setLookPin", "look": "neon", "pin": { "version": 1.5 } }),
        json!({ "op": "setLookPin", "look": "neon", "pin": { "version": 1, "variants": { "a": 3 } } }),
        json!({ "op": "removeLookPin" }),
    ] {
        assert_eq!(err(run(&b.state, json!([bad]), &human())).code, "Invalid");
    }
    // A failing op later in the batch undoes the pin.
    let mut s = b.state.clone();
    let r = apply_json(
        &mut s,
        &human(),
        json!([
            { "op": "setLookPin", "look": "neon", "pin": pin(1) },
            { "op": "removeAsset", "asset": "missing" },
        ])
        .as_array()
        .unwrap(),
        ApplyOpts::default(),
    );
    assert!(r.is_err());
    assert_eq!(s.project, b.state.project);
}

#[test]
fn look_pin_ops_round_trip_through_the_typed_op() {
    let ops = json!([
        { "op": "setLookPin", "look": "neon", "pin": pin(2) },
        { "op": "removeLookPin", "look": "neon" },
    ]);
    let typed: Vec<ovs_project::Op> = serde_json::from_value(ops.clone()).unwrap();
    assert_eq!(serde_json::to_value(&typed).unwrap(), ops);
}

#[test]
fn a_failed_batch_that_replaced_a_pin_leaves_the_pins_serialised_as_before() {
    let b = setup();
    let (s, _) = ok(run(
        &b.state,
        json!([
            { "op": "setLookPin", "look": "a", "pin": pin(1) },
            { "op": "setLookPin", "look": "b", "pin": pin(1) },
            { "op": "setLookPin", "look": "c", "pin": pin(1) },
        ]),
        &human(),
    ));
    let before = serde_json::to_string(&s.project).unwrap();
    for first in ["a", "b"] {
        let mut t = s.clone();
        let r = apply_json(
            &mut t,
            &human(),
            json!([
                { "op": "setLookPin", "look": first, "pin": pin(9) },
                { "op": "removeLookPin", "look": "c" },
                { "op": "removeAsset", "asset": "missing" },
            ])
            .as_array()
            .unwrap(),
            ApplyOpts::default(),
        );
        assert!(r.is_err());
        assert_eq!(serde_json::to_string(&t.project).unwrap(), before);
    }
}

// --- technique pins (3c) ----------------------------------------------------------------------------------

fn tpin(version: i64) -> Value {
    json!({ "version": version, "models": { "flux": { "familyVersion": "1.0.0", "variants": { "unet": "fp8" } }, "depth": {} } })
}

#[test]
fn set_technique_pin_adds_a_pin_and_undo_removes_it_so_the_project_is_as_before() {
    let b = setup();
    let (s, fwd) = ok(run(
        &b.state,
        json!([{ "op": "setTechniquePin", "technique": "relight", "pin": tpin(2) }]),
        &human(),
    ));
    let v = serde_json::to_value(&s.project).unwrap();
    assert_eq!(v["techniquePins"]["relight"], tpin(2));
    assert_eq!(
        serde_json::to_value(&fwd.inverse).unwrap(),
        json!([{ "op": "removeTechniquePin", "technique": "relight" }])
    );
    let mut back = s.clone();
    apply(&mut back, &human(), &fwd.inverse, ApplyOpts::default()).unwrap();
    assert_eq!(back.project, b.state.project);
    assert!(
        serde_json::to_value(&back.project)
            .unwrap()
            .get("techniquePins")
            .is_none()
    );
}

#[test]
fn set_technique_pin_over_a_pin_is_undone_to_the_old_pin_and_redo_applies_again() {
    let b = setup();
    let (s1, _) = ok(run(
        &b.state,
        json!([{ "op": "setTechniquePin", "technique": "relight", "pin": tpin(1) }]),
        &human(),
    ));
    let (s2, fwd) = ok(run(
        &s1,
        json!([{ "op": "setTechniquePin", "technique": "relight", "pin": { "version": 3, "models": {} } }]),
        &human(),
    ));
    assert_eq!(
        serde_json::to_value(&fwd.inverse).unwrap(),
        json!([{ "op": "setTechniquePin", "technique": "relight", "pin": tpin(1) }])
    );
    let mut undone = s2.clone();
    let inv = apply(&mut undone, &human(), &fwd.inverse, ApplyOpts::default()).unwrap();
    assert_eq!(undone.project, s1.project);
    let mut redone = undone.clone();
    apply(&mut redone, &human(), &inv.inverse, ApplyOpts::default()).unwrap();
    assert_eq!(redone.project, s2.project);
    assert_eq!(
        serde_json::to_value(&s2.project).unwrap()["techniquePins"]["relight"],
        json!({ "version": 3, "models": {} })
    );
}

#[test]
fn remove_technique_pin_is_undone_by_set_technique_pin_and_an_unknown_technique_is_a_no_op() {
    let b = setup();
    let (s1, _) = ok(run(
        &b.state,
        json!([{ "op": "setTechniquePin", "technique": "relight", "pin": tpin(1) }]),
        &human(),
    ));
    let (s2, fwd) = ok(run(
        &s1,
        json!([{ "op": "removeTechniquePin", "technique": "relight" }]),
        &human(),
    ));
    assert!(
        serde_json::to_value(&s2.project)
            .unwrap()
            .get("techniquePins")
            .is_none()
    );
    assert_eq!(
        serde_json::to_value(&fwd.inverse).unwrap(),
        json!([{ "op": "setTechniquePin", "technique": "relight", "pin": tpin(1) }])
    );
    let mut back = s2.clone();
    apply(&mut back, &human(), &fwd.inverse, ApplyOpts::default()).unwrap();
    assert_eq!(back.project, s1.project);
    let (s3, r) = ok(run(
        &b.state,
        json!([{ "op": "removeTechniquePin", "technique": "nope" }]),
        &human(),
    ));
    assert_eq!(s3.project, b.state.project);
    assert!(r.inverse.is_empty());
}

#[test]
fn technique_pin_ops_are_validated_and_roll_back_with_their_batch() {
    let b = setup();
    for bad in [
        json!({ "op": "setTechniquePin", "technique": "", "pin": tpin(1) }),
        json!({ "op": "setTechniquePin", "technique": "relight" }),
        json!({ "op": "setTechniquePin", "technique": "relight", "pin": { "version": 0, "models": {} } }),
        json!({ "op": "setTechniquePin", "technique": "relight", "pin": { "version": 1.5, "models": {} } }),
        json!({ "op": "setTechniquePin", "technique": "relight", "pin": { "version": 1 } }),
        json!({ "op": "setTechniquePin", "technique": "relight", "pin": { "version": 1, "models": { "m": { "variants": { "a": 3 } } } } }),
        json!({ "op": "removeTechniquePin" }),
    ] {
        assert_eq!(err(run(&b.state, json!([bad]), &human())).code, "Invalid");
    }
    let mut s = b.state.clone();
    let r = apply_json(
        &mut s,
        &human(),
        json!([
            { "op": "setTechniquePin", "technique": "relight", "pin": tpin(1) },
            { "op": "removeAsset", "asset": "missing" },
        ])
        .as_array()
        .unwrap(),
        ApplyOpts::default(),
    );
    assert!(r.is_err());
    assert_eq!(s.project, b.state.project);
}

#[test]
fn technique_pin_ops_round_trip_through_the_typed_op() {
    let ops = json!([
        { "op": "setTechniquePin", "technique": "relight", "pin": tpin(2) },
        { "op": "removeTechniquePin", "technique": "relight" },
    ]);
    let typed: Vec<ovs_project::Op> = serde_json::from_value(ops.clone()).unwrap();
    assert_eq!(serde_json::to_value(&typed).unwrap(), ops);
}

#[test]
fn a_failed_batch_that_replaced_a_technique_pin_leaves_the_pins_serialised_as_before() {
    let b = setup();
    let (s, _) = ok(run(
        &b.state,
        json!([
            { "op": "setTechniquePin", "technique": "a", "pin": tpin(1) },
            { "op": "setTechniquePin", "technique": "b", "pin": tpin(1) },
            { "op": "setTechniquePin", "technique": "c", "pin": tpin(1) },
        ]),
        &human(),
    ));
    let before = serde_json::to_string(&s.project).unwrap();
    for first in ["a", "b"] {
        let mut t = s.clone();
        let r = apply_json(
            &mut t,
            &human(),
            json!([
                { "op": "setTechniquePin", "technique": first, "pin": tpin(9) },
                { "op": "removeTechniquePin", "technique": "c" },
                { "op": "removeAsset", "asset": "missing" },
            ])
            .as_array()
            .unwrap(),
            ApplyOpts::default(),
        );
        assert!(r.is_err());
        assert_eq!(serde_json::to_string(&t.project).unwrap(), before);
    }
}

// --- clip speed (stage 2) ------------------------------------------------------------------------------
// The behaviour is pinned by conformance/ops/speed.json; these cover what the corpus cannot: the Rust-only API
// (`room_after`, the typed patch) and outside input that must be refused, never panic.

#[test]
fn room_after_is_the_frames_to_the_next_item_on_the_track() {
    let s = with_two_clips();
    let seq = &s.state.sequences[&s.seq];
    assert_eq!(ovs_project::room_after(seq, "c1"), Some(30));
    assert_eq!(ovs_project::room_after(seq, "c2"), None);
    assert_eq!(ovs_project::room_after(seq, "nope"), None);
}

#[test]
fn a_typed_speed_patch_sets_and_removes_the_speed_fields() {
    use ovs_project::{ItemPatch, Keyed, Op};
    let s = with_two_clips();
    let (state, _) = ok(run(
        &s.state,
        json!([{ "op": "moveItem", "sequence": s.seq, "item": "c2", "start": 100 }]),
        &human(),
    ));
    let set = |patch: ItemPatch| Op::SetItem {
        sequence: s.seq.clone(),
        item: "c1".into(),
        patch: Box::new(patch),
        expect: None,
    };
    let mut slow = state.clone();
    let patch = ItemPatch {
        speed: Some(Some(Keyed::Num(0.5))),
        speed_from: Some(Some(0)),
        duration: Some(Some(60)),
        ..Default::default()
    };
    apply(&mut slow, &human(), &[set(patch)], ApplyOpts::default()).expect("speed set");
    assert_match(
        find(&slow, &s.seq, "c1"),
        json!({ "speed": 0.5, "speedFrom": 0, "duration": 60, "in": 0, "out": 30 }),
    );
    let mut back = slow.clone();
    let off = ItemPatch {
        speed: Some(None),
        ..Default::default()
    };
    apply(&mut back, &human(), &[set(off)], ApplyOpts::default()).expect("speed removed");
    let c1 = serde_json::to_value(find(&back, &s.seq, "c1").unwrap()).unwrap();
    for k in ["speed", "speedFrom", "speedCut", "duration"] {
        assert!(c1.get(k).is_none(), "{k} left on {c1}");
    }
}

#[test]
fn speed_fields_out_of_range_are_refused_without_panicking() {
    let s = setup();
    let base = |extra: Value| {
        let mut c = clip("c1", 0, 0, 30);
        c.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        c
    };
    let cases = [
        json!({ "speed": 16, "speedFrom": 0, "duration": i64::MAX }),
        json!({ "speed": -16, "speedFrom": i64::MAX, "duration": 10 }),
        json!({ "speed": 0.5, "speedFrom": 0, "speedCut": i64::MAX, "duration": 10 }),
        json!({ "speed": -0.5, "speedFrom": 10, "speedCut": i64::MIN, "duration": i64::MAX }),
        json!({ "speed": { "keys": [{ "f": 0, "v": 2 }, { "f": i64::MAX, "v": 4 }] }, "speedFrom": 0, "duration": 10 }),
    ];
    for extra in cases {
        let add = json!([{ "op": "addItem", "sequence": s.seq, "track": s.v1, "item": base(extra.clone()) }]);
        assert_eq!(
            err(run(&s.state, add, &human())).code,
            "Invalid",
            "addItem {extra}"
        );
    }
    let with_c1 = ok(run(
        &s.state,
        json!([{ "op": "addItem", "sequence": s.seq, "track": s.v1, "item": clip("c1", 0, 0, 30) }]),
        &human(),
    ))
    .0;
    for patch in [
        json!({ "speed": 16, "speedFrom": 0, "duration": i64::MAX }),
        json!({ "speed": 2, "speedFrom": i64::MAX, "duration": 5 }),
    ] {
        let set = json!([{ "op": "setItem", "sequence": s.seq, "item": "c1", "patch": patch }]);
        assert_eq!(
            err(run(&with_c1, set, &human())).code,
            "Invalid",
            "setItem {patch}"
        );
    }
}
