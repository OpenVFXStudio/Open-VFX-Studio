//! Crash recovery: crash reports (local only, `<OVS home>/crashes`), renders a crash interrupted, and agent runs a
//! crash interrupted, all listed by `GET /api/recovery` so the studio and the agent know where to start again.
use crate::common;

use common::*;
use ovs_core::crash::{self, CrashReport};
use serde_json::{Value, json};

/// A core that died without shutting down leaves its marker in `<home>/running`, no longer locked by anyone.
fn leave_stale_marker(home: &std::path::Path, project: &str) {
    let dir = home.join("running");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("4242-dead.json"),
        json!({ "pid": 4242, "startedAt": "2026-12-07T09:00:00Z", "version": "0.0.0", "context": { "project": project, "jobs": ["Render Main (youtube) → out.mp4 41%"] } }).to_string(),
    )
    .unwrap();
}

async fn recovery(core: &Core) -> Value {
    let r = core.get("/api/recovery").await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

#[tokio::test]
async fn a_core_that_died_is_reported_once_with_what_it_was_doing() {
    let home = Tmp::new("ovs-home-");
    leave_stale_marker(home.path(), "C:/work/Trailer");
    let core = Core::boot_with(Boot {
        home: Some(home),
        ..Default::default()
    })
    .await;

    let crashes = recovery(&core).await["crashes"].clone();
    assert_eq!(crashes.as_array().unwrap().len(), 1, "{crashes}");
    let c = &crashes[0];
    assert_eq!(c["kind"], json!("unclean-exit"));
    assert_eq!(c["context"]["project"], json!("C:/work/Trailer"));
    assert!(
        c["message"]
            .as_str()
            .unwrap()
            .contains("closed unexpectedly"),
        "{c}"
    );
    let file = c["file"].as_str().unwrap();
    assert!(
        std::path::Path::new(file).starts_with(core.home.path().join("crashes")),
        "{file}"
    );
    assert!(
        !core
            .home
            .path()
            .join("running")
            .join("4242-dead.json")
            .exists()
    );

    let id = c["id"].as_str().unwrap();
    assert_eq!(
        core.post(&format!("/api/crashes/{id}/seen"), json!({}))
            .await
            .status,
        200
    );
    assert_eq!(recovery(&core).await["crashes"], json!([]));
    // Seen reports stay on disk.
    assert_eq!(crash::list_reports(core.home.path()).len(), 1);
}

#[tokio::test]
async fn a_clean_shutdown_is_not_a_crash() {
    let mut first = Core::boot().await;
    first.close().await;
    let home = std::mem::replace(&mut first.home, Tmp::new("ovs-unused-"));
    assert_eq!(
        std::fs::read_dir(home.path().join("running"))
            .map(|d| d.count())
            .unwrap_or(0),
        0
    );
    let second = Core::boot_with(Boot {
        home: Some(home),
        ..Default::default()
    })
    .await;
    assert_eq!(recovery(&second).await["crashes"], json!([]));
}

#[tokio::test]
async fn a_running_core_is_not_mistaken_for_a_dead_one() {
    // Two cores on one home: the second must not report the first, which still holds its marker.
    let first = Core::boot().await;
    let shared = first.home.path().to_path_buf();
    let second = ovs_core::crash::begin_session(&shared).unwrap();
    assert!(second.found.is_empty(), "{:?}", second.found);
    drop(second);
    assert_eq!(recovery(&first).await["crashes"], json!([]));
}

#[test]
fn keeps_the_newest_fifty_reports() {
    let home = Tmp::new("ovs-crash-");
    for i in 0..55 {
        let mut r = CrashReport::new("core-panic", format!("boom {i}"));
        r.at = format!("2026-12-07T10:{:02}:00Z", i);
        r.id = format!("r{i:02}");
        crash::write_report(home.path(), &r).unwrap();
    }
    let list = crash::list_reports(home.path());
    assert_eq!(list.len(), 50);
    assert_eq!(list[0].message, "boom 54");
}

#[tokio::test]
async fn a_render_a_crash_interrupted_can_be_resumed_or_dismissed() {
    let core = Core::boot().await;
    let (dir, seq, _) = core.with_project().await;
    let out = dir.join("out.mp4").to_string_lossy().into_owned();
    // What a render in progress leaves behind when the core dies.
    std::fs::create_dir_all(dir.join("cache")).unwrap();
    std::fs::write(
        dir.join("cache").join("renders.json"),
        json!([
            { "jobId": "old1", "sequence": seq, "preset": "youtube", "outFile": out, "startedAt": "2026-12-07T09:00:00Z", "progress": 0.6 },
            { "jobId": "old2", "sequence": seq, "preset": "youtube", "outFile": out, "startedAt": "2026-12-07T09:00:00Z", "progress": 0.1 }
        ])
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        core.post("/api/project/open", json!({ "dir": dir }))
            .await
            .status,
        200
    );

    let renders = recovery(&core).await["renders"].clone();
    assert_eq!(renders.as_array().unwrap().len(), 2, "{renders}");
    assert_eq!(renders[0]["progress"], json!(0.6));
    assert_eq!(renders[0]["outFile"], json!(out));

    assert_eq!(
        core.post("/api/recovery/renders/old2/dismiss", json!({}))
            .await
            .status,
        200
    );
    let r = core
        .post("/api/recovery/renders/old1/resume", json!({}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["kind"], json!("render"));
    let left = recovery(&core).await["renders"].clone();
    assert!(
        left.as_array()
            .unwrap()
            .iter()
            .all(|e| e["jobId"] != "old1" && e["jobId"] != "old2"),
        "{left}"
    );
    assert_eq!(
        core.post("/api/recovery/renders/nope/resume", json!({}))
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn an_interrupted_render_of_a_part_is_resumed_as_that_part() {
    let core = Core::boot().await;
    let (dir, seq, _) = core.with_project().await;
    let tl = core.get(&format!("/api/sequence/{seq}")).await.json();
    let caption = json!({ "type": "caption", "id": "k", "start": 0, "duration": 90, "text": "hi", "style": "default" });
    let op = json!({ "op": "addItem", "sequence": seq, "track": tl["tracks"][2]["id"], "item": caption });
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": [op] }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    // A render of the project now waiting is journaled with its part.
    let out = dir.join("out-part.mp4").to_string_lossy().into_owned();
    std::fs::create_dir_all(dir.join("cache")).unwrap();
    std::fs::write(
        dir.join("cache").join("renders.json"),
        json!([{ "jobId": "old", "sequence": seq, "preset": "youtube", "outFile": out,
            "startedAt": "2026-12-07T09:00:00Z", "progress": 0.6, "range": { "in": 10, "out": 40 } }])
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        recovery(&core).await["renders"][0]["range"],
        json!({ "in": 10, "out": 40 })
    );
    let r = core
        .post("/api/recovery/renders/old/resume", json!({}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let label = r.json()["label"].as_str().unwrap().to_string();
    assert!(label.contains("(youtube, 0.33s-1.33s)"), "{label}");
    assert!(label.ends_with("out-part.mp4"), "{label}");
}

#[tokio::test]
async fn a_finished_or_failed_render_leaves_nothing_to_resume() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let r = core
        .post("/api/render", json!({ "outFile": dir.join("x.mp4") }))
        .await;
    let id = r.json()["id"].as_str().unwrap().to_string();
    for _ in 0..200 {
        let j = core.get(&format!("/api/jobs/{id}")).await.json();
        if ["done", "failed", "cancelled"].contains(&j["state"].as_str().unwrap_or("")) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let text = std::fs::read_to_string(dir.join("cache").join("renders.json"))
        .unwrap_or_else(|_| "[]".into());
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), json!([]));
    assert_eq!(recovery(&core).await["renders"], json!([]));
}

#[tokio::test]
async fn an_agent_run_a_crash_interrupted_is_listed_with_its_steps_until_it_is_ended() {
    let mut first = Core::boot().await;
    let (dir, seq, v1) = first.with_project().await;
    let agent = json!({ "kind": "agent", "name": "claude-code" });
    let run = first
        .post(
            "/api/runs",
            json!({ "actor": agent, "description": "Tighten the intro" }),
        )
        .await
        .json();
    let run_id = run["id"].as_str().unwrap().to_string();
    let op = json!({ "op": "addMarker", "sequence": seq, "marker": { "at": 30, "label": "cut here", "kind": "marker" } });
    let r = first
        .post(
            "/api/ops",
            json!({ "actor": agent, "runId": run_id, "description": "Mark the cut", "ops": [op] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let _ = v1;
    // A run begun by this core is in progress, not interrupted.
    assert_eq!(recovery(&first).await["runs"], json!([]));
    first.close().await; // the run never ended

    let second = Core::boot().await;
    assert_eq!(
        second
            .post("/api/project/open", json!({ "dir": dir }))
            .await
            .status,
        200
    );
    let runs = recovery(&second).await["runs"].clone();
    assert_eq!(runs.as_array().unwrap().len(), 1, "{runs}");
    assert_eq!(runs[0]["id"], json!(run_id));
    assert_eq!(runs[0]["description"], json!("Tighten the intro"));
    assert_eq!(runs[0]["steps"], json!(["Mark the cut"]));

    assert_eq!(
        second
            .post(&format!("/api/runs/{run_id}/end"), json!({}))
            .await
            .status,
        200
    );
    assert_eq!(recovery(&second).await["runs"], json!([]));
}

#[tokio::test]
async fn recovery_without_a_project_lists_only_crashes() {
    let core = Core::boot().await;
    assert_eq!(
        recovery(&core).await,
        json!({ "crashes": [], "renders": [], "runs": [], "recordings": [], "restored": [] })
    );
}

/// The file as a power cut leaves it: its length kept, only zeros inside.
fn zero(file: &std::path::Path) {
    let len = std::fs::metadata(file).unwrap().len() as usize;
    std::fs::write(file, vec![0u8; len]).unwrap();
}

/// A project with one marker made since it was opened, saved and closed.
async fn closed_project(core: &Core) -> (std::path::PathBuf, String) {
    let (dir, seq, _) = core.with_project().await;
    let op = json!({ "op": "addMarker", "sequence": seq,
        "marker": { "id": "m_here", "at": 12, "kind": "marker", "label": "여기" } });
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": [op] }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = core.post("/api/project/close", json!({})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    (dir, seq)
}

#[tokio::test]
async fn a_sequence_a_power_cut_emptied_is_put_back_and_told() {
    let core = Core::boot().await;
    let (dir, seq) = closed_project(&core).await;
    let file = dir.join("sequences").join(format!("{seq}.json"));
    let good = std::fs::read(&file).unwrap();
    zero(&file);
    let r = core.post("/api/project/open", json!({ "dir": dir })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(std::fs::read(&file).unwrap(), good);
    let told = recovery(&core).await["restored"].clone();
    assert_eq!(told.as_array().unwrap().len(), 1, "{told}");
    assert_eq!(told[0]["to"], json!("lastSave"));
    assert_eq!(told[0]["file"], json!(file));
    let kept = std::path::PathBuf::from(told[0]["kept"].as_str().unwrap());
    assert!(std::fs::read(kept).unwrap().iter().all(|b| *b == 0));
    // Once it was read it is not told again.
    assert_eq!(
        core.post("/api/recovery/restored/seen", json!({}))
            .await
            .status,
        200
    );
    assert_eq!(recovery(&core).await["restored"], json!([]));
}

#[tokio::test]
async fn a_project_of_a_newer_ovs_has_a_refusal_of_its_own() {
    let core = Core::boot().await;
    let (dir, _) = closed_project(&core).await;
    let file = dir.join("project.json");
    let mut p: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    p["schema"] = json!(99);
    std::fs::write(&file, p.to_string()).unwrap();
    let r = core.post("/api/project/open", json!({ "dir": dir })).await;
    let e = r.json()["error"].clone();
    assert_eq!((r.status, &e["code"]), (409, &json!("ProjectNewer")), "{e}");
}

#[tokio::test]
async fn a_damaged_project_that_cannot_be_put_back_is_named_and_not_written_over() {
    let core = Core::boot().await;
    let (dir, _) = closed_project(&core).await;
    std::fs::remove_file(dir.join("history").join("base.json")).unwrap();
    let file = dir.join("project.json");
    zero(&file);
    let bad = std::fs::read(&file).unwrap();
    let r = core.post("/api/project/open", json!({ "dir": dir })).await;
    let e = r.json()["error"].clone();
    assert_eq!(
        (r.status, &e["code"]),
        (409, &json!("ProjectDamaged")),
        "{e}"
    );
    assert_eq!(e["file"], json!(file));
    assert!(
        e["message"].as_str().unwrap().contains("project.json"),
        "{e}"
    );
    // Nor does making a project there start over it.
    let r = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "Again" }),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(std::fs::read(&file).unwrap(), bad);
    assert_eq!(core.get("/api/project").await.status, 400);
}
