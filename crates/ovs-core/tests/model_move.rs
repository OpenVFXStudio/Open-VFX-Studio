//! Moving the folder with the downloaded models (Open-VFX-Studio-dev specs/2026-12-23-0.2.0-additions-design.md §3): however and
//! wherever it stops, the folder in use is whole and stays in use. Small made files in temporary folders.
use crate::common;

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use common::*;
use ovs_core::models::folder::{self, Alone, Layout, Place};
use ovs_core::models::folder_look::{Drive, Look, Pc, Refusal, look};
use ovs_core::models::folder_move::{self, Left, Move, Moved, NotDeleted, Step, Stop};
use serde_json::json;

const REPO: &str = "models/hf/hub/models--org--name";

/// Every file below `dir` with its bytes.
pub fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                walk(root, &p, out);
            } else {
                let rel = p
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, std::fs::read(&p).unwrap_or_default());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

pub fn put(p: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

/// A home with one model (a large file, a small one, an empty one), its marker and an add-on; beside them what does
/// not move.
pub fn home() -> Tmp {
    let t = Tmp::new("ovs-이동 home-");
    let h = t.path();
    let big: Vec<u8> = (0..9_000_000u32).map(|i| (i * 7 + i / 251) as u8).collect();
    put(&h.join(REPO).join("snapshots/abc/model.safetensors"), &big);
    put(&h.join(REPO).join("snapshots/abc/config.json"), b"{}");
    put(&h.join(REPO).join("refs/main"), b"abc");
    put(&h.join(REPO).join(".no_exist/abc/none"), b"");
    put(&h.join("models/installed/name.json"), b"{\"id\":\"name\"}");
    put(
        &h.join("addons/lora/addon.json"),
        b"{\"source\":\"huggingface\"}",
    );
    put(&h.join("addons/lora/lora.safetensors"), &[5; 3000]);
    put(&h.join("models/recipes/name/recipe.json"), b"mine");
    put(&h.join("envs/name/pyvenv.cfg"), b"home = x");
    t
}

fn downloads(all: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, Vec<u8>> {
    all.iter()
        .filter_map(|(k, v)| {
            let part = |from: &str, to: &str| k.strip_prefix(from).map(|r| format!("{to}{r}"));
            let k = part("models/hf/", "hf/")
                .or_else(|| part("models/installed/", "installed/"))
                .or_else(|| part("addons/", "addons/"))?;
            Some((k, v.clone()))
        })
        .collect()
}

/// The models moved to `to`, the old folder still there.
pub fn moved(home: &Path, to: &Path) {
    run(home, Some(to), None).unwrap();
}

/// They come back to the usual place, which is empty.
pub fn moved_home(home: &Path) {
    run(home, None, None).unwrap();
}

pub type Hook<'a> = &'a (dyn Fn(Step<'_>) -> io::Result<()> + Sync);

fn alone(home: &Path) -> Alone {
    folder::alone(home)
        .unwrap()
        .expect("nobody uses the models")
}

pub fn run(home: &Path, to: Option<&Path>, hook: Option<Hook<'_>>) -> Result<Moved, Stop> {
    Move {
        home,
        to,
        cancelled: &|| false,
        said: &|_, _| {},
        hook,
    }
    .run(&alone(home))
}

/// Stops a move once every file is there.
fn at_the_end(s: Step<'_>) -> io::Result<()> {
    match s {
        Step::Compared => Err(io::Error::other("stop")),
        _ => Ok(()),
    }
}

fn at_once(_: Step<'_>) -> io::Result<()> {
    Err(io::Error::other("stop"))
}

/// The folder in use still holds everything, and OVS uses it.
fn whole(home: &Path, was: &BTreeMap<String, Vec<u8>>) {
    let place = folder::place(home);
    assert!(place.there(), "{place:?}");
    let l = place.layout(home);
    let mut now = BTreeMap::new();
    for (name, dir) in l.parts() {
        for (k, v) in files(dir) {
            now.insert(format!("{name}/{k}"), v);
        }
    }
    let was = downloads(was);
    assert_eq!(
        now.keys().collect::<Vec<_>>(),
        was.keys().collect::<Vec<_>>()
    );
    assert!(now == was, "a file's bytes changed");
    assert!(folder::use_in(home).is_ok());
}

#[test]
fn everything_is_copied_then_used_there_and_the_old_folder_goes_only_when_asked() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    let was = files(h.path());
    let seen = AtomicU64::new(0);
    let r = Move {
        home: h.path(),
        to: Some(&to),
        cancelled: &|| false,
        said: &|d, all| {
            assert!(d <= all);
            assert!(d >= seen.swap(d, Ordering::SeqCst));
        },
        hook: None,
    }
    .run(&alone(h.path()))
    .unwrap();
    assert_eq!(r.files, 7);
    assert_eq!(seen.load(Ordering::SeqCst), r.bytes * 2);
    assert_eq!(folder::place(h.path()).folder(), Some(to.as_path()));
    whole(h.path(), &was);
    // The old folder is untouched until the person says so.
    let mut now = files(h.path());
    now.retain(|k, _| was.contains_key(k));
    assert!(now == was);
    assert!(matches!(folder_move::left(h.path()), Left::Old(_)));

    let (held, _) = folder::use_in(h.path()).unwrap();
    let d = folder_move::delete_old(h.path(), &held).unwrap();
    assert_eq!((d.files, d.bytes, d.kept.len()), (7, r.bytes, 0));
    assert!(!h.path().join("models/hf").exists());
    assert!(!h.path().join("addons").exists());
    assert!(h.path().join("models/recipes/name/recipe.json").is_file());
    assert!(h.path().join("envs/name/pyvenv.cfg").is_file());
    whole(h.path(), &was);
    assert_eq!(folder_move::left(h.path()), Left::Nothing);
    assert_eq!(
        folder_move::delete_old(h.path(), &held),
        Err(NotDeleted::Nothing)
    );
    drop(held);

    // And back to the usual place.
    run(h.path(), None, None).unwrap();
    assert_eq!(folder::place(h.path()), Place::Usual);
    whole(h.path(), &was);
    let (held, _) = folder::use_in(h.path()).unwrap();
    assert_eq!(folder_move::delete_old(h.path(), &held).unwrap().files, 7);
    assert!(!to.exists(), "{:?}", files(&to).keys());
    whole(h.path(), &was);
}

/// Every step of a move, by name.
fn steps() -> Vec<String> {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let all = std::sync::Mutex::new(Vec::new());
    let see = |s: Step<'_>| {
        all.lock().unwrap().push(format!("{s:?}"));
        Ok(())
    };
    run(h.path(), Some(&t.path().join("ovs-models")), Some(&see)).unwrap();
    all.into_inner().unwrap()
}

#[test]
fn ended_at_any_step_ovs_goes_on_with_the_old_folder_and_the_move_can_go_on() {
    let steps = steps();
    assert!(steps.len() > 20, "{steps:?}");
    for (i, name) in steps.iter().enumerate() {
        let h = home();
        let t = Tmp::new("ovs-new-");
        let to = t.path().join("ovs-models");
        let was = files(h.path());
        let n = AtomicU64::new(0);
        // As when the process is ended: nothing after this step runs, nothing is tidied up.
        let die = |_: Step<'_>| {
            if n.fetch_add(1, Ordering::SeqCst) == i as u64 {
                std::panic::resume_unwind(Box::new("ended"));
            }
            Ok(())
        };
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(h.path(), Some(&to), Some(&die))
        }));
        assert!(r.is_err(), "{name}");
        whole(h.path(), &was);
        let switched = name == "Switched";
        assert_eq!(
            folder::place(h.path()).folder().is_some(),
            switched,
            "{name}"
        );
        match folder_move::left(h.path()) {
            Left::Copy(j) => assert!(!switched && j.why.is_none(), "{name}"),
            Left::Old(_) => assert!(switched, "{name}"),
            // Whole, only the note was not written: the folder is offered as it is.
            Left::Nothing => {
                assert_eq!(name, "Marked", "the half copy is forgotten");
                let l = look(h.path(), Some(&to), &pc(&drive(1 << 40))).unwrap();
                assert!(l.holds.is_some());
                folder_move::adopt(h.path(), &to, &alone(h.path())).unwrap();
                whole(h.path(), &was);
                assert!(matches!(folder_move::left(h.path()), Left::Old(_)));
                continue;
            }
        }
        if switched {
            continue;
        }
        // Every other one is deleted instead: the old folder is not touched by that either.
        if i % 2 == 0 {
            let (held, _) = folder::use_in(h.path()).unwrap();
            let d = folder_move::delete_copy(h.path(), &held).unwrap();
            assert!(d.kept.is_empty(), "{name}: {d:?}");
            assert!(!to.exists(), "{name}: {:?}", files(&to).keys());
            whole(h.path(), &was);
        }
        run(h.path(), Some(&to), None).unwrap();
        assert_eq!(folder::place(h.path()).folder(), Some(to.as_path()));
        whole(h.path(), &was);
        assert!(!files(&to).keys().any(|k| k.ends_with(".ovs-part")));
    }
}

