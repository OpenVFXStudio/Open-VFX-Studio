//! Chains (spec: agent chains): several tool calls handed to the core at once, run in order as one run. The VFX
//! cases (a step that waits for a job) are in `vfx.rs`, next to its fake engine.
use crate::common;

use common::*;
use serde_json::{Value, json};

async fn chain(core: &Core, body: Value) -> Resp {
    core.post("/api/chains", body).await
}

async fn ended(core: &Core, id: &str) -> Value {
    for _ in 0..1500 {
        let j = core.get(&format!("/api/jobs/{id}")).await.json();
        if ["done", "failed", "cancelled"].contains(&j["state"].as_str().unwrap_or("")) {
            return j;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("chain {id} did not end");
}

fn body(steps: Value) -> Value {
    json!({ "label": "test", "actor": agent(), "side": "external", "steps": steps })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chain_runs_its_steps_in_order() {
    let core = Core::boot().await;
    let (_, seq, _) = core.with_project().await;
    let r = chain(
        &core,
        body(json!([
            { "id": "t", "tool": "add_track", "args": { "kind": "video", "name": "B roll" } },
            { "tool": "add_clip", "args": { "asset": "av", "track": { "$from": "t", "path": "id" }, "startSec": 0 } },
            { "tool": "add_marker", "args": { "atSec": 1, "label": "done" } },
        ])),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let run = r.json()["runId"].as_str().unwrap().to_string();
    let j = ended(&core, r.json()["job"]["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(j["kind"], "chain");
    let steps = j["result"]["steps"].as_array().unwrap();
    assert!(steps.iter().all(|s| s["state"] == "done"), "{j}");
    assert_eq!(steps[0]["output"]["name"], "B roll");
    assert_eq!(j["log"].as_array().unwrap().len(), 3, "{j}");
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    assert!(
        s["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "B roll")
    );
    // The chain's run is ended, and one undo takes the chain back.
    let h = core.get("/api/history?summary=1").await.json();
    let r_ = h["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == run.as_str())
        .unwrap()
        .clone();
    assert_eq!(r_["description"], "Chain: test");
    assert!(!r_["endedAt"].is_null());
    let u = core
        .post("/api/undo", json!({ "runId": run, "actor": agent() }))
        .await;
    assert_eq!(u.status, 200, "{}", u.text());
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    assert!(
        !s["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "B roll")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn stops_at_the_first_failure() {
    let core = Core::boot().await;
    core.with_project().await;
    let r = chain(
        &core,
        body(json!([
            { "tool": "add_marker", "args": { "atSec": 1, "label": "a" } },
            { "tool": "trim_item", "args": { "item": "ghost", "edge": "end", "toSec": 2 } },
            { "tool": "add_marker", "args": { "atSec": 2, "label": "b" } },
        ])),
    )
    .await;
    let run = r.json()["runId"].as_str().unwrap().to_string();
    let j = ended(&core, r.json()["job"]["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "failed", "{j}");
    let steps = j["result"]["steps"].as_array().unwrap();
    assert_eq!(
        steps
            .iter()
            .map(|s| s["state"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["done", "failed", "notRun"]
    );
    let err = j["error"].as_str().unwrap();
    assert!(err.starts_with("Step 2 (trim_item) failed: "), "{err}");
    assert!(
        err.contains(&format!("Step 1 is done; undo it with undo_run {run}")),
        "{err}"
    );
    assert!(
        err.ends_with("(files written and models installed stay)."),
        "{err}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_chain_is_refused_whole() {
    let core = Core::boot().await;
    core.with_project().await;
    let r = chain(
        &core,
        body(json!([
            { "id": "a", "tool": "get_frame", "args": { "atSec": 0 } },
            { "id": "a", "tool": "add_marker", "args": { "atSec": 1, "label": { "$from": "later", "path": "x" } } },
            { "id": "later", "tool": "begin_run", "args": { "description": "x" } },
        ])),
    )
    .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "BadChain");
    let m = r.json()["error"]["message"].as_str().unwrap().to_string();
    for want in ["get_frame", "a is used twice", "later", "begin_run"] {
        assert!(m.contains(want), "{want}: {m}");
    }
    assert_eq!(chain(&core, body(json!([]))).await.status, 400);
}

/// Bringing a model in is not a chain step: inspect_model only reads, and write_family asks the user and tries the
/// model in its own job.
#[tokio::test(flavor = "multi_thread")]
async fn bringing_a_model_in_is_not_a_step() {
    let core = Core::boot().await;
    core.with_project().await;
    let r = chain(
        &core,
        body(json!([
            { "tool": "inspect_model", "args": { "repo": "org/name" } },
            { "tool": "write_family", "args": { "family": {}, "familyPy": "x", "recipe": {}, "example": {} } },
        ])),
    )
    .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let m = r.json()["error"]["message"].as_str().unwrap().to_string();
    for want in [
        "step 1: inspect_model only reads",
        "step 2: write_family cannot be a step",
    ] {
        assert!(m.contains(want), "{want}: {m}");
    }
}

/// `export_style` only reads the project but writes a file the chain waits for, as `export_otio`: it may be a step;
/// `list_styles` only reads and may not.
#[tokio::test(flavor = "multi_thread")]
async fn export_style_is_a_step_and_list_styles_is_not() {
    let core = Core::boot().await;
    core.with_project().await;
    let r = core
        .post(
            "/api/styles",
            json!({ "name": "Neon", "doc": "# Look", "actor": human() }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let dest = core
        .tmp
        .path()
        .join("공유 폴더")
        .join("네온 스타일.ovsstyle");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    let r = chain(
        &core,
        body(json!([
            { "tool": "export_style", "args": { "style": "Neon", "path": dest } },
        ])),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = ended(&core, r.json()["job"]["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    assert!(dest.is_file());
    let r = chain(&core, body(json!([{ "tool": "list_styles", "args": {} }]))).await;
    assert_eq!(r.status, 400, "{}", r.text());
    let m = r.json()["error"]["message"].as_str().unwrap().to_string();
    assert!(m.contains("step 1: list_styles only reads"), "{m}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chain_goes_on_whoever_begins_meanwhile() {
    let core = Core::boot().await;
    core.with_project().await;
    // The chain is an outside agent's; the one in OVS has the project by the time it runs.
    let c = core
        .post(
            "/api/control/claim",
            json!({ "side": "inApp", "client": "Claude" }),
        )
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    let r = chain(
        &core,
        body(json!([{ "tool": "add_marker", "args": { "atSec": 1, "label": "a" } }])),
    )
    .await;
    let j = ended(&core, r.json()["job"]["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chain_keeps_the_agents_seen_versions() {
    let core = Core::boot().await;
    let (_, seq, v1) = core.with_project().await;
    core.post(
        "/api/ops",
        json!({ "actor": human(), "ops": [clip_op(&seq, &v1, "c1", 0, 30)] }),
    )
    .await;
    // The user moves it after the agent looked (the agent saw version 1).
    core.post(
        "/api/ops",
        json!({ "actor": human(), "ops": [{ "op": "moveItem", "sequence": seq, "item": "c1", "start": 5 }] }),
    )
    .await;
    let mut b =
        body(json!([{ "tool": "trim_item", "args": { "item": "c1", "edge": "end", "toSec": 2 } }]));
    b["seen"] = json!({ "c1": 1 });
    let r = chain(&core, b).await;
    let j = ended(&core, r.json()["job"]["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "failed", "{j}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_core_refuses_chains() {
    let core = Core::boot().await;
    core.with_project().await;
    core.post("/api/agent-work/stop", json!({})).await;
    let r = chain(
        &core,
        body(json!([{ "tool": "add_marker", "args": { "atSec": 1, "label": "a" } }])),
    )
    .await;
    assert_eq!(r.status, 409);
    assert_eq!(r.json()["error"]["code"], "Stopped");
}

#[tokio::test(flavor = "multi_thread")]
async fn status_lists_running_chains() {
    let core = Core::boot().await;
    core.with_project().await;
    let r = chain(
        &core,
        body(json!([{ "tool": "add_marker", "args": { "atSec": 1, "label": "a" } }])),
    )
    .await;
    let id = r.json()["job"]["id"].as_str().unwrap().to_string();
    ended(&core, &id).await;
    // An ended chain is not listed.
    assert_eq!(core.get("/api/status").await.json()["chains"], json!([]));
}

/// 2d UX review: an edit tool answers with what changed, and `created` names what it made (here the clip add_clip
/// made, and the caption add_caption made), so a later step reaches it by
/// `{"$from", "path": "created.0"}`.
#[tokio::test(flavor = "multi_thread")]
async fn a_step_reads_the_ids_an_edit_created() {
    let core = Core::boot().await;
    let (_, seq, _) = core.with_project().await;
    let r = chain(
        &core,
        body(json!([
            { "id": "c", "tool": "add_clip", "args": { "asset": "av", "track": "V1", "startSec": 0 } },
            { "tool": "move_item", "args": { "item": { "$from": "c", "path": "created.0" }, "startSec": 4 } },
            { "id": "k", "tool": "add_caption", "args": { "text": "hi", "startSec": 1, "durationSec": 1 } },
        ])),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = ended(&core, r.json()["job"]["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let steps = j["result"]["steps"].as_array().unwrap();
    let clip = steps[0]["output"]["created"][0]
        .as_str()
        .unwrap()
        .to_string();
    assert!(steps[0]["output"].get("ops").is_none(), "{j}");
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    let items: Vec<Value> = s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["items"].as_array().unwrap().clone())
        .collect();
    let moved = items.iter().find(|i| i["id"] == clip.as_str()).unwrap();
    assert_eq!(moved["start"], 120, "{moved}");
    // add_caption names the caption it made.
    let made: Vec<&str> = steps[2]["output"]["created"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let track = s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "caption")
        .unwrap();
    let caption = track["items"][0]["id"].as_str().unwrap();
    assert!(made.contains(&caption), "{made:?}");
}
