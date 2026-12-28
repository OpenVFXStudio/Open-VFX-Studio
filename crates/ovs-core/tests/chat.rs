//! The in-app agent chat: the core starts the chosen agent in the open project with OVS's tools attached, streams its turn
//! into a transcript, approves OVS tool calls (others wait for the user), handles sign-in, queues prompts, and recovers
//! from a dying agent or a project switch. The agent is [`FakeAgent`] over real pipes, and each test that talks runs three
//! times: with Claude Code's language, with Codex's, and with another agent's (`every_agent!` at the end).
use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use common::fake_agent::{
    ANTIGRAVITY_EXE, CLAUDE_EXE, CODEX_EXE, FakeAgent, FakeAgentSpawner, FakePrograms, Step, Who,
};
use common::*;
use ovs_core::chat::{ChatHub, ChatState, EntryRole, PromptOrigin};
use ovs_core::secrets::{MemorySecrets, Secrets};
use ovs_core::settings::{Settings, save_settings};
use serde_json::{Value, json};

struct Chat {
    core: Core,
    agent: Arc<FakeAgent>,
    dir: PathBuf,
    who: Who,
}

impl Chat {
    fn hub(&self) -> Arc<ChatHub> {
        self.core.handle().chat().clone()
    }
}

/// A core with a project, the agent installed and chosen, and the fake agent as the process.
async fn chat_with(who: Who, secrets: Arc<dyn Secrets>) -> Chat {
    let mut c = chat_no_project(who, secrets).await;
    let (dir, _, _) = c.core.with_project().await;
    c.dir = dir;
    c
}

/// The same, with no project open (the welcome screen).
async fn chat_no_project(who: Who, secrets: Arc<dyn Secrets>) -> Chat {
    let agent = FakeAgent::new();
    let home = Tmp::new("ovs-home-");
    save_settings(home.path(), &who.settings()).unwrap();
    let core = Core::boot_with(Boot {
        spawner: Some(Arc::new(FakeAgentSpawner(agent.clone()))),
        programs: Some(FakePrograms::all()),
        secrets: Some(secrets),
        home: Some(home),
        ..Default::default()
    })
    .await;
    Chat {
        core,
        agent,
        dir: PathBuf::new(),
        who,
    }
}

/// As a conversation's list says whose it is.
fn name(who: Who) -> &'static str {
    match who {
        Who::Claude => "claude",
        Who::Codex => "codex",
        Who::Antigravity => "antigravity",
        Who::Other => "custom",
    }
}

async fn chat(who: Who) -> Chat {
    chat_with(who, Arc::new(MemorySecrets::default())).await
}

fn state(hub: &ChatHub) -> ChatState {
    hub.status().state
}

/// The folder the agent's process is started in: the project's, and for Codex OVS's own (it reads the settings of the
/// folder it starts in before OVS can say that the project is not trusted). Antigravity is never let into the project's.
fn starts_in(c: &Chat, project: &Path) -> PathBuf {
    match c.who {
        Who::Antigravity => c.core.home.path().join("agent-desk"),
        Who::Codex => c.core.home.path().to_path_buf(),
        _ => project.to_path_buf(),
    }
}

async fn until_state(hub: &ChatHub, want: ChatState) {
    until(&format!("chat state {want:?}"), || state(hub) == want).await;
}

async fn a_prompt_starts_the_agent_in_the_project_with_the_ovs_mcp_server_and_streams_the_reply(
    who: Who,
) {
    let c = chat(who).await;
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
        match who {
            Who::Claude => CLAUDE_EXE,
            Who::Codex => CODEX_EXE,
            Who::Antigravity => ANTIGRAVITY_EXE,
            Who::Other => "other-agent",
        }
    );
    assert_eq!(spawn.cwd, Some(starts_in(&c, &c.dir)));
    assert!(spawn.stdin_piped);

    let starts = c.agent.starts();
    assert_eq!(starts.len(), 1);
    let start = &starts[0];
    assert_eq!((start.who, start.resume.clone()), (who, None));
    assert_eq!(start.cwd, works_in(&c, &c.dir));
    assert!(start.args.iter().any(|a| a == "mcp"), "{:?}", start.args);
    assert!(!start.command.is_empty());
    let home = c.core.home.path().to_string_lossy().into_owned();
    assert_eq!(
        start.env.get("OVS_HOME"),
        Some(&home),
        "OVS's tools find this core"
    );
    assert_eq!(start.env.get("OVS_MCP_IN_APP").unwrap(), "1");
    assert_eq!(c.agent.prompts(), vec!["make it red".to_string()]);
    // The agent is told it works inside OVS: what it makes goes on the timeline with the ovs tools, not into a
    // web page or an artifact (it once answered "make a motion graphic" with an artifact link).
    let guide = &start.guide;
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