#[test]
fn a_full_or_failing_drive_at_any_step_leaves_the_old_folder_in_use() {
    let kinds = [
        (io::ErrorKind::StorageFull, "full"),
        (io::ErrorKind::Other, "write"),
    ];
    let steps = [
        "Began",
        "Writing(\"hf",
        "Written(\"addons",
        "Named(\"hf",
        "Compared",
        "Marked",
    ];
    for (kind, code) in kinds {
        for at in steps {
            let h = home();
            let t = Tmp::new("ovs-new-");
            let to = t.path().join("ovs-models");
            let was = files(h.path());
            let fail = |s: Step<'_>| {
                if format!("{s:?}").starts_with(at) {
                    return Err(io::Error::new(kind, "made up"));
                }
                Ok(())
            };
            let e = run(h.path(), Some(&to), Some(&fail)).unwrap_err();
            assert_eq!(e.code(), code, "{at}: {e}");
            assert_eq!(folder::place(h.path()), Place::Usual, "{at}");
            whole(h.path(), &was);
            let Left::Copy(j) = folder_move::left(h.path()) else {
                panic!("{at}");
            };
            assert_eq!(j.why.as_deref(), Some(code));
            run(h.path(), Some(&to), None).unwrap();
            whole(h.path(), &was);
        }
    }
}

#[test]
fn a_flush_that_fails_stops_the_move() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let was = files(h.path());
    let w = ovs_disk::watch::Watch::below(t.path());
    w.fail_flushes(|p| p.to_string_lossy().contains("lora.safetensors"));
    let e = run(h.path(), Some(&t.path().join("ovs-models")), None).unwrap_err();
    assert_eq!(e.code(), "write", "{e}");
    whole(h.path(), &was);
}

#[test]
fn each_file_and_the_note_are_on_the_disk_before_they_get_their_names() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    let (a, b) = (
        ovs_disk::watch::Watch::below(t.path()),
        ovs_disk::watch::Watch::below(h.path()),
    );
    run(h.path(), Some(&to), None).unwrap();
    for f in files(&to).keys() {
        let p = f.split('/').fold(to.clone(), |p, s| p.join(s));
        assert!(a.flushed_then_renamed(&p), "{f}");
    }
    assert!(b.flushed_then_renamed(&h.path().join("models-folder.json")));
}

