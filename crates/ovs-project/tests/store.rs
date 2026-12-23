//! Port of packages/project/test/store.test.ts (11 cases) plus the partial-line fixes (load and failed append).
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::sleep;
use std::time::Duration;

use ovs_project::{
    Actor, ActorKind, ApplyOpts, CreateProjectOpts, History, HistoryRecord, NewEntry, State, Store,
    StoreError, Touched, UndoTarget, apply_json,
};
use serde_json::{Value, json};

/// A temp root holding `테스트 폴더 (1)`; removed on drop.
struct Tmp {
    root: PathBuf,
    dir: PathBuf,
}
impl Tmp {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "ovs-store-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let dir = root.join("테스트 폴더 (1)");
        Tmp { root, dir }
    }
    fn store(&self) -> Store {
        Store::new(&self.dir)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn actor() -> Actor {
    Actor {
        kind: ActorKind::Human,
        name: "josh".into(),
    }
}

fn asset(id: &str, p: &str) -> Value {
    json!({ "id": id, "path": p, "kind": "video", "durationFrames": 90, "srcFps": 30, "width": 1280, "height": 720,
            "hasAudio": true, "vfr": false, "proxy": null, "meta": {} })
}

fn entry(description: &str, run_id: Option<&str>, touched: Value) -> NewEntry {
    NewEntry {
        actor: actor(),
        run_id: run_id.map(str::to_string),
        description: description.into(),
        ops: vec![],
        inverse: vec![],
        touched: serde_json::from_value::<Touched>(touched).unwrap(),
        undo_of: None,
    }
}

fn ls(p: &Path) -> Vec<String> {
    fs::read_dir(p)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

fn history_file(dir: &Path) -> PathBuf {
    dir.join("history").join("history.jsonl")
}

fn ts(lines: &str) -> Vec<String> {
    lines
        .trim()
        .split('\n')
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["t"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

fn with_extra(st: &State) -> State {
    let mut extra = st.sequences[&st.project.main_sequence].clone();
    extra.id = "q_extra".into();
    let mut s = st.clone();
    s.project.sequence_ids.push("q_extra".into());
    s.sequences.insert("q_extra".into(), extra);
    s
}

#[test]
fn creates_the_folder_layout() {
    let t = Tmp::new();
    t.store()
        .init("Demo", CreateProjectOpts::default())
        .unwrap();
    let names = ls(&t.dir);
    for n in [
        "project.json",
        "sequences",
        "assets",
        "scenes",
        "history",
        "cache",
    ] {
        assert!(names.contains(&n.to_string()), "{n} in {names:?}");
    }
}

#[test]
fn round_trips_init_load_op_save_dirty_load() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let loaded = store.load().unwrap();
    assert_eq!(loaded.state.project.name, "Demo");
    assert_eq!(loaded.state.sequences.len(), 1);
    let seq_id = loaded.state.project.main_sequence.clone();
    let track = loaded.state.sequences[&seq_id].tracks[0].id.clone();
    let mut state = loaded.state;
    let r = apply_json(
        &mut state,
        &actor(),
        &[
            json!({ "op": "addAsset", "asset": asset("a1", "assets/a1.mp4") }),
            json!({ "op": "addItem", "sequence": seq_id, "track": track, "item": { "type": "clip", "asset": "a1", "start": 0, "in": 0, "out": 30, "volumeDb": 0, "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 } } }),
        ],
        ApplyOpts::default(),
    )
    .unwrap();
    store.save(&state, &r.dirty_sequences).unwrap();
    let again = store.load().unwrap();
    let mut want = state.project.clone();
    want.assets.get_mut("a1").unwrap().missing = Some(true);
    assert_eq!(again.state.project, want);
    assert_eq!(again.state.sequences[&seq_id], state.sequences[&seq_id]);
}

/// As packages/project/test/store.test.ts: schema 2 is written only while a stage 1 field is used.
#[test]
fn writes_schema_2_only_while_a_stage_1_field_is_used() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let file = t.dir.join("project.json");
    let made = fs::read(&file).unwrap();
    let mut st = store.load().unwrap().state;
    let seq_id = st.project.main_sequence.clone();
    store.save(&st, std::slice::from_ref(&seq_id)).unwrap();
    assert_eq!(
        fs::read(&file).unwrap(),
        made,
        "a project without stage 1 is byte-identical"
    );
    let clip: ovs_project::Item =
        ovs_project::parse_json(json!({"type": "clip", "id": "c1", "start": 0,
        "version": 1, "asset": "a1", "in": 0, "out": 30, "volumeDb": 0,
        "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1, "flipX": true}}))
        .unwrap();
    st.sequences.get_mut(&seq_id).unwrap().tracks[0]
        .items
        .push(clip);
    store.save(&st, std::slice::from_ref(&seq_id)).unwrap();
    let written: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(written["schema"], json!(2));
    assert_eq!(store.load().unwrap().state.project.schema, 2);
    // The field taken away again: back to 1, as made.
    st.sequences.get_mut(&seq_id).unwrap().tracks[0]
        .items
        .clear();
    st.project.schema = 2;
    store.save(&st, std::slice::from_ref(&seq_id)).unwrap();
    assert_eq!(fs::read(&file).unwrap(), made);
    // A folder in the media library is of the pro editor: 3.
    st.project.bins = vec![ovs_project::Bin {
        id: "x".into(),
        name: "X".into(),
        assets: vec![],
    }];
    store.save(&st, &[]).unwrap();
    let written: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(written["schema"], json!(3));
    // So is an export loudness of the project's own.
    st.project.bins.clear();
    for (lufs, as_mixed) in [(-23.0, None), (-14.0, Some(true))] {
        st.project.settings.loudness_lufs = lufs;
        st.project.settings.as_mixed = as_mixed;
        store.save(&st, &[]).unwrap();
        let written: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(written["schema"], json!(3));
    }
}

/// A later OVS writes a higher number, and fields this one cannot even read: it is named as newer, not as broken.
#[test]
fn a_project_of_a_newer_ovs_is_named_as_such_and_left_alone() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let file = t.dir.join("project.json");
    let mut p: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    p["schema"] = json!(4);
    p["fps"] = json!({ "of": "tomorrow" });
    let newer = p.to_string();
    fs::write(&file, &newer).unwrap();
    let e = store.open().unwrap_err();
    assert!(
        matches!(&e, StoreError::Newer { path, schema: 4 } if path == &file),
        "{e}"
    );
    assert!(e.to_string().contains("newer Open VFX Studio"), "{e}");
    assert_eq!(fs::read_to_string(&file).unwrap(), newer);
}

#[test]
fn saves_only_dirty_sequence_files() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let st = store.load().unwrap().state;
    let seq_id = st.project.main_sequence.clone();
    let mut other = st.sequences[&seq_id].clone();
    other.id = "q_other".into();
    other.name = "Other".into();
    let mut s = st.clone();
    s.project.sequence_ids.push("q_other".into());
    s.sequences.insert("q_other".into(), other);
    store.save(&s, &[seq_id.clone(), "q_other".into()]).unwrap();
    let mt = |id: &str| {
        fs::metadata(t.dir.join("sequences").join(format!("{id}.json")))
            .unwrap()
            .modified()
            .unwrap()
    };
    let before = mt("q_other");
    sleep(Duration::from_millis(30));
    s.sequences.get_mut(&seq_id).unwrap().name = "Renamed".into();
    store.save(&s, std::slice::from_ref(&seq_id)).unwrap();
    assert_eq!(mt("q_other"), before);
    assert_eq!(
        store.load().unwrap().state.sequences[&seq_id].name,
        "Renamed"
    );
}

#[test]
fn deletes_the_file_of_a_dirty_sequence_that_no_longer_exists() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let st = store.load().unwrap().state;
    store.save(&with_extra(&st), &["q_extra".into()]).unwrap();
    assert!(ls(&t.dir.join("sequences")).contains(&"q_extra.json".to_string()));
    store.save(&st, &["q_extra".into()]).unwrap();
    assert!(!ls(&t.dir.join("sequences")).contains(&"q_extra.json".to_string()));
}

#[test]
fn removing_a_sequence_a_crash_before_project_json_is_renamed_is_ended_by_the_next_opening() {
    let t = Tmp::new();
    let mut store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let st = store.load().unwrap().state;
    store.save(&with_extra(&st), &["q_extra".into()]).unwrap();
    store.hooks.before_rename = Some(Box::new(|target: &Path| {
        if target.ends_with("project.json") {
            Err(io::Error::other("crash"))
        } else {
            Ok(())
        }
    }));
    let err = store.save(&st, &["q_extra".into()]).unwrap_err();
    assert!(err.to_string().contains("crash"), "{err}");
    store.hooks.before_rename = None;
    let again = store.load().unwrap().state;
    assert!(!again.project.sequence_ids.contains(&"q_extra".to_string()));
    assert!(!again.sequences.contains_key("q_extra"));
    assert!(!ls(&t.dir.join("sequences")).contains(&"q_extra.json".to_string()));
    // what it wrote beside has its name now
    assert!(ls(&t.dir).iter().all(|n| !n.ends_with(".tmp")));
}

#[test]
fn keeps_the_old_project_json_readable_when_a_save_crashes_before_rename() {
    let t = Tmp::new();
    let mut store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let mut st = store.load().unwrap().state;
    store.hooks.before_rename = Some(Box::new(|_| Err(io::Error::other("crash"))));
    st.project.name = "New".into();
    let err = store.save(&st, &[]).unwrap_err();
    assert!(err.to_string().contains("crash"), "{err}");
    store.hooks.before_rename = None;
    assert_eq!(store.load().unwrap().state.project.name, "Demo");
}

#[test]
fn marks_assets_whose_file_is_gone_as_missing() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    fs::write(t.dir.join("assets").join("here.mp4"), "x").unwrap();
    let mut st = store.load().unwrap().state;
    apply_json(
        &mut st,
        &actor(),
        &[
            json!({ "op": "addAsset", "asset": asset("a1", "assets/here.mp4") }),
            json!({ "op": "addAsset", "asset": asset("a2", "assets/gone.mp4") }),
        ],
        ApplyOpts::default(),
    )
    .unwrap();
    store.save(&st, &[]).unwrap();
    // `missing` is never persisted
    let pj = fs::read_to_string(t.dir.join("project.json")).unwrap();
    assert!(!pj.contains("missing"));
    let again = store.load().unwrap().state;
    assert!(!again.project.assets["a1"].missing.unwrap_or(false));
    assert_eq!(again.project.assets["a2"].missing, Some(true));
}

#[test]
fn saves_and_loads_history() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let mut h = History::default();
    let run = h.begin_run(&actor(), "test");
    h.end_run(&run.id).unwrap();
    store.save_history(&h).unwrap();
    let again = store.load().unwrap();
    assert_eq!(again.history.runs(), h.runs());
    let text = fs::read_to_string(history_file(&t.dir)).unwrap();
    assert_eq!(ts(&text), vec!["run"]);
}

#[test]
fn i6_appends_history_changes_without_rewriting_earlier_lines_reloads_them() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let file = history_file(&t.dir);
    let mut h = History::default();
    let run = h.begin_run(&actor(), "one");
    h.record(entry("a", Some(&run.id), json!({ "x": 1 })))
        .unwrap();
    store.append_history(&h.drain()).unwrap();
    let first = fs::read_to_string(&file).unwrap();
    let e2 = h.record(entry("b", None, json!({}))).unwrap();
    h.end_run(&run.id).unwrap();
    h.mark_undone(&UndoTarget::entry(e2.id)).unwrap();
    store.append_history(&h.drain()).unwrap();
    let second = fs::read_to_string(&file).unwrap();
    assert!(second.starts_with(&first));
    assert_eq!(ts(&second[first.len()..]), vec!["entry", "run", "undone"]);
    let again = store.load().unwrap().history;
    assert_eq!(again.to_json(), h.to_json());
    assert!(again.runs()[0].ended_at.is_some());
}

#[test]
fn i6_drops_a_torn_last_line_crash_mid_append_and_repairs_the_file() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let mut h = History::default();
    h.record(entry("kept", None, json!({}))).unwrap();
    store.append_history(&h.drain()).unwrap();
    let file = history_file(&t.dir);
    let good = fs::read_to_string(&file).unwrap();
    fs::write(
        &file,
        format!("{good}{{\"t\":\"entry\",\"entry\":{{\"id\":\"h"),
    )
    .unwrap();
    let again = store.load().unwrap().history;
    let d: Vec<String> = again
        .summaries()
        .into_iter()
        .map(|e| e.description)
        .collect();
    assert_eq!(d, vec!["kept"]);
    let repaired = fs::read_to_string(&file).unwrap();
    assert!(repaired.ends_with('\n'));
    // Rust: the torn line is truncated away, earlier lines are kept byte for byte.
    assert_eq!(repaired, good);
}

#[test]
fn i6_migrates_a_legacy_history_json_to_history_jsonl() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let mut h = History::default();
    h.begin_run(&actor(), "old");
    h.record(entry("legacy", None, json!({}))).unwrap();
    fs::write(
        t.dir.join("history").join("history.json"),
        serde_json::to_string(&h.to_json()).unwrap(),
    )
    .unwrap();
    let again = store.load().unwrap().history;
    assert_eq!(again.to_json(), h.to_json());
    let names = ls(&t.dir.join("history"));
    assert!(names.contains(&"history.jsonl".to_string()));
    assert!(!names.contains(&"history.json".to_string()));
    assert_eq!(store.load().unwrap().history.to_json(), h.to_json());
}

