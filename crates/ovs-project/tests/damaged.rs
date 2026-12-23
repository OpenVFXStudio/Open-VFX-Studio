//! What a power cut leaves: a file whose name and length are right and whose bytes are zeros. Saves flush so that it
//! does not happen; a project it happened to is put back from its history, or refused by the file's name.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use ovs_disk::watch::Watch;
use ovs_project::{
    Actor, ActorKind, ApplyOpts, CreateProjectOpts, History, LoadedProject, NewEntry, RestoredTo,
    State, Store, StoreError, UndoTarget, apply_json, with_ids,
};
use serde_json::{Value, json};

struct Tmp(PathBuf);
impl Tmp {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "ovs-damaged 정전 {}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&d);
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn actor() -> Actor {
    Actor {
        kind: ActorKind::Human,
        name: "josh".into(),
    }
}

/// An open project, edited and saved the way the core does it.
struct Open {
    store: Store,
    state: State,
    history: History,
}
impl Open {
    fn new(dir: &Path) -> Open {
        let store = Store::new(dir);
        store.init("Demo", CreateProjectOpts::default()).unwrap();
        Open::at(dir)
    }
    fn at(dir: &Path) -> Open {
        let store = Store::new(dir);
        let LoadedProject { state, history, .. } = store.open().unwrap();
        Open {
            store,
            state,
            history,
        }
    }
    fn edit(&mut self, ops: &[Value]) -> String {
        let ops = with_ids(ops);
        let r = apply_json(&mut self.state, &actor(), &ops, ApplyOpts::default()).unwrap();
        let e = self
            .history
            .record(NewEntry {
                actor: actor(),
                run_id: None,
                description: "edit".into(),
                ops,
                inverse: r
                    .inverse
                    .iter()
                    .map(|o| serde_json::to_value(o).unwrap())
                    .collect(),
                touched: r.touched,
                undo_of: None,
            })
            .unwrap();
        self.save(&r.dirty_sequences);
        e.id
    }
    fn undo(&mut self, entry: String) {
        let out = self
            .history
            .undo(
                &mut self.state,
                &UndoTarget::entry(entry),
                false,
                &actor(),
                ApplyOpts::default(),
            )
            .unwrap();
        assert!(out.conflicts.is_empty() && out.undone > 0, "{out:?}");
        self.save(&out.result.unwrap().dirty_sequences);
    }
    fn save(&mut self, dirty: &[String]) {
        self.store.save(&self.state, dirty).unwrap();
        self.store.append_history(&self.history.drain()).unwrap();
    }
    fn main(&self) -> String {
        self.state.project.main_sequence.clone()
    }
    /// A caption on the caption track, `n` seconds in.
    fn caption(&mut self, n: i64, text: &str) -> String {
        let q = self.main();
        let track = self.state.sequences[&q].tracks[2].id.clone();
        self.edit(&[json!({ "op": "addItem", "sequence": q, "track": track,
            "item": { "type": "caption", "start": n * 30, "duration": 30, "text": text } })])
    }
}

fn seq_file(dir: &Path, id: &str) -> PathBuf {
    dir.join("sequences").join(format!("{id}.json"))
}

/// The file as a power cut leaves it: its length kept, only zeros inside.
fn zero(file: &Path) {
    let len = fs::metadata(file).unwrap().len();
    fs::write(file, vec![0u8; len as usize]).unwrap();
}

fn json_of(file: &Path) -> Value {
    serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
}

/// A project opened twice, with edits after each opening (one undone).
fn edited(dir: &Path) -> Open {
    let mut p = Open::new(dir);
    p.caption(0, "one");
    let mut p = Open::at(dir);
    p.caption(1, "둘");
    let three = p.caption(2, "three");
    p.undo(three);
    p.edit(&[json!({ "op": "addSequence", "sequence": { "id": "q_cut", "name": "Cut", "tracks": [], "markers": [], "comments": [] } })]);
    p.caption(3, "four");
    p
}

#[test]
fn a_save_flushes_each_file_before_it_gets_its_name_and_the_history_after_them() {
    let t = Tmp::new();
    let mut p = Open::new(&t.0);
    let w = Watch::below(&t.0);
    p.edit(&[json!({ "op": "addSequence", "sequence": { "id": "q_cut", "name": "Cut", "tracks": [], "markers": [], "comments": [] } })]);
    assert!(w.flushed_then_renamed(&seq_file(&t.0, "q_cut")));
    assert!(w.flushed_then_renamed(&t.0.join("project.json")));
    p.caption(0, "one");
    assert!(w.flushed_then_renamed(&seq_file(&t.0, &p.main())));
    let log = t.0.join("history").join("history.jsonl");
    assert_eq!(
        w.steps().last(),
        Some(&ovs_disk::watch::Step::Flush(log)),
        "{:?}",
        w.steps()
    );
}

#[test]
fn a_save_whose_flush_fails_says_so_and_keeps_the_old_files() {
    let t = Tmp::new();
    let mut p = Open::new(&t.0);
    p.caption(0, "one");
    let q = seq_file(&t.0, &p.main());
    let before = fs::read(&q).unwrap();
    let w = Watch::below(&t.0);
    w.fail_flushes(|_| true);
    assert!(p.store.save(&p.state, &[p.main()]).is_err());
    assert_eq!(fs::read(&q).unwrap(), before);
    // The history too: a line that is not on the disk is not kept as if it were.
    let log = t.0.join("history").join("history.jsonl");
    let before = fs::read(&log).unwrap();
    p.history.begin_run(&actor(), "a run");
    assert!(p.store.append_history(&p.history.drain()).is_err());
    assert_eq!(fs::read(&log).unwrap(), before);
}

#[test]
fn a_sequence_of_only_zeros_comes_back_from_the_history_and_the_damaged_one_is_kept() {
    for damage in ["zeros", "empty", "cut off", "zeros at the end"] {
        let t = Tmp::new();
        let p = edited(&t.0);
        let q = seq_file(&t.0, &p.main());
        let good = json_of(&q);
        let bytes = fs::read(&q).unwrap();
        match damage {
            "zeros" => zero(&q),
            "empty" => fs::write(&q, "").unwrap(),
            "cut off" => fs::write(&q, &bytes[..bytes.len() / 2]).unwrap(),
            _ => {
                let mut b = bytes.clone();
                let half = b.len() / 2;
                b[half..].fill(0);
                fs::write(&q, b).unwrap();
            }
        }
        let bad = fs::read(&q).unwrap();
        let l = Store::new(&t.0).open().unwrap();
        assert_eq!(l.state.sequences, p.state.sequences, "{damage}");
        assert_eq!(json_of(&q), good, "{damage}");
        assert_eq!(l.restored.len(), 1, "{damage}: {:?}", l.restored);
        let r = &l.restored[0];
        assert_eq!((&r.file, r.to), (&q, RestoredTo::LastSave));
        assert_eq!(fs::read(&r.kept).unwrap(), bad, "{damage}");
        assert_eq!(r.kept.parent(), q.parent());
        // Once: the next opening finds nothing wrong.
        assert!(Store::new(&t.0).open().unwrap().restored.is_empty());
    }
}

#[test]
fn a_project_file_of_only_zeros_comes_back_with_everything_it_named() {
    let t = Tmp::new();
    let p = edited(&t.0);
    let good = json_of(&t.0.join("project.json"));
    zero(&t.0.join("project.json"));
    zero(&seq_file(&t.0, "q_cut"));
    let l = Store::new(&t.0).open().unwrap();
    assert_eq!(l.state, p.state);
    assert_eq!(json_of(&t.0.join("project.json")), good);
    assert_eq!(l.restored.len(), 2, "{:?}", l.restored);
}

/// The history was lost with the file: what the project was when it was last opened is still there, and it says so.
#[test]
fn with_the_history_gone_too_it_comes_back_as_it_was_last_opened() {
    let t = Tmp::new();
    let mut p = Open::new(&t.0);
    p.caption(0, "one");
    let mut p = Open::at(&t.0);
    let opened = p.state.clone();
    p.caption(1, "two");
    zero(&seq_file(&t.0, &p.main()));
    zero(&t.0.join("history").join("history.jsonl"));
    let l = Store::new(&t.0).open().unwrap();
    assert_eq!(l.state.sequences, opened.sequences);
    assert_eq!(l.restored[0].to, RestoredTo::LastOpened);
}

#[test]
fn a_damaged_file_that_cannot_be_put_back_is_named_and_left_alone() {
    for name in ["project.json", "sequence"] {
        let t = Tmp::new();
        let p = edited(&t.0);
        fs::remove_file(t.0.join("history").join("base.json")).unwrap();
        let f = match name {
            "sequence" => seq_file(&t.0, &p.main()),
            n => t.0.join(n),
        };
        zero(&f);
        let bad = fs::read(&f).unwrap();
        let e = Store::new(&t.0).open().unwrap_err();
        assert!(
            matches!(&e, StoreError::Damaged { path, .. } if path == &f),
            "{e:?}"
        );
        let said = e.to_string();
        assert!(
            said.contains(&*f.file_name().unwrap().to_string_lossy())
                && said.contains("only zeros"),
            "{said}"
        );
        assert_eq!(fs::read(&f).unwrap(), bad);
    }
}

/// Text that is whole but not JSON was written by someone: theirs to mend, never replaced.
#[test]
fn a_file_someone_broke_by_hand_is_not_replaced() {
    let t = Tmp::new();
    let p = edited(&t.0);
    let q = seq_file(&t.0, &p.main());
    fs::write(&q, "{ \"id\": oops }").unwrap();
    assert!(matches!(
        Store::new(&t.0).open().unwrap_err(),
        StoreError::Json { .. }
    ));
    assert_eq!(fs::read_to_string(&q).unwrap(), "{ \"id\": oops }");
}

/// Opening a project unchanged writes nothing.
#[test]
fn the_base_is_written_only_when_something_changed() {
    let t = Tmp::new();
    edited(&t.0);
    Store::new(&t.0).open().unwrap();
    let w = Watch::below(&t.0);
    Store::new(&t.0).open().unwrap();
    assert_eq!(w.steps(), []);
}