#[test]
fn a_copy_that_is_not_the_same_is_never_used() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    let was = files(h.path());
    // One byte wrong on the new disk, the size right.
    let spoil = |s: Step<'_>| {
        if let Step::Written(f) = s
            && f.ends_with("model.safetensors")
        {
            let p = Layout::at(&to).of(&format!("{f}.ovs-part")).unwrap();
            let mut b = std::fs::read(&p).unwrap();
            b[4_500_000] ^= 1;
            std::fs::write(&p, b).unwrap();
        }
        Ok(())
    };
    let e = run(h.path(), Some(&to), Some(&spoil)).unwrap_err();
    assert_eq!(e.code(), "differs", "{e}");
    whole(h.path(), &was);
    // The same after it had its name, found by the next try.
    run(h.path(), Some(&to), Some(&at_the_end)).unwrap_err();
    let p = to.join("hf/hub/models--org--name/snapshots/abc/model.safetensors");
    let mut b = std::fs::read(&p).unwrap();
    b[10] ^= 1;
    std::fs::write(&p, &b).unwrap();
    assert_eq!(
        run(h.path(), Some(&to), None).unwrap_err().code(),
        "differs"
    );
    assert_eq!(folder::place(h.path()), Place::Usual);
    // Nobody knows which of the two is right: the other one stays, and is named.
    let r = run(h.path(), Some(&to), None).unwrap();
    let other = p.with_file_name("model.safetensors.ovs-aside1");
    let named: Vec<_> = r.others.iter().filter_map(|p| p.file_name()).collect();
    assert_eq!(named, [other.file_name().unwrap()]);
    assert!(std::fs::read(&other).unwrap() == b);
    std::fs::remove_file(&other).unwrap();
    whole(h.path(), &was);
}

/// The file in use went bad after it was copied, or is shorter now: the good copy is not lost by going on.
#[test]
fn going_on_never_deletes_the_better_of_two() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    run(h.path(), Some(&to), Some(&at_the_end)).unwrap_err();
    let repo = h.path().join(REPO);
    std::fs::write(repo.join("refs/main"), b"\0\0\0").unwrap();
    std::fs::write(repo.join("snapshots/abc/config.json"), b"").unwrap();
    let stop = run(h.path(), Some(&to), None).unwrap_err();
    assert_eq!(stop.code(), "differs");
    // Stopped once more on the way, and to the end.
    run(h.path(), Some(&to), Some(&at_the_end)).unwrap_err();
    let r = run(h.path(), Some(&to), None).unwrap();
    let new = to.join("hf/hub/models--org--name");
    let read = |p: &str| std::fs::read(new.join(p)).unwrap();
    assert_eq!(read("refs/main"), b"\0\0\0");
    assert_eq!(read("refs/main.ovs-aside1"), b"abc");
    assert_eq!(read("snapshots/abc/config.json"), b"");
    assert_eq!(read("snapshots/abc/config.json.ovs-aside1"), b"{}");
    assert_eq!(r.others.len(), 2, "{:?}", r.others);
    // They go along with the next move.
    let (held, _) = folder::use_in(h.path()).unwrap();
    folder_move::delete_old(h.path(), &held).unwrap();
    drop(held);
    run(h.path(), None, None).unwrap();
    assert_eq!(
        std::fs::read(repo.join("refs/main.ovs-aside1")).unwrap(),
        b"abc"
    );
}

#[test]
fn a_file_that_changes_comes_or_goes_meanwhile_stops_the_move() {
    fn written(h: &Path) {
        // Copied already: only the second look at the old folder can see it.
        std::fs::write(h.join("addons/lora/addon.json"), b"[]").unwrap();
    }
    fn new(h: &Path) {
        std::fs::write(h.join("models/installed/other.json"), b"{}").unwrap();
    }
    fn gone(h: &Path) {
        std::fs::remove_file(h.join(REPO).join("refs/main")).unwrap();
    }
    for (name, change) in [
        ("written", written as fn(&Path)),
        ("new", new),
        ("gone", gone),
    ] {
        let h = home();
        let t = Tmp::new("ovs-new-");
        let once = AtomicBool::new(false);
        let hook = |s: Step<'_>| {
            let last = matches!(s, Step::Named(f) if f.starts_with("installed/"));
            if last && !once.swap(true, Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(20));
                change(h.path());
            }
            Ok(())
        };
        let e = run(h.path(), Some(&t.path().join("ovs-models")), Some(&hook)).unwrap_err();
        assert_eq!(e.code(), "changed", "{name}: {e}");
        assert_eq!(folder::place(h.path()), Place::Usual);
        whole(h.path(), &files(h.path()));
    }
}

#[cfg(windows)]
#[test]
fn a_file_another_program_holds_is_named() {
    use std::os::windows::fs::OpenOptionsExt;
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    let p = h
        .path()
        .join("addons")
        .join("lora")
        .join("lora.safetensors");
    let hold = |share| {
        std::fs::File::options()
            .read(true)
            .share_mode(share)
            .open(&p)
            .unwrap()
    };
    let lock = hold(0);
    let e = run(h.path(), Some(&to), None).unwrap_err();
    assert_eq!((e.code(), e.file()), ("read", Some(p.as_path())), "{e}");
    assert_eq!(folder::place(h.path()), Place::Usual);
    drop(lock);
    // The old one's deletion leaves what is held, and says so.
    run(h.path(), Some(&to), None).unwrap();
    let lock = hold(1);
    let (held, _) = folder::use_in(h.path()).unwrap();
    let d = folder_move::delete_old(h.path(), &held).unwrap();
    assert_eq!(d.kept, vec![p.clone()]);
    drop(lock);
}

