//! Imports belong to the run they were made in, so undoing that run takes them back (chains, spec: agent chains).
use crate::common;

use common::*;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn import_lands_in_the_run() {
    ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let wav = dir.join("내 폴더").join("a b.wav");
    std::fs::create_dir_all(wav.parent().unwrap()).unwrap();
    std::fs::copy(fixtures().join("tone-3s.wav"), &wav).unwrap();
    let run = core
        .post(
            "/api/runs",
            json!({ "actor": agent(), "description": "import" }),
        )
        .await
        .json();
    let run_id = run["id"].as_str().unwrap().to_string();
    let imp = core
        .post(
            "/api/import",
            json!({ "paths": [wav], "actor": agent(), "runId": run_id }),
        )
        .await;
    assert_eq!(imp.status, 200, "{}", imp.text());
    let id = imp.json()["assets"][0]["id"].as_str().unwrap().to_string();
    let u = core
        .post("/api/undo", json!({ "runId": run_id, "actor": agent() }))
        .await;
    assert_eq!(u.status, 200, "{}", u.text());
    let p = core.get("/api/project").await.json();
    assert!(
        p["project"]["assets"].get(&id).is_none(),
        "{}",
        p["project"]["assets"]
    );
}

/// Adding media to the project is not held while an agent works (only timeline edits wait).
#[tokio::test(flavor = "multi_thread")]
async fn the_user_imports_while_an_agent_works() {
    ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let wav = dir.join("내 소리.wav");
    std::fs::copy(fixtures().join("tone-3s.wav"), &wav).unwrap();
    core.post(
        "/api/runs",
        json!({ "actor": agent(), "description": "busy" }),
    )
    .await;
    let imp = core
        .post("/api/import", json!({ "paths": [wav], "actor": human() }))
        .await;
    assert_eq!(imp.status, 200, "{}", imp.text());
}
