//! The panic hook (its own test binary: a panic hook is process-wide).
use crate::common;

use std::sync::Arc;

use common::Tmp;
use ovs_core::crash;
use serde_json::json;

#[test]
fn a_panic_is_reported_once_with_where_it_happened_and_what_was_running() {
    let home = Tmp::new("ovs-crash-hook-");
    let session = Arc::new(crash::begin_session(home.path()).unwrap());
    session.note("project", json!("C:/work/Trailer"));
    crash::install_panic_hook(session.clone());

    let r = std::thread::Builder::new()
        .name("render".into())
        .spawn(|| panic!("encoder exploded"))
        .unwrap()
        .join();
    assert!(r.is_err());

    let reports = crash::list_reports(home.path());
    assert_eq!(reports.len(), 1, "{reports:?}");
    let p = &reports[0];
    assert_eq!(p.kind, "core-panic");
    assert_eq!(p.message, "encoder exploded");
    assert!(
        p.location.as_deref().unwrap().contains("crash_hook.rs"),
        "{:?}",
        p.location
    );
    assert!(p.backtrace.is_some());
    assert_eq!(p.context["project"], json!("C:/work/Trailer"));
    assert_eq!(p.context["thread"], json!("render"));
    assert_eq!(p.context["pid"], json!(std::process::id()));

    // The process dies after a panic (its marker is left behind): the next start must not report it a second time.
    // (The hook still holds this session's own marker, so leave the dead process's marker by hand.)
    std::fs::write(
        home.path().join("running").join("dead.json"),
        json!({ "pid": std::process::id(), "startedAt": "2026-12-07T09:00:00Z", "context": {} })
            .to_string(),
    )
    .unwrap();
    let next = crash::begin_session(home.path()).unwrap();
    assert!(!home.path().join("running").join("dead.json").exists());
    assert!(next.found.is_empty(), "{:?}", next.found);
    assert_eq!(crash::list_reports(home.path()).len(), 1);
}

/// A core ended by force leaves its ffmpeg running: the next one ends it.
#[test]
fn what_a_dead_core_left_running_is_ended() {
    let home = Tmp::new("ovs-crash-left-");
    let running = home.path().join("running");
    std::fs::create_dir_all(&running).unwrap();
    let ffmpeg = ovs_media::ffmpeg_path().unwrap();
    let mut left = std::process::Command::new(&ffmpeg)
        .args("-v error -re -f lavfi -i anullsrc -f null -".split(' '))
        .stdin(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    std::fs::write(running.join("dead.json"), b"{}").unwrap();
    let notes = running.join("dead.started");
    let line = format!("{}\t{at}\t{}\n", left.id(), ffmpeg.display());
    std::fs::write(&notes, line).unwrap();
    let s = crash::begin_session(home.path()).unwrap();
    assert!(!left.wait().unwrap().success());
    assert!(!notes.exists());
    // A core that shuts down takes its own notes with it.
    std::fs::write(s.started_file(), b"").unwrap();
    s.end();
    assert!(!s.started_file().exists());
}

/// M3: a core's marker appears only once it is locked (made under `<name>.json.new`, locked, then renamed), so another
/// starting core never takes an unlocked marker for a dead core's. A fresh `.json.new` is a core starting: it is left
/// alone and counts as running; one a minute old or more, unlocked, is a start that died: it goes.
#[test]
fn markers_appear_only_locked_and_starting_cores_count_as_running() {
    let home = Tmp::new("ovs-crash-marker-");
    let running = home.path().join("running");
    std::fs::create_dir_all(&running).unwrap();
    let starting = running.join("111-aaaaaaaa.json.new");
    std::fs::write(&starting, b"").unwrap();
    let died = running.join("222-bbbbbbbb.json.new");
    let f = std::fs::File::create(&died).unwrap();
    f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(600))
        .unwrap();
    drop(f);
    let s = crash::begin_session(home.path()).unwrap();
    assert_eq!(s.others_running, 1);
    assert!(starting.is_file(), "a starting core's marker is left alone");
    assert!(!died.exists(), "a dead start's marker goes");
    let names: Vec<String> = std::fs::read_dir(&running)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    let mine: Vec<&String> = names.iter().filter(|n| n.ends_with(".json")).collect();
    assert_eq!(mine.len(), 1, "{names:?}");
    assert_eq!(names.len(), 2, "{names:?}");
    let other = std::fs::File::open(running.join(mine[0])).unwrap();
    assert!(other.try_lock().is_err(), "this core's marker is locked");
    s.end();
}