#[test]
fn a_drive_that_goes_away_is_said_and_nothing_is_lost() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    let was = files(h.path());
    let pull = |s: Step<'_>| {
        if matches!(s, Step::Named(f) if f.ends_with("config.json")) {
            std::fs::remove_dir_all(&to).unwrap();
            return Err(io::Error::from_raw_os_error(21)); // the device is not ready
        }
        Ok(())
    };
    let e = run(h.path(), Some(&to), Some(&pull)).unwrap_err();
    assert_eq!(e.code(), "gone", "{e}");
    whole(h.path(), &was);
}

#[test]
fn cancelling_stops_it_between_two_parts() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let was = files(h.path());
    let n = AtomicU64::new(0);
    let e = Move {
        home: h.path(),
        to: Some(&t.path().join("ovs-models")),
        cancelled: &|| n.fetch_add(1, Ordering::SeqCst) > 9,
        said: &|_, _| {},
        hook: None,
    }
    .run(&alone(h.path()))
    .unwrap_err();
    assert_eq!(e.code(), "cancelled");
    whole(h.path(), &was);
}

/// A link to a folder, as `mklink /J` makes it (without any rights).
pub fn junction(to: &Path, at: &Path) {
    #[cfg(windows)]
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(at)
        .arg(to)
        .output()
        .is_ok_and(|o| o.status.success());
    #[cfg(not(windows))]
    let made = std::os::unix::fs::symlink(to, at).is_ok();
    assert!(made, "no link at {at:?}");
}

#[test]
fn no_link_out_of_the_folder_is_followed() {
    let outside = Tmp::new("ovs-outside-");
    put(&outside.path().join("photo.jpg"), b"mine");
    // In the folder: the move does not begin, and says which.
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    let snaps = h
        .path()
        .join("models")
        .join("hf")
        .join("hub")
        .join("models--org--name")
        .join("snapshots");
    let link = snaps.join("other");
    junction(outside.path(), &link);
    let e = run(h.path(), Some(&to), None).unwrap_err();
    assert_eq!((e.code(), e.file()), ("leads", Some(link.as_path())));
    assert!(!to.exists());
    std::fs::remove_dir(&link)
        .or_else(|_| std::fs::remove_file(&link))
        .unwrap();

    // Put there after the move, in place of a folder of the old one: what it leads to is not deleted.
    run(h.path(), Some(&to), None).unwrap();
    let lora = h.path().join("addons").join("lora");
    std::fs::rename(&lora, outside.path().join("lora")).unwrap();
    junction(&outside.path().join("lora"), &lora);
    let (held, _) = folder::use_in(h.path()).unwrap();
    folder_move::delete_old(h.path(), &held).unwrap();
    assert!(outside.path().join("lora/lora.safetensors").is_file());
    assert_eq!(
        std::fs::read(outside.path().join("photo.jpg")).unwrap(),
        b"mine"
    );
}

#[test]
fn an_old_folder_that_leads_to_the_new_one_is_not_deleted() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    let was = files(h.path());
    run(h.path(), Some(&to), None).unwrap();
    // The person put a link in the old place, for another program.
    let hf = h.path().join("models").join("hf");
    std::fs::rename(&hf, h.path().join("models").join("hf-before")).unwrap();
    junction(&to.join("hf"), &hf);
    let (held, _) = folder::use_in(h.path()).unwrap();
    assert_eq!(
        folder_move::delete_old(h.path(), &held),
        Err(NotDeleted::Same)
    );
    whole(h.path(), &was);
}

#[test]
fn files_ovs_did_not_put_there_stay_and_are_named() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    let at = |rel: &str| {
        rel.split('/')
            .fold(h.path().to_path_buf(), |p, s| p.join(s))
    };
    let mine = [
        at("models/hf/token"),
        at("models/hf/hub/my notes.txt"),
        at(REPO).join("backup"),
        at("addons/my loras"),
    ];
    put(&mine[0], b"hf_secret");
    put(&mine[1], b"notes");
    put(&mine[2].join("a.safetensors"), b"a");
    put(&mine[3].join("b.safetensors"), b"b");
    let mut r = run(h.path(), Some(&to), None).unwrap();
    r.others.sort();
    let mut want = mine.to_vec();
    want.sort();
    assert_eq!(r.others, want);
    let (held, _) = folder::use_in(h.path()).unwrap();
    // One of the old files was changed since: that one stays too.
    let changed = at("models/installed/name.json");
    std::fs::write(&changed, b"{\"id\":\"mine now\"}").unwrap();
    let d = folder_move::delete_old(h.path(), &held).unwrap();
    want.push(changed.clone());
    want.sort();
    assert_eq!(d.kept, want);
    assert!(mine[2].join("a.safetensors").is_file() && mine[3].join("b.safetensors").is_file());
    assert!(changed.is_file() && mine[0].is_file() && mine[1].is_file());
    let new = files(&to);
    assert!(
        !new.keys()
            .any(|k| k.contains("token") || k.contains("notes"))
    );
}

#[test]
fn an_old_file_whose_copy_is_gone_is_the_last_one_and_stays() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    run(h.path(), Some(&to), None).unwrap();
    std::fs::remove_file(to.join("addons/lora/lora.safetensors")).unwrap();
    let (held, _) = folder::use_in(h.path()).unwrap();
    let d = folder_move::delete_old(h.path(), &held).unwrap();
    let last = h.path().join("addons").join("lora");
    assert_eq!(d.kept, vec![last.join("lora.safetensors")]);
    // And with the whole drive gone nothing is deleted at all.
    let h = home();
    let was = files(h.path());
    run(h.path(), Some(&t.path().join("two")), None).unwrap();
    let (held, _) = folder::use_in(h.path()).unwrap();
    std::fs::remove_dir_all(t.path().join("two")).unwrap();
    assert!(folder_move::delete_old(h.path(), &held).is_err());
    let mut now = files(h.path());
    now.retain(|k, _| was.contains_key(k));
    assert!(now == was);
}

