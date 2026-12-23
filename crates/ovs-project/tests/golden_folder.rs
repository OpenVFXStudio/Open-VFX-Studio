//! Review Focus 1: a project folder made by the TypeScript core (scripts/make-golden-project.ts, committed under
//! tests/fixtures/ts-made-project) opens in Rust, its history lists, its old agent run undoes cleanly, and the
//! result saves into `<workspace>/target/golden-out/` and re-opens. packages/project/test/rust-written.test.ts
//! then opens that folder with the TS store (the other direction).
use crate::common;

use std::fs;
use std::path::{Path, PathBuf};

use common::diff;
use ovs_project::{
    Actor, ActorKind, ApplyOpts, CommentStatus, HistoryRecord, Item, OtioOptions, Store,
    UndoTarget, to_otio,
};
use serde_json::{Value, json};

const MAIN: &str = "q0nsq3i5d";

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ts-made-project")
}

fn golden_out() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/golden-out")
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            fs::copy(e.path(), dest).unwrap();
        }
    }
}

fn item<'a>(st: &'a ovs_project::State, seq: &str, id: &str) -> Option<&'a Item> {
    st.sequences[seq]
        .tracks
        .iter()
        .flat_map(|t| &t.items)
        .find(|i| i.id() == id)
}

fn clip_out_volume(st: &ovs_project::State, id: &str) -> (i64, i64, f64) {
    match item(st, MAIN, id) {
        Some(Item::Clip(c)) => (c.start, c.out, c.volume_db.value()),
        other => panic!("{id}: {other:?}"),
    }
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}