// --- Rust-only: the parked "partial appendFile" fix -------------------------------------------------------------

#[test]
fn a_torn_last_line_with_a_multibyte_character_cut_in_half_is_truncated() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let mut h = History::default();
    h.record(entry("첫 번째", None, json!({}))).unwrap();
    h.record(entry("두 번째", None, json!({}))).unwrap();
    store.append_history(&h.drain()).unwrap();
    let file = history_file(&t.dir);
    let full = fs::read(&file).unwrap();
    // cut the last line inside a 3-byte Hangul character
    let second_start = full[..full.len() - 1]
        .iter()
        .rposition(|&b| b == b'\n')
        .unwrap()
        + 1;
    let hangul = full[second_start..]
        .iter()
        .position(|&b| b >= 0x80)
        .unwrap();
    fs::write(&file, &full[..second_start + hangul + 1]).unwrap();
    let again = store.load().unwrap().history;
    assert_eq!(again.entries().len(), 1);
    assert_eq!(again.entries()[0].description, "첫 번째");
    assert_eq!(fs::read(&file).unwrap(), full[..second_start].to_vec());
    // the next append continues a valid file
    let mut h2 = again;
    h2.record(entry("세 번째", None, json!({}))).unwrap();
    store.append_history(&h2.drain()).unwrap();
    assert_eq!(store.load().unwrap().history.entries().len(), 2);
}