#[test]
fn links_inside_the_cache_come_along() {
    let h = home();
    let repo = h.path().join(REPO);
    put(&repo.join("blobs/123"), b"weights");
    let at = repo.join("snapshots/abc/linked.bin");
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file("..\\..\\blobs\\123", &at);
    #[cfg(not(windows))]
    let made = std::os::unix::fs::symlink("../../blobs/123", &at);
    if made.is_err() {
        eprintln!("skipped: Windows makes links only with developer mode or as administrator");
        return;
    }
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    run(h.path(), Some(&to), None).unwrap();
    let new = to.join("hf/hub/models--org--name/snapshots/abc/linked.bin");
    assert_eq!(std::fs::read(&new).unwrap(), b"weights");
    assert!(std::fs::symlink_metadata(&new).unwrap().is_symlink());
    let (held, _) = folder::use_in(h.path()).unwrap();
    let d = folder_move::delete_old(h.path(), &held).unwrap();
    assert!(d.kept.is_empty(), "{d:?}");
    assert!(!repo.exists());
}

fn link_file(to: &str, at: &Path) -> io::Result<()> {
    std::fs::create_dir_all(at.parent().unwrap())?;
    // Windows takes no `/` in a link.
    let to: PathBuf = to.split('/').collect();
    #[cfg(windows)]
    return std::os::windows::fs::symlink_file(to, at);
    #[cfg(not(windows))]
    return std::os::unix::fs::symlink(to, at);
}

/// Puts `bytes` where OVS 0.2.0 let the download library put large files: once for all repositories in
/// `hub/blobs/<2 letters>/<hash>`, with a link there in the repository's own `blobs` and one to that in the snapshot.
/// → the file; an error where links cannot be made.
pub fn in_store(hub: &Path, repo: &str, snapshot: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let hash = crate::models::sha(bytes);
    let file = hub.join("blobs").join(&hash[..2]).join(&hash);
    let root = hub.join(repo);
    link_file(
        &format!("../../blobs/{}/{hash}", &hash[..2]),
        &root.join("blobs").join(&hash),
    )?;
    let up = "../".repeat(snapshot.split('/').count());
    link_file(
        &format!("{up}blobs/{hash}"),
        &root.join("snapshots").join(snapshot),
    )?;
    put(&file, bytes);
    put(&file.with_extension("refs"), b"a list");
    put(&file.with_extension("lock"), b"");
    put(&hub.join("blobs/.huggingface-shared-blobs"), b"1");
    Ok(file)
}

/// A model OVS 0.2.0 installed where links can be made: its large files are in the store beside the repositories.
#[test]
fn what_the_cache_keeps_for_all_repositories_comes_along() {
    let h = home();
    let hub = h.path().join("models/hf/hub");
    let two = "models--org--two";
    for repo in ["models--org--name", two] {
        if in_store(&hub, repo, "abc/deep/linked.bin", b"weights").is_err() {
            eprintln!("skipped: Windows makes links only with developer mode or as administrator");
            return;
        }
    }
    let real = |hub: &Path| {
        let links = |p: &Path| std::fs::symlink_metadata(p).unwrap().is_symlink();
        let all = files(hub).into_iter();
        all.filter(|(k, v)| v == b"weights" && !links(&hub.join(k)))
            .count()
    };
    let was = files(h.path());
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    for (to, new) in [(Some(to.as_path()), to.join("hf/hub")), (None, hub.clone())] {
        let old = folder::place(h.path()).layout(h.path()).hf;
        let r = run(h.path(), to, None).unwrap();
        assert!(r.others.is_empty(), "{r:?}");
        whole(h.path(), &was);
        assert_eq!(real(&new), 1, "once on the disk");
        let (held, _) = folder::use_in(h.path()).unwrap();
        let d = folder_move::delete_old(h.path(), &held).unwrap();
        assert!(d.kept.is_empty(), "{d:?}");
        assert!(!old.exists(), "the old place still holds some of it");
        whole(h.path(), &was);
    }
    // What is no part of the store is not OVS's.
    put(&hub.join("blobs/my notes/one.txt"), b"mine");
    put(&hub.join("blobs/ab/two.txt"), b"mine");
    let r = run(h.path(), Some(&to), None).unwrap();
    assert_eq!(r.others.len(), 2, "{r:?}");
}

/// Another OVS took the folder after it was looked at: its mark is not written over.
#[test]
fn a_new_move_goes_into_no_folder_that_has_a_mark() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    let mark = to.join("ovs-models.json");
    let theirs = br#"{"id":"theirs","home":"C:\\other","whole":true}"#;
    put(&mark, theirs);
    let was = files(h.path());
    let e = run(h.path(), Some(&to), None).unwrap_err();
    assert_eq!(e.code(), "notEmpty");
    assert_eq!(std::fs::read(&mark).unwrap(), theirs);
    assert_eq!(folder::place(h.path()), Place::Usual);
    whole(h.path(), &was);
}

/// Removed from the old folder since: the copy is the only one left, so going on does not delete it. It is a whole
/// add-on, listed and removed there like any other.
#[test]
fn going_on_deletes_no_copy_whose_file_is_gone() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    run(h.path(), Some(&to), Some(&at_the_end)).unwrap_err();
    let copied = files(&to.join("addons"));
    assert_eq!(copied.len(), 2);
    std::fs::remove_dir_all(h.path().join("addons/lora")).unwrap();
    // Also when it stops once more.
    run(h.path(), Some(&to), Some(&at_the_end)).unwrap_err();
    let r = run(h.path(), Some(&to), None).unwrap();
    assert_eq!(files(&to.join("addons")), copied);
    assert_eq!(r.others.len(), 2, "and says so: {:?}", r.others);
}