async fn tool_calls_become_tool_entries_updated_in_place(who: Who) {
    let c = chat(who).await;
    let hub = c.hub();
    c.agent.turn(vec![
        Step::Chunk("Trimming."),
        Step::Tool {
            id: "t1",
            title: "Trim clip",
        },
        Step::ToolDone { id: "t1", ok: true },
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
    // Each text once, though the agents send it in pieces and then whole.
    let said: Vec<_> = t
        .iter()
        .filter(|e| e.role == EntryRole::Agent)
        .map(|e| e.text.as_str())
        .collect();
    assert_eq!(said, vec!["Trimming.", "Done."]);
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

async fn ovs_tool_permissions_are_approved_automatically_others_wait_for_the_user(who: Who) {
    let c = chat(who).await;
    let hub = c.hub();
    c.agent.turn(vec![
        Step::AskOvs {
            tool: "trim_item",
            input: json!({}),
        },
        Step::AskOvs {
            tool: "add_scene",
            input: json!({}),
        },
        Step::AskCommand("rm -rf build"),
        Step::Chunk("ok"),
    ]);
    hub.prompt("go".into(), PromptOrigin::User).await.unwrap();
    until("the command's permission entry", || {
        hub.transcript()
            .iter()
            .any(|e| e.role == EntryRole::Permission)
    })
    .await;
    assert_eq!(
        c.agent.answers(),
        vec!["once", "once"],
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
    let kinds: Vec<_> = p.options.iter().map(|o| o.kind.as_str()).collect();
    assert_eq!(kinds, vec!["allow_once", "allow_always", "reject_once"]);
    hub.answer_permission(&p.request_id, Some(who.no()))
        .await
        .unwrap();
    until_state(&hub, ChatState::Ready).await;
    assert_eq!(c.agent.answers()[2], "no");
    let answered = hub
        .transcript()
        .into_iter()
        .find(|e| e.role == EntryRole::Permission)
        .unwrap();
    assert_eq!(
        answered.permission.unwrap().outcome.as_deref(),
        Some(who.no())
    );
}

/// Started on the home screen, Claude Code works in OVS's own folder, so the project it makes there is outside of it and
/// it asked before it looked at its own pictures (0.2.2: a person who looks away finds it standing still).
#[tokio::test(flavor = "multi_thread")]
async fn what_lies_in_the_open_project_is_read_without_a_question() {
    let c = chat_no_project(Who::Claude, Arc::new(MemorySecrets::default())).await;
    let hub = c.hub();
    let dir = project_with_a_conversation(&c).await;
    let made = Path::new(&dir).join("generated").join("사진 1.png");
    std::fs::create_dir_all(made.parent().unwrap()).unwrap();
    std::fs::write(&made, "png").unwrap();
    let outside = c.core.tmp.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let secret = outside.join("secret.txt");
    std::fs::write(&secret, "x").unwrap();
    let up = Path::new(&dir).join("..").join("outside");

    let ask = |tool, input, reason| Step::AskTool {
        tool,
        input,
        reason,
    };
    let dir_wide = "workingDir";
    let asked = vec![
        ("Read", json!({ "file_path": secret }), dir_wide),
        (
            "Read",
            json!({ "file_path": up.join("secret.txt") }),
            dir_wide,
        ),
        (
            "Read",
            json!({ "file_path": Path::new(&dir).join("no such file") }),
            dir_wide,
        ),
        ("Read", json!({ "file_path": "generated" }), dir_wide),
        ("Glob", json!({ "path": dir, "pattern": "../**" }), dir_wide),
        (
            "Glob",
            json!({ "path": dir, "pattern": outside.join("*") }),
            dir_wide,
        ),
        ("Grep", json!({ "pattern": "x" }), dir_wide),
        (
            "Write",
            json!({ "file_path": made, "content": "" }),
            dir_wide,
        ),
        // The person's own rule says to ask.
        ("Read", json!({ "file_path": made }), "rule"),
    ];
    let mut steps = vec![
        Step::Chunk("opening it."),
        Step::Hold,
        ask("Read", json!({ "file_path": made }), dir_wide),
        ask(
            "Glob",
            json!({ "path": dir, "pattern": "**/*.png" }),
            dir_wide,
        ),
        ask("Grep", json!({ "path": dir, "pattern": "x" }), dir_wide),
    ];
    let count = asked.len();
    steps.extend(asked.into_iter().map(|(t, i, r)| ask(t, i, r)));
    c.agent.turn(steps);
    hub.prompt("open Old".into(), PromptOrigin::User)
        .await
        .unwrap();
    until("the turn started", || {
        hub.transcript().iter().any(|e| e.text == "opening it.")
    })
    .await;
    let opened = c
        .core
        .post("/api/project/open", json!({ "dir": dir }))
        .await;
    assert_eq!(opened.status, 200);
    c.agent.release();
    for n in 0..count {
        let open = || {
            let all = hub.transcript();
            let mut asked = all.into_iter().filter_map(|e| e.permission);
            asked.find(|p| p.outcome.is_none())
        };
        until(&format!("question {n}"), || open().is_some()).await;
        assert_eq!(c.agent.answers().len(), 3 + n);
        hub.answer_permission(&open().unwrap().request_id, Some(Who::Claude.no()))
            .await
            .unwrap();
        until("its answer", || c.agent.answers().len() == 4 + n).await;
    }
    let answers = c.agent.answers();
    assert_eq!(answers[..3], ["once"; 3], "its own work is read unasked");
    assert_eq!(answers[3..], vec!["no"; count], "everything else is asked");
}

async fn with_auto_approve_off_ovs_tools_ask_too(who: Who) {
    let c = chat(who).await;
    save_settings(
        c.core.home.path(),
        &Settings {
            auto_approve_ovs_tools: false,
            ..who.settings()
        },
    )
    .unwrap();
    let hub = c.hub();
    c.agent.turn(vec![Step::AskOvs {
        tool: "trim_item",
        input: json!({}),
    }]);
    hub.prompt("go".into(), PromptOrigin::User).await.unwrap();
    until("the permission entry", || {
        hub.transcript()
            .iter()
            .any(|e| e.role == EntryRole::Permission)
    })
    .await;
    assert!(c.agent.answers().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn auth_required_puts_the_chat_in_needs_sign_in_with_the_methods() {
    let c = chat(Who::Other).await;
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
    assert_eq!(c.agent.prompts(), vec!["hello".to_string()]);
    assert!(
        hub.transcript()
            .iter()
            .any(|e| e.text == "signed in and done")
    );
}

async fn a_prompt_while_working_is_queued_and_sent_after_the_turn(who: Who) {
    let c = chat(who).await;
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
    assert_eq!(c.agent.spawned(), 1, "one session");
}

async fn cancel_answers_a_pending_permission_cancelled_and_ends_the_turn(who: Who) {
    let c = chat(who).await;
    let hub = c.hub();
    c.agent
        .turn(vec![Step::AskCommand("rm -rf build"), Step::WaitStop]);
    hub.prompt("go".into(), PromptOrigin::User).await.unwrap();
    until("the permission entry", || {
        hub.transcript()
            .iter()
            .any(|e| e.role == EntryRole::Permission)
    })
    .await;
    hub.cancel().await;
    until_state(&hub, ChatState::Ready).await;
    assert_eq!(c.agent.answers(), vec!["no"], "no answer is a no");
    assert_eq!(c.agent.stops.load(Ordering::SeqCst), 1);
}

async fn the_agent_dying_mid_turn_is_an_error_and_the_next_prompt_starts_a_new_one(who: Who) {
    let c = chat(who).await;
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
    assert_eq!(c.agent.spawned(), 2);
    assert!(hub.transcript().iter().any(|e| e.text == "back"));
}

async fn opening_another_project_stops_the_session(who: Who) {
    let c = chat(who).await;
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
    let starts = c.agent.starts();
    assert_eq!(starts.len(), 2);
    assert_eq!(starts[1].resume, None);
    assert_eq!(starts[1].cwd, works_in(&c, &other));
}

/// The folder its session works in.
fn works_in(c: &Chat, project: &Path) -> PathBuf {
    match c.who {
        Who::Antigravity => starts_in(c, project),
        _ => project.to_path_buf(),
    }
}

/// The welcome screen's chat (spec: floating agent): with no project open, the agent starts in OVS's own folder; a
/// project that opens during the conversation (the agent made it, or the user opened it) keeps the same session and
/// transcript.
async fn with_no_project_the_agent_starts_in_ovs_own_folder_and_a_project_opening_keeps_the_conversation(
    who: Who,
) {
    let c = chat_no_project(who, Arc::new(MemorySecrets::default())).await;
    let hub = c.hub();
    c.agent.turn(vec![Step::Chunk("on it")]);
    hub.prompt("make me a 4K project".into(), PromptOrigin::User)
        .await
        .unwrap();
    until_state(&hub, ChatState::Ready).await;
    let desk = c.core.home.path().join("agent-desk");
    assert!(desk.is_dir());
    let spawn = c.agent.spawns.lock().unwrap()[0].clone();
    assert_eq!(spawn.cwd, Some(starts_in(&c, &desk)));
    assert_eq!(c.agent.starts()[0].cwd, desk);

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
    assert_eq!(c.agent.fresh(), 1, "the same session");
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
    let c = chat_with(Who::Claude, secrets).await;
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
        "the key is never sent in a message"
    );
}

async fn shutting_down_the_core_stops_the_agent(who: Who) {
    let mut c = chat(who).await;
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

/// The agent starts its own processes (such as `ovs mcp`). Stopping the chat must end them all, or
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
    // The "agent": starts a grandchild and then waits on stdin forever (never answers).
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
async fn a_message_tells_the_agent_about_the_open_comments_and_marks_them_sent(who: Who) {
    let c = chat(who).await;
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

async fn without_open_comments_the_message_goes_as_written(who: Who) {
    let c = chat(who).await;
    let hub = c.hub();
    c.agent.turn(vec![Step::Chunk("hi")]);
    hub.prompt("hello".into(), PromptOrigin::User)
        .await
        .unwrap();
    until_state(&hub, ChatState::Ready).await;
    assert_eq!(c.agent.prompts(), vec!["hello".to_string()]);
    assert!(!hub.transcript().iter().any(|e| e.role == EntryRole::Notice));
}

async fn a_stopped_turn_hands_its_comments_back_to_pending(who: Who) {
    let c = chat(who).await;
    let hub = c.hub();
    let (seq, ids) = add_comments(&c.core, 1).await;
    c.agent.turn(vec![Step::WaitStop]);
    hub.prompt("go".into(), PromptOrigin::User).await.unwrap();
    until("sent", || comment_status(&c.core, &seq, &ids[0]) == "sent").await;
    hub.cancel().await;
    until_state(&hub, ChatState::Ready).await;
    until("pending again", || {
        comment_status(&c.core, &seq, &ids[0]) == "pending"
    })
    .await;
}

/// When the user approves each OVS tool, the ask for a chain lists its steps: one yes covers those, nothing else.
async fn a_chain_ask_lists_its_steps(who: Who) {
    let c = chat(who).await;
    save_settings(
        c.core.home.path(),
        &Settings {
            auto_approve_ovs_tools: false,
            ..who.settings()
        },
    )
    .unwrap();
    c.agent.turn(vec![Step::AskOvs {
        tool: "run_chain",
        input: json!({"label": "title behind", "steps": [
            {"tool": "make_mask", "args": {"item": "c1", "method": "select"}},
            {"tool": "render", "args": {"preset": "1080p", "outFile": "C:/내 영상/out.mp4"}},
            {"tool": "add_marker", "args": {"atSec": 1}}
        ]}),
    }]);
    let hub = c.hub();
    hub.prompt("go".into(), PromptOrigin::User).await.unwrap();
    let asked = || {
        hub.transcript()
            .into_iter()
            .find_map(|e| e.permission.map(|p| p.title))
    };
    until("the question", || asked().is_some()).await;
    assert_eq!(
        asked().unwrap(),
        "Run 3 steps: title behind\n1. make_mask c1\n2. render C:/내 영상/out.mp4\n3. add_marker"
    );
}

/// The chat of a project is kept (in OVS's home, by project) and comes back when the project is opened again; the
/// agent resumes that conversation when it can, so it remembers it too.
async fn the_chat_is_kept_and_the_agent_resumes_it(who: Who) {
    let c = chat(who).await;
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
    c.agent.turn(vec![Step::Chunk("again")]);
    hub.prompt("one more".into(), PromptOrigin::User)
        .await
        .unwrap();
    until("the second reply", || {
        hub.transcript().iter().any(|e| e.text == "again")
    })
    .await;
    let load = c.agent.resumed();
    assert_eq!(load.len(), 1, "{load:?}");
    assert_eq!(load[0], "s1");
    assert_eq!(c.agent.fresh(), 1, "no second new session");
    assert!(
        !hub.transcript()
            .iter()
            .any(|e| e.text.contains("old reply"))
    );
}

/// In developer mode the in-app agent is told the user is developing OVS itself.
async fn developer_mode_is_in_the_in_app_guide(who: Who) {
    let c = chat(who).await;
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
    let guide = c.agent.starts()[0].guide.clone();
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

async fn a_new_conversation_keeps_the_old_one_and_starts_a_fresh_session(who: Who) {
    let c = chat(who).await;
    let hub = c.hub();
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
    assert_eq!(c.agent.fresh(), 2, "a fresh session");
    assert!(c.agent.resumed().is_empty());
    let list = hub.conversations();
    assert_eq!(list.conversations.len(), 2);
    assert_eq!(list.conversations[0].title, "second topic");
    assert_eq!(list.conversations[0].agent.as_deref(), Some(name(who)));
}

async fn switching_while_the_agent_works_asks_first(who: Who) {
    let c = chat(who).await;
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

async fn reopening_a_conversation_resumes_its_agent_session(who: Who) {
    let c = chat(who).await;
    let hub = c.hub();
    talk(&c, "first topic", "ok one").await;
    let first = hub.conversations().current.clone().unwrap();
    hub.new_conversation(false).await.unwrap();
    talk(&c, "second topic", "ok two").await;
    hub.open_conversation(&first, false).await.unwrap();
    assert!(hub.transcript().iter().any(|e| e.text == "ok one"));
    assert!(!hub.transcript().iter().any(|e| e.text == "ok two"));
    assert_eq!(hub.conversations().current.as_deref(), Some(first.as_str()));
    talk(&c, "back again", "welcome back").await;
    let load = c.agent.resumed();
    assert_eq!(load.len(), 1, "{load:?}");
    assert_eq!(load[0], "s1", "the first conversation's session");
    assert_eq!(
        hub.open_conversation("nope", false).await.unwrap_err().code,
        "NotFound"
    );
}

async fn deleting_the_open_conversation_leaves_an_empty_one(who: Who) {
    let c = chat(who).await;
    let hub = c.hub();
    talk(&c, "old topic", "ok").await;
    let id = hub.conversations().current.clone().unwrap();
    hub.delete_conversation(&id, false).await.unwrap();
    assert!(hub.transcript().is_empty());
    let list = hub.conversations();
    assert!(list.conversations.is_empty());
    assert_eq!(list.current, None);
}

async fn opening_a_project_opens_its_most_recently_used_conversation(who: Who) {
    let c = chat(who).await;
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

async fn a_welcome_screen_conversation_is_kept_and_listed(who: Who) {
    let c = chat_no_project(who, Arc::new(MemorySecrets::default())).await;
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
        Some(name(c.who)),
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

async fn opening_a_project_hands_the_welcome_talk_to_its_conversation(who: Who) {
    let c = chat_no_project(who, Arc::new(MemorySecrets::default())).await;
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
    talk(&c, "and make it pulse", "pulsing").await;
    let load = c.agent.resumed();
    assert_eq!(load.last().unwrap(), "s-old");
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

async fn the_agent_opening_the_project_mid_turn_finishes_its_task_first(who: Who) {
    let c = chat_no_project(who, Arc::new(MemorySecrets::default())).await;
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
    talk(&c, "now add a title", "title added").await;
    assert_eq!(c.agent.resumed().last().unwrap(), "s-old");
    let spawn = c.agent.spawns.lock().unwrap().last().unwrap().clone();
    assert_eq!(spawn.cwd, Some(starts_in(&c, &dir)));
    let prompts = c.agent.prompts();
    assert!(
        prompts
            .last()
            .unwrap()
            .contains("User: open Old and cut the intro"),
        "{prompts:?}"
    );
}

async fn a_failed_turn_after_the_project_opened_still_hands_off(who: Who) {
    let c = chat_no_project(who, Arc::new(MemorySecrets::default())).await;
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
    talk(&c, "try again", "done").await;
    assert_eq!(c.agent.resumed().last().unwrap(), "s-old");
    assert!(c.agent.prompts().last().unwrap().contains("User: open Old"));
}

#[tokio::test(flavor = "multi_thread")]
async fn another_agent_starts_fresh_with_the_conversation_as_text() {
    let c = chat(Who::Claude).await;
    let hub = c.hub();
    talk(&c, "first topic", "ok one").await;
    hub.stop().await;
    let home = c.core.home.path();
    let mut s = ovs_core::settings::load_settings(home);
    s.agent = ovs_core::settings::AgentChoice::Codex;
    save_settings(home, &s).unwrap();
    talk(&c, "carry on", "carrying on").await;
    assert!(
        c.agent.resumed().is_empty(),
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

async fn a_reopened_conversation_never_reuses_an_entry_id(who: Who) {
    let c = chat(who).await;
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
        Some(name(who)),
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

async fn a_failed_resume_sends_the_conversation_as_text(who: Who) {
    let c = chat(who).await;
    let hub = c.hub();
    talk(&c, "first topic", "ok one").await;
    hub.stop().await;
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

async fn only_a_welcome_conversation_used_this_run_is_handed_over(who: Who) {
    let c = chat_no_project(who, Arc::new(MemorySecrets::default())).await;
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

async fn stopping_the_carried_turn_still_hands_off(who: Who) {
    let c = chat_no_project(who, Arc::new(MemorySecrets::default())).await;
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
    talk(&c, "go on", "going").await;
    assert_eq!(c.agent.resumed().last().unwrap(), "s-old");
    assert!(c.agent.prompts().last().unwrap().contains("User: open Old"));
}

async fn restarting_the_agent_mid_carry_moves_to_the_projects_session(who: Who) {
    let c = chat_no_project(who, Arc::new(MemorySecrets::default())).await;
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
    c.agent.turn(vec![Step::Chunk("resumed")]);
    hub.restart_keeping_queue().await;
    c.agent.release();
    until("the requeued turn", || {
        hub.transcript().iter().any(|e| e.text == "resumed")
    })
    .await;
    assert_eq!(c.agent.resumed().last().unwrap(), "s-old");
    let spawn = c.agent.spawns.lock().unwrap().last().unwrap().clone();
    assert_eq!(spawn.cwd, Some(starts_in(&c, &dir)));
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

async fn the_welcome_conversation_stays_until_the_projects_copy_is_written(who: Who) {
    let c = chat_no_project(who, Arc::new(MemorySecrets::default())).await;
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

async fn a_turn_in_progress_is_on_disk(who: Who) {
    let c = chat(who).await;
    let hub = c.hub();
    c.agent.turn(vec![
        Step::Chunk("Drafting the style: warm paper, ink lines."),
        Step::Tool {
            id: "t1",
            title: "Write style",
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
    let who = Who::Claude;
    const CHUNKS: usize = 40;
    let c = chat(who).await;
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

async fn a_crash_mid_turn_keeps_what_was_said(who: Who) {
    let mut c = chat(who).await;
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

/// A mid-turn write that fails (here: the disk refuses it) is tried again in the next window, though no
/// more text arrives.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_write_is_tried_again() {
    let who = Who::Claude;
    let c = chat(who).await;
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
    let disk = ovs_disk::watch::Watch::below(&folder);
    disk.fail_flushes(|_| true);
    c.agent.release();
    until("the streamed text", || {
        agent_text(&hub.transcript()) == "start more"
    })
    .await;
    // Its trailing write (within 2 s) fails.
    tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
    assert_eq!(agent_text(&on_disk(&c)), "start ");
    disk.fail_flushes(|_| false);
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

/// Every test above that takes an agent, for each of the three.
macro_rules! every_agent {
    ($($test:ident,)*) => {
        every_agent!(claude, Who::Claude, $($test,)*);
        every_agent!(codex, Who::Codex, $($test,)*);
        every_agent!(antigravity, Who::Antigravity, $($test,)*);
        every_agent!(other, Who::Other, $($test,)*);
    };
    ($module:ident, $who:expr, $($test:ident,)*) => {
        mod $module {
            use super::Who;
            $(
                #[tokio::test(flavor = "multi_thread")]
                async fn $test() {
                    super::$test($who).await
                }
            )*
        }
    };
}

every_agent!(
    a_chain_ask_lists_its_steps,
    a_prompt_starts_the_agent_in_the_project_with_the_ovs_mcp_server_and_streams_the_reply,
    tool_calls_become_tool_entries_updated_in_place,
    ovs_tool_permissions_are_approved_automatically_others_wait_for_the_user,
    with_auto_approve_off_ovs_tools_ask_too,
    a_prompt_while_working_is_queued_and_sent_after_the_turn,
    cancel_answers_a_pending_permission_cancelled_and_ends_the_turn,
    the_agent_dying_mid_turn_is_an_error_and_the_next_prompt_starts_a_new_one,
    opening_another_project_stops_the_session,
    with_no_project_the_agent_starts_in_ovs_own_folder_and_a_project_opening_keeps_the_conversation,
    shutting_down_the_core_stops_the_agent,
    a_message_tells_the_agent_about_the_open_comments_and_marks_them_sent,
    without_open_comments_the_message_goes_as_written,
    a_stopped_turn_hands_its_comments_back_to_pending,
    the_chat_is_kept_and_the_agent_resumes_it,
    developer_mode_is_in_the_in_app_guide,
    a_new_conversation_keeps_the_old_one_and_starts_a_fresh_session,
    switching_while_the_agent_works_asks_first,
    reopening_a_conversation_resumes_its_agent_session,
    deleting_the_open_conversation_leaves_an_empty_one,
    opening_a_project_opens_its_most_recently_used_conversation,
    a_welcome_screen_conversation_is_kept_and_listed,
    opening_a_project_hands_the_welcome_talk_to_its_conversation,
    the_agent_opening_the_project_mid_turn_finishes_its_task_first,
    a_failed_turn_after_the_project_opened_still_hands_off,
    a_reopened_conversation_never_reuses_an_entry_id,
    a_failed_resume_sends_the_conversation_as_text,
    only_a_welcome_conversation_used_this_run_is_handed_over,
    stopping_the_carried_turn_still_hands_off,
    restarting_the_agent_mid_carry_moves_to_the_projects_session,
    the_welcome_conversation_stays_until_the_projects_copy_is_written,
    a_turn_in_progress_is_on_disk,
    a_crash_mid_turn_keeps_what_was_said,
);
