//! Every state a move of the models can leave, with every button: where the note points, what the journal says, which
//! folders are there. The table is `model_states.txt`; after it, long random histories of moves, crashes, drives that
//! come and go, and answers. What must hold in all of them: no file is lost, another OVS's disk is never written, and
//! the models in use stay in use.
use crate::common;
use crate::model_move::{drive, files, pc, put};

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use common::*;
use ovs_core::models::folder::{self, Layout};
use ovs_core::models::folder_look::look;
use ovs_core::models::folder_move::{self, Left, Move, NotDeleted, Step};
use ovs_core::models::folder_remove::delete_all;
use serde_json::json;

type Files = BTreeMap<String, Vec<u8>>;

/// A home and two drives, each a folder that can be renamed away as a drive is pulled out.
struct World {
    t: Tmp,
    /// What was installed and not removed: no button may lose one of these.
    all: Files,
    models: usize,
}

const OTHERS: &str = "models--o--m1/blobs/w";

impl World {
    fn new() -> World {
        let t = Tmp::new("ovs-states-");
        for d in ["home", "E", "F", "store", "their home"] {
            std::fs::create_dir_all(t.path().join(d)).unwrap();
        }
        // Disks of somebody else that get the letters E and F: OVS's folder too, with files of the same names and sizes.
        for d in ["E", "F"] {
            let f = t
                .path()
                .join("store")
                .join(format!("{d} other"))
                .join("ovs-models");
            put(&f.join("hf/hub").join(OTHERS), &[9; 300]);
            let m = json!({"id": "theirs", "home": t.path().join("their home"), "whole": true});
            put(&f.join("ovs-models.json"), m.to_string().as_bytes());
        }
        // They use it, under the letter it has on their side.
        let note = json!({"id": "theirs", "folder": "X:/ovs-models"});
        let file = t.path().join("their home").join("models-folder.json");
        put(&file, note.to_string().as_bytes());
        let mut w = World {
            t,
            all: Files::new(),
            models: 0,
        };
        w.install();
        w.install();
        w
    }
    fn home(&self) -> PathBuf {
        self.t.path().join("home")
    }
    fn folder(&self, d: &str) -> PathBuf {
        self.t.path().join(d).join("ovs-models")
    }

    /// A model and an add-on where the models are now.
    fn install(&mut self) {
        self.models += 1;
        let n = self.models;
        let l = folder::place(&self.home()).layout(&self.home());
        for (rel, size) in [
            (format!("hf/hub/models--o--m{n}/blobs/w"), 300),
            (format!("hf/hub/models--o--m{n}/refs/main"), 40),
            (format!("installed/m{n}.json"), 20),
            (format!("addons/a{n}/addon.json"), 20),
            (format!("addons/a{n}/w.safetensors"), 200),
        ] {
            let bytes = vec![n as u8 + 10; size];
            put(&l.of(&rel).unwrap(), &bytes);
            self.all.insert(rel, bytes);
        }
    }

    /// Every file of the world (but the locks), with when it was written.
    fn snap(&self) -> BTreeMap<String, (Vec<u8>, SystemTime)> {
        files(self.t.path())
            .into_iter()
            .filter(|(k, _)| !k.ends_with("models.lock"))
            .map(|(k, v)| {
                let m = std::fs::metadata(self.t.path().join(&k)).unwrap();
                (k, (v, m.modified().unwrap()))
            })
            .collect()
    }
    fn restore(&self, was: &BTreeMap<String, (Vec<u8>, SystemTime)>) {
        let now = self.snap();
        for k in now.keys().filter(|k| !was.contains_key(*k)) {
            std::fs::remove_file(self.t.path().join(k)).unwrap();
        }
        for (k, v) in was.iter().filter(|(k, v)| now.get(*k) != Some(v)) {
            let p = self.t.path().join(k);
            put(&p, &v.0);
            let f = std::fs::File::options().write(true).open(&p).unwrap();
            f.set_modified(v.1).unwrap();
        }
    }

    /// Every file that was installed is somewhere, on a drive that is there or not.
    fn nothing_lost(&self, what: &str) {
        let now = files(self.t.path());
        let places = [
            "home",
            "E/ovs-models",
            "F/ovs-models",
            "store/E/ovs-models",
            "store/F/ovs-models",
        ];
        for (rel, bytes) in &self.all {
            let at = |p: &&str| match (*p, rel.starts_with("addons/")) {
                ("home", false) => format!("home/models/{rel}"),
                (p, _) => format!("{p}/{rel}"),
            };
            assert!(
                places.iter().any(|p| now.get(&at(p)) == Some(bytes)),
                "{rel} is lost: {what}"
            );
        }
        for d in ["E", "F"] {
            let f = [
                format!("store/{d} other/ovs-models"),
                format!("{d}/ovs-models"),
            ];
            let same = f.iter().any(|f| {
                now.get(&format!("{f}/hf/hub/{OTHERS}")) == Some(&vec![9; 300])
                    && now
                        .get(&format!("{f}/ovs-models.json"))
                        .is_some_and(|m| String::from_utf8_lossy(m).contains("theirs"))
            });
            assert!(same, "the other disk {d} was written: {what}");
        }
    }

