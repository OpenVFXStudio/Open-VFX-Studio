//! The chat, settings and key routes, and Send to agent through the in-app chat (the agent is [`FakeAgent`]).
use crate::common;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use common::fake_acp::{FakeAcpSpawner, FakeAgent, Step};
use common::*;
use ovs_core::AGENT_PROMPT;
use ovs_core::acp_launch::{AcpRuntime, CLAUDE_ADAPTER, CODEX_ADAPTER, adapter_entry};
use ovs_core::secrets::{MemorySecrets, Secrets};
use serde_json::{Value, json};

struct Env {
    core: Core,
    agent: Arc<FakeAgent>,
    secrets: Arc<MemorySecrets>,
    seq: String,
    _agents: Tmp,
}

async fn env() -> Env {
    let agent = FakeAgent::new();
    let agents = Tmp::new("ovs-agents-");
    for pkg in [CLAUDE_ADAPTER, CODEX_ADAPTER] {
        let entry = adapter_entry(agents.path(), pkg);
        std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
        std::fs::write(&entry, "// adapter").unwrap();
    }
    let secrets = Arc::new(MemorySecrets::default());
    let core = Core::boot_with(Boot {
        spawner: Some(Arc::new(FakeAcpSpawner(agent.clone()))),
        agent_runtime: Some(AcpRuntime {
            node: Some(PathBuf::from("node")),
            agents_dir: agents.path().to_path_buf(),
        }),
        secrets: Some(secrets.clone()),
        ..Default::default()
    })
    .await;
    let (_, seq, _) = core.with_project().await;
    Env {
        core,
        agent,
        secrets,
        seq,
        _agents: agents,
    }
}

async fn add_comments(core: &Core, seq: &str, n: usize) -> Vec<String> {
    let mut ids = Vec::new();
    for i in 0..n {
        let r = core
            .post(
                "/api/comments",
                json!({ "sequence": seq, "comment": { "at": 10 * i, "text": format!("fix {i}") } }),
            )
            .await;
        ids.push(r.json()["comment"]["id"].as_str().unwrap().to_string());
    }
    ids
}

fn status_of(core: &Core, seq: &str, id: &str) -> String {
    let (_, state) = core.handle().service().require().unwrap();
    let c = state.sequences[seq]
        .comments
        .iter()
        .find(|c| c.id == id)
        .unwrap();
    serde_json::to_value(c.status)
        .unwrap()
        .as_str()
        .unwrap()
        .to_string()
}

