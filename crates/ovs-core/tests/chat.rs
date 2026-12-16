//! The in-app agent chat: the core starts the chosen ACP agent in the open project with the OVS MCP server attached,
//! streams its turn into a transcript, approves OVS tool calls (others wait for the user), handles sign-in, queues
//! prompts, and recovers from a dying agent or a project switch. The agent is [`FakeAgent`] over real pipes.
use crate::common;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use common::fake_acp::{FakeAcpSpawner, FakeAgent, Step};
use common::*;
use ovs_core::acp_launch::{AcpRuntime, CLAUDE_ADAPTER, adapter_entry};
use ovs_core::chat::{ChatHub, ChatState, EntryRole, PromptOrigin};
use ovs_core::secrets::{MemorySecrets, Secrets};
use ovs_core::settings::{Settings, save_settings};
use serde_json::{Value, json};

struct Chat {
    core: Core,
    agent: Arc<FakeAgent>,
    dir: PathBuf,
    _agents: Tmp,
}

impl Chat {
    fn hub(&self) -> Arc<ChatHub> {
        self.core.handle().chat().clone()
    }
}

/// A core with a project, Claude "installed" (its adapter entry exists, Node given), and the fake agent as the process.
async fn chat_with(secrets: Arc<dyn Secrets>) -> Chat {
    let mut c = chat_no_project(secrets).await;
    let (dir, _, _) = c.core.with_project().await;
    c.dir = dir;
    c
}

/// The same, with no project open (the welcome screen).
async fn chat_no_project(secrets: Arc<dyn Secrets>) -> Chat {
    let agent = FakeAgent::new();
    let agents = Tmp::new("ovs-agents-");
    let entry = adapter_entry(agents.path(), CLAUDE_ADAPTER);
    std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
    std::fs::write(&entry, "// adapter").unwrap();
    let core = Core::boot_with(Boot {
        spawner: Some(Arc::new(FakeAcpSpawner(agent.clone()))),
        agent_runtime: Some(AcpRuntime {
            node: Some(PathBuf::from("C:/node 홈/node.exe")),
            agents_dir: agents.path().to_path_buf(),
        }),
        secrets: Some(secrets),
        ..Default::default()
    })
    .await;
    Chat {
        core,
        agent,
        dir: PathBuf::new(),
        _agents: agents,
    }
}

async fn chat() -> Chat {
    chat_with(Arc::new(MemorySecrets::default())).await
}

fn state(hub: &ChatHub) -> ChatState {
    hub.status().state
}