/// Half an add-on or model must not look like an installed one: what says so is copied last.
#[test]
fn what_says_that_a_model_is_installed_is_copied_last() {
    let named: Vec<String> = steps()
        .into_iter()
        .filter_map(|s| Some(s.strip_prefix("Named(\"")?.strip_suffix("\")")?.to_string()))
        .collect();
    assert_eq!(
        named[named.len() - 2..],
        ["addons/lora/addon.json", "installed/name.json"]
    );
}

/// The way that lost everything: done, never answered, the drive away, back to the usual folder, the drive back.
#[test]
fn a_finished_move_is_never_taken_for_a_stopped_copy() {
    for half in [false, true] {
        let h = home();
        let t = Tmp::new("ovs-new-");
        let to = t.path().join("ovs-models");
        run(h.path(), Some(&to), None).unwrap();
        if half {
            // The power went during Delete old.
            std::fs::remove_dir_all(h.path().join(REPO)).unwrap();
        }
        let away = t.path().join("away");
        std::fs::rename(&to, &away).unwrap();
        folder_move::go_usual(h.path(), &alone(h.path())).unwrap();
        assert_eq!(folder_move::left(h.path()), Left::Nothing);
        std::fs::rename(&away, &to).unwrap();
        assert_eq!(folder_move::left(h.path()), Left::Nothing);
        let was = files(&to);
        let (held, _) = folder::use_in(h.path()).unwrap();
        assert_eq!(
            folder_move::delete_copy(h.path(), &held),
            Err(NotDeleted::Nothing)
        );
        drop(held);
        assert_eq!(
            run(h.path(), Some(&to), None).unwrap_err().code(),
            "notEmpty"
        );
        assert!(files(&to) == was);
        // Chosen again, it is used as it is.
        let l = look(h.path(), Some(t.path()), &pc(&drive(1 << 40))).unwrap();
        assert!(l.holds.is_some() && !l.resumes);

        // The same with the note lost some other way: the folder itself says that it is whole.
        let h = home();
        let to = t.path().join("two");
        run(h.path(), Some(&to), None).unwrap();
        std::fs::remove_file(h.path().join("models-folder.json")).unwrap();
        assert_eq!(folder_move::left(h.path()), Left::Nothing);
    }
}

/// Another disk with somebody's models that has the letter now.
fn other_disk(at: &Path, names: &[&str]) -> BTreeMap<String, Vec<u8>> {
    let mark = json!({"id": "theirs", "home": at.join("their home"), "whole": true});
    put(&at.join("ovs-models.json"), mark.to_string().as_bytes());
    for n in names {
        put(&at.join(n), b"theirs");
    }
    files(at)
}

#[test]
fn a_stopped_move_goes_on_only_into_its_own_folder() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    let was = files(h.path());
    run(h.path(), Some(&to), Some(&at_the_end)).unwrap_err();
    let away = t.path().join("away");
    std::fs::rename(&to, &away).unwrap();
    // A file of a name in the list that is no longer wanted: it would have been cleaned up.
    let theirs = other_disk(&to, &["hf/hub/models--org--name/refs/main"]);
    std::fs::remove_file(h.path().join(REPO).join("refs/main")).unwrap();
    assert_eq!(run(h.path(), Some(&to), None).unwrap_err().code(), "gone");
    assert_eq!(files(&to), theirs);
    let (held, _) = folder::use_in(h.path()).unwrap();
    let d = folder_move::delete_copy(h.path(), &held).unwrap();
    assert!(d.away && d.files == 0, "{d:?}");
    assert_eq!(files(&to), theirs);
    drop(held);
    // It is remembered, and goes on once its own drive is back.
    std::fs::remove_dir_all(&to).unwrap();
    assert!(matches!(folder_move::left(h.path()), Left::Copy(_)));
    std::fs::rename(&away, &to).unwrap();
    put(&h.path().join(REPO).join("refs/main"), b"abc");
    run(h.path(), Some(&to), None).unwrap();
    whole(h.path(), &was);
}

#[test]
fn an_old_folder_that_is_away_is_remembered_and_another_disk_is_not_touched() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let (one, two) = (t.path().join("one"), t.path().join("two"));
    run(h.path(), Some(&one), None).unwrap();
    folder_move::keep_left(h.path()).unwrap();
    run(h.path(), Some(&two), None).unwrap();
    let away = t.path().join("away");
    std::fs::rename(&one, &away).unwrap();
    let (held, _) = folder::use_in(h.path()).unwrap();
    let gone = |d: folder_move::Deleted| {
        assert!(d.away && d.files == 0 && d.kept.is_empty(), "{d:?}");
        assert!(matches!(folder_move::left(h.path()), Left::Old(_)));
    };
    gone(folder_move::delete_old(h.path(), &held).unwrap());
    let theirs = other_disk(&one, &["installed/theirs.json"]);
    gone(folder_move::delete_old(h.path(), &held).unwrap());
    assert_eq!(files(&one), theirs);
    std::fs::remove_dir_all(&one).unwrap();
    std::fs::rename(&away, &one).unwrap();
    let d = folder_move::delete_old(h.path(), &held).unwrap();
    assert_eq!((d.files, d.away, d.kept.len()), (7, false, 0));
    assert!(!one.exists());
    assert_eq!(folder_move::left(h.path()), Left::Nothing);
}

