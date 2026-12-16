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
async fn external_without_a_connected_agent_is_no_agent() {
    let e = env().await;
    let ids = add_comments(&e.core, &e.seq, 1).await;
    let s = e
        .core
        .api("PUT", "/api/settings", Some(json!({ "agent": "external" })))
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
        json!({ "agent": "claude", "customCommand": null, "autoApproveOvsTools": true, "claudeAuth": "plan", "developerMode": false,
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

// --- who is editing: Claude in OVS or the Claude Code desktop app (one at a time) ---------------------------------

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

/// Nobody is in control at first; the first side to edit takes it, and keeps it until the user switches.
#[tokio::test(flavor = "multi_thread")]
async fn the_first_side_to_edit_takes_control() {
    let e = env().await;
    assert_eq!(
        control(&e.core).await,
        json!({ "owner": "none", "request": null })
    );
    let r = claim(&e.core, "external").await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(control(&e.core).await["owner"], "external");
    // Claude in OVS is off while the desktop app edits: a message to it is refused, nothing starts.
    let p = e
        .core
        .post("/api/chat/prompt", json!({ "text": "hi" }))
        .await;
    assert_eq!(p.status, 409);
    assert_eq!(p.json()["error"]["code"], "ExternalInControl");
    assert!(e.agent.spawns.lock().unwrap().is_empty());
}

/// While Claude in OVS edits, the desktop app's edits are refused and OVS shows its request to take over.
#[tokio::test(flavor = "multi_thread")]
async fn while_claude_in_ovs_edits_the_desktop_app_must_ask() {
    let e = env().await;
    e.agent.turn(vec![Step::Chunk("hi")]);
    e.core
        .post("/api/chat/prompt", json!({ "text": "hello" }))
        .await;
    until_chat(&e.core, "ready").await;
    assert_eq!(control(&e.core).await["owner"], "inApp");

    let mut ws = e.core.events().await;
    let r = claim(&e.core, "external").await;
    assert_eq!(r.status, 409);
    assert_eq!(r.json()["error"]["code"], "NotInControl");
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Hand over to the desktop app")
    );
    let c = control(&e.core).await;
    assert_eq!(c["owner"], "inApp");
    assert_eq!(c["request"]["client"], "claude-code");
    ws.wait_for(|m| m["type"] == "control" && m["request"]["client"] == "claude-code")
        .await;

    // The user hands over: Claude in OVS stops, the desktop app may edit, the request is gone.
    let h = e
        .core
        .post("/api/control", json!({ "owner": "external" }))
        .await;
    assert_eq!(h.status, 200, "{}", h.text());
    assert_eq!(
        control(&e.core).await,
        json!({ "owner": "external", "request": null })
    );
    until("the in-OVS agent stopped", || {
        e.agent.kills.load(Ordering::SeqCst) == 1
    })
    .await;
    assert_eq!(claim(&e.core, "external").await.status, 200);
    assert_eq!(claim(&e.core, "inApp").await.status, 409);

    // And back: Claude in OVS takes over again and the desktop app is refused.
    e.core
        .post("/api/control", json!({ "owner": "inApp" }))
        .await;
    assert_eq!(control(&e.core).await["owner"], "inApp");
    assert_eq!(claim(&e.core, "external").await.status, 409);
}

/// Choosing the desktop app in the picker hands it control; choosing Claude in OVS again takes it back.
#[tokio::test(flavor = "multi_thread")]
async fn the_picker_choice_sets_who_is_in_control() {
    let e = env().await;
    e.core
        .api("PUT", "/api/settings", Some(json!({ "agent": "external" })))
        .await;
    assert_eq!(control(&e.core).await["owner"], "external");
    assert_eq!(claim(&e.core, "inApp").await.status, 409);
    e.core
        .api("PUT", "/api/settings", Some(json!({ "agent": "claude" })))
        .await;
    assert_eq!(control(&e.core).await["owner"], "inApp");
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