async fn until_state(hub: &ChatHub, want: ChatState) {
    until(&format!("chat state {want:?}"), || state(hub) == want).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_starts_the_agent_in_the_project_with_the_ovs_mcp_server_and_streams_the_reply() {
    let c = chat().await;
    let hub = c.hub();
    let mut ws = c.core.events().await;
    c.agent.turn(vec![Step::Chunk("Hel"), Step::Chunk("lo")]);
    hub.prompt("make it red".into(), PromptOrigin::User)
        .await
        .unwrap();
    until_state(&hub, ChatState::Ready).await;
    until("the reply", || {
        hub.transcript()
            .iter()
            .any(|e| e.role == EntryRole::Agent && e.text == "Hello")
    })
    .await;

    let spawn = c.agent.spawns.lock().unwrap()[0].clone();
    assert_eq!(
        spawn.program,
        PathBuf::from("C:/node 홈/node.exe").into_os_string()
    );
    assert_eq!(spawn.cwd.as_deref(), Some(c.dir.as_path()));
    assert!(spawn.stdin_piped);

    let new = c.agent.params_of("session/new");
    assert_eq!(new.len(), 1);
    assert_eq!(new[0]["cwd"], json!(c.dir.to_string_lossy()));
    let ovs = &new[0]["mcpServers"][0];
    assert_eq!(ovs["name"], "ovs");
    assert!(
        ovs["args"].as_array().unwrap().iter().any(|a| a == "mcp"),
        "{ovs}"
    );
    let home = c.core.home.path().to_string_lossy().into_owned();
    assert!(
        ovs["env"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == "OVS_HOME" && e["value"] == json!(home)),
        "the MCP server finds this core: {ovs}"
    );
    assert_eq!(c.agent.prompts(), vec!["make it red".to_string()]);
    // The agent is told it works inside OVS: what it makes goes on the timeline with the ovs tools, not into a
    // web page or an artifact (it once answered "make a motion graphic" with an artifact link).
    let guide = new[0]["_meta"]["systemPrompt"]["append"]
        .as_str()
        .unwrap_or_default();
    assert!(guide.contains("Open VFX Studio"), "{guide}");
    assert!(
        guide.contains("write_scene") && guide.contains("add_scene"),
        "{guide}"
    );
    assert!(guide.contains("artifact"), "{guide}");

    let t = hub.transcript();
    assert_eq!(t[0].role, EntryRole::User);
    assert_eq!(t[0].text, "make it red");
    assert_eq!(t.iter().filter(|e| e.role == EntryRole::Agent).count(), 1);

    // The studio saw the state change and the entries over WS.
    ws.wait_for(|e| e["type"] == "chat" && e["status"]["state"] == "working")
        .await;
    ws.wait_for(|e| e["type"] == "chat" && e["entry"]["text"] == "Hello")
        .await;
    ws.wait_for(|e| e["type"] == "chat" && e["status"]["state"] == "ready")
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tool_calls_become_tool_entries_updated_in_place() {
    let c = chat().await;
    let hub = c.hub();
    c.agent.turn(vec![
        Step::Chunk("Trimming."),
        Step::Tool {
            id: "t1",
            title: "Trim clip",
            status: "pending",
        },
        Step::ToolUpdate {
            id: "t1",
            status: "completed",
        },
        Step::Chunk("Done."),
    ]);
    hub.prompt("trim".into(), PromptOrigin::User).await.unwrap();
    until_state(&hub, ChatState::Ready).await;
    let t = hub.transcript();
    let tools: Vec<_> = t.iter().filter(|e| e.role == EntryRole::Tool).collect();
    assert_eq!(tools.len(), 1);
    let tool = tools[0].tool.as_ref().unwrap();
    assert_eq!(tool.title, "Trim clip");
    assert_eq!(tool.status, "completed");
    // Text after the tool call is a new agent entry, so the order reads as it happened.
    let roles: Vec<_> = t.iter().map(|e| e.role).collect();
    assert_eq!(
        roles,
        vec![
            EntryRole::User,
            EntryRole::Agent,
            EntryRole::Tool,
            EntryRole::Agent
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn ovs_tool_permissions_are_approved_automatically_others_wait_for_the_user() {
    let c = chat().await;
    let hub = c.hub();
    c.agent.turn(vec![
        // Claude names the tool in _meta.claudeCode.toolName; Codex titles it "MCP <tool> on ovs".
        Step::Permission {
            tool_id: "t1",
            title: "Trim",
            meta: json!({"claudeCode": {"toolName": "mcp__ovs__trim_item"}}),
        },
        Step::Permission {
            tool_id: "t2",
            title: "MCP add_scene on ovs",
            meta: json!({}),
        },
        Step::Permission {
            tool_id: "t3",
            title: "rm -rf build",
            meta: json!({"claudeCode": {"toolName": "Bash"}}),
        },
        Step::Chunk("ok"),
    ]);
    hub.prompt("go".into(), PromptOrigin::User).await.unwrap();
    until("the Bash permission entry", || {
        hub.transcript()
            .iter()
            .any(|e| e.role == EntryRole::Permission)
    })
    .await;
    let outcomes = c.agent.outcomes.lock().unwrap().clone();
    assert_eq!(
        outcomes,
        vec![
            json!({"outcome": "selected", "optionId": "allow"}),
            json!({"outcome": "selected", "optionId": "allow"}),
        ],
        "the two OVS tools were allowed once without asking"
    );
    assert_eq!(state(&hub), ChatState::Working);
    let p = hub
        .transcript()
        .into_iter()
        .find(|e| e.role == EntryRole::Permission)
        .unwrap()
        .permission
        .unwrap();
    assert_eq!(p.title, "rm -rf build");
    assert_eq!(p.options.len(), 3);
    hub.answer_permission(&p.request_id, Some("reject"))
        .await
        .unwrap();
    until_state(&hub, ChatState::Ready).await;
    assert_eq!(
        c.agent.outcomes.lock().unwrap()[2],
        json!({"outcome": "selected", "optionId": "reject"})
    );
    let answered = hub
        .transcript()
        .into_iter()
        .find(|e| e.role == EntryRole::Permission)
        .unwrap();
    assert_eq!(
        answered.permission.unwrap().outcome.as_deref(),
        Some("reject")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn with_auto_approve_off_ovs_tools_ask_too() {
    let c = chat().await;
    save_settings(
        c.core.home.path(),
        &Settings {
            auto_approve_ovs_tools: false,
            ..Settings::default()
        },
    )
    .unwrap();
    let hub = c.hub();
    c.agent.turn(vec![Step::Permission {
        tool_id: "t1",
        title: "Trim",
        meta: json!({"claudeCode": {"toolName": "mcp__ovs__trim_item"}}),
    }]);
    hub.prompt("go".into(), PromptOrigin::User).await.unwrap();
    until("the permission entry", || {
        hub.transcript()
            .iter()
            .any(|e| e.role == EntryRole::Permission)
    })
    .await;
    assert!(c.agent.outcomes.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn auth_required_puts_the_chat_in_needs_sign_in_with_the_methods() {
    let c = chat().await;
    *c.agent.auth_methods.lock().unwrap() = json!([
        {"id": "chat-gpt", "name": "ChatGPT", "description": "Use ChatGPT"},
        {"id": "claude-ai-login", "name": "Claude Subscription",
         "_meta": {"terminal-auth": {"command": "node", "args": ["x.js", "--cli", "auth", "login", "--claudeai"], "label": "Claude Login"}}}
    ]);
    c.agent.needs_auth.store(true, Ordering::SeqCst);
    c.agent.turn(vec![Step::Chunk("signed in and done")]);
    let hub = c.hub();
    hub.prompt("hello".into(), PromptOrigin::User)
        .await
        .unwrap();
    until_state(&hub, ChatState::NeedsSignIn).await;
    let s = hub.status();
    assert!(s.error.is_none(), "{:?}", s.error);
    let m = serde_json::to_value(&s.auth_methods).unwrap();
    assert_eq!(m[0]["id"], "chat-gpt");
    assert_eq!(m[0]["kind"], json!({"type": "agent"}));
    assert_eq!(m[1]["id"], "claude-ai-login");
    assert_eq!(
        m[1]["kind"],
        json!({"type": "terminal", "command": "node", "args": ["x.js", "--cli", "auth", "login", "--claudeai"]})
    );
    assert_eq!(s.queued, 1, "the prompt waits for the sign-in");

    hub.sign_in("chat-gpt").await.unwrap();
    until_state(&hub, ChatState::Ready).await;
    assert_eq!(c.agent.params_of("authenticate")[0]["methodId"], "chat-gpt");
    assert_eq!(c.agent.prompts(), vec!["hello".to_string()]);
    assert!(
        hub.transcript()
            .iter()
            .any(|e| e.text == "signed in and done")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_while_working_is_queued_and_sent_after_the_turn() {
    let c = chat().await;
    let hub = c.hub();
    c.agent.turn(vec![Step::Chunk("first"), Step::Hold]);
    c.agent.turn(vec![Step::Chunk("second")]);
    hub.prompt("one".into(), PromptOrigin::User).await.unwrap();
    until("the first turn", || c.agent.prompts().len() == 1).await;
    hub.prompt("two".into(), PromptOrigin::User).await.unwrap();
    until("queued", || hub.status().queued == 1).await;
    assert_eq!(c.agent.prompts().len(), 1, "not sent while the turn runs");
    c.agent.release();
    until("the second turn", || c.agent.prompts().len() == 2).await;
    until_state(&hub, ChatState::Ready).await;
    assert_eq!(c.agent.prompts(), vec!["one".to_string(), "two".into()]);
    assert_eq!(hub.status().queued, 0);
    assert_eq!(c.agent.spawns.lock().unwrap().len(), 1, "one session");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_answers_a_pending_permission_cancelled_and_ends_the_turn() {
    let c = chat().await;
    let hub = c.hub();
    c.agent.turn(vec![
        Step::Permission {
            tool_id: "t1",
            title: "rm -rf build",
            meta: json!({}),
        },
        Step::WaitCancel,
    ]);
    hub.prompt("go".into(), PromptOrigin::User).await.unwrap();
    until("the permission entry", || {
        hub.transcript()
            .iter()
            .any(|e| e.role == EntryRole::Permission)
    })
    .await;
    hub.cancel().await;
    until_state(&hub, ChatState::Ready).await;
    assert_eq!(
        c.agent.outcomes.lock().unwrap()[0],
        json!({"outcome": "cancelled"})
    );
    assert_eq!(c.agent.params_of("session/cancel").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agent_dying_mid_turn_is_an_error_and_the_next_prompt_starts_a_new_one() {
    let c = chat().await;
    let hub = c.hub();
    c.agent.turn(vec![
        Step::Chunk("working"),
        Step::Die {
            stderr: "Error: model overloaded",
        },
    ]);
    c.agent.turn(vec![Step::Chunk("back")]);
    hub.prompt("one".into(), PromptOrigin::User).await.unwrap();
    until_state(&hub, ChatState::Error).await;
    let err = hub.status().error.unwrap_or_default();
    assert!(err.contains("model overloaded"), "{err}");
    hub.prompt("two".into(), PromptOrigin::User).await.unwrap();
    until_state(&hub, ChatState::Ready).await;
    assert_eq!(c.agent.spawns.lock().unwrap().len(), 2);
    assert!(hub.transcript().iter().any(|e| e.text == "back"));
}

#[tokio::test(flavor = "multi_thread")]
async fn opening_another_project_stops_the_session() {
    let c = chat().await;
    let hub = c.hub();
    c.agent.turn(vec![Step::Chunk("hi")]);
    hub.prompt("one".into(), PromptOrigin::User).await.unwrap();
    until_state(&hub, ChatState::Ready).await;
    let (other, _, _) = c.core.with_project().await;
    until("the old agent stopped", || {
        c.agent.kills.load(Ordering::SeqCst) == 1
    })
    .await;
    until_state(&hub, ChatState::Idle).await;
    assert!(
        hub.transcript().is_empty(),
        "a new project starts a new chat"
    );
    c.agent.turn(vec![Step::Chunk("hi again")]);
    hub.prompt("two".into(), PromptOrigin::User).await.unwrap();
    until_state(&hub, ChatState::Ready).await;
    let new = c.agent.params_of("session/new");
    assert_eq!(new.len(), 2);
    assert_eq!(new[1]["cwd"], json!(other.to_string_lossy()));
}

/// The welcome screen's chat (spec: floating agent): with no project open, the agent starts in OVS's own folder; a
/// project that opens during the conversation (the agent made it, or the user opened it) keeps the same session and
/// transcript.
#[tokio::test(flavor = "multi_thread")]
async fn with_no_project_the_agent_starts_in_ovs_own_folder_and_a_project_opening_keeps_the_conversation()
 {
    let c = chat_no_project(Arc::new(MemorySecrets::default())).await;
    let hub = c.hub();
    c.agent.turn(vec![Step::Chunk("on it")]);
    hub.prompt("make me a 4K project".into(), PromptOrigin::User)
        .await
        .unwrap();
    until_state(&hub, ChatState::Ready).await;
    let desk = c.core.home.path().join("agent-desk");
    assert!(desk.is_dir());
    let spawn = c.agent.spawns.lock().unwrap()[0].clone();
    assert_eq!(spawn.cwd.as_deref(), Some(desk.as_path()));

    let (_proj, _, _) = c.core.with_project().await;
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    assert_eq!(
        c.agent.kills.load(Ordering::SeqCst),
        0,
        "the conversation goes on"
    );
    assert_eq!(state(&hub), ChatState::Ready);
    assert!(
        hub.transcript()
            .iter()
            .any(|e| e.text == "make me a 4K project")
    );

    c.agent.turn(vec![Step::Chunk("done")]);
    hub.prompt("now add a title".into(), PromptOrigin::User)
        .await
        .unwrap();
    until("the second reply", || {
        hub.transcript()
            .iter()
            .any(|e| e.role == EntryRole::Agent && e.text == "done")
    })
    .await;
    assert_eq!(
        c.agent.params_of("session/new").len(),
        1,
        "the same session"
    );
    assert_eq!(
        hub.transcript()
            .iter()
            .filter(|e| e.role == EntryRole::User)
            .count(),
        2
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_api_key_never_reaches_events_or_the_transcript() {
    let secrets = Arc::new(MemorySecrets::default());
    secrets.set("anthropic", "sk-secret-123").unwrap();
    let c = chat_with(secrets).await;
    save_settings(
        c.core.home.path(),
        &Settings {
            claude_auth: ovs_core::settings::ClaudeAuth::ApiKey,
            ..Settings::default()
        },
    )
    .unwrap();
    let hub = c.hub();
    let mut ws = c.core.events().await;
    c.agent.turn(vec![Step::Chunk("hi")]);
    hub.prompt("one".into(), PromptOrigin::User).await.unwrap();
    until_state(&hub, ChatState::Ready).await;
    let spawn = c.agent.spawns.lock().unwrap()[0].clone();
    assert!(
        spawn
            .env
            .iter()
            .any(|(k, v)| k == "ANTHROPIC_API_KEY" && v == "sk-secret-123"),
        "the agent gets the key"
    );
    let mut seen = Vec::<Value>::new();
    let last = ws
        .wait_for(|e| e["type"] == "chat" && e["status"]["state"] == "ready")
        .await;
    seen.push(last);
    let all = format!(
        "{}{}{}",
        serde_json::to_string(&hub.transcript()).unwrap(),
        serde_json::to_string(&hub.status()).unwrap(),
        serde_json::to_string(&seen).unwrap()
    );
    assert!(!all.contains("sk-secret-123"));
    assert!(
        !c.agent
            .received
            .lock()
            .unwrap()
            .iter()
            .any(|m| m.to_string().contains("sk-secret-123")),
        "the key is never sent over ACP"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn shutting_down_the_core_stops_the_agent() {
    let mut c = chat().await;
    let hub = c.hub();
    c.agent.turn(vec![Step::Chunk("hi")]);
    hub.prompt("one".into(), PromptOrigin::User).await.unwrap();
    until_state(&hub, ChatState::Ready).await;
    c.core.close().await;
    until("the agent stopped", || {
        c.agent.kills.load(Ordering::SeqCst) == 1
    })
    .await;
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

/// The adapter starts its own processes (Claude Code, and its `ovs mcp`). Stopping the chat must end them all, or
/// they would keep running — and keep editing — on Windows, where killing a parent leaves its children.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn stopping_the_chat_kills_the_agents_whole_process_tree() {
    let tmp = Tmp::new("ovs-chat-tree-");
    let dir = tmp.path().join("agent dir");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("hang.cjs"),
        "require('fs').writeFileSync(require('path').join(__dirname, 'pid.txt'), String(process.pid));\n\
         setInterval(() => {}, 1e9);\n",
    )
    .unwrap();
    // The "agent": starts a grandchild and then waits on stdin forever (never answers ACP).
    std::fs::write(
        dir.join("agent.cjs"),
        "require('child_process').spawn(process.execPath, [require('path').join(__dirname, 'hang.cjs')], { stdio: 'ignore' });\n\
         process.stdin.resume();\n",
    )
    .unwrap();
    let core = Core::boot().await;
    core.with_project().await;
    save_settings(
        core.home.path(),
        &Settings {
            agent: ovs_core::settings::AgentChoice::Custom,
            custom_command: Some(format!(
                "\"{}\" \"{}\"",
                node().display(),
                dir.join("agent.cjs").display()
            )),
            ..Settings::default()
        },
    )
    .unwrap();
    let hub = core.handle().chat().clone();
    hub.prompt("hi".into(), PromptOrigin::User).await.unwrap();
    let pid_file = dir.join("pid.txt");
    until("the grandchild pid", || {
        std::fs::read_to_string(&pid_file).is_ok_and(|s| !s.is_empty())
    })
    .await;
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(pid_alive(pid));
    hub.stop().await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while pid_alive(pid) && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let alive = pid_alive(pid);
    if alive {
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .output();
    }
    assert!(!alive, "the agent's grandchild {pid} still runs after Stop");
}

async fn add_comments(core: &Core, n: usize) -> (String, Vec<String>) {
    let (_, state) = core.handle().service().require().unwrap();
    let seq = state.project.main_sequence.clone();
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
    (seq, ids)
}

fn comment_status(core: &Core, seq: &str, id: &str) -> String {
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

/// No Send button: any message to the agent carries the open review comments, which the agent reads itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_tells_the_agent_about_the_open_comments_and_marks_them_sent() {
    let c = chat().await;
    let hub = c.hub();
    let (seq, ids) = add_comments(&c.core, 2).await;
    c.agent.turn(vec![Step::Chunk("on it")]);
    hub.prompt("do my comments".into(), PromptOrigin::User)
        .await
        .unwrap();
    until_state(&hub, ChatState::Ready).await;
    let sent = c.agent.prompts()[0].clone();
    assert!(sent.contains("2 open review comments"), "{sent}");
    assert!(sent.contains("get_pending_edits"), "{sent}");
    assert!(sent.ends_with("do my comments"), "{sent}");
    for id in &ids {
        assert_eq!(comment_status(&c.core, &seq, id), "sent");
    }
    let t = hub.transcript();
    assert_eq!(t[0].role, EntryRole::User);
    assert_eq!(
        t[0].text, "do my comments",
        "the transcript shows what the user wrote"
    );
    assert!(
        t.iter().any(|e| e.role == EntryRole::Notice
            && e.text == "Included your 2 comments from the preview."),
        "{t:?}"
    );

    // The next message still mentions them (sent, not resolved), without marking anything twice.
    c.agent.turn(vec![Step::Chunk("ok")]);
    hub.prompt("thanks".into(), PromptOrigin::User)
        .await
        .unwrap();
    until("the second turn", || c.agent.prompts().len() == 2).await;
    assert!(c.agent.prompts()[1].contains("2 open review comments"));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_open_comments_the_message_goes_as_written() {
    let c = chat().await;
    let hub = c.hub();
    c.agent.turn(vec![Step::Chunk("hi")]);
    hub.prompt("hello".into(), PromptOrigin::User)
        .await
        .unwrap();
    until_state(&hub, ChatState::Ready).await;
    assert_eq!(c.agent.prompts(), vec!["hello".to_string()]);
    assert!(!hub.transcript().iter().any(|e| e.role == EntryRole::Notice));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_turn_hands_its_comments_back_to_pending() {
    let c = chat().await;
    let hub = c.hub();
    let (seq, ids) = add_comments(&c.core, 1).await;
    c.agent.turn(vec![Step::WaitCancel]);
    hub.prompt("go".into(), PromptOrigin::User).await.unwrap();
    until("sent", || comment_status(&c.core, &seq, &ids[0]) == "sent").await;
    hub.cancel().await;
    until_state(&hub, ChatState::Ready).await;
    until("pending again", || {
        comment_status(&c.core, &seq, &ids[0]) == "pending"
    })
    .await;
}

/// Parallel agents (Open-VFX-Studio-dev specs/2026-12-07-parallel-agents-design.md): Claude Code's subagents are Agent
/// tool calls, and every step a subagent takes carries `_meta.claudeCode.parentToolUseId`. Entries keep both, so the
/// studio can show each subagent's steps in its own card.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagents_steps_name_the_subagent_that_made_them() {
    let c = chat().await;
    let hub = c.hub();
    let cc = |name: &str, parent: Option<&str>| match parent {
        Some(p) => json!({"claudeCode": {"toolName": name, "parentToolUseId": p}}),
        None => json!({"claudeCode": {"toolName": name}}),
    };
    c.agent.turn(vec![
        Step::Update(json!({"sessionUpdate": "tool_call", "toolCallId": "a1", "title": "Make the titles", "kind": "think", "status": "in_progress", "_meta": cc("Agent", None)})),
        Step::Update(json!({"sessionUpdate": "tool_call", "toolCallId": "a2", "title": "Write captions", "kind": "think", "status": "in_progress", "_meta": cc("Agent", None)})),
        Step::Update(json!({"sessionUpdate": "tool_call", "toolCallId": "s1", "title": "ovs: write_scene", "status": "pending", "_meta": cc("mcp__ovs__write_scene", Some("a1"))})),
        Step::Update(json!({"sessionUpdate": "tool_call", "toolCallId": "s2", "title": "ovs: add_caption", "status": "pending", "_meta": cc("mcp__ovs__add_caption", Some("a2"))})),
        // A later update can lose the parent: the step stays where it was.
        Step::Update(json!({"sessionUpdate": "tool_call_update", "toolCallId": "s1", "status": "completed"})),
        Step::Update(json!({"sessionUpdate": "tool_call_update", "toolCallId": "a1", "status": "completed", "_meta": cc("Agent", None)})),
        Step::Chunk("Both done."),
    ]);
    hub.prompt("titles and captions".into(), PromptOrigin::User)
        .await
        .unwrap();
    until_state(&hub, ChatState::Ready).await;
    let t = hub.transcript();
    let by_title = |s: &str| {
        t.iter()
            .find(|e| e.tool.as_ref().is_some_and(|x| x.title == s))
            .unwrap()
            .clone()
    };
    let (a1, a2) = (by_title("Make the titles"), by_title("Write captions"));
    let (s1, s2) = (by_title("ovs: write_scene"), by_title("ovs: add_caption"));
    assert_eq!(a1.tool.as_ref().unwrap().name.as_deref(), Some("Agent"));
    assert_eq!(a1.parent, None);
    assert_eq!(s1.parent.as_deref(), Some(a1.id.as_str()));
    assert_eq!(s2.parent.as_deref(), Some(a2.id.as_str()));
    assert_eq!(s1.tool.as_ref().unwrap().status, "completed");
    assert_eq!(a1.tool.as_ref().unwrap().status, "completed");
    assert_eq!(a2.tool.as_ref().unwrap().status, "in_progress");
}

/// When the user approves each OVS tool, the ask for a chain lists its steps: one yes covers those, nothing else.
#[test]
fn a_chain_ask_lists_its_steps() {
    let call = json!({
        "title": "mcp__ovs__run_chain",
        "_meta": {"claudeCode": {"toolName": "mcp__ovs__run_chain"}},
        "rawInput": {"label": "title behind", "steps": [
            {"tool": "make_mask", "args": {"item": "c1", "method": "select"}},
            {"tool": "render", "args": {"preset": "1080p", "outFile": "C:/내 영상/out.mp4"}},
            {"tool": "add_marker", "args": {"atSec": 1}}
        ]}
    });
    assert_eq!(
        ovs_core::chat::acp::ask_title(&call),
        "Run 3 steps: title behind
1. make_mask c1
2. render C:/내 영상/out.mp4
3. add_marker"
    );
    let other = json!({"title": "mcp__ovs__add_marker"});
    assert_eq!(
        ovs_core::chat::acp::ask_title(&other),
        "mcp__ovs__add_marker"
    );
    assert_eq!(
        ovs_core::chat::acp::ask_title(&json!({})),
        "The agent asks for permission"
    );
}

/// The chat of a project is kept (in OVS's home, by project) and comes back when the project is opened again; the
/// agent resumes that conversation when it can, so it remembers it too.
#[tokio::test(flavor = "multi_thread")]
async fn the_chat_is_kept_and_the_agent_resumes_it() {
    let c = chat().await;
    let hub = c.hub();
    c.agent.turn(vec![Step::Chunk("hi there")]);
    hub.prompt("hello".into(), PromptOrigin::User)
        .await
        .unwrap();
    until("the reply", || {
        hub.transcript().iter().any(|e| e.text == "hi there") && state(&hub) == ChatState::Ready
    })
    .await;
    // Another project: an empty chat. Back to this one: its chat again.
    let other = c.core.tmp.path().join("다른 프로젝트");
    assert_eq!(
        c.core
            .post("/api/project/create", json!({ "dir": other, "name": "B" }))
            .await
            .status,
        200
    );
    until("an empty chat", || hub.transcript().is_empty()).await;
    assert_eq!(
        c.core
            .post("/api/project/open", json!({ "dir": c.dir }))
            .await
            .status,
        200
    );
    until("the kept chat", || {
        hub.transcript().iter().any(|e| e.text == "hello")
    })
    .await;
    assert!(hub.transcript().iter().any(|e| e.text == "hi there"));
    // The next message resumes the agent's session; what it replays while loading is not shown twice.
    c.agent.can_load.store(true, Ordering::SeqCst);
    c.agent.turn(vec![Step::Chunk("again")]);
    hub.prompt("one more".into(), PromptOrigin::User)
        .await
        .unwrap();
    until("the second reply", || {
        hub.transcript().iter().any(|e| e.text == "again")
    })
    .await;
    let load = c.agent.params_of("session/load");
    assert_eq!(load.len(), 1, "{load:?}");
    assert_eq!(load[0]["sessionId"], "s1");
    assert_eq!(
        c.agent.params_of("session/new").len(),
        1,
        "no second new session"
    );
    assert!(
        !hub.transcript()
            .iter()
            .any(|e| e.text.contains("old reply"))
    );
}

/// In developer mode the in-app agent is told the user is developing OVS itself.
#[tokio::test(flavor = "multi_thread")]
async fn developer_mode_is_in_the_in_app_guide() {
    let c = chat().await;
    let hub = c.hub();
    c.core
        .api(
            "PUT",
            "/api/settings",
            Some(json!({ "developerMode": true })),
        )
        .await;
    c.agent.turn(vec![Step::Chunk("ok")]);
    hub.prompt("hi".into(), PromptOrigin::User).await.unwrap();
    until_state(&hub, ChatState::Ready).await;
    let new = c.agent.params_of("session/new");
    let guide = new[0]["_meta"]["systemPrompt"]["append"]
        .as_str()
        .unwrap_or_default();
    assert!(guide.contains("developing OVS itself"), "{guide}");
}

// --- several conversations per project (spec: 2026-12-08-agent-conversations-design.md) ----------------------------

/// Sends `text`, waits for `reply` and Ready.
async fn talk(c: &Chat, text: &str, reply: &'static str) {
    let hub = c.hub();
    c.agent.turn(vec![Step::Chunk(reply)]);
    hub.prompt(text.into(), PromptOrigin::User).await.unwrap();
    until(reply, || {
        hub.transcript().iter().any(|e| e.text == reply) && state(&hub) == ChatState::Ready
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_conversation_keeps_the_old_one_and_starts_a_fresh_session() {
    let c = chat().await;
    let hub = c.hub();
    c.agent.can_load.store(true, Ordering::SeqCst);
    talk(&c, "first topic", "ok one").await;
    hub.new_conversation(false).await.unwrap();
    assert!(hub.transcript().is_empty());
    let list = hub.conversations();
    assert_eq!(list.conversations.len(), 1);
    assert_eq!(list.conversations[0].title, "first topic");
    assert_eq!(
        list.current, None,
        "the new one is not saved until it has a message"
    );
    talk(&c, "second topic", "ok two").await;
    assert_eq!(c.agent.params_of("session/new").len(), 2, "a fresh session");
    assert!(c.agent.params_of("session/load").is_empty());
    let list = hub.conversations();
    assert_eq!(list.conversations.len(), 2);
    assert_eq!(list.conversations[0].title, "second topic");
    assert_eq!(list.conversations[0].agent.as_deref(), Some("claude"));
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_while_the_agent_works_asks_first() {
    let c = chat().await;
    let hub = c.hub();
    c.agent.turn(vec![Step::Chunk("working on it"), Step::Hold]);
    hub.prompt("long job".into(), PromptOrigin::User)
        .await
        .unwrap();
    until_state(&hub, ChatState::Working).await;
    let err = hub.new_conversation(false).await.unwrap_err();
    assert_eq!(err.code, "AgentWorking");
    assert!(
        hub.transcript().iter().any(|e| e.text == "long job"),
        "nothing changed"
    );
    hub.new_conversation(true).await.unwrap();
    assert!(hub.transcript().is_empty());
    assert_eq!(state(&hub), ChatState::Idle);
    until("the agent stopped", || {
        c.agent.kills.load(Ordering::SeqCst) >= 1
    })
    .await;
    assert_eq!(
        hub.conversations().conversations[0].title,
        "long job",
        "the stopped one is kept"
    );
    c.agent.release();
}

#[tokio::test(flavor = "multi_thread")]
async fn reopening_a_conversation_resumes_its_agent_session() {
    let c = chat().await;
    let hub = c.hub();
    talk(&c, "first topic", "ok one").await;
    let first = hub.conversations().current.clone().unwrap();
    hub.new_conversation(false).await.unwrap();
    talk(&c, "second topic", "ok two").await;
    hub.open_conversation(&first, false).await.unwrap();
    assert!(hub.transcript().iter().any(|e| e.text == "ok one"));
    assert!(!hub.transcript().iter().any(|e| e.text == "ok two"));
    assert_eq!(hub.conversations().current.as_deref(), Some(first.as_str()));
    c.agent.can_load.store(true, Ordering::SeqCst);
    talk(&c, "back again", "welcome back").await;
    let load = c.agent.params_of("session/load");
    assert_eq!(load.len(), 1, "{load:?}");
    assert_eq!(
        load[0]["sessionId"], "s1",
        "the first conversation's session"
    );
    assert_eq!(
        hub.open_conversation("nope", false).await.unwrap_err().code,
        "NotFound"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_the_open_conversation_leaves_an_empty_one() {
    let c = chat().await;
    let hub = c.hub();
    talk(&c, "old topic", "ok").await;
    let id = hub.conversations().current.clone().unwrap();
    hub.delete_conversation(&id, false).await.unwrap();
    assert!(hub.transcript().is_empty());
    let list = hub.conversations();
    assert!(list.conversations.is_empty());
    assert_eq!(list.current, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn opening_a_project_opens_its_most_recently_used_conversation() {
    let c = chat().await;
    let hub = c.hub();
    talk(&c, "older", "ok older").await;
    hub.new_conversation(false).await.unwrap();
    talk(&c, "newer", "ok newer").await;
    let other = c.core.tmp.path().join("다른 프로젝트");
    c.core
        .post("/api/project/create", json!({ "dir": other, "name": "B" }))
        .await;
    until("B's empty chat", || hub.transcript().is_empty()).await;
    assert!(hub.conversations().conversations.is_empty(), "B's own list");
    c.core
        .post("/api/project/open", json!({ "dir": c.dir }))
        .await;
    until("the newest conversation", || {
        hub.transcript().iter().any(|e| e.text == "ok newer")
    })
    .await;
    assert_eq!(hub.conversations().conversations.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_welcome_screen_conversation_is_kept_and_listed() {
    let c = chat_no_project(Arc::new(MemorySecrets::default())).await;
    let hub = c.hub();
    talk(&c, "what can you do", "lots").await;
    let desk = c.core.home.path().join("chats").join("desk");
    assert!(
        desk.join("index.json").is_file(),
        "kept on the welcome screen"
    );
    let list = hub.conversations();
    assert_eq!(list.conversations.len(), 1);
    assert_eq!(list.conversations[0].title, "what can you do");
}

// --- the welcome-screen conversation is handed to the project's conversation ---------------------------------------

/// A project on disk (made by another core) whose conversation was held before with Claude (session `s-old`), not
/// open in `c`. Returns its folder.
async fn project_with_a_conversation(c: &Chat) -> PathBuf {
    let maker = Core::boot_with(Boot::default()).await;
    let dir = c.core.tmp.path().join("예전 프로젝트");
    assert_eq!(
        maker
            .post("/api/project/create", json!({ "dir": dir, "name": "Old" }))
            .await
            .status,
        200
    );
    let id = maker.get("/api/project").await.json()["project"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    drop(maker);
    let at = "2026-12-01T10:00:00Z".to_string();
    let e = |id: &str, role: EntryRole, text: &str| ovs_core::chat::ChatEntry {
        id: id.into(),
        role,
        text: text.into(),
        tool: None,
        permission: None,
        parent: None,
        at: at.clone(),
    };
    let kept = ovs_core::chat::conversations::Kept {
        session_id: Some("s-old".into()),
        entries: vec![
            e("e1", EntryRole::User, "trim the intro"),
            e("e2", EntryRole::Agent, "trimmed"),
        ],
    };
    ovs_core::chat::conversations::save(
        c.core.home.path(),
        &ovs_core::chat::conversations::Scope::Project(id),
        "c-old",
        &kept,
        Some("claude"),
    )
    .unwrap();
    dir
}

fn roles(hub: &ChatHub) -> Vec<(EntryRole, String)> {
    hub.transcript()
        .into_iter()
        .map(|e| (e.role, e.text))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn opening_a_project_hands_the_welcome_talk_to_its_conversation() {
    let c = chat_no_project(Arc::new(MemorySecrets::default())).await;
    let hub = c.hub();
    let dir = project_with_a_conversation(&c).await;
    talk(&c, "make the logo glow", "sure").await;
    assert_eq!(
        c.core
            .post("/api/project/open", json!({ "dir": dir }))
            .await
            .status,
        200
    );
    until("the project's conversation", || {
        hub.transcript().iter().any(|e| e.text == "trimmed")
    })
    .await;
    let r = roles(&hub);
    let div = r
        .iter()
        .position(|(role, _)| *role == EntryRole::Divider)
        .expect("a divider");
    assert!(r[..div].iter().any(|(_, t)| t == "trim the intro"), "{r:?}");
    assert!(
        r[div + 1..].iter().any(|(_, t)| t == "make the logo glow"),
        "{r:?}"
    );
    assert!(r[div + 1..].iter().any(|(_, t)| t == "sure"), "{r:?}");
    let list = hub.conversations();
    assert_eq!(list.current.as_deref(), Some("c-old"));
    assert!(
        conversations_on_desk(&c).is_empty(),
        "the welcome conversation now lives in the project's"
    );
    // The next message resumes the project's own session and carries the welcome exchange once.
    c.agent.can_load.store(true, Ordering::SeqCst);
    talk(&c, "and make it pulse", "pulsing").await;
    let load = c.agent.params_of("session/load");
    assert_eq!(load.last().unwrap()["sessionId"], "s-old");
    let prompts = c.agent.prompts();
    let sent = prompts.last().unwrap();
    assert!(sent.contains("welcome screen"), "{sent}");
    assert!(sent.contains("User: make the logo glow"), "{sent}");
    assert!(sent.contains("You: sure"), "{sent}");
    assert!(sent.ends_with("and make it pulse"), "{sent}");
    talk(&c, "thanks", "any time").await;
    assert_eq!(c.agent.prompts().last().unwrap(), "thanks", "only once");
}

fn conversations_on_desk(c: &Chat) -> Vec<ovs_core::chat::conversations::ConversationMeta> {
    ovs_core::chat::conversations::load_index(
        c.core.home.path(),
        &ovs_core::chat::conversations::Scope::Desk,
    )
    .conversations
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agent_opening_the_project_mid_turn_finishes_its_task_first() {
    let c = chat_no_project(Arc::new(MemorySecrets::default())).await;
    let hub = c.hub();
    let dir = project_with_a_conversation(&c).await;
    c.agent.turn(vec![
        Step::Chunk("opening it. "),
        Step::Hold,
        Step::Chunk("intro cut"),
    ]);
    hub.prompt("open Old and cut the intro".into(), PromptOrigin::User)
        .await
        .unwrap();
    until("the turn started", || {
        hub.transcript()
            .iter()
            .any(|e| e.text.starts_with("opening it"))
    })
    .await;
    // The agent opens the project in the middle of its turn.
    assert_eq!(
        c.core
            .post("/api/project/open", json!({ "dir": dir }))
            .await
            .status,
        200
    );
    until("the project's conversation", || {
        hub.transcript().iter().any(|e| e.text == "trimmed")
    })
    .await;
    assert_eq!(c.agent.kills.load(Ordering::SeqCst), 0, "the task goes on");
    assert_eq!(state(&hub), ChatState::Working);
    c.agent.release();
    until("the task finished", || {
        hub.transcript()
            .iter()
            .any(|e| e.text == "opening it. intro cut")
    })
    .await;
    let r = roles(&hub);
    let div = r
        .iter()
        .position(|(role, _)| *role == EntryRole::Divider)
        .unwrap();
    assert!(
        r[div + 1..]
            .iter()
            .any(|(_, t)| t == "opening it. intro cut"),
        "{r:?}"
    );
    until("the welcome session ended", || {
        c.agent.kills.load(Ordering::SeqCst) >= 1
    })
    .await;
    // The conversation goes on in the project's own session, in the project's folder.
    c.agent.can_load.store(true, Ordering::SeqCst);
    talk(&c, "now add a title", "title added").await;
    assert_eq!(
        c.agent.params_of("session/load").last().unwrap()["sessionId"],
        "s-old"
    );
    let spawn = c.agent.spawns.lock().unwrap().last().unwrap().clone();
    assert_eq!(spawn.cwd.as_deref(), Some(dir.as_path()));
    let prompts = c.agent.prompts();
    assert!(
        prompts
            .last()
            .unwrap()
            .contains("User: open Old and cut the intro"),
        "{prompts:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_turn_after_the_project_opened_still_hands_off() {
    let c = chat_no_project(Arc::new(MemorySecrets::default())).await;
    let hub = c.hub();
    let dir = project_with_a_conversation(&c).await;
    c.agent.turn(vec![
        Step::Chunk("on it"),
        Step::Hold,
        Step::Die { stderr: "crashed" },
    ]);
    hub.prompt("open Old".into(), PromptOrigin::User)
        .await
        .unwrap();
    until("the turn started", || {
        hub.transcript().iter().any(|e| e.text == "on it")
    })
    .await;
    c.core
        .post("/api/project/open", json!({ "dir": dir }))
        .await;
    until("the project's conversation", || {
        hub.transcript().iter().any(|e| e.text == "trimmed")
    })
    .await;
    c.agent.release();
    until_state(&hub, ChatState::Error).await;
    c.agent.can_load.store(true, Ordering::SeqCst);
    talk(&c, "try again", "done").await;
    assert_eq!(
        c.agent.params_of("session/load").last().unwrap()["sessionId"],
        "s-old"
    );
    assert!(c.agent.prompts().last().unwrap().contains("User: open Old"));
}

#[tokio::test(flavor = "multi_thread")]
async fn another_agent_starts_fresh_with_the_conversation_as_text() {
    let c = chat().await;
    let hub = c.hub();
    let codex = adapter_entry(c._agents.path(), ovs_core::acp_launch::CODEX_ADAPTER);
    std::fs::create_dir_all(codex.parent().unwrap()).unwrap();
    std::fs::write(&codex, "// adapter").unwrap();
    talk(&c, "first topic", "ok one").await;
    hub.stop().await;
    let home = c.core.home.path();
    let mut s = ovs_core::settings::load_settings(home);
    s.agent = ovs_core::settings::AgentChoice::Codex;
    save_settings(home, &s).unwrap();
    c.agent.can_load.store(true, Ordering::SeqCst);
    talk(&c, "carry on", "carrying on").await;
    assert!(
        c.agent.params_of("session/load").is_empty(),
        "no memory to load across agents"
    );
    assert!(
        hub.transcript()
            .iter()
            .any(|e| e.role == EntryRole::Notice && e.text.contains("can't continue")),
        "{:?}",
        roles(&hub)
    );
    let sent = c.agent.prompts().last().unwrap().clone();
    assert!(sent.contains("User: first topic"), "{sent}");
    assert!(sent.contains("You: ok one"), "{sent}");
    assert!(sent.ends_with("carry on"), "{sent}");
    assert_eq!(
        hub.conversations().conversations[0].agent.as_deref(),
        Some("codex")
    );
}

// --- final review fixes ----------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_reopened_conversation_never_reuses_an_entry_id() {
    let c = chat().await;
    let hub = c.hub();
    let id = c.core.get("/api/project").await.json()["project"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    // A conversation whose ids start high (it was started second in an earlier run).
    let e = |id: &str, role: EntryRole, text: &str| ovs_core::chat::ChatEntry {
        id: id.into(),
        role,
        text: text.into(),
        tool: None,
        permission: None,
        parent: None,
        at: "2026-12-07T10:00:00Z".into(),
    };
    let kept = ovs_core::chat::conversations::Kept {
        session_id: None,
        entries: vec![
            e("e5", EntryRole::User, "old question"),
            e("e6", EntryRole::Agent, "old answer"),
        ],
    };
    ovs_core::chat::conversations::save(
        c.core.home.path(),
        &ovs_core::chat::conversations::Scope::Project(id),
        "c-high",
        &kept,
        Some("claude"),
    )
    .unwrap();
    hub.new_conversation(false).await.unwrap();
    hub.open_conversation("c-high", false).await.unwrap();
    c.agent
        .turn(vec![Step::Chunk("new "), Step::Chunk("answer")]);
    hub.prompt("next".into(), PromptOrigin::User).await.unwrap();
    until("the reply", || {
        hub.transcript().iter().any(|e| e.text == "new answer")
    })
    .await;
    let t = hub.transcript();
    let mut ids: Vec<&str> = t.iter().map(|e| e.id.as_str()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), t.len(), "{t:?}");
    assert!(
        t.iter().any(|e| e.text == "old answer"),
        "the old answer is untouched: {t:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_resume_sends_the_conversation_as_text() {
    let c = chat().await;
    let hub = c.hub();
    talk(&c, "first topic", "ok one").await;
    hub.stop().await;
    c.agent.can_load.store(true, Ordering::SeqCst);
    c.agent.load_fails.store(true, Ordering::SeqCst);
    talk(&c, "carry on", "carrying on").await;
    assert!(
        hub.transcript()
            .iter()
            .any(|e| e.role == EntryRole::Notice && e.text.contains("can't continue")),
        "{:?}",
        roles(&hub)
    );
    let sent = c.agent.prompts().last().unwrap().clone();
    assert!(sent.contains("User: first topic"), "{sent}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_welcome_conversation_used_this_run_is_handed_over() {
    let c = chat_no_project(Arc::new(MemorySecrets::default())).await;
    let hub = c.hub();
    let dir = project_with_a_conversation(&c).await;
    talk(&c, "an old idea", "noted").await;
    let old = hub.conversations().current.clone().unwrap();
    hub.new_conversation(false).await.unwrap();
    talk(&c, "another idea", "noted too").await;
    hub.stop().await;
    // Reopened from the list (as the welcome screen does at start), but not talked in.
    hub.open_conversation(&old, false).await.unwrap();
    c.core
        .post("/api/project/open", json!({ "dir": dir }))
        .await;
    until("the project's conversation", || {
        hub.transcript().iter().any(|e| e.text == "trimmed")
    })
    .await;
    assert!(
        !hub.transcript()
            .iter()
            .any(|e| e.role == EntryRole::Divider),
        "{:?}",
        roles(&hub)
    );
    assert_eq!(
        conversations_on_desk(&c).len(),
        2,
        "both stay on the welcome screen"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_the_carried_turn_still_hands_off() {
    let c = chat_no_project(Arc::new(MemorySecrets::default())).await;
    let hub = c.hub();
    let dir = project_with_a_conversation(&c).await;
    c.agent.turn(vec![Step::Chunk("on it"), Step::Hold]);
    hub.prompt("open Old".into(), PromptOrigin::User)
        .await
        .unwrap();
    until("the turn started", || {
        hub.transcript().iter().any(|e| e.text == "on it")
    })
    .await;
    c.core
        .post("/api/project/open", json!({ "dir": dir }))
        .await;
    until("the project's conversation", || {
        hub.transcript().iter().any(|e| e.text == "trimmed")
    })
    .await;
    hub.stop().await;
    c.agent.release();
    c.agent.can_load.store(true, Ordering::SeqCst);
    talk(&c, "go on", "going").await;
    assert_eq!(
        c.agent.params_of("session/load").last().unwrap()["sessionId"],
        "s-old"
    );
    assert!(c.agent.prompts().last().unwrap().contains("User: open Old"));
}

#[tokio::test(flavor = "multi_thread")]
async fn restarting_the_agent_mid_carry_moves_to_the_projects_session() {
    let c = chat_no_project(Arc::new(MemorySecrets::default())).await;
    let hub = c.hub();
    let dir = project_with_a_conversation(&c).await;
    c.agent.turn(vec![Step::Chunk("on it"), Step::Hold]);
    hub.prompt("open Old".into(), PromptOrigin::User)
        .await
        .unwrap();
    until("the turn started", || {
        hub.transcript().iter().any(|e| e.text == "on it")
    })
    .await;
    c.core
        .post("/api/project/open", json!({ "dir": dir }))
        .await;
    until("the project's conversation", || {
        hub.transcript().iter().any(|e| e.text == "trimmed")
    })
    .await;
    c.agent.can_load.store(true, Ordering::SeqCst);
    c.agent.turn(vec![Step::Chunk("resumed")]);
    hub.restart_keeping_queue().await;
    c.agent.release();
    until("the requeued turn", || {
        hub.transcript().iter().any(|e| e.text == "resumed")
    })
    .await;
    assert_eq!(
        c.agent.params_of("session/load").last().unwrap()["sessionId"],
        "s-old"
    );
    let spawn = c.agent.spawns.lock().unwrap().last().unwrap().clone();
    assert_eq!(spawn.cwd.as_deref(), Some(dir.as_path()));
    let saved = ovs_core::chat::conversations::load_index(
        c.core.home.path(),
        &ovs_core::chat::conversations::Scope::Project(
            c.core.get("/api/project").await.json()["project"]["id"]
                .as_str()
                .unwrap()
                .to_string(),
        ),
    );
    let kept = ovs_core::chat::conversations::load(
        c.core.home.path(),
        &ovs_core::chat::conversations::Scope::Project(
            c.core.get("/api/project").await.json()["project"]["id"]
                .as_str()
                .unwrap()
                .to_string(),
        ),
        "c-old",
    )
    .unwrap();
    assert_eq!(saved.current.as_deref(), Some("c-old"));
    assert_eq!(
        kept.session_id.as_deref(),
        Some("s-old"),
        "the project's memory is kept"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_welcome_conversation_stays_until_the_projects_copy_is_written() {
    let c = chat_no_project(Arc::new(MemorySecrets::default())).await;
    let hub = c.hub();
    // A project on disk with no conversation, whose conversation folder cannot be made (a file is in the way).
    let maker = Core::boot_with(Boot::default()).await;
    let dir = c.core.tmp.path().join("막힌 프로젝트");
    assert_eq!(
        maker
            .post(
                "/api/project/create",
                json!({ "dir": dir, "name": "Blocked" })
            )
            .await
            .status,
        200
    );
    let id = maker.get("/api/project").await.json()["project"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    drop(maker);
    let chats = c.core.home.path().join("chats");
    std::fs::create_dir_all(&chats).unwrap();
    std::fs::write(chats.join(&id), "in the way").unwrap();
    talk(&c, "make the logo glow", "sure").await;
    c.core
        .post("/api/project/open", json!({ "dir": dir }))
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(
        conversations_on_desk(&c).len(),
        1,
        "not lost: the project's copy could not be written"
    );
    assert!(
        hub.transcript()
            .iter()
            .any(|e| e.text == "make the logo glow")
    );
}

// --- the conversation is kept during a turn, so a crash mid-turn loses (almost) nothing -----------------------------

/// The open project's conversation as it is on disk now (`<home>/chats/<project id>/<conversation>.json`; the test
/// has one). Read straight from the file, so the test never writes the index the hub is writing.
fn on_disk(c: &Chat) -> Vec<ovs_core::chat::ChatEntry> {
    let (_, st) = c.core.handle().service().require().unwrap();
    let folder = c.core.home.path().join("chats").join(&st.project.id);
    let Ok(read) = std::fs::read_dir(&folder) else {
        return Vec::new();
    };
    for f in read.flatten() {
        let p = f.path();
        if p.extension().and_then(|e| e.to_str()) != Some("json")
            || p.file_stem().and_then(|s| s.to_str()) == Some("index")
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else {
            return Vec::new();
        };
        let v: Value = serde_json::from_str(&text).expect("the conversation file is valid JSON");
        return serde_json::from_value(v["entries"].clone()).unwrap();
    }
    Vec::new()
}

fn agent_text(entries: &[ovs_core::chat::ChatEntry]) -> String {
    entries
        .iter()
        .filter(|e| e.role == EntryRole::Agent)
        .map(|e| e.text.clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_in_progress_is_on_disk() {
    let c = chat().await;
    let hub = c.hub();
    c.agent.turn(vec![
        Step::Chunk("Drafting the style: warm paper, ink lines."),
        Step::Tool {
            id: "t1",
            title: "Write style",
            status: "in_progress",
        },
        Step::Hold,
    ]);
    hub.prompt("make me a paper style".into(), PromptOrigin::User)
        .await
        .unwrap();
    until("the tool step", || {
        hub.transcript().iter().any(|e| e.role == EntryRole::Tool)
    })
    .await;
    assert_eq!(state(&hub), ChatState::Working, "the turn is still running");
    // A new entry is written as it is added: by the time the studio sees it, it is on disk.
    let kept = on_disk(&c);
    let roles: Vec<_> = kept.iter().map(|e| (e.role, e.text.as_str())).collect();
    assert_eq!(
        roles,
        vec![
            (EntryRole::User, "make me a paper style"),
            (
                EntryRole::Agent,
                "Drafting the style: warm paper, ink lines."
            ),
            (EntryRole::Tool, ""),
        ]
    );
    let tool = kept[2].tool.as_ref().unwrap();
    assert_eq!(
        (tool.title.as_str(), tool.status.as_str()),
        ("Write style", "in_progress")
    );
    c.agent.release();
    until_state(&hub, ChatState::Ready).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn streamed_text_is_written_at_most_every_two_seconds() {
    const CHUNKS: usize = 40;
    let c = chat().await;
    let hub = c.hub();
    let mut steps = vec![Step::Chunk("style ")];
    for _ in 0..CHUNKS {
        steps.push(Step::Hold);
        steps.push(Step::Chunk("draft "));
    }
    steps.push(Step::Hold);
    c.agent.turn(steps);
    hub.prompt("draft a style".into(), PromptOrigin::User)
        .await
        .unwrap();
    let live = || agent_text(&hub.transcript());
    until("the first chunk", || live() == "style ").await;
    // The new agent entry was written at once; from here on only streamed text arrives.
    let before = hub.saves();
    let start = std::time::Instant::now();
    for i in 1..=CHUNKS {
        c.agent.release();
        let want = format!("style {}", "draft ".repeat(i));
        until("the next chunk", || live() == want).await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let full = format!("style {}", "draft ".repeat(CHUNKS));
    let last = std::time::Instant::now();
    // The turn has not ended: only the trailing write can put the last text on disk.
    until("the full text on disk", || agent_text(&on_disk(&c)) == full).await;
    assert!(
        last.elapsed() < std::time::Duration::from_secs(3),
        "the last text took {:?} to reach the disk",
        last.elapsed()
    );
    assert_eq!(state(&hub), ChatState::Working, "the turn is still running");
    let writes = hub.saves() - before;
    let window = start.elapsed().as_secs_f64();
    assert!(
        writes as f64 <= window / 2.0 + 1.0,
        "{writes} writes for {CHUNKS} chunks in {window:.1} s"
    );
    c.agent.release();
    until_state(&hub, ChatState::Ready).await;
    assert_eq!(agent_text(&on_disk(&c)), full);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_mid_turn_keeps_what_was_said() {
    let mut c = chat().await;
    let hub = c.hub();
    c.agent
        .turn(vec![Step::Chunk("Here is the draft so far."), Step::Hold]);
    hub.prompt("draft a style".into(), PromptOrigin::User)
        .await
        .unwrap();
    until("the agent's text", || {
        hub.transcript()
            .iter()
            .any(|e| e.text == "Here is the draft so far.")
    })
    .await;
    assert_eq!(state(&hub), ChatState::Working);
    // Already on disk while the turn runs (the old hub lives on in its session task after the drop below, so the
    // reboot alone would not prove it was written before the "crash").
    let kept: Vec<_> = on_disk(&c)
        .iter()
        .map(|e| (e.role, e.text.clone()))
        .collect();
    assert_eq!(
        kept,
        vec![
            (EntryRole::User, "draft a style".to_string()),
            (EntryRole::Agent, "Here is the draft so far.".to_string()),
        ]
    );
    c.core.handle().service().flush().await.unwrap();
    // OVS dies mid-turn: no end of turn, no shutdown. The home and the project folder outlive it.
    let home = std::mem::replace(&mut c.core.home, Tmp::new("ovs-gone-"));
    let tmp = std::mem::replace(&mut c.core.tmp, Tmp::new("ovs-gone-"));
    let dir = c.dir.clone();
    drop(hub);
    drop(c);
    let next = Core::boot_with(Boot {
        home: Some(home),
        project_dir: Some(dir),
        ..Default::default()
    })
    .await;
    let t = next.handle().chat().transcript();
    let roles: Vec<_> = t.iter().map(|e| (e.role, e.text.as_str())).collect();
    assert_eq!(
        roles,
        vec![
            (EntryRole::User, "draft a style"),
            (EntryRole::Agent, "Here is the draft so far."),
        ]
    );
    drop(next);
    drop(tmp);
}

/// A mid-turn write that fails (here: a folder where the temp file goes, as an antivirus holding it would) is tried
/// again in the next window, though no more text arrives.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_write_is_tried_again() {
    let c = chat().await;
    let hub = c.hub();
    c.agent.turn(vec![
        Step::Chunk("start "),
        Step::Hold,
        Step::Chunk("more"),
        Step::Hold,
    ]);
    hub.prompt("draft a style".into(), PromptOrigin::User)
        .await
        .unwrap();
    until("the first text on disk", || {
        agent_text(&on_disk(&c)) == "start "
    })
    .await;
    let (_, st) = c.core.handle().service().require().unwrap();
    let folder = c.core.home.path().join("chats").join(&st.project.id);
    let file = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .map(|f| f.path())
        .find(|p| p.file_stem().and_then(|s| s.to_str()) != Some("index"))
        .unwrap();
    let blocker = file.with_extension("json.tmp");
    std::fs::create_dir(&blocker).unwrap();
    c.agent.release();
    until("the streamed text", || {
        agent_text(&hub.transcript()) == "start more"
    })
    .await;
    // Its trailing write (within 2 s) fails.
    tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
    assert_eq!(agent_text(&on_disk(&c)), "start ");
    std::fs::remove_dir(&blocker).unwrap();
    let freed = std::time::Instant::now();
    until("the text written on a retry", || {
        agent_text(&on_disk(&c)) == "start more"
    })
    .await;
    assert!(
        freed.elapsed() < std::time::Duration::from_secs(3),
        "the retry took {:?}",
        freed.elapsed()
    );
    assert_eq!(state(&hub), ChatState::Working, "the turn is still running");
    c.agent.release();
    until_state(&hub, ChatState::Ready).await;
}