#[test]
fn a_copy_goes_only_while_its_file_is_there_and_the_same() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    run(h.path(), Some(&to), Some(&at_the_end)).unwrap_err();
    // One is gone from the folder in use, one has other bytes, one only another time.
    let lora = h.path().join("addons").join("lora");
    std::fs::remove_file(lora.join("lora.safetensors")).unwrap();
    std::fs::write(h.path().join(REPO).join("refs/main"), b"abd").unwrap();
    std::fs::write(h.path().join(REPO).join("snapshots/abc/config.json"), b"{}").unwrap();
    let (held, _) = folder::use_in(h.path()).unwrap();
    let d = folder_move::delete_copy(h.path(), &held).unwrap();
    let left: Vec<String> = files(&to).into_keys().collect();
    let kept = [
        "addons/lora/lora.safetensors",
        "hf/hub/models--org--name/refs/main",
        "ovs-models.json",
    ];
    assert_eq!(left, kept);
    assert_eq!((d.files, d.kept.len()), (5, 2), "{d:?}");
    drop(held);
    // What stayed may be the last there is of it: the move can go on, and then OVS has it.
    assert!(matches!(folder_move::left(h.path()), Left::Copy(_)));
    let stop = run(h.path(), Some(&to), None).unwrap_err();
    assert_eq!(stop.code(), "differs"); // said once, then put aside
    run(h.path(), Some(&to), None).unwrap();
    assert_eq!(
        std::fs::read(to.join("addons/lora/lora.safetensors")).unwrap(),
        [5; 3000]
    );
}

/// Another OVS (its own home) uses the old folder since, which the first one never answered about.
#[test]
fn an_old_folder_another_home_uses_by_now_is_not_deleted() {
    let (h, b) = (home(), Tmp::new("ovs-home-b-"));
    let t = Tmp::new("ovs-new-");
    let (one, two) = (t.path().join("one"), t.path().join("two"));
    run(h.path(), Some(&one), None).unwrap();
    folder_move::keep_left(h.path()).unwrap();
    run(h.path(), Some(&two), None).unwrap();
    let l = look(b.path(), Some(&one), &pc(&drive(1 << 40))).unwrap();
    assert!(l.holds.is_some());
    folder_move::adopt(b.path(), &one, &alone(b.path())).unwrap();
    let was = files(&one);
    let (held, _) = folder::use_in(h.path()).unwrap();
    let d = folder_move::delete_old(h.path(), &held).unwrap();
    assert!(d.away && d.files == 0, "{d:?}");
    drop(held);
    assert_eq!(files(&one), was);
    // The first one's uninstaller neither.
    ovs_core::models::folder_remove::delete_all(h.path()).unwrap();
    assert_eq!(files(&one), was);
    assert!(folder::use_in(b.path()).is_ok());
    // Chosen again by the home that has it, it keeps its id: what that one remembers of it still fits.
    let mark = || std::fs::read(one.join("ovs-models.json")).unwrap();
    let before = mark();
    folder_move::adopt(b.path(), &one, &alone(b.path())).unwrap();
    assert_eq!(mark(), before);
}

#[test]
fn an_old_file_goes_only_while_its_copy_has_the_same_bytes() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    run(h.path(), Some(&to), None).unwrap();
    // The copy was written again: with the same size but other bytes, and with the same bytes.
    let of = |n: &str| to.join("hf/hub/models--org--name").join(n);
    std::fs::write(of("refs/main"), b"xyz").unwrap();
    std::fs::write(of("snapshots/abc/config.json"), b"{}").unwrap();
    let (held, _) = folder::use_in(h.path()).unwrap();
    let d = folder_move::delete_old(h.path(), &held).unwrap();
    let main = REPO
        .split('/')
        .chain(["refs", "main"])
        .fold(h.path().to_path_buf(), |p, s| p.join(s));
    assert_eq!(d.kept, std::slice::from_ref(&main));
    assert_eq!(std::fs::read(main).unwrap(), b"abc");
}

/// A drive that rounds times (FAT to 2 s): nearly the same time is no proof that nothing was written, nor is none (0).
#[test]
fn rounded_times_do_not_stand_for_the_same_bytes() {
    let none = std::time::UNIX_EPOCH;
    let some = none + std::time::Duration::from_secs(1_797_970_870);
    for (at, copied) in [
        (some, some + std::time::Duration::from_secs(1)),
        (none, none),
    ] {
        let h = home();
        let t = Tmp::new("ovs-new-");
        let to = t.path().join("ovs-models");
        let main = h.path().join(REPO).join("refs/main");
        let set = |p: &Path, at| {
            let f = std::fs::File::options().write(true).open(p).unwrap();
            f.set_modified(at).unwrap();
        };
        set(&main, at);
        run(h.path(), Some(&to), None).unwrap();
        let copy = to.join("hf/hub/models--org--name/refs/main");
        std::fs::write(&copy, b"xyz").unwrap();
        set(&copy, copied);
        let (held, _) = folder::use_in(h.path()).unwrap();
        let d = folder_move::delete_old(h.path(), &held).unwrap();
        assert_eq!(d.kept.len(), 1, "{at:?}: {d:?}");
        assert_eq!(std::fs::read(main).unwrap(), b"abc");
    }
}

#[test]
fn a_new_drive_letter_keeps_the_old_folder_to_answer_about() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let (one, two) = (t.path().join("one"), t.path().join("two"));
    run(h.path(), Some(&one), None).unwrap();
    std::fs::rename(&one, &two).unwrap();
    folder_move::adopt(h.path(), &two, &alone(h.path())).unwrap();
    let (held, _) = folder::use_in(h.path()).unwrap();
    assert!(matches!(folder_move::left(h.path()), Left::Old(_)));
    assert_eq!(folder_move::delete_old(h.path(), &held).unwrap().files, 7);
    drop(held);
    // And a move away from it that stopped goes on from the new letter.
    run(h.path(), None, Some(&at_the_end)).unwrap_err();
    std::fs::rename(&two, &one).unwrap();
    folder_move::adopt(h.path(), &one, &alone(h.path())).unwrap();
    assert!(matches!(folder_move::left(h.path()), Left::Copy(_)));
    run(h.path(), None, None).unwrap();
}

