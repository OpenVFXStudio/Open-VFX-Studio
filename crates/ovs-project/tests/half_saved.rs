//! A save writes several files. Whoever opens the project meanwhile (a second OVS), or after
//! the power went in the middle of it, gets the project before the save or after it, never a part of each.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use ovs_project::{
    Actor, ActorKind, ApplyOpts, CreateProjectOpts, History, Item, LoadedProject, NewEntry,
    RestoredTo, State, Store, apply_json,
};
use serde_json::json;

struct Tmp(PathBuf);
impl Tmp {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "ovs-half 저장 {}-{}",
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
        kind: ActorKind::Agent,
        name: "agent".into(),
    }
}

/// One edit as an agent makes it: a file comes into the project and its clip onto the timeline (project.json, the
/// sequence and the history all change). Gives the sequences to save.
fn add_clip(state: &mut State, history: &mut History, n: usize) -> Vec<String> {
    let q = state.project.main_sequence.clone();
    let track = state.sequences[&q].tracks[0].id.clone();
    let id = format!("a{n}");
    let ops = vec![
        json!({ "op": "addAsset", "asset": { "id": id, "path": format!("assets/{id}.mp4"), "kind": "video",
            "durationFrames": 90, "srcFps": 30, "width": 1280, "height": 720, "hasAudio": false, "vfr": false,
            "proxy": null, "meta": {} } }),
        json!({ "op": "addItem", "sequence": q, "track": track, "item": { "id": format!("c{n}"), "type": "clip",
            "asset": id, "start": n * 30, "in": 0, "out": 30, "volumeDb": 0,
            "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 } } }),
    ];
    let r = apply_json(state, &actor(), &ops, ApplyOpts::default()).unwrap();
    history
        .record(NewEntry {
            actor: actor(),
            run_id: None,
            description: id,
            ops,
            inverse: vec![],
            touched: r.touched,
            undo_of: None,
        })
        .unwrap();
    r.dirty_sequences
}

/// How many clips the project has, when its files belong together: each clip's file is in the project, and the history
/// has one entry for each.
fn whole(l: &LoadedProject) -> Result<usize, String> {
    let q = &l.state.sequences[&l.state.project.main_sequence];
    let clips: Vec<&str> = q.tracks[0]
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Clip(c) => Some(c.asset.as_str()),
            _ => None,
        })
        .collect();
    let (files, steps) = (l.state.project.assets.len(), l.history.entries().len());
    let there = clips
        .iter()
        .all(|a| l.state.project.assets.contains_key(*a));
    if there && files == clips.len() && steps == clips.len() {
        Ok(clips.len())
    } else {
        Err(format!(
            "{} clips, {files} files, {steps} steps",
            clips.len()
        ))
    }
}

fn left_over(dir: &Path) -> Vec<String> {
    ["", "sequences", "history"]
        .iter()
        .flat_map(|d| fs::read_dir(dir.join(d)).unwrap())
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tmp") || n == "saving.json")
        .collect()
}

#[test]
fn whoever_opens_a_project_while_it_is_saved_gets_it_whole() {
    let t = Tmp::new();
    let store = Store::new(&t.0);
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let reader = std::thread::spawn({
        let (dir, done) = (t.0.clone(), done.clone());
        move || {
            let (mut seen, mut last) = (0, 0);
            while !done.load(Ordering::Relaxed) {
                let l = Store::new(&dir).load().map_err(|e| e.to_string())?;
                let n = whole(&l)?;
                if n < last {
                    return Err(format!("{n} clips after {last}"));
                }
                last = n;
                seen += 1;
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Ok(seen)
        }
    });
    let LoadedProject {
        mut state,
        mut history,
        ..
    } = store.load().unwrap();
    for n in 0..60 {
        let dirty = add_clip(&mut state, &mut history, n);
        // Something else may hold a file for a moment (the reader does): the core tries again as well.
        let lines = history.drain();
        let mut tries = 0;
        while let Err(e) = store.save_with(&state, &dirty, &lines) {
            tries += 1;
            assert!(tries < 50, "{e}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
    done.store(true, Ordering::Relaxed);
    let seen: Result<usize, String> = reader.join().unwrap();
    assert!(seen.unwrap() > 5);
    assert_eq!(whole(&store.load().unwrap()), Ok(60));
    assert_eq!(left_over(&t.0), [""; 0]);
}

/// The first edit of a cut save, or the second: a clip, and with the second one sequence comes and another goes.
fn edit(state: &mut State, history: &mut History, n: usize) -> Vec<String> {
    let mut dirty = add_clip(state, history, n);
    let mut ops = vec![
        json!({ "op": "addSequence", "sequence": { "id": format!("q_{n}"), "name": "Cut",
        "tracks": [], "markers": [], "comments": [] } }),
    ];
    if n > 0 {
        ops.push(json!({ "op": "removeSequence", "sequence": format!("q_{}", n - 1) }));
    }
    let r = apply_json(state, &actor(), &ops, ApplyOpts::default()).unwrap();
    dirty.extend(r.dirty_sequences);
    dirty
}

/// A project whose second save was cut off just before the `cut`th thing it does; none when it does fewer.
struct CutOff {
    t: Tmp,
    /// The project before that save and after it, with the steps of its history.
    old: (State, History),
    new: (State, History),
}

fn cut_off(cut: usize) -> Option<CutOff> {
    let t = Tmp::new();
    let mut store = Store::new(&t.0);
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let LoadedProject {
        mut state,
        mut history,
        ..
    } = store.load().unwrap();
    let dirty = edit(&mut state, &mut history, 0);
    store.save_with(&state, &dirty, &history.drain()).unwrap();
    let old = (state.clone(), history.clone());
    let at = AtomicUsize::new(0);
    store.hooks.before_rename = Some(Box::new(move |_| {
        if at.fetch_add(1, Ordering::Relaxed) >= cut {
            Err(io::Error::other("cut"))
        } else {
            Ok(())
        }
    }));
    let dirty = edit(&mut state, &mut history, 1);
    store
        .save_with(&state, &dirty, &history.drain())
        .is_err()
        .then_some(CutOff {
            t,
            old,
            new: (state, history),
        })
}

/// Before each name, each removal and the history's lines of a save that does all of it.
const CUTS: usize = 7;

fn is(l: &LoadedProject, (state, history): &(State, History)) -> bool {
    // Which files are missing is seen, and the project's schema worked out, as it is read and written.
    let plain = |s: &State| {
        let mut s = s.clone();
        for a in s.project.assets.values_mut() {
            a.missing = None;
        }
        s.project.schema = 1;
        s
    };
    plain(&l.state) == plain(state) && l.history.to_json() == history.to_json()
}

fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut all: Vec<_> = ["", "sequences", "history"]
        .iter()
        .flat_map(|d| fs::read_dir(dir.join(d)).unwrap())
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file() && !p.ends_with("saving.lock"))
        .map(|p| (p.clone(), fs::read(p).unwrap()))
        .collect();
    all.sort();
    all
}

/// The project as a program that knows nothing of the list reads it (OVS 0.1.9): its files as they are.
fn as_an_older_ovs(dir: &Path) -> (serde_json::Value, usize) {
    let of = |f: PathBuf| -> serde_json::Value {
        serde_json::from_slice(&fs::read(&f).unwrap_or_else(|e| panic!("{}: {e}", f.display())))
            .unwrap()
    };
    let p = of(dir.join("project.json"));
    for id in p["sequenceIds"].as_array().unwrap() {
        of(dir
            .join("sequences")
            .join(format!("{}.json", id.as_str().unwrap())));
    }
    let log = fs::read_to_string(dir.join("history").join("history.jsonl")).unwrap();
    for l in log.lines() {
        serde_json::from_str::<serde_json::Value>(l).unwrap();
    }
    (p, log.lines().count())
}

/// The power goes just before each thing a save does, one after another.
#[test]
fn a_save_cut_off_anywhere_opens_as_before_it_or_after_it() {
    assert!(cut_off(CUTS).is_none(), "a save does more than CUTS says");
    for cut in 0..CUTS {
        let c = cut_off(cut).unwrap_or_else(|| panic!("no cut at {cut}"));
        // An older OVS finds each sequence the project names, as after a cut in its own save.
        as_an_older_ovs(&c.t.0);
        let cut_files = files(&c.t.0);
        let l = Store::new(&c.t.0).open().unwrap();
        assert!(
            is(&l, if cut == 0 { &c.old } else { &c.new }),
            "cut at {cut}"
        );
        assert!(l.restored.is_empty());
        assert_eq!(left_over(&c.t.0), [""; 0], "cut at {cut}");
        // The same once more, as when the list and what lay beside came back.
        let after = files(&c.t.0);
        for (f, bytes) in &cut_files {
            let n = f.file_name().unwrap().to_string_lossy();
            if n == "saving.json" || n.ends_with(".tmp") {
                fs::write(f, bytes).unwrap();
            }
        }
        let l = Store::new(&c.t.0).open().unwrap();
        assert!(
            is(&l, if cut == 0 { &c.old } else { &c.new }),
            "again, cut at {cut}"
        );
        assert!(l.restored.is_empty());
        assert!(files(&c.t.0) == after, "again, cut at {cut}");
    }
}

/// While a save goes on in one OVS, another that opens the project waits for it and touches nothing.
#[test]
fn a_save_under_way_is_waited_for_and_not_ended_by_somebody_else() {
    let t = Tmp::new();
    let mut store = Store::new(&t.0);
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let LoadedProject {
        mut state,
        mut history,
        ..
    } = store.load().unwrap();
    let (here, reached) = std::sync::mpsc::channel();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let (here, wait) = (std::sync::Mutex::new(here), std::sync::Mutex::new(wait));
    store.hooks.before_rename = Some(Box::new(move |to: &Path| {
        if to.ends_with("project.json") {
            here.lock().unwrap().send(()).unwrap();
            wait.lock().unwrap().recv().unwrap();
        }
        Ok(())
    }));
    let dirty = add_clip(&mut state, &mut history, 0);
    let lines = history.drain();
    std::thread::scope(|s| {
        let saving = s.spawn(|| store.save_with(&state, &dirty, &lines));
        reached.recv().unwrap();
        let before = files(&t.0);
        let other = s.spawn(|| Store::new(&t.0).load());
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert!(!other.is_finished(), "it read in the middle of a save");
        assert!(files(&t.0) == before, "it changed a file");
        go.send(()).unwrap();
        saving.join().unwrap().unwrap();
        let l = other.join().unwrap().unwrap();
        assert_eq!(whole(&l), Ok(1));
        assert!(l.restored.is_empty());
    });
}

/// What a list from another time names is not touched when the files are not those that save found or left.
#[test]
fn a_list_that_does_not_fit_changes_nothing_and_is_named() {
    type Change = fn(&Path);
    fn beside(dir: &Path) -> Vec<PathBuf> {
        files(dir)
            .into_iter()
            .map(|f| f.0)
            .filter(|f| f.extension().is_some_and(|x| x == "tmp"))
            .collect()
    }
    // With no name given yet, and with the sequences renamed.
    let cases: [(&str, Change); 5] = [
        ("an older OVS worked on", |d| {
            let log = d.join("history").join("history.jsonl");
            let mut text = fs::read_to_string(&log).unwrap();
            let last = text
                .lines()
                .last()
                .unwrap()
                .replace("\"id\":\"", "\"id\":\"x");
            text.push_str(&format!("{last}\n"));
            fs::write(&log, text).unwrap();
        }),
        ("a newer project.json", |d| {
            let f = d.join("project.json");
            let text = fs::read_to_string(&f).unwrap().replace("Demo", "Newer");
            fs::write(&f, text).unwrap();
        }),
        ("what lay beside is gone", |d| {
            for f in beside(d) {
                fs::remove_file(f).unwrap();
            }
        }),
        ("what lay beside is only zeros", |d| {
            for f in beside(d) {
                let len = fs::metadata(&f).unwrap().len() as usize;
                fs::write(f, vec![0; len]).unwrap();
            }
        }),
        ("the list is only zeros", |d| {
            fs::write(d.join("history").join("saving.json"), [0; 300]).unwrap();
        }),
    ];
    for (what, change, cut) in cases.iter().flat_map(|(w, c)| [(w, c, 1), (w, c, 3)]) {
        let c = cut_off(cut).unwrap();
        change(&c.t.0);
        let list = c.t.0.join("history").join("saving.json");
        let mine = |dir: &Path| -> Vec<_> {
            let mut all = files(dir);
            all.retain(|f| !f.0.to_string_lossy().contains("saving.json"));
            all
        };
        let before = mine(&c.t.0);
        let store = Store::new(&c.t.0);
        let l = store.load().unwrap();
        assert!(mine(&c.t.0) == before, "{what}: a file changed");
        let [r] = &l.restored[..] else {
            panic!("{what}: {:?}", l.restored)
        };
        assert_eq!((&r.file, r.to), (&list, RestoredTo::AsItIs), "{what}");
        assert!(r.kept.is_file() && !list.exists(), "{what}");
        // Said once, and work goes on.
        let LoadedProject {
            mut state,
            mut history,
            restored,
            ..
        } = store.open().unwrap();
        assert!(restored.is_empty(), "{what}");
        let dirty = add_clip(&mut state, &mut history, 5);
        store.save_with(&state, &dirty, &history.drain()).unwrap();
        assert!(is(&store.load().unwrap(), &(state, history)), "{what}");
    }
}

/// A power cut in the middle of the history's lines leaves a part of them, or zeros where they were to come.
#[test]
fn lines_cut_off_in_the_middle_are_written_whole() {
    let of = |c: &CutOff| {
        let log = c.t.0.join("history").join("history.jsonl");
        let list = fs::read(c.t.0.join("history").join("saving.json")).unwrap();
        let list: serde_json::Value = serde_json::from_slice(&list).unwrap();
        (log, list["lines"].as_str().unwrap().to_string())
    };
    type Tail = fn(&str) -> Vec<u8>;
    let tails: [Tail; 4] = [
        |l| vec![0; l.len()],
        |l| l.as_bytes()[..l.len() / 2].to_vec(),
        |l| {
            [
                &l.as_bytes()[..l.len() / 2],
                &vec![0; l.len() - l.len() / 2][..],
            ]
            .concat()
        },
        |_| vec![0; 1],
    ];
    for (n, tail) in tails.iter().enumerate() {
        let c = cut_off(CUTS - 2).unwrap();
        let (log, lines) = of(&c);
        let mut text = fs::read(&log).unwrap();
        text.extend(tail(&lines));
        fs::write(&log, text).unwrap();
        let l = Store::new(&c.t.0).open().unwrap();
        assert!(is(&l, &c.new), "{n}");
        assert!(l.restored.is_empty(), "{n}");
        assert_eq!(left_over(&c.t.0), [""; 0], "{n}");
    }
}

/// What came back beside a file that has its name already never takes its place.
#[test]
fn a_bad_file_beside_a_good_one_is_thrown_away() {
    // The main sequence has its name, the rest not.
    let c = cut_off(2).unwrap();
    let list = fs::read(c.t.0.join("history").join("saving.json")).unwrap();
    let list: serde_json::Value = serde_json::from_slice(&list).unwrap();
    let tmp = c.t.0.join(list["files"][0]["tmp"].as_str().unwrap());
    assert!(!tmp.exists());
    fs::write(&tmp, [0; 500]).unwrap();
    let l = Store::new(&c.t.0).open().unwrap();
    assert!(is(&l, &c.new));
    assert_eq!(left_over(&c.t.0), [""; 0]);
}

/// A file a power cut emptied holds nothing newer than what lies beside it.
#[test]
fn a_file_emptied_in_a_cut_save_gets_what_lies_beside() {
    let c = cut_off(3).unwrap();
    let file = c.t.0.join("project.json");
    let len = fs::metadata(&file).unwrap().len() as usize;
    fs::write(&file, vec![0; len]).unwrap();
    let l = Store::new(&c.t.0).open().unwrap();
    assert!(is(&l, &c.new));
    assert!(l.restored.is_empty());
}

/// Something else removes a file of a save before it has its name: the save says that it failed, and the next one has all.
#[test]
fn a_save_whose_file_vanished_fails_and_is_done_again() {
    let t = Tmp::new();
    let mut store = Store::new(&t.0);
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let LoadedProject {
        mut state,
        mut history,
        ..
    } = store.load().unwrap();
    let dir = t.0.clone();
    store.hooks.before_rename = Some(Box::new(move |to: &Path| {
        if to.parent().is_some_and(|p| p.ends_with("sequences")) {
            for (f, _) in files(&dir) {
                if f.extension().is_some_and(|x| x == "tmp") {
                    fs::remove_file(f)?;
                }
            }
        }
        Ok(())
    }));
    let dirty = add_clip(&mut state, &mut history, 0);
    let lines = history.drain();
    store.save_with(&state, &dirty, &lines).unwrap_err();
    store.hooks.before_rename = None;
    store.save_with(&state, &dirty, &lines).unwrap();
    assert!(is(&store.load().unwrap(), &(state, history)));
}

/// While one file is held, newer edits still reach the disk; and the project opens whole although nothing can be ended.
#[test]
fn edits_made_while_a_file_is_held_are_kept() {
    let t = Tmp::new();
    let held = || {
        let mut s = Store::new(&t.0);
        s.hooks.before_rename = Some(Box::new(|to: &Path| match to.ends_with("project.json") {
            true => Err(io::Error::other("held")),
            false => Ok(()),
        }));
        s
    };
    Store::new(&t.0)
        .init("Demo", CreateProjectOpts::default())
        .unwrap();
    let store = held();
    let LoadedProject {
        mut state,
        mut history,
        ..
    } = store.load().unwrap();
    let (mut dirty, mut lines) = (vec![], vec![]);
    for n in 0..3 {
        dirty.extend(edit(&mut state, &mut history, n));
        lines.extend(history.drain());
        store.save_with(&state, &dirty, &lines).unwrap_err();
        // The core ends here, and the file is still held.
        let l = held().load().unwrap();
        assert!(is(&l, &(state.clone(), history.clone())), "{n}");
        assert!(l.restored.is_empty());
    }
    let new = (state, history);
    assert!(is(&Store::new(&t.0).load().unwrap(), &new));
    assert_eq!(left_over(&t.0), [""; 0]);
    // The core goes on after all: each step is there once.
    Store::new(&t.0).save_with(&new.0, &dirty, &lines).unwrap();
    assert!(is(&Store::new(&t.0).load().unwrap(), &new));
}

/// A disk that knows no locks, or a folder where nothing can be written: a list may be of another's save that goes on.
fn no_lock(dir: &Path) {
    let lock = dir.join("history").join("saving.lock");
    let _ = fs::remove_file(&lock);
    fs::create_dir_all(&lock).unwrap();
}

#[test]
fn without_a_lock_an_opening_reads_a_cut_save_and_writes_nothing() {
    for cut in [1, 3, CUTS - 1] {
        let c = cut_off(cut).unwrap();
        no_lock(&c.t.0);
        let before = files(&c.t.0);
        let store = Store::new(&c.t.0);
        let l = store.load().unwrap();
        assert!(is(&l, &c.new), "cut at {cut}");
        assert!(l.restored.is_empty());
        assert!(files(&c.t.0) == before, "cut at {cut}: a file changed");
        // What is not in the files yet goes there with the next save.
        let (dirty, lines) = &l.unsaved;
        store.save_with(&l.state, dirty, lines).unwrap();
        assert!(is(&store.load().unwrap(), &c.new), "saved, cut at {cut}");
        assert_eq!(left_over(&c.t.0), [""; 0]);
    }
}

#[test]
fn without_a_lock_a_list_that_does_not_fit_stays_and_a_torn_line_too() {
    let c = cut_off(3).unwrap();
    for f in files(&c.t.0) {
        if f.0.extension().is_some_and(|x| x == "tmp") {
            fs::remove_file(f.0).unwrap();
        }
    }
    let log = c.t.0.join("history").join("history.jsonl");
    let text = fs::read_to_string(&log).unwrap();
    fs::write(&log, format!("{text}{}", &text[..text.len() / 2])).unwrap();
    no_lock(&c.t.0);
    let before = files(&c.t.0);
    let store = Store::new(&c.t.0);
    let l = store.load().unwrap();
    assert_eq!(l.restored.len(), 1);
    assert_eq!(l.restored[0].to, RestoredTo::AsItIs);
    assert!(files(&c.t.0) == before, "a file changed");
    // A save goes on after the last whole line.
    let LoadedProject {
        mut state,
        mut history,
        ..
    } = l;
    let dirty = add_clip(&mut state, &mut history, 5);
    store.save_with(&state, &dirty, &history.drain()).unwrap();
    assert!(is(&store.load().unwrap(), &(state, history)));
}

/// The project was read with a save that could not be ended; then that save is lost. The next one holds all of it.
#[test]
fn a_save_that_could_not_be_ended_goes_with_the_next_edits() {
    for lost in [false, true] {
        let c = cut_off(1).unwrap();
        let mut held = Store::new(&c.t.0);
        held.hooks.before_rename = Some(Box::new(|_| Err(io::Error::other("held"))));
        let l = held.load().unwrap();
        assert!(is(&l, &c.new));
        let LoadedProject {
            mut state,
            mut history,
            unsaved: (mut dirty, mut lines),
            ..
        } = l;
        assert!(!dirty.is_empty() && !lines.is_empty());
        dirty.extend(add_clip(&mut state, &mut history, 5));
        lines.extend(history.drain());
        if lost {
            for f in files(&c.t.0) {
                if f.0.extension().is_some_and(|x| x == "tmp") {
                    fs::remove_file(f.0).unwrap();
                }
            }
        } else {
            // Still held: the newer edit is on the disk all the same.
            let mut held = Store::new(&c.t.0);
            held.hooks.before_rename =
                Some(Box::new(|to: &Path| match to.ends_with("saving.json") {
                    true => Ok(()),
                    false => Err(io::Error::other("held")),
                }));
            held.save_with(&state, &dirty, &lines).unwrap_err();
            let l = held.load().unwrap();
            assert!(is(&l, &(state.clone(), history.clone())));
        }
        let store = Store::new(&c.t.0);
        store.save_with(&state, &dirty, &lines).unwrap();
        let l = store.load().unwrap();
        assert!(is(&l, &(state, history)), "lost: {lost}");
        assert!(l.unsaved.0.is_empty() && l.unsaved.1.is_empty());
    }
}

/// Files a cut before the list left are removed a day later, and only those.
#[test]
fn what_a_cut_before_the_list_left_goes_later() {
    let t = Tmp::new();
    let store = Store::new(&t.0);
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 24 * 3600);
    let make = |name: &str, old_one: bool| {
        let f = t.0.join(name);
        fs::write(&f, "x").unwrap();
        if old_one {
            let f = fs::OpenOptions::new().write(true).open(&f).unwrap();
            f.set_modified(old).unwrap();
        }
        f
    };
    let goes = [
        make("project.json.12.3.tmp", true),
        make("sequences/q_1.json.12.4.tmp", true),
    ];
    let stays = [
        make("project.json.12.5.tmp", false),
        make("notes.tmp", true),
        make("sequences/mine.json.tmp", true),
    ];
    // A list that was set aside names it: it may hold the only copy of an edit.
    let named = make("project.json.12.6.tmp", true);
    make("history/saving.json.damaged-1", true);
    fs::write(
        t.0.join("history").join("saving.json.damaged-1"),
        r#"{"files":[{"tmp":"project.json.12.6.tmp"}]}"#,
    )
    .unwrap();
    store.load().unwrap();
    assert!(goes.iter().all(|f| !f.exists()));
    assert!(named.exists());
    assert!(stays.iter().all(|f| f.exists()));
}

/// A save that failed after some files had their names is tried again with newer edits in it.
#[test]
fn a_save_tried_again_keeps_each_step_once() {
    for opened_between in [false, true] {
        let t = Tmp::new();
        let mut store = Store::new(&t.0);
        store.init("Demo", CreateProjectOpts::default()).unwrap();
        let LoadedProject {
            mut state,
            mut history,
            ..
        } = store.load().unwrap();
        store.hooks.before_rename = Some(Box::new(|to: &Path| {
            if to.ends_with("project.json") {
                Err(io::Error::other("held"))
            } else {
                Ok(())
            }
        }));
        let mut dirty = add_clip(&mut state, &mut history, 0);
        let mut lines = history.drain();
        store.save_with(&state, &dirty, &lines).unwrap_err();
        store.hooks.before_rename = None;
        if opened_between {
            assert_eq!(whole(&Store::new(&t.0).load().unwrap()), Ok(1));
        }
        dirty.extend(add_clip(&mut state, &mut history, 1));
        lines.extend(history.drain());
        store.save_with(&state, &dirty, &lines).unwrap();
        assert!(is(&store.load().unwrap(), &(state, history)));
        assert_eq!(left_over(&t.0), [""; 0]);
    }
}

/// A project may come from somebody else: its list of a save names files of the project only.
#[test]
fn a_save_that_names_files_elsewhere_is_not_ended() {
    let t = Tmp::new();
    let dir = t.0.join("project");
    let store = Store::new(&dir);
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let mine = t.0.join("mine.json");
    fs::write(&mine, "mine").unwrap();
    fs::write(t.0.join("mine.json.1.1.tmp"), "theirs").unwrap();
    for file in [
        "../mine.json",
        "sequences/../../mine.json",
        "sequences/..\\..\\mine.json",
    ] {
        let files =
            json!([{ "file": file, "tmp": format!("{file}.1.1.tmp"), "was": null, "now": 1 }]);
        for list in [
            json!({ "files": files, "removed": [], "history": 0, "lines": "" }),
            json!({ "files": [], "removed": [[file, 1]], "history": 0, "lines": "" }),
        ] {
            fs::write(dir.join("history").join("saving.json"), list.to_string()).unwrap();
            assert_eq!(store.load().unwrap().restored.len(), 1, "{list}");
            assert_eq!(fs::read_to_string(&mine).unwrap(), "mine", "{list}");
        }
    }
}

/// How long a save of a large project takes, by hand (`--release -- --ignored --nocapture`): 1000 clips and 1000
/// captions, one clip moved before each save.
#[test]
#[ignore = "a measurement"]
fn measure_a_save_of_1000_clips() {
    let t = Tmp::new();
    let store = Store::new(&t.0);
    store.init("Demo", CreateProjectOpts::default()).unwrap();
    let LoadedProject {
        mut state,
        mut history,
        ..
    } = store.load().unwrap();
    for n in 0..1000 {
        add_clip(&mut state, &mut history, n);
    }
    let q = state.project.main_sequence.clone();
    let track = state.sequences[&q].tracks[2].id.clone();
    let captions: Vec<_> = (0..1000)
        .map(|n| {
            json!({ "op": "addItem", "sequence": q, "track": track, "item": { "id": format!("t{n}"),
                "type": "caption", "start": n * 30, "duration": 30, "text": format!("caption number {n}") } })
        })
        .collect();
    apply_json(&mut state, &actor(), &captions, ApplyOpts::default()).unwrap();
    store
        .save_with(&state, std::slice::from_ref(&q), &history.drain())
        .unwrap();
    let mut ms = Vec::new();
    for n in 0..100 {
        let ops = vec![
            json!({ "op": "setItem", "sequence": q, "item": "c500", "patch": { "volumeDb": -(n % 20) } }),
        ];
        let r = apply_json(&mut state, &actor(), &ops, ApplyOpts::default()).unwrap();
        history
            .record(NewEntry {
                actor: actor(),
                run_id: None,
                description: "level".into(),
                ops,
                inverse: vec![],
                touched: r.touched,
                undo_of: None,
            })
            .unwrap();
        let lines = history.drain();
        let at = std::time::Instant::now();
        store.save_with(&state, &r.dirty_sequences, &lines).unwrap();
        ms.push(at.elapsed().as_secs_f64() * 1000.0);
    }
    ms.sort_by(f64::total_cmp);
    let size = |f: PathBuf| fs::metadata(f).unwrap().len() / 1024;
    let at = std::time::Instant::now();
    store.load().unwrap();
    println!(
        "sequence {} KB, project.json {} KB; a save: median {:.1} ms, 95 of 100 under {:.1} ms, longest {:.1} ms; opening {:.0} ms",
        size(t.0.join("sequences").join(format!("{q}.json"))),
        size(t.0.join("project.json")),
        ms[50],
        ms[95],
        ms[99],
        at.elapsed().as_secs_f64() * 1000.0,
    );
}