    /// The files in use now; `None` while they are not there.
    fn used(&self) -> Option<Files> {
        let place = folder::place(&self.home());
        place.there().then(|| listed(&place.layout(&self.home())))
    }

    fn plugged(&self, d: &str) -> bool {
        self.t.path().join(d).is_dir()
    }
    /// The drive `d` goes; with `other`, another disk gets its letter.
    fn unplug(&self, d: &str, other: bool) {
        let store = self.t.path().join("store");
        std::fs::rename(self.t.path().join(d), store.join(d)).unwrap();
        if other {
            std::fs::rename(store.join(format!("{d} other")), self.t.path().join(d)).unwrap();
        }
    }
    fn plug(&self, d: &str) {
        let (at, store) = (self.t.path().join(d), self.t.path().join("store"));
        if at.exists() {
            std::fs::rename(&at, store.join(format!("{d} other"))).unwrap();
        }
        std::fs::rename(store.join(d), at).unwrap();
    }
}

fn listed(l: &Layout) -> Files {
    let mut out = Files::new();
    for (name, dir) in l.parts() {
        out.extend(
            files(dir)
                .into_iter()
                .map(|(k, v)| (format!("{name}/{k}"), v)),
        );
    }
    out
}

type Hook<'a> = &'a (dyn Fn(Step<'_>) -> io::Result<()> + Sync);

/// What the studio's Move, Move back and Continue do: look, then move. `None`: the usual folder.
fn go(w: &World, to: Option<&str>, hook: Option<Hook<'_>>) -> String {
    let at = to.map(|d| w.folder(d));
    if let Some(d) = to
        && !w.plugged(d)
    {
        return "NotAFolder".into();
    }
    match look(&w.home(), at.as_deref(), &pc(&drive(1 << 40))) {
        Err(r) => r.code().into(),
        Ok(l) if l.holds.is_some() => "offers Use".into(),
        Ok(_) => run(w, at.as_deref(), hook),
    }
}

fn run(w: &World, to: Option<&Path>, hook: Option<Hook<'_>>) -> String {
    let alone = folder::alone(&w.home()).unwrap().unwrap();
    let r = Move {
        home: &w.home(),
        to,
        cancelled: &|| false,
        said: &|_, _| {},
        hook,
    }
    .run(&alone);
    match r {
        Ok(_) => "moved".into(),
        Err(s) => format!("stops: {}", s.code()),
    }
}

/// The buttons, as the routes do them.
fn press(w: &World, button: &str) -> String {
    let home = w.home();
    let (what, d) = button.split_once(' ').unwrap_or((button, ""));
    let deleted = |r: Result<folder_move::Deleted, NotDeleted>| match r {
        Err(NotDeleted::Nothing) => "nothing".to_string(),
        Err(e) => format!("no: {e:?}"),
        Ok(d) if d.away => "away, kept".into(),
        Ok(d) if d.kept.is_empty() => "deleted".into(),
        Ok(_) => "deleted in part".into(),
    };
    match what {
        "move" => go(w, (d != "home").then_some(d), None),
        "use" => {
            if !w.plugged(d) {
                return "NotAFolder".into();
            }
            match look(&home, Some(&w.folder(d)), &pc(&drive(1 << 40))) {
                Err(r) => r.code().into(),
                Ok(l) if l.holds.is_none() => "holds none".into(),
                Ok(l) => {
                    folder_move::adopt(&home, &l.folder, &folder::alone(&home).unwrap().unwrap())
                        .unwrap();
                    "used".into()
                }
            }
        }
        "usual" => {
            if folder::place(&home).there() {
                return "is there".into();
            }
            folder_move::go_usual(&home, &folder::alone(&home).unwrap().unwrap()).unwrap();
            "used".into()
        }
        "delete-old" => match folder::use_in(&home) {
            Err(_) => "away".into(),
            Ok((held, _)) => deleted(folder_move::delete_old(&home, &held)),
        },
        "delete-copy" => match folder::use_in(&home) {
            Err(_) => "away".into(),
            Ok((held, _)) => deleted(folder_move::delete_copy(&home, &held)),
        },
        "keep" => {
            folder_move::keep_left(&home).unwrap();
            "forgotten".into()
        }
        "uninstall" => match delete_all(&home).unwrap() {
            None => "in use".into(),
            Some(d) if d.files == 0 => "deletes nothing".into(),
            Some(d) if d.kept.is_empty() => "deleted".into(),
            Some(_) => "deleted in part".into(),
        },
        _ => unreachable!("{button}"),
    }
}

/// `button` in a world, and what must hold after it.
fn pressed(w: &World, button: &str, what: &str) -> String {
    let (was, before) = (w.used(), w.snap());
    let said = press(w, button);
    let what = format!("{what}, then {button}: {said}");
    if button == "uninstall" {
        // Only while the models are there, and nothing on a drive that is not.
        let now = w.snap();
        let rest = |k: &String| was.is_none() || k.starts_with("store/");
        for (k, v) in before.iter().filter(|(k, _)| rest(k)) {
            assert_eq!(now.get(k), Some(v), "{k}: {what}");
        }
        return said;
    }
    w.nothing_lost(&what);
    if let Some(was) = was {
        let now = w.used();
        let now = now.unwrap_or_else(|| panic!("the models are not there any more: {what}"));
        if !button.starts_with("use ") {
            for (k, v) in &was {
                assert_eq!(now.get(k), Some(v), "{k} is not in use any more: {what}");
            }
        }
    }
    said
}

fn delete_half_of_the_old(w: &World) {
    let Left::Old(j) = folder_move::left(&w.home()) else {
        panic!("not finished");
    };
    let l = j
        .from
        .as_deref()
        .map_or_else(|| Layout::usual(&w.home()), Layout::at);
    for f in j
        .files
        .iter()
        .filter(|f| f.rel.contains("m1") || f.rel.contains("a1"))
    {
        std::fs::remove_file(l.of(&f.rel).unwrap()).unwrap();
    }
}

fn stop_after(n: usize) -> impl Fn(Step<'_>) -> io::Result<()> + Sync {
    let seen = std::sync::atomic::AtomicUsize::new(0);
    move |s| match s {
        Step::Named(_) if seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == n => {
            Err(io::Error::other("stop"))
        }
        _ => Ok(()),
    }
}

const JOURNALS: [&str; 4] = ["none", "stopped", "finished", "deleting"];
const NOTES: [&str; 3] = ["as it was", "gone", "damaged"];
const FOLDERS: [&str; 6] = [
    "both",
    "old away",
    "new away",
    "neither",
    "other disk at old",
    "other disk at new",
];

/// The table of one direction, a line for each state.
fn table(from: &str, to: &str) -> String {
    let mut out = String::new();
    for journal in JOURNALS {
        for note in NOTES {
            for folders in FOLDERS {
                let (o, n) = match folders {
                    "both" => ("", ""),
                    "old away" => ("away", ""),
                    "new away" => ("", "away"),
                    "neither" => ("away", "away"),
                    "other disk at old" => ("other", ""),
                    _ => ("", "other"),
                };
                // The home does not go away.
                if (from == "home" && !o.is_empty()) || (to == "home" && !n.is_empty()) {
                    continue;
                }
                let w = World::new();
                let target = (to != "home").then_some(to);
                if from != "home" {
                    assert_eq!(go(&w, Some(from), None), "moved");
                    assert_eq!(press(&w, "delete-old"), "deleted");
                }
                match journal {
                    "none" => {}
                    "stopped" => {
                        assert_eq!(go(&w, target, Some(&stop_after(3))), "stops: write");
                    }
                    _ => assert_eq!(go(&w, target, None), "moved"),
                }
                if journal == "deleting" {
                    delete_half_of_the_old(&w);
                }
                let file = w.home().join("models-folder.json");
                match note {
                    "gone" => {
                        if std::fs::remove_file(&file).is_err() {
                            continue; // the same as the line above
                        }
                    }
                    "damaged" => std::fs::write(&file, [0u8; 40]).unwrap(),
                    _ => {}
                }
                for (d, how) in [(from, o), (to, n)] {
                    if !how.is_empty() {
                        w.unplug(d, how == "other");
                    }
                }
                let state = format!("{from} to {to} | {journal} | note {note} | {folders}");
                let seen = seen(&w);
                let was = w.snap();
                let mut said = Vec::new();
                for b in [
                    format!("move {to}"),
                    format!("move {from}"),
                    format!("use {to}"),
                    format!("use {from}"),
                    "delete-copy".into(),
                    "delete-old".into(),
                    "keep".into(),
                    "usual".into(),
                    "uninstall".into(),
                ] {
                    if b == "use home" {
                        continue;
                    }
                    said.push(format!("{b}: {}", pressed(&w, &b, &state)));
                    w.restore(&was);
                }
                out += &format!("{state} | {seen} | {}\n", said.join("; "));
            }
        }
    }
    out
}

/// What Settings shows.
fn seen(w: &World) -> String {
    let s = ovs_core::models::folder_routes::status_of(&w.home());
    let left = match s["left"]["state"].as_str() {
        None => "nothing left".to_string(),
        Some(x) if s["left"]["there"] == false => format!("{x} left, away"),
        Some(x) => format!("{x} left"),
    };
    let there = if s["there"] == true { "there" } else { "away" };
    format!("models {there}, {left}")
}

/// The lines of `model_states.txt` for this direction. `OVS_WRITE_STATES=1` writes them anew.
fn as_written(from: &str, to: &str) {
    let now = table(from, to);
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/model_states")
        .join(format!("{from}-{to}.txt"));
    if std::env::var_os("OVS_WRITE_STATES").is_some() {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &now).unwrap();
        return;
    }
    let was = std::fs::read_to_string(&file)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    for (a, b) in now.lines().zip(was.lines()) {
        assert_eq!(a, b);
    }
    assert_eq!(now.lines().count(), was.lines().count());
}

#[test]
fn every_state_and_button_from_the_home_to_a_drive() {
    as_written("home", "E");
}
#[test]
fn every_state_and_button_from_a_drive_to_another() {
    as_written("E", "F");
}
#[test]
fn every_state_and_button_from_a_drive_to_the_home() {
    as_written("E", "home");
}

/// Histories nobody thought of. A failing one names its seed and every step.
#[test]
fn no_history_of_moves_crashes_and_drives_loses_a_file() {
    for seed in 0..300 {
        let mut r = fastrand::Rng::with_seed(seed);
        let mut w = World::new();
        let mut told = format!("seed {seed}");
        for _ in 0..18 {
            let d = if r.bool() { "E" } else { "F" };
            let step = match r.u8(0..20) {
                0..=2 => format!("move {d}"),
                3 => "move home".into(),
                4 => format!("use {d}"),
                5 => "usual".into(),
                6 | 7 => "delete-old".into(),
                8 | 9 => "delete-copy".into(),
                10 => "keep".into(),
                11 | 12 => "crash".into(),
                13 | 14 => "drive".into(),
                15 => "other".into(),
                16 => "half".into(),
                17 => "install".into(),
                18 => "write".into(),
                _ => "note".into(),
            };
            told += &format!(", {step}");
            match step.as_str() {
                "crash" => {
                    let n = std::sync::atomic::AtomicI32::new(r.i32(1..40));
                    let die = |_: Step<'_>| {
                        if n.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                            std::panic::resume_unwind(Box::new("ended"));
                        }
                        Ok(())
                    };
                    let to = r.bool().then_some(d);
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        go(&w, to, Some(&die))
                    }));
                    told += &format!(" to {to:?}");
                }
                "drive" | "other" => {
                    told += d;
                    if w.t.path().join("store").join(d).exists() {
                        w.plug(d);
                    } else {
                        w.unplug(d, step == "other");
                    }
                }
                "half" => {
                    let there = |j: &folder_move::Journal| match &j.from {
                        None => true,
                        Some(f) => w.plugged(if *f == w.folder("E") { "E" } else { "F" }),
                    };
                    if let Left::Old(j) = folder_move::left(&w.home())
                        && w.used().is_some()
                        && there(&j)
                    {
                        // As far as Delete old came before the power went: it began at the front.
                        let was = std::fs::read(w.home().join("models-move.json")).unwrap();
                        let (held, _) = folder::use_in(&w.home()).unwrap();
                        let before = w.snap();
                        let _ = folder_move::delete_old(&w.home(), &held);
                        // Half of what went is back.
                        let now = w.snap();
                        for (k, v) in before.iter().filter(|(k, _)| !now.contains_key(*k)) {
                            if k.ends_with("ovs-models.json") || r.bool() {
                                let p = w.t.path().join(k);
                                put(&p, &v.0);
                                let f = std::fs::File::options().write(true).open(&p).unwrap();
                                f.set_modified(v.1).unwrap();
                            }
                        }
                        std::fs::write(w.home().join("models-move.json"), was).unwrap();
                    }
                }
                "install" => {
                    if w.used().is_some() {
                        w.install();
                    }
                }
                "write" => {
                    // A file of the same size and other bytes: a model's newer version.
                    if w.used().is_some() {
                        let l = folder::place(&w.home()).layout(&w.home());
                        let rel = "hf/hub/models--o--m1/refs/main".to_string();
                        let p = l.of(&rel).unwrap();
                        if p.exists() {
                            let bytes = vec![r.u8(100..); 40];
                            put(&p, &bytes);
                            w.all.insert(rel, bytes);
                        }
                    }
                }
                "note" => {
                    let f = w.home().join("models-folder.json");
                    if f.exists() && r.bool() {
                        told += " damaged";
                        std::fs::write(f, [0u8; 40]).unwrap();
                    } else {
                        let _ = std::fs::remove_file(f);
                    }
                }
                b => told += &format!(": {}", pressed(&w, b, &told)),
            }
            w.nothing_lost(&told);
        }
    }
}