#[test]
fn ts_made_project_opens_undoes_its_agent_run_saves_and_reopens() {
    let out = golden_out();
    let _ = fs::remove_dir_all(&out);
    copy_dir(&fixture(), &out);
    let store = Store::new(&out);

    // --- open the TS-made folder ---
    let loaded = store.load().unwrap();
    let mut state = loaded.state;
    let mut history = loaded.history;
    assert_eq!(state.project.name, "Golden 골든 프로젝트");
    assert_eq!(state.project.main_sequence, MAIN);
    assert_eq!(
        state.sequences.keys().collect::<Vec<_>>(),
        vec![MAIN, "q-inner", "q-mix"]
    );
    let main = &state.sequences[MAIN];
    assert_eq!(
        main.tracks[0].items.len(),
        4999,
        "5,000 clips minus the one the agent deleted"
    );
    assert_eq!(state.project.assets["a1"].missing, None);
    assert_eq!(state.project.assets["a2"].missing, Some(true));
    for c in &main.comments {
        let shot = c.screenshot.as_deref().expect("screenshot");
        let png = fs::read(out.join(shot)).unwrap();
        assert_eq!(&png[1..4], b"PNG", "{shot}");
    }
    assert_eq!(main.comments[0].status, CommentStatus::Resolved);

    // --- list history ---
    let summaries = history.summaries();
    let listed: Vec<(&str, bool)> = summaries
        .iter()
        .map(|e| (e.description.as_str(), e.undone))
        .collect();
    assert_eq!(
        listed,
        vec![
            ("Comment: tighten this", false),
            ("Send to agent", false),
            ("delete c0003", false),
            ("extend c0002", false),
            ("quieter c0004, chapter, caption", false),
            ("resolve m1", false),
            ("quieter c4000", false),
            ("move c4999", true), // from the `undone` marker line
            ("Undo: move c4999", false),
            ("Comment: music too loud", false),
        ]
    );
    let run = history.runs()[0].clone();
    assert_eq!(run.description, "tighten the intro");
    assert!(run.ended_at.is_some());
    assert_eq!(history.runs().len(), 1);

    // --- undo the (old) agent run ---
    let human = Actor {
        kind: ActorKind::Human,
        name: "josh".into(),
    };
    let target = UndoTarget::run(&run.id);
    let o = history
        .undo(&mut state, &target, false, &human, ApplyOpts::default())
        .unwrap();
    assert!(o.conflicts.is_empty(), "{:?}", o.conflicts);
    assert_eq!(
        o.undone, 6,
        "c0003, c0002, c0004, cap1, the chapter marker, comment m1's status"
    );
    let r = o.result.expect("applied");
    assert_eq!(r.dirty_sequences, vec![MAIN.to_string()]);
    assert_eq!(clip_out_volume(&state, "c0003"), (30, 10, 0.0));
    assert_eq!(clip_out_volume(&state, "c0002"), (20, 10, 0.0));
    assert_eq!(clip_out_volume(&state, "c0004"), (40, 10, 0.0));
    assert_eq!(
        clip_out_volume(&state, "c4000"),
        (40000, 10, -3.0),
        "later human edit kept"
    );
    assert!(item(&state, MAIN, "cap1").is_none());
    let main = &state.sequences[MAIN];
    assert_eq!(main.tracks[0].items.len(), 5000);
    assert!(main.markers.iter().all(|m| m.id != "mk1"));
    assert_eq!(main.comments[0].status, CommentStatus::Sent);
    assert_eq!(main.comments[0].resolution, None);
    assert_eq!(main.comments.len(), 2);

    // --- save: only the touched sequence is rewritten; history is appended ---
    let jsonl = out.join("history").join("history.jsonl");
    let jsonl_before = fs::read(&jsonl).unwrap();
    store.save(&state, &r.dirty_sequences).unwrap();
    let drained = history.drain();
    assert_eq!(
        drained
            .iter()
            .map(|r| match r {
                HistoryRecord::Entry { .. } => "entry",
                HistoryRecord::Run { .. } => "run",
                HistoryRecord::Undone { .. } => "undone",
            })
            .collect::<Vec<_>>(),
        vec!["entry", "undone"]
    );
    store.append_history(&drained).unwrap();
    let jsonl_after = fs::read(&jsonl).unwrap();
    assert!(jsonl_after.starts_with(&jsonl_before), "append-only");
    for f in ["sequences/q-mix.json", "sequences/q-inner.json"] {
        assert_eq!(
            fs::read(out.join(f)).unwrap(),
            fs::read(fixture().join(f)).unwrap(),
            "{f} untouched"
        );
    }
    let pj = read_json(&out.join("project.json"));
    assert_eq!(
        diff(&pj, &read_json(&fixture().join("project.json")), "project"),
        None
    );

    // --- re-open in Rust ---
    let again = store.load().unwrap();
    assert_eq!(again.state, state);
    assert_eq!(again.history.to_json(), history.to_json());
    let last = again.history.summaries().last().unwrap().clone();
    assert_eq!(last.description, "Undo: tighten the intro");
    assert_eq!(last.undo_of, Some(target.clone()));
    assert!(
        again
            .history
            .entries()
            .iter()
            .filter(|e| e.run_id.as_deref() == Some(run.id.as_str()))
            .all(|e| e.undone)
    );
    // nothing left to undo for the run; the undo itself can be undone (redo) without conflicts
    let v = ovs_project::current_versions(&again.state);
    let plan = again
        .history
        .undo_plan(&target, |id| v.get(id).copied(), Some(&again.state))
        .unwrap();
    assert!(plan.ops.is_empty() && plan.conflicts.is_empty());
    let redo = again
        .history
        .undo_plan(
            &UndoTarget::entry(&last.id),
            |id| v.get(id).copied(),
            Some(&again.state),
        )
        .unwrap();
    assert!(redo.conflicts.is_empty() && !redo.ops.is_empty());

    // the committed fixture was not touched
    assert_eq!(
        fs::read(fixture().join("history/history.jsonl")).unwrap(),
        jsonl_before
    );
}

#[test]
fn ts_made_project_otio_matches_the_ts_export() {
    // A copy: whoever loads a project holds its lock file.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/golden-otio");
    let _ = fs::remove_dir_all(&dir);
    copy_dir(&fixture(), &dir);
    let loaded = Store::new(dir).load().unwrap();
    let opts = OtioOptions {
        scene_files: [("s1".to_string(), "C:/renders/내 렌더/title.mov".to_string())]
            .into_iter()
            .collect(),
        project_dir: Some("C:\\proj dir\\".into()),
    };
    let got = to_otio(&loaded.state, "q-mix", &opts).unwrap();
    let want = read_json(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/ts-made-project.expected/otio-q-mix.json"),
    );
    assert_eq!(diff(&got, &want, "otio"), None);
    assert_eq!(got["name"], json!("Golden 골든 프로젝트 - Mix 믹스"));
}