#[test]
fn a_complete_last_line_without_its_newline_is_kept_and_terminated() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let mut h = History::default();
    h.record(entry("one", None, json!({}))).unwrap();
    store.append_history(&h.drain()).unwrap();
    let file = history_file(&t.dir);
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, text.trim_end()).unwrap();
    assert_eq!(store.load().unwrap().history.entries().len(), 1);
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
}

#[test]
fn a_corrupt_line_before_the_last_one_is_an_error_not_silently_dropped() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let mut h = History::default();
    h.record(entry("one", None, json!({}))).unwrap();
    store.append_history(&h.drain()).unwrap();
    let file = history_file(&t.dir);
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, format!("{{broken\n{text}")).unwrap();
    let err = store.load().unwrap_err();
    assert!(err.to_string().contains("line 1 is corrupt"), "{err}");
}

#[test]
fn a_failed_append_is_cut_back_so_the_retry_leaves_a_valid_log() {
    let t = Tmp::new();
    let mut store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let file = history_file(&t.dir);
    let mut h = History::default();
    h.record(entry("kept", None, json!({}))).unwrap();
    store.append_history(&h.drain()).unwrap();
    let before = fs::read(&file).unwrap();

    let run = h.begin_run(&actor(), "agent work");
    h.record(entry(
        "lost then retried",
        Some(&run.id),
        json!({ "c1": 2 }),
    ))
    .unwrap();
    let pending: Vec<HistoryRecord> = h.drain();
    store.hooks.fail_append_after = Some(25); // a partial line, mid-JSON
    assert!(store.append_history(&pending).is_err());
    assert_eq!(
        fs::read(&file).unwrap(),
        before,
        "partial write truncated back"
    );

    // the core keeps the lines pending and retries them on the next save
    store.hooks.fail_append_after = None;
    store.append_history(&pending).unwrap();
    let again = store.load().unwrap().history;
    assert_eq!(again.to_json(), h.to_json());
    assert_eq!(
        fs::read_to_string(&file).unwrap().lines().count(),
        3,
        "no duplicated or torn lines"
    );
}

#[test]
fn a_complete_last_line_with_an_unknown_actor_kind_is_an_error_and_never_truncated() {
    let t = Tmp::new();
    let store = t.store();
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let mut h = History::default();
    h.record(entry("one", None, json!({}))).unwrap();
    store.append_history(&h.drain()).unwrap();
    let file = history_file(&t.dir);
    let text = fs::read_to_string(&file).unwrap();
    // Complete JSON, but a record the Rust types reject: must not be mistaken for a torn line.
    let odd = text
        .trim_end()
        .replace("\"kind\":\"human\"", "\"kind\":\"robot\"");
    let bytes = format!("{text}{odd}\n");
    fs::write(&file, &bytes).unwrap();
    let err = store.load().unwrap_err();
    assert!(err.to_string().contains("line 2"), "{err}");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        bytes,
        "file left untouched"
    );
}