#[test]
fn going_back_half_way_and_then_giving_up_the_drive_does_not_offer_to_delete_it() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let to = t.path().join("ovs-models");
    run(h.path(), Some(&to), None).unwrap();
    let (held, _) = folder::use_in(h.path()).unwrap();
    folder_move::delete_old(h.path(), &held).unwrap();
    drop(held);
    run(h.path(), None, Some(&at_the_end)).unwrap_err();
    folder_move::go_usual(h.path(), &alone(h.path())).unwrap();
    assert_eq!(folder::place(h.path()), Place::Usual);
    assert_eq!(folder_move::left(h.path()), Left::Nothing);
}

pub fn pc(drives: &[Drive]) -> Pc<'_> {
    Pc {
        drives,
        app: None,
        env: &|_| None,
    }
}

pub fn drive(free: u64) -> Vec<Drive> {
    let at = std::env::temp_dir();
    let mount: PathBuf = at.ancestors().last().unwrap().into();
    vec![Drive {
        mount,
        free,
        name: String::new(),
        format: "NTFS".into(),
        spinning: false,
        removable: false,
    }]
}

#[test]
fn a_folder_is_looked_at_before_anything_moves() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let ask = |to: &Path, d: &[Drive]| look(h.path(), Some(to), &pc(d));
    let roomy = drive(1 << 40);
    let l: Look = ask(t.path(), &roomy).unwrap();
    assert!(l.folder.ends_with("ovs-models") && !l.usual && l.slow.is_none() && !l.resumes);
    assert!(l.bytes > 9_000_000 && l.free == 1 << 40);
    assert_eq!(files(t.path()).len(), 0, "looking leaves nothing behind");

    let mut hdd = drive(1 << 40);
    hdd[0].spinning = true;
    assert_eq!(json!(ask(t.path(), &hdd).unwrap())["slow"], "disk");
    assert!(matches!(
        ask(t.path(), &drive(1000)),
        Err(Refusal::NoRoom { free: 1000, .. })
    ));
    assert_eq!(ask(&h.path().join("x"), &roomy), Err(Refusal::InsideHome));
    put(&t.path().join("film/project.json"), b"{}");
    assert_eq!(
        ask(&t.path().join("film/media"), &roomy),
        Err(Refusal::InsideProject)
    );
    std::fs::create_dir_all(t.path().join("OneDrive - Me")).unwrap();
    assert_eq!(
        ask(&t.path().join("OneDrive - Me"), &roomy),
        Err(Refusal::Cloud("OneDrive".into()))
    );
    #[cfg(windows)]
    assert_eq!(
        ask(Path::new(r"\\nas\models"), &roomy),
        Err(Refusal::Network)
    );
    assert_eq!(ask(Path::new("models"), &roomy), Err(Refusal::NotAFolder));
    assert_eq!(look(h.path(), None, &pc(&roomy)), Err(Refusal::Same));
    put(&t.path().join("full/ovs-models/photo.jpg"), b"x");
    assert!(matches!(
        ask(&t.path().join("full"), &roomy),
        Err(Refusal::NotEmpty(p)) if p.ends_with("photo.jpg")
    ));
    if cfg!(windows) {
        let deep = t.path().join("a".repeat(100)).join("b".repeat(80));
        assert_eq!(ask(&deep, &roomy), Err(Refusal::TooLong));
    }
    let app = Pc {
        app: Some(l.folder.parent().unwrap().to_path_buf()),
        ..pc(&roomy)
    };
    assert_eq!(
        look(h.path(), Some(&t.path().join("prog")), &app),
        Err(Refusal::InsideApp)
    );
    // An earlier move is settled first; the same one goes on.
    let to = l.folder;
    run(h.path(), Some(&to), Some(&at_once)).unwrap_err();
    assert!(ask(t.path(), &roomy).unwrap().resumes);
    let e = ask(&t.path().join("elsewhere"), &roomy).unwrap_err();
    assert_eq!(e.code(), "MoveUnsettled");
    run(h.path(), Some(&to), None).unwrap();
    assert_eq!(ask(t.path(), &roomy), Err(Refusal::Same));
    let e = look(h.path(), None, &pc(&roomy)).unwrap_err();
    assert_eq!(e.code(), "MoveUnsettled");
}

#[test]
fn a_folder_that_holds_ovs_models_is_used_without_copying() {
    let h = home();
    let t = Tmp::new("ovs-new-");
    let little = drive(1000);
    let to = look(h.path(), Some(t.path()), &pc(&drive(1 << 40)))
        .unwrap()
        .folder;
    run(h.path(), Some(&to), None).unwrap();
    // The program was removed and set up again: a new home that knows nothing.
    let new = Tmp::new("ovs-home-");
    let e = look(new.path(), Some(&to), &pc(&little)).unwrap_err();
    assert_eq!(e.code(), "FolderTaken", "the first home still uses it");
    // It is the same folder also when that home knows it by another letter, or cannot be asked: another account's.
    let note = h.path().join("models-folder.json");
    let mark: serde_json::Value =
        serde_json::from_slice(&std::fs::read(to.join("ovs-models.json")).unwrap()).unwrap();
    for said in [
        json!({"folder": "X:/ovs-models", "id": mark["id"]}).to_string(),
        "not readable".into(),
    ] {
        std::fs::write(&note, said).unwrap();
        let e = look(new.path(), Some(&to), &pc(&little)).unwrap_err();
        assert_eq!(e.code(), "FolderTaken");
    }
    std::fs::remove_dir_all(h.path()).unwrap();
    let l = look(new.path(), Some(&to), &pc(&little)).unwrap();
    assert!(l.holds.unwrap() > 9_000_000);
    folder_move::adopt(new.path(), &to, &alone(new.path())).unwrap();
    assert!(folder::place(new.path()).there());
    // A half copy is not one.
    let half = home();
    let two = t.path().join("two");
    run(half.path(), Some(&two), Some(&at_once)).unwrap_err();
    assert!(folder_move::adopt(new.path(), &two, &alone(new.path())).is_err());
}
