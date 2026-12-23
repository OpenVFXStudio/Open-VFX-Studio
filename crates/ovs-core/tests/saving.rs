//! Edits reach the project's folder by themselves; a save that fails keeps them, says why, and is tried again until one
//! works.
use crate::common::{Core, human, until};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

async fn mark(core: &Core, seq: &str, id: &str) -> u64 {
    let op = json!({ "op": "addMarker", "sequence": seq, "marker": { "id": id, "at": 1, "label": "", "kind": "marker" } });
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": [op] }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()["rev"].as_u64().unwrap()
}

fn seq_file(dir: &Path, seq: &str) -> PathBuf {
    dir.join("sequences").join(format!("{seq}.json"))
}

fn marks(dir: &Path, seq: &str) -> Vec<String> {
    let s: Value = serde_json::from_slice(&std::fs::read(seq_file(dir, seq)).unwrap()).unwrap();
    let list = s["markers"].as_array().unwrap().iter();
    list.map(|m| m["id"].as_str().unwrap().to_string())
        .collect()
}

fn is_save(v: &Value) -> bool {
    v["type"] == "save"
}

async fn waiting_piece(core: &Core) -> Option<Value> {
    let w = core.get("/api/work").await.json();
    let pieces = w["pieces"].as_array().unwrap().iter();
    pieces.clone().find(|p| p["kind"] == "save").cloned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_save_that_fails_is_told_keeps_the_edits_and_is_tried_again_by_itself() {
    let core = Core::boot().await;
    let (dir, seq, _) = core.with_project().await;
    let mut ws = core.events().await;
    let rev = mark(&core, &seq, "m1").await;
    let e = ws.wait_for(|v| is_save(v) && v["rev"] == rev).await;
    assert_eq!(e["problem"], Value::Null);
    let p = core.get("/api/project").await.json();
    assert_eq!(p["savedRev"], rev);
    assert!(p.get("saveProblem").is_none());
    assert_eq!(waiting_piece(&core).await, None);

    // A folder in the place of the file: no write of it works.
    let (file, away) = (seq_file(&dir, &seq), dir.join("away.json"));
    std::fs::rename(&file, &away).unwrap();
    std::fs::create_dir_all(file.join("in the way")).unwrap();
    let last = mark(&core, &seq, "m2").await;
    let e = ws.wait_for(|v| is_save(v) && !v["problem"].is_null()).await;
    assert_eq!(e["rev"], rev, "what is on the disk is as old as before");
    let code = e["problem"]["code"].as_str().unwrap();
    assert!(["noAccess", "other"].contains(&code), "{e}");
    let p = core.get("/api/project").await.json();
    assert_eq!(p["savedRev"], rev);
    assert_eq!(p["saveProblem"]["code"], code);
    // Closing OVS asks first.
    let w = waiting_piece(&core).await.expect("a piece of work");
    assert_eq!((&w["waiting"], &w["fate"]), (&json!(true), &json!("lost")));

    // Nobody edits any more: it is saved once it can be.
    std::fs::remove_dir_all(&file).unwrap();
    let e = ws.wait_for(is_save).await;
    assert_eq!((&e["problem"], &e["rev"]), (&Value::Null, &json!(last)));
    assert_eq!(marks(&dir, &seq), ["m1", "m2"]);
    let log = std::fs::read_to_string(dir.join("history/history.jsonl")).unwrap();
    assert!(log.contains("\"m2\""), "the history has it too");
    assert_eq!(waiting_piece(&core).await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_folder_that_went_away_is_not_begun_anew() {
    let core = Core::boot().await;
    let (dir, seq, _) = core.with_project().await;
    let mut ws = core.events().await;
    let rev = mark(&core, &seq, "m1").await;
    ws.wait_for(|v| is_save(v) && v["rev"] == rev).await;
    let away = dir.with_file_name("옮긴 프로젝트");
    std::fs::rename(&dir, &away).unwrap();
    mark(&core, &seq, "m2").await;
    let e = ws.wait_for(is_save).await;
    assert_eq!(e["problem"]["code"], "folderGone", "{e}");
    assert!(!dir.exists(), "no half project where it was");
    std::fs::rename(&away, &dir).unwrap();
    let e = ws.wait_for(is_save).await;
    assert_eq!(e["problem"], Value::Null, "{e}");
    assert_eq!(marks(&dir, &seq), ["m1", "m2"]);
}

/// A save was cut off, and a program holds one of its files when the project is opened again: it is there with that save's
/// edits. Nothing is written for that alone, and it can be closed; the next edit takes them along, once it can.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_save_cut_off_that_cannot_be_ended_at_once_is_done_again() {
    use std::os::windows::fs::OpenOptionsExt;
    let core = Core::boot().await;
    let (dir, seq, _) = core.with_project().await;
    core.handle().service().close_project().await.unwrap();
    let mut store = ovs_project::Store::new(&dir);
    let mut state = store.load().unwrap().state;
    let marker = state.sequences[&seq].markers.first().cloned();
    assert!(marker.is_none());
    let op = json!({ "op": "addMarker", "sequence": seq, "marker": { "id": "m1", "at": 1, "label": "", "kind": "marker" } });
    let by = serde_json::from_value(human()).unwrap();
    ovs_project::apply_json(&mut state, &by, &[op], Default::default()).unwrap();
    store.hooks.before_rename = Some(Box::new(|to: &Path| match to.ends_with("saving.json") {
        true => Ok(()),
        false => Err(std::io::Error::other("cut")),
    }));
    store.save(&state, std::slice::from_ref(&seq)).unwrap_err();
    assert_eq!(marks(&dir, &seq), [""; 0]);

    // Others may read it, nobody may put another in its place.
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(seq_file(&dir, &seq))
        .unwrap();
    let mut ws = core.events().await;
    for again in [false, true] {
        let r = core.post("/api/project/open", json!({ "dir": dir })).await;
        assert_eq!(r.status, 200, "{}", r.text());
        let there = core.handle().service().require().unwrap().1;
        assert_eq!(there.sequences[&seq].markers.len(), 1);
        assert_eq!(waiting_piece(&core).await, None);
        if !again {
            core.handle().service().close_project().await.unwrap();
        }
    }
    let rev = mark(&core, &seq, "m2").await;
    ws.wait_for(|v| is_save(v) && !v["problem"].is_null()).await;
    assert_eq!(marks(&dir, &seq), [""; 0]);
    drop(held);
    let e = ws.wait_for(is_save).await;
    assert_eq!((&e["problem"], &e["rev"]), (&Value::Null, &json!(rev)));
    assert_eq!(marks(&dir, &seq), ["m1", "m2"]);
}

/// Edits go on while another project is being opened: each one that was taken is in the folder it was made in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_edit_made_while_another_project_opens_is_kept() {
    let core = Core::boot().await;
    let (b, _, _) = core.with_project().await;
    // A long history, so reading it takes a while.
    let line = std::fs::read_to_string(b.join("history/history.jsonl")).unwrap_or_default();
    let (a, seq, _) = core.with_project().await;
    if let Some(l) = line.lines().last() {
        let more = format!("{l}\n").repeat(3000);
        std::fs::write(b.join("history/history.jsonl"), line.clone() + &more).unwrap();
    }
    let svc = core.handle().service().clone();
    let open = tokio::spawn({
        let (svc, b) = (svc.clone(), b.clone());
        async move { svc.open(&b).await }
    });
    let (mut taken, began) = (vec![], std::time::Instant::now());
    for i in 0.. {
        assert!(
            began.elapsed().as_secs() < 20,
            "project b is still not open"
        );
        let id = format!("m{i}");
        let op = json!({ "op": "addMarker", "sequence": seq, "marker": { "id": id, "at": 1, "label": "", "kind": "marker" } });
        let r = core
            .post("/api/ops", json!({ "actor": human(), "ops": [op] }))
            .await;
        if r.status != 200 {
            break;
        }
        // One edit after the other: the opening never finds a moment without one.
        taken.push(id);
    }
    open.await.unwrap().unwrap();
    assert!(!taken.is_empty());
    assert_eq!(marks(&a, &seq), taken);
    until("project b", || svc.dir().is_some_and(|d| d == b)).await;
}

/// Edits one after the other while `job` runs: it ends all the same, and each edit that was taken is in the folder.
async fn ends_while_edits_go_on(again: bool) {
    let core = Core::boot().await;
    let (a, seq, _) = core.with_project().await;
    let svc = core.handle().service().clone();
    let job = tokio::spawn({
        let (svc, a) = (svc.clone(), a.clone());
        async move {
            match again {
                true => svc.open(&a).await,
                false => svc.close_project().await.map(|_| ()),
            }
        }
    });
    let (mut taken, began) = (vec![], std::time::Instant::now());
    for i in 0.. {
        assert!(began.elapsed().as_secs() < 20, "still not done");
        if again && job.is_finished() {
            break;
        }
        let id = format!("m{i}");
        let op = json!({ "op": "addMarker", "sequence": seq, "marker": { "id": id, "at": 1, "label": "", "kind": "marker" } });
        let r = core
            .post("/api/ops", json!({ "actor": human(), "ops": [op] }))
            .await;
        if r.status != 200 {
            break;
        }
        taken.push(id);
    }
    job.await.unwrap().unwrap();
    assert_eq!(svc.dir().is_some(), again);
    svc.flush().await.unwrap();
    assert!(!taken.is_empty());
    assert_eq!(marks(&a, &seq), taken);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn edits_that_do_not_stop_keep_no_project_from_closing() {
    ends_while_edits_go_on(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn edits_that_do_not_stop_keep_no_project_from_opening_again() {
    ends_while_edits_go_on(true).await;
}
