//! `POST /api/project/close`: back to the welcome screen (no project open), the project's work saved first; refused
//! while the project's own jobs run (app-wide ones, like model installs, do not hold it).
use crate::common;

use common::*;
use ovs_core::jobs::{JobError, JobSpec};
use serde_json::{Value, json};

/// A job of `kind` that runs until it is cancelled.
fn hold(core: &Core, kind: &str, label: &str) -> String {
    core.handle()
        .service()
        .jobs()
        .add(JobSpec::new(kind, label, false, |ctx| async move {
            ctx.cancel_token().cancelled().await;
            Err::<Value, _>(JobError::Cancelled)
        }))
        .id
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_leaves_no_project_open_and_tells_every_window() {
    let core = Core::boot().await;
    let (dir, seq, v1) = core.with_project().await;
    let mut events = core.events().await;
    // An edit not saved yet (saves are debounced): closing writes it first.
    let a = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [clip_op(&seq, &v1, "c1", 0, 30)] }),
        )
        .await;
    assert_eq!(a.status, 200, "{}", a.text());
    let r = core.post("/api/project/close", json!({})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    events.wait_for(|e| e["type"] == "project").await;
    let p = core.get("/api/project").await;
    assert_eq!(p.status, 400, "{}", p.text());
    assert_eq!(p.json()["error"]["code"], "NoProject");
    assert_eq!(core.get("/api/health").await.json()["project"], Value::Null);
    // Closing again is fine (nothing to close).
    assert_eq!(core.post("/api/project/close", json!({})).await.status, 200);
    // The edit was kept: it is there when the project opens again.
    let o = core.post("/api/project/open", json!({ "dir": dir })).await;
    assert_eq!(o.status, 200, "{}", o.text());
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    assert_eq!(ids_of(&s), ["c1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_projects_own_jobs_hold_the_close_and_are_named() {
    let core = Core::boot().await;
    core.with_project().await;
    let render = hold(&core, "render", "Render Main (youtube) → intro.mp4");
    let r = core.post("/api/project/close", json!({})).await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "JobsRunning");
    let msg = r.json()["error"]["message"].as_str().unwrap().to_string();
    assert!(msg.contains("Render Main (youtube) → intro.mp4"), "{msg}");
    // Nothing was cut off: the job runs on and the project stays open.
    assert!(
        core.handle()
            .service()
            .jobs()
            .get(&render)
            .unwrap()
            .state
            .is_live()
    );
    assert_eq!(core.get("/api/project").await.status, 200);
    core.handle().service().jobs().cancel(&render);
    until("render ended", || {
        !core
            .handle()
            .service()
            .jobs()
            .get(&render)
            .unwrap()
            .state
            .is_live()
    })
    .await;
    assert_eq!(core.post("/api/project/close", json!({})).await.status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn model_installs_are_not_the_projects_and_do_not_hold_the_close() {
    let core = Core::boot().await;
    core.with_project().await;
    let install = hold(&core, "install-model", "Install FLUX.2");
    let r = core.post("/api/project/close", json!({})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    // The install goes on.
    assert!(
        core.handle()
            .service()
            .jobs()
            .get(&install)
            .unwrap()
            .state
            .is_live()
    );
    core.handle().service().jobs().cancel(&install);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_agent_may_not_close_the_users_project() {
    let core = Core::boot().await;
    core.with_project().await;
    assert_eq!(
        core.post("/api/agent-work/stop", json!({})).await.status,
        200
    );
    let r = core
        .post("/api/project/close", json!({ "actor": agent() }))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "Stopped");
    assert_eq!(core.get("/api/project").await.status, 200);
}
