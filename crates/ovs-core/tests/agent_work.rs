//! While an agent works the user waits or presses Stop; Stop is a state agents can read (spec: agent chains).
use crate::common;

use common::*;
use serde_json::{Value, json};

async fn begin(core: &Core) -> String {
    let r = core
        .post(
            "/api/runs",
            json!({ "actor": agent(), "description": "Cut the intro" }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()["id"].as_str().unwrap().to_string()
}

fn marker(seq: &str) -> Value {
    json!({ "op": "addMarker", "sequence": seq, "marker": { "at": 10, "label": "x", "kind": "marker" } })
}

#[tokio::test(flavor = "multi_thread")]
async fn human_edits_wait_while_an_agent_works() {
    let core = Core::boot().await;
    let (_, seq, _) = core.with_project().await;
    let run = begin(&core).await;
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [marker(&seq)] }),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "AgentWorking");
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Cut the intro")
    );
    // Undo waits too.
    let u = core
        .post("/api/undo", json!({ "runId": run, "actor": human() }))
        .await;
    assert_eq!(u.json()["error"]["code"], "AgentWorking", "{}", u.text());
    // Comments are how the user steers: they go through.
    let c = core
        .post(
            "/api/comments",
            json!({ "sequence": seq, "actor": human(), "comment": { "at": 0, "text": "louder" } }),
        )
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    assert_eq!(
        core.post(&format!("/api/runs/{run}/end"), json!({}))
            .await
            .status,
        200
    );
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [marker(&seq)] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_runs_and_refuses_agents() {
    let core = Core::boot().await;
    let (_, seq, _) = core.with_project().await;
    let run = begin(&core).await;
    let s = core.post("/api/agent-work/stop", json!({})).await;
    assert_eq!(s.status, 200, "{}", s.text());
    assert_eq!(s.json()["stopped"]["runs"], json!([run]));
    let h = core.get("/api/history?summary=1").await.json();
    let ended = h["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == run.as_str())
        .unwrap()["endedAt"]
        .clone();
    assert!(!ended.is_null(), "{h}");
    let a = core
        .post(
            "/api/ops",
            json!({ "actor": agent(), "ops": [marker(&seq)] }),
        )
        .await;
    assert_eq!(a.status, 409);
    assert_eq!(a.json()["error"]["code"], "Stopped");
    assert!(
        a.json()["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("The user pressed Stop in OVS.")
    );
    let b = core
        .post(
            "/api/runs",
            json!({ "actor": agent(), "description": "again" }),
        )
        .await;
    assert_eq!(b.json()["error"]["code"], "Stopped", "{}", b.text());
    let h = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [marker(&seq)] }),
        )
        .await;
    assert_eq!(h.status, 200, "{}", h.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn resume_lets_agents_edit_again() {
    let core = Core::boot().await;
    core.with_project().await;
    core.post("/api/agent-work/stop", json!({})).await;
    assert_eq!(
        core.post("/api/agent-work/resume", json!({})).await.status,
        200
    );
    let b = core
        .post(
            "/api/runs",
            json!({ "actor": agent(), "description": "again" }),
        )
        .await;
    assert_eq!(b.status, 200, "{}", b.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forgotten_run_is_ended_by_stop() {
    let core = Core::boot().await;
    core.with_project().await;
    let run = begin(&core).await;
    let w = core.get("/api/agent-work").await.json();
    assert_eq!(w["editing"][0]["runId"], run.as_str(), "{w}");
    assert_eq!(w["editing"][0]["actor"], "claude");
    assert_eq!(w["editing"][0]["description"], "Cut the intro");
    assert!(w["editing"][0]["sinceSec"].as_f64().unwrap() >= 0.0);
    assert!(w["stopped"].is_null());
    core.post("/api/agent-work/stop", json!({})).await;
    let w = core.get("/api/agent-work").await.json();
    assert_eq!(w["editing"], json!([]));
    assert_eq!(w["stopped"]["by"], "user");
}

#[tokio::test(flavor = "multi_thread")]
async fn reads_carry_the_stopped_state() {
    let core = Core::boot().await;
    let (_, seq, _) = core.with_project().await;
    assert!(
        core.get("/api/project")
            .await
            .json()
            .get("stopped")
            .is_none()
    );
    core.post("/api/agent-work/stop", json!({})).await;
    assert_eq!(
        core.get("/api/project").await.json()["stopped"]["by"],
        "user"
    );
    assert_eq!(
        core.get(&format!("/api/sequence/{seq}")).await.json()["stopped"]["by"],
        "user"
    );
    core.post("/api/agent-work/resume", json!({})).await;
    assert!(
        core.get("/api/project")
            .await
            .json()
            .get("stopped")
            .is_none()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_studio_hears_agent_work_change() {
    let core = Core::boot().await;
    core.with_project().await;
    let mut ws = core.events().await;
    begin(&core).await;
    let e = ws.wait_for(|e| e["type"] == "agent_work").await;
    assert_eq!(e["editing"][0]["description"], "Cut the intro");
    core.post("/api/agent-work/stop", json!({})).await;
    let e = ws
        .wait_for(|e| e["type"] == "agent_work" && !e["stopped"].is_null())
        .await;
    assert_eq!(e["editing"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn jobs_alone_do_not_count() {
    let core = Core::boot().await;
    let (_, seq, _) = core.with_project().await;
    // A run an agent ended is not work in progress.
    let run = begin(&core).await;
    core.post(&format!("/api/runs/{run}/end"), json!({})).await;
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [marker(&seq)] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        core.get("/api/agent-work").await.json()["editing"],
        json!([])
    );
}

/// After Stop, tools that start work on the project answer with the Stop message instead of starting it.
#[tokio::test(flavor = "multi_thread")]
async fn stop_refuses_agents_starting_jobs() {
    let core = Core::boot().await;
    core.with_project().await;
    core.post("/api/agent-work/stop", json!({})).await;
    for (path, body) in [
        (
            "/api/vfx/mask",
            json!({ "item": "x", "method": "cutout", "actor": agent() }),
        ),
        (
            "/api/vfx/subject-on-top",
            json!({ "item": "x", "actor": agent() }),
        ),
        (
            "/api/vfx/remove-object",
            json!({ "item": "x", "target": { "what": "cup" }, "actor": agent() }),
        ),
        (
            "/api/generate",
            json!({ "model": "x", "inputs": {}, "actor": agent() }),
        ),
        ("/api/import", json!({ "paths": [], "actor": agent() })),
    ] {
        let r = core.post(path, body).await;
        assert_eq!(r.json()["error"]["code"], "Stopped", "{path}: {}", r.text());
    }
}

/// While an agent works, the user's direct VFX actions wait like other edits.
#[tokio::test(flavor = "multi_thread")]
async fn human_vfx_actions_wait_while_an_agent_works() {
    let core = Core::boot().await;
    core.with_project().await;
    begin(&core).await;
    let r = core
        .post(
            "/api/vfx/subject-on-top",
            json!({ "item": "x", "actor": human() }),
        )
        .await;
    assert_eq!(r.json()["error"]["code"], "AgentWorking", "{}", r.text());
}

/// An agent run cut short by opening another project does not hold the user when they come back to it.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_left_in_another_project_does_not_hold_the_user() {
    let core = Core::boot().await;
    let (dir_a, seq_a, _) = core.with_project().await;
    begin(&core).await;
    let b = core.tmp.path().join("다른 프로젝트");
    assert_eq!(
        core.post("/api/project/create", json!({ "dir": b, "name": "B" }))
            .await
            .status,
        200
    );
    assert_eq!(
        core.post("/api/project/open", json!({ "dir": dir_a }))
            .await
            .status,
        200
    );
    assert_eq!(
        core.get("/api/agent-work").await.json()["editing"],
        json!([])
    );
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [marker(&seq_a)] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

/// "ovs-core" is the core's own name: no client may use it (it is never held by Stop).
#[tokio::test(flavor = "multi_thread")]
async fn no_client_may_act_as_the_core() {
    let core = Core::boot().await;
    let (_, seq, _) = core.with_project().await;
    let me = json!({ "kind": "agent", "name": "ovs-core" });
    let r = core
        .post("/api/runs", json!({ "actor": me, "description": "x" }))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = core
        .post("/api/ops", json!({ "actor": me, "ops": [marker(&seq)] }))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
}

/// The pending edits an agent reads first after a channel event carry the stopped state too.
#[tokio::test(flavor = "multi_thread")]
async fn comments_carry_the_stopped_state() {
    let core = Core::boot().await;
    core.with_project().await;
    core.post("/api/agent-work/stop", json!({})).await;
    assert_eq!(
        core.get("/api/comments").await.json()["stopped"]["by"],
        "user"
    );
}