async fn chat_state(core: &Core) -> String {
    core.get("/api/chat").await.json()["status"]["state"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

async fn until_chat(core: &Core, want: &str) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if chat_state(core).await == want {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for chat state {want}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn send_to_agent_marks_the_comments_sent_and_prompts_the_in_app_agent() {
    let e = env().await;
    let ids = add_comments(&e.core, &e.seq, 2).await;
    e.agent.turn(vec![Step::Chunk("on it")]);
    let r = e
        .core
        .post("/api/send-to-agent", json!({ "sequence": e.seq }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json(), json!({ "via": "chat", "agent": "Claude Code" }));
    for id in &ids {
        assert_eq!(status_of(&e.core, &e.seq, id), "sent");
    }
    until_chat(&e.core, "ready").await;
    assert_eq!(e.agent.prompts(), vec![AGENT_PROMPT.to_string()]);
    assert_eq!(
        AGENT_PROMPT,
        "Open VFX Studio has pending edit requests from the user. Call get_pending_edits, then call begin_run with a one-line description, make the edits with the ovs tools, call resolve_pending_edit for each one with what you did, and finish with end_run. Do not render unless a request asks for it."
    );
    let chat = e.core.get("/api/chat").await.json();
    assert_eq!(
        chat["entries"][0]["text"],
        "Make my 2 pending edits (review comments)."
    );
}

/// Review Focus 1: the agent dies mid-turn → chat error, and the comments of that turn are `pending` again.
#[tokio::test(flavor = "multi_thread")]
async fn the_agent_dying_hands_the_sent_comments_back() {
    let e = env().await;
    let ids = add_comments(&e.core, &e.seq, 1).await;
    e.agent.turn(vec![Step::Die {
        stderr: "fatal: crashed",
    }]);
    e.core
        .post("/api/send-to-agent", json!({ "sequence": e.seq }))
        .await;
    until_chat(&e.core, "error").await;
    until("pending again", || {
        status_of(&e.core, &e.seq, &ids[0]) == "pending"
    })
    .await;
    let chat = e.core.get("/api/chat").await.json();
    assert_eq!(chat["status"]["error"], "fatal: crashed");
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_the_chat_hands_the_comments_back() {
    let e = env().await;
    let ids = add_comments(&e.core, &e.seq, 1).await;
    e.agent.turn(vec![Step::Hold]);
    e.core
        .post("/api/send-to-agent", json!({ "sequence": e.seq }))
        .await;
    until("the turn", || e.agent.prompts().len() == 1).await;
    let r = e.core.post("/api/chat/stop", json!({})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    until_chat(&e.core, "idle").await;
    until("pending again", || {
        status_of(&e.core, &e.seq, &ids[0]) == "pending"
    })
    .await;
    assert_eq!(e.agent.kills.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn own_app_without_a_connected_agent_is_no_agent() {
    let e = env().await;
    let ids = add_comments(&e.core, &e.seq, 1).await;
    let s = e
        .core
        .api("PUT", "/api/settings", Some(json!({ "talk": "ownApp" })))
        .await;
    assert_eq!(s.status, 200, "{}", s.text());
    let r = e
        .core
        .post("/api/send-to-agent", json!({ "sequence": e.seq }))
        .await;
    assert_eq!(r.status, 409);
    assert_eq!(r.json()["error"]["code"], "NoAgent");
    assert_eq!(status_of(&e.core, &e.seq, &ids[0]), "pending");
    assert!(e.agent.spawns.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn background_mode_is_gone() {
    let e = env().await;
    let ids = add_comments(&e.core, &e.seq, 1).await;
    let r = e
        .core
        .post(
            "/api/send-to-agent",
            json!({ "sequence": e.seq, "mode": "background" }),
        )
        .await;
    assert_eq!(r.status, 400);
    assert_eq!(status_of(&e.core, &e.seq, &ids[0]), "pending");
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_round_trip_and_changing_the_agent_stops_the_session() {
    let e = env().await;
    let d = e.core.get("/api/settings").await;
    assert_eq!(d.status, 200);
    assert_eq!(
        d.json(),
        json!({ "agent": "claude", "talk": "here", "customCommand": null, "autoApproveOvsTools": true, "claudeAuth": "plan", "developerMode": false,
                "modelQuality": "balanced", "engineIdleMinutes": 15, "engineRamShare": 0.5,
                "recordWithoutAsking": false, "showAdultAddons": false, "keys": { "anthropic": false, "openai": false } })
    );
    e.agent.turn(vec![Step::Chunk("hi")]);
    e.core
        .post("/api/chat/prompt", json!({ "text": "hello" }))
        .await;
    until_chat(&e.core, "ready").await;

    let r = e
        .core
        .api(
            "PUT",
            "/api/settings",
            Some(json!({ "agent": "codex", "autoApproveOvsTools": false })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["agent"], "codex");
    assert_eq!(r.json()["autoApproveOvsTools"], false);
    let file: Value = serde_json::from_str(
        &std::fs::read_to_string(e.core.home.path().join("settings.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(file["agent"], "codex");
    until_chat(&e.core, "idle").await;
    assert_eq!(e.agent.kills.load(Ordering::SeqCst), 1);

    for bad in [
        json!({ "agent": "robot" }),
        json!({ "claudeAuth": "free" }),
        json!({ "autoApproveOvsTools": "yes" }),
        json!({ "customCommand": 5 }),
    ] {
        let r = e.core.api("PUT", "/api/settings", Some(bad.clone())).await;
        assert_eq!(r.status, 400, "{bad}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_reject_an_unknown_quality() {
    let e = env().await;
    for bad in [
        json!({ "modelQuality": "ultra" }),
        json!({ "modelQuality": 3 }),
        json!({ "engineIdleMinutes": 7 }),
        json!({ "engineIdleMinutes": "15" }),
        json!({ "engineRamShare": 0.9 }),
        json!({ "engineRamShare": "half" }),
    ] {
        let r = e.core.api("PUT", "/api/settings", Some(bad.clone())).await;
        assert_eq!(r.status, 400, "{bad}");
        assert_eq!(r.json()["error"]["code"], "Invalid", "{bad}: {}", r.text());
    }
    let r = e
        .core
        .api(
            "PUT",
            "/api/settings",
            Some(json!({ "modelQuality": "fastest", "engineIdleMinutes": 0, "engineRamShare": 0.25 })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let s = e.core.get("/api/settings").await.json();
    assert_eq!(s["modelQuality"], "fastest");
    assert_eq!(s["engineIdleMinutes"], 0);
    assert_eq!(s["engineRamShare"], 0.25);
    for ok in [
        json!({ "engineIdleMinutes": 5 }),
        json!({ "engineIdleMinutes": 60 }),
        json!({ "engineRamShare": 0.75 }),
        json!({ "modelQuality": "best" }),
    ] {
        let r = e.core.api("PUT", "/api/settings", Some(ok.clone())).await;
        assert_eq!(r.status, 200, "{ok}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_is_stored_in_the_keychain_and_never_returned() {
    let e = env().await;
    let r = e
        .core
        .api(
            "PUT",
            "/api/agent-keys/anthropic",
            Some(json!({ "key": "  sk-ant-test-1  " })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json(), json!({ "set": true }));
    assert_eq!(e.secrets.get("anthropic").as_deref(), Some("sk-ant-test-1"));
    let s = e.core.get("/api/settings").await;
    assert_eq!(
        s.json()["keys"],
        json!({ "anthropic": true, "openai": false })
    );
    assert!(!s.text().contains("sk-ant"));
    let file =
        std::fs::read_to_string(e.core.home.path().join("settings.json")).unwrap_or_default();
    assert!(!file.contains("sk-ant"));

    let d = e
        .core
        .api("DELETE", "/api/agent-keys/anthropic", None)
        .await;
    assert_eq!(d.json(), json!({ "set": false }));
    assert_eq!(e.secrets.get("anthropic"), None);

    for (path, body) in [
        ("/api/agent-keys/google", json!({ "key": "x" })),
        ("/api/agent-keys/openai", json!({ "key": "   " })),
        ("/api/agent-keys/openai", json!({ "key": "k".repeat(513) })),
        ("/api/agent-keys/openai", json!({})),
    ] {
        let r = e.core.api("PUT", path, Some(body)).await;
        assert_eq!(r.status, 400, "{path}");
    }
}

/// A chat waiting for a sign-in restarts with the key once one is saved, and the waiting prompt then runs.
#[tokio::test(flavor = "multi_thread")]
async fn saving_a_key_restarts_a_chat_waiting_for_sign_in() {
    let e = env().await;
    e.agent.needs_auth.store(true, Ordering::SeqCst);
    e.agent.turn(vec![Step::Chunk("done")]);
    e.core
        .post("/api/chat/prompt", json!({ "text": "hello" }))
        .await;
    until_chat(&e.core, "needsSignIn").await;
    e.agent.needs_auth.store(false, Ordering::SeqCst); // the key is what was missing
    e.core
        .api(
            "PUT",
            "/api/agent-keys/anthropic",
            Some(json!({ "key": "sk-ant-x" })),
        )
        .await;
    until_chat(&e.core, "ready").await;
    let spawns = e.agent.spawns.lock().unwrap().clone();
    assert_eq!(spawns.len(), 2);
    assert!(
        spawns[1]
            .env
            .iter()
            .any(|(k, v)| k == "ANTHROPIC_API_KEY" && v == "sk-ant-x")
    );
    assert_eq!(e.agent.prompts(), vec!["hello".to_string()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_routes_validate_and_answer() {
    let e = env().await;
    let empty = e.core.get("/api/chat").await;
    assert_eq!(empty.status, 200);
    assert_eq!(empty.json()["status"]["state"], "idle");
    assert_eq!(empty.json()["entries"], json!([]));

    for bad in [json!({}), json!({ "text": "" }), json!({ "text": 3 })] {
        let r = e.core.post("/api/chat/prompt", bad.clone()).await;
        assert_eq!(r.status, 400, "{bad}");
    }
    let r = e
        .core
        .post(
            "/api/chat/permission",
            json!({ "requestId": "p404", "optionId": "allow" }),
        )
        .await;
    assert_eq!(r.status, 404);
    let r = e
        .core
        .post("/api/chat/sign-in", json!({ "methodId": "x" }))
        .await;
    assert_eq!(r.status, 409);
    assert_eq!(e.core.post("/api/chat/cancel", json!({})).await.status, 200);

    e.agent.turn(vec![Step::Permission {
        tool_id: "t1",
        title: "Bash: ls",
        meta: json!({}),
    }]);
    e.core
        .post("/api/chat/prompt", json!({ "text": "list" }))
        .await;
    let mut ws = e.core.events().await;
    let ev = ws
        .wait_for(|m| m["type"] == "chat" && m["entry"]["role"] == "permission")
        .await;
    let rid = ev["entry"]["permission"]["requestId"]
        .as_str()
        .unwrap()
        .to_string();
    let r = e
        .core
        .post(
            "/api/chat/permission",
            json!({ "requestId": rid, "optionId": "allow" }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    until_chat(&e.core, "ready").await;
    assert_eq!(
        e.agent.outcomes.lock().unwrap()[0],
        json!({ "outcome": "selected", "optionId": "allow" })
    );
}

#[tokio::test(flavor = "multi_thread")]
/// The welcome screen's chat (spec: floating agent): with no project open a message is taken, not refused with
/// NoProject; the agent works in OVS's own folder until a project opens.
async fn prompting_without_a_project_is_taken() {
    let agent = FakeAgent::new();
    let core = Core::boot_with(Boot {
        spawner: Some(Arc::new(FakeAcpSpawner(agent.clone()))),
        ..Default::default()
    })
    .await;
    let r = core.post("/api/chat/prompt", json!({ "text": "hi" })).await;
    assert_ne!(r.json()["error"]["code"], "NoProject", "{}", r.text());
}

// --- who has the project: the agent in OVS or one in its own app --------------------------------------------------

async fn control(core: &Core) -> Value {
    core.get("/api/control").await.json()
}

async fn claim(core: &Core, side: &str) -> Resp {
    core.post(
        "/api/control/claim",
        json!({ "side": side, "client": "claude-code" }),
    )
    .await
}

async fn say(e: &Env, text: &str) -> Resp {
    e.core
        .post("/api/chat/prompt", json!({ "text": text }))
        .await
}

const FREE: fn() -> Value = || json!({ "owner": "none", "request": null });

/// An agent in its own app gets the project without a question while the agent in OVS does nothing: before anybody
/// began, and after the agent in OVS has answered.
#[tokio::test(flavor = "multi_thread")]
async fn an_outside_agent_needs_no_question_while_the_agent_in_ovs_is_idle() {
    let e = env().await;
    assert_eq!(control(&e.core).await, FREE());
    assert_eq!(claim(&e.core, "external").await.status, 200);
    assert_eq!(control(&e.core).await["owner"], "external");

    e.agent.turn(vec![Step::Chunk("hi")]);
    assert_eq!(
        say(&e, "hello").await.status,
        200,
        "the chat is open to the user all the same"
    );
    until_chat(&e.core, "ready").await;
    // It has finished: it holds nothing, and its session goes on.
    assert_eq!(control(&e.core).await, FREE());
    assert_eq!(claim(&e.core, "external").await.status, 200);
    assert_eq!(chat_state(&e.core).await, "ready");
    assert_eq!(e.agent.kills.load(Ordering::SeqCst), 0);
}

/// While the agent in OVS works, one in its own app is refused and OVS asks the user; "let it" stops the work here.
#[tokio::test(flavor = "multi_thread")]
async fn while_the_agent_in_ovs_works_an_outside_agent_must_ask() {
    let e = env().await;
    e.agent.turn(vec![Step::Chunk("on it"), Step::Hold]);
    say(&e, "hello").await;
    until_chat(&e.core, "working").await;
    assert_eq!(control(&e.core).await["owner"], "inApp");

    // What it has open: a run of its own, as its chains have.
    let run = |side: &str| json!({ "actor": { "kind": "agent", "name": "claude-code" }, "description": side, "side": side });
    let here = e.core.post("/api/runs", run("inApp")).await.json();
    let there = e.core.post("/api/runs", run("external")).await.json();

    let mut ws = e.core.events().await;
    let r = claim(&e.core, "external").await;
    assert_eq!(r.status, 409);
    assert_eq!(r.json()["error"]["code"], "NotInControl");
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Stop it and let this one edit")
    );
    let c = control(&e.core).await;
    assert_eq!(c["owner"], "inApp");
    assert_eq!(c["request"]["client"], "claude-code");
    ws.wait_for(|m| m["type"] == "control" && m["request"]["client"] == "claude-code")
        .await;

    let h = e
        .core
        .post("/api/control", json!({ "owner": "external" }))
        .await;
    assert_eq!(h.status, 200, "{}", h.text());
    assert_eq!(
        control(&e.core).await,
        json!({ "owner": "external", "request": null })
    );
    until("the agent in OVS stopped", || {
        e.agent.kills.load(Ordering::SeqCst) == 1
    })
    .await;
    assert_eq!(claim(&e.core, "external").await.status, 200);
    // A tool call left over from the stopped session does not take the project back, and its open run takes no more.
    assert_eq!(claim(&e.core, "inApp").await.status, 409);
    let work = e.core.get("/api/agent-work").await.json();
    assert_eq!(work["editing"].as_array().unwrap().len(), 1, "{work}");
    assert_eq!(work["editing"][0]["runId"], there["id"]);
    let late = e
        .core
        .post(
            "/api/ops",
            json!({ "actor": { "kind": "agent", "name": "claude-code" }, "runId": here["id"], "ops": [
                { "op": "addTrack", "sequence": e.seq, "kind": "video", "name": "late" }] }),
        )
        .await;
    assert_ne!(late.status, 200, "{}", late.text());
    assert_eq!(control(&e.core).await["owner"], "external");
}

/// "Finish here first" is one answer for the whole piece of work: the agent may try again, the user is not asked again.
/// The end of the work lets it in by itself.
#[tokio::test(flavor = "multi_thread")]
async fn finish_here_first_is_asked_once_and_ends_with_the_work() {
    let e = env().await;
    e.agent.turn(vec![Step::Hold]);
    say(&e, "hello").await;
    until_chat(&e.core, "working").await;
    claim(&e.core, "external").await;
    e.core
        .post("/api/control", json!({ "owner": "inApp" }))
        .await;
    assert_eq!(control(&e.core).await["request"], Value::Null);
    assert_eq!(claim(&e.core, "external").await.status, 409);
    assert_eq!(
        control(&e.core).await["request"],
        Value::Null,
        "not asked again"
    );
    assert_eq!(chat_state(&e.core).await, "working");

    e.agent.release();
    until_chat(&e.core, "ready").await;
    assert_eq!(control(&e.core).await, FREE());
    assert_eq!(claim(&e.core, "external").await.status, 200);

    // The next piece of work asks anew.
    e.agent.turn(vec![Step::Hold]);
    say(&e, "more").await;
    until_chat(&e.core, "working").await;
    claim(&e.core, "external").await;
    assert_eq!(control(&e.core).await["request"]["client"], "claude-code");
    // Unanswered, the question goes with the work it was about.
    e.agent.release();
    until_chat(&e.core, "ready").await;
    assert_eq!(control(&e.core).await, FREE());
}

/// The user writes to the agent in OVS while an outside agent's run is open: it starts at once and has the project; the
/// outside agent's next edit asks, its run stays open, and both runs stay their own undo step.
#[tokio::test(flavor = "multi_thread")]
async fn the_agent_in_ovs_may_start_while_an_outside_run_is_open() {
    let e = env().await;
    assert_eq!(claim(&e.core, "external").await.status, 200);
    let run = |name: &'static str, side: &'static str| json!({ "actor": { "kind": "agent", "name": name }, "description": side, "side": side });
    let track = |name: &str, run: &Value, label: &str| {
        json!({ "actor": { "kind": "agent", "name": name }, "runId": run["id"], "ops": [
            { "op": "addTrack", "sequence": e.seq, "kind": "video", "name": label }] })
    };
    let outside = e
        .core
        .post("/api/runs", run("codex", "external"))
        .await
        .json();
    e.core
        .post("/api/ops", track("codex", &outside, "from outside"))
        .await;

    e.agent.turn(vec![Step::Hold]);
    assert_eq!(say(&e, "hello").await.status, 200);
    until_chat(&e.core, "working").await;
    assert_eq!(control(&e.core).await["owner"], "inApp");
    assert_eq!(claim(&e.core, "inApp").await.status, 200);
    let here = e
        .core
        .post("/api/runs", run("claude-code", "inApp"))
        .await
        .json();
    e.core
        .post("/api/ops", track("claude-code", &here, "from the chat"))
        .await;
    assert_eq!(claim(&e.core, "external").await.status, 409);
    assert_eq!(
        e.core.get("/api/agent-work").await.json()["editing"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    e.agent.release();
    until_chat(&e.core, "ready").await;
    // Free again: the outside agent goes on in its own run.
    assert_eq!(claim(&e.core, "external").await.status, 200);
    let r = e
        .core
        .post("/api/ops", track("codex", &outside, "from outside, later"))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    for id in [&outside["id"], &here["id"]] {
        e.core
            .post(
                &format!("/api/runs/{}/end", id.as_str().unwrap()),
                json!({}),
            )
            .await;
    }
    let undone = e
        .core
        .post("/api/undo", json!({ "runId": outside["id"] }))
        .await
        .json();
    assert_eq!(undone["undone"], 2, "{undone}");
    let (_, st) = e.core.handle().service().require().unwrap();
    let names: Vec<String> = st.sequences[&e.seq]
        .tracks
        .iter()
        .map(|t| t.name.clone())
        .collect();
    assert!(names.contains(&"from the chat".to_string()), "{names:?}");
    assert!(
        !names.iter().any(|n| n.starts_with("from outside")),
        "{names:?}"
    );
}

/// Both begin at the same moment, many times over: one side always has the project, never both, and the message is
/// never lost.
#[tokio::test(flavor = "multi_thread")]
async fn both_starting_at_once_leaves_one_side_with_the_project() {
    let e = env().await;
    for i in 0..12 {
        e.agent.turn(vec![Step::Hold]);
        let (p, c) = tokio::join!(say(&e, "go"), claim(&e.core, "external"));
        assert_eq!(p.status, 200);
        assert!([200, 409].contains(&c.status), "{}", c.text());
        until_chat(&e.core, "working").await;
        // Whoever was first, the agent in OVS works now: it has the project, and the other asks.
        assert_eq!(claim(&e.core, "inApp").await.status, 200);
        assert_eq!(control(&e.core).await["owner"], "inApp");
        assert_eq!(claim(&e.core, "external").await.status, 409);
        e.agent.release();
        until_chat(&e.core, "ready").await;
        assert_eq!(control(&e.core).await, FREE());
        assert_eq!(e.agent.prompts().len(), i + 1);
    }
}

/// A message that waits for a sign-in is not work: an outside agent is not held up by it. Signed in, the work takes over.
#[tokio::test(flavor = "multi_thread")]
async fn waiting_for_a_sign_in_does_not_hold_the_project() {
    let e = env().await;
    e.agent.needs_auth.store(true, Ordering::SeqCst);
    *e.agent.auth_methods.lock().unwrap() = json!([{ "id": "login", "name": "Sign in" }]);
    e.agent.turn(vec![Step::Hold]);
    say(&e, "hello").await;
    until_chat(&e.core, "needsSignIn").await;
    assert_eq!(control(&e.core).await, FREE());
    assert_eq!(claim(&e.core, "external").await.status, 200);
    let r = e
        .core
        .post("/api/chat/sign-in", json!({ "methodId": "login" }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    until_chat(&e.core, "working").await;
    assert_eq!(control(&e.core).await["owner"], "inApp");
    e.agent.release();
}

/// The agent in OVS stopped by the user, or gone with an error, lets go of the project.
#[tokio::test(flavor = "multi_thread")]
async fn stopping_or_failing_lets_go_of_the_project() {
    let e = env().await;
    e.agent.turn(vec![Step::Hold]);
    say(&e, "hello").await;
    until_chat(&e.core, "working").await;
    e.core.post("/api/chat/stop", json!({})).await;
    assert_eq!(control(&e.core).await, FREE());
    e.agent.turn(vec![Step::Die { stderr: "fatal" }]);
    say(&e, "again").await;
    until_chat(&e.core, "error").await;
    assert_eq!(control(&e.core).await, FREE());
}

/// The tab is where the user talks, not a lock: changing it hands nothing over and stops nothing.
#[tokio::test(flavor = "multi_thread")]
async fn where_the_user_talks_changes_nothing_about_who_has_the_project() {
    let e = env().await;
    e.agent.turn(vec![Step::Hold]);
    say(&e, "hello").await;
    until_chat(&e.core, "working").await;
    for talk in ["ownApp", "here", "ownApp"] {
        let r = e
            .core
            .api("PUT", "/api/settings", Some(json!({ "talk": talk })))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        assert_eq!(r.json()["talk"], talk);
        assert_eq!(r.json()["agent"], "claude");
        assert_eq!(control(&e.core).await["owner"], "inApp");
        assert_eq!(chat_state(&e.core).await, "working");
    }
    assert_eq!(e.agent.kills.load(Ordering::SeqCst), 0);
    e.agent.release();
    for bad in [json!({ "talk": "phone" }), json!({ "agent": "external" })] {
        let r = e.core.api("PUT", "/api/settings", Some(bad.clone())).await;
        assert_eq!(r.status, 400, "{bad}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn control_routes_validate() {
    let e = env().await;
    for bad in [json!({}), json!({ "owner": "both" })] {
        assert_eq!(
            e.core.post("/api/control", bad.clone()).await.status,
            400,
            "{bad}"
        );
    }
    for bad in [json!({}), json!({ "side": "phone", "client": "x" })] {
        assert_eq!(
            e.core.post("/api/control/claim", bad.clone()).await.status,
            400,
            "{bad}"
        );
    }
}

/// A message to the in-app agent is the user telling agents to go on: it clears Stop.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_message_resumes_after_stop() {
    let e = env().await;
    e.core.post("/api/agent-work/stop", json!({})).await;
    assert!(!e.core.get("/api/agent-work").await.json()["stopped"].is_null());
    e.agent.turn(vec![Step::Chunk("ok")]);
    let r = e
        .core
        .post("/api/chat/prompt", json!({ "text": "go on" }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(e.core.get("/api/agent-work").await.json()["stopped"].is_null());
}

// --- conversations (spec: 2026-12-08-agent-conversations-design.md) ------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn the_conversation_routes_list_start_open_and_delete() {
    let e = env().await;
    let mut ws = e.core.events().await;
    e.agent.turn(vec![Step::Chunk("hi")]);
    e.core
        .post("/api/chat/prompt", json!({ "text": "hello there" }))
        .await;
    let ev = ws
        .wait_for(|v| {
            v["type"] == "chat_conversations"
                && v["conversations"].as_array().is_some_and(|a| !a.is_empty())
        })
        .await;
    let id = ev["current"].as_str().unwrap().to_string();
    assert_eq!(ev["conversations"][0]["title"], "hello there");
    until("ready", || {
        e.core.handle().chat().status().state == ovs_core::chat::ChatState::Ready
    })
    .await;

    let list = e.core.get("/api/chat/conversations").await.json();
    assert_eq!(list["current"], json!(id));
    assert_eq!(list["conversations"][0]["entries"], 2);

    let r = e.core.post("/api/chat/new", json!({})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    ws.wait_for(|v| v["type"] == "chat_conversations" && v["current"].is_null())
        .await;
    assert_eq!(e.core.get("/api/chat").await.json()["entries"], json!([]));

    assert_eq!(
        e.core
            .post("/api/chat/open", json!({ "id": id }))
            .await
            .status,
        200
    );
    assert_eq!(
        e.core.get("/api/chat").await.json()["entries"][0]["text"],
        "hello there"
    );
    assert_eq!(
        e.core
            .post("/api/chat/open", json!({ "id": "nope" }))
            .await
            .status,
        404
    );

    let r = e
        .core
        .api(
            "DELETE",
            &format!("/api/chat/conversations/{id}"),
            Some(json!({})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        e.core.get("/api/chat/conversations").await.json()["conversations"],
        json!([])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn starting_a_new_conversation_while_the_agent_works_is_409_until_forced() {
    let e = env().await;
    e.agent.turn(vec![Step::Hold]);
    e.core
        .post("/api/chat/prompt", json!({ "text": "long job" }))
        .await;
    until("working", || {
        e.core.handle().chat().status().state == ovs_core::chat::ChatState::Working
    })
    .await;
    let r = e.core.post("/api/chat/new", json!({})).await;
    assert_eq!(r.status, 409);
    assert_eq!(r.json()["error"]["code"], "AgentWorking");
    assert_eq!(
        e.core
            .post("/api/chat/new", json!({ "force": true }))
            .await
            .status,
        200
    );
    e.agent.release();
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_project_waits_for_the_agents_turn_then_the_chat_goes_to_the_welcome_screen() {
    let e = env().await;
    e.agent.turn(vec![Step::Hold]);
    e.core
        .post("/api/chat/prompt", json!({ "text": "long job" }))
        .await;
    until("working", || {
        e.core.handle().chat().status().state == ovs_core::chat::ChatState::Working
    })
    .await;
    let r = e.core.post("/api/project/close", json!({})).await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "AgentWorking");
    assert_eq!(e.core.get("/api/project").await.status, 200);
    e.agent.release();
    until("idle", || {
        e.core.handle().chat().status().state != ovs_core::chat::ChatState::Working
    })
    .await;
    let r = e.core.post("/api/project/close", json!({})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    // The welcome screen's chat: the project's conversation is kept in the project, not shown here.
    until("desk chat", || {
        e.core.handle().chat().transcript().is_empty()
    })
    .await;
    assert_eq!(
        e.core.get("/api/chat/conversations").await.json()["conversations"],
        json!([])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_an_unknown_conversation_or_the_index_is_404_and_changes_nothing() {
    let e = env().await;
    e.agent.turn(vec![Step::Chunk("hi")]);
    e.core
        .post("/api/chat/prompt", json!({ "text": "keep me" }))
        .await;
    until("kept", || {
        !e.core
            .handle()
            .chat()
            .conversations()
            .conversations
            .is_empty()
    })
    .await;
    for id in ["index", "nope"] {
        let r = e
            .core
            .api(
                "DELETE",
                &format!("/api/chat/conversations/{id}"),
                Some(json!({})),
            )
            .await;
        assert_eq!(r.status, 404, "{id}: {}", r.text());
    }
    let list = e.core.get("/api/chat/conversations").await.json();
    assert_eq!(list["conversations"].as_array().unwrap().len(), 1);
    assert_eq!(list["conversations"][0]["title"], "keep me");
}
