//! One agent session: install the agent if needed, start its process in the project folder, speak ACP over its
//! stdin/stdout (initialize, sign-in, `session/new` with the OVS MCP server, prompt turns, cancel), and report
//! everything to the [`ChatHub`]. Ends when the hub cancels `kill`, or the agent exits.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    AuthenticateRequest, CancelNotification, ClientCapabilities, ContentBlock, EnvVariable,
    Implementation, InitializeRequest, LoadSessionRequest, McpServer, McpServerStdio,
    NewSessionRequest, PromptRequest, RequestPermissionOutcome, RequestPermissionRequest,
    RequestPermissionResponse, SelectedPermissionOutcome, SessionId, SessionNotification,
    StopReason, TextContent,
};
use agent_client_protocol::{Agent, ByteStreams, ErrorCode};
use serde_json::{Value, json};
use tokio::io::AsyncBufReadExt;
use tokio::sync::mpsc;
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};
use tokio_util::sync::CancellationToken;

use super::{AuthKind, AuthMethodInfo, ChatHub, Cmd, PermOption};
use crate::acp_launch::{AcpLaunch, acp_launch};
use crate::agent_install::{agent_label, ensure_agent};
use crate::mcp_launch::mcp_launch_command_with;
use crate::process::{SpawnSpec, Spawned, spawn_with};
use crate::settings::load_settings;

/// Whether an agent's tool call is one of the OVS MCP tools: Claude names it `mcp__ovs__<tool>` (in
/// `_meta.claudeCode.toolName`, sometimes the title); Codex titles it `MCP <tool> on ovs`.
pub fn is_ovs_tool(tool_call: &Value) -> bool {
    let title = tool_call["title"].as_str().unwrap_or("");
    let name = tool_call["_meta"]["claudeCode"]["toolName"]
        .as_str()
        .unwrap_or("");
    name.starts_with("mcp__ovs__") || title.starts_with("mcp__ovs__") || title.ends_with(" on ovs")
}

/// What the user is asked to allow: the tool's title, or for an OVS chain, its steps (one line each, with the
/// step's main argument), so one yes covers exactly those.
pub fn ask_title(tool_call: &Value) -> String {
    let title = tool_call["title"]
        .as_str()
        .unwrap_or("The agent asks for permission")
        .to_string();
    let name = tool_call["_meta"]["claudeCode"]["toolName"]
        .as_str()
        .unwrap_or(&title);
    let input = &tool_call["rawInput"];
    let Some(steps) = input["steps"]
        .as_array()
        .filter(|_| is_ovs_tool(tool_call) && name.ends_with("run_chain"))
    else {
        return title;
    };
    let mut lines = vec![format!(
        "Run {} steps: {}",
        steps.len(),
        input["label"].as_str().unwrap_or("")
    )];
    for (i, st) in steps.iter().enumerate() {
        let tool = st["tool"].as_str().unwrap_or("?");
        let a = &st["args"];
        let main = ["item", "query", "model", "outFile"]
            .iter()
            .find_map(|k| a[*k].as_str())
            .or_else(|| a["paths"][0].as_str());
        lines.push(match main {
            Some(m) => format!("{}. {tool} {m}", i + 1),
            None => format!("{}. {tool}", i + 1),
        });
    }
    lines.join(
        "
",
    )
}

/// What the in-app agent is told before anything else (appended to its own system prompt): it works inside OVS, so
/// what the user asks for goes into their project with the `ovs` tools; then OVS's whole guide for agents.
pub const IN_APP_GUIDE: &str = concat!(
    "You are the agent inside Open VFX Studio (OVS), a video editor. The user talks to you from OVS about the video \n     project open there. Everything they ask you to make or change for the video (motion graphics, titles, \n     animations, captions, cuts, effects) you make in that project with the `ovs` MCP tools, so it appears on their \n     timeline. An animation can be code (a scene: `write_scene`, `add_scene`, then `get_frame`) or a clip from a \n     video model (`generate`), or both: take the one the user's words or the project's style say, else ask the \n     user which (the guide below, An animation: code or a video model). Do not make it as a web page, an artifact, or a file somewhere else, unless \n     the user asks for exactly that. OVS's guide for agents follows.

",
    include_str!("../../../../playbooks/AGENTS.md")
);

/// The sign-in methods from `initialize`'s `authMethods`.
pub fn parse_auth_methods(v: &Value) -> Vec<AuthMethodInfo> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?.to_string();
            let name = m["name"].as_str().unwrap_or(&id).to_string();
            let description = m["description"].as_str().map(str::to_string);
            let term = &m["_meta"]["terminal-auth"];
            let kind = if let Some(command) = term["command"].as_str() {
                AuthKind::Terminal {
                    command: command.to_string(),
                    args: term["args"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|a| a.as_str().map(str::to_string))
                        .collect(),
                }
            } else if let Some(provider) = m["_meta"]["api-key"]["provider"].as_str() {
                AuthKind::ApiKey {
                    provider: provider.to_string(),
                }
            } else if m["type"] == "terminal" {
                // A terminal method without a command we can run is left out.
                return None;
            } else {
                AuthKind::Agent
            };
            Some(AuthMethodInfo {
                id,
                name,
                description,
                kind,
            })
        })
        .collect()
}

fn is_auth_required(e: &agent_client_protocol::Error) -> bool {
    e.code == ErrorCode::AUTH_REQUIRED
}

/// Runs session `generation` to its end and reports how it ended.
pub(crate) async fn run(
    hub: Arc<ChatHub>,
    generation: u64,
    dir: PathBuf,
    cmd: mpsc::UnboundedReceiver<Cmd>,
    kill: CancellationToken,
) {
    // `start` watches `kill` itself, so a stopped session still kills its agent process on the way out.
    let res = start(hub.clone(), generation, dir, cmd, kill.clone()).await;
    if kill.is_cancelled() {
        return;
    }
    let msg = match res {
        Ok(()) => "The agent stopped.".to_string(),
        Err(m) => m,
    };
    hub.session_failed(generation, msg);
}

async fn start(
    hub: Arc<ChatHub>,
    generation: u64,
    dir: PathBuf,
    cmd: mpsc::UnboundedReceiver<Cmd>,
    kill: CancellationToken,
) -> Result<(), String> {
    let deps = hub.deps();
    let home = deps.home.clone();
    let settings = tokio::task::spawn_blocking(move || load_settings(&home))
        .await
        .map_err(|e| e.to_string())?;
    hub.set_agent(generation, agent_label(settings.agent));
    hub.set_session_agent(generation, settings.agent);
    let h = hub.clone();
    let log = move |line| h.notice(generation, line);
    let rt = tokio::select! {
        r = ensure_agent(settings.agent, &deps.runtime, &deps.home, &deps.install, &log) => {
            r.map_err(|e| e.message)?
        }
        _ = kill.cancelled() => return Ok(()),
    };
    let launch = acp_launch(&settings, &rt, deps.secrets.as_ref()).map_err(|e| e.message)?;
    hub.set_agent(generation, &launch.label);

    let mut spec = SpawnSpec::new(launch.program.clone())
        .args(launch.args.clone())
        .cwd(&dir)
        .stdin_piped();
    spec.env = launch.env.clone();
    let sp = spawn_with(deps.spawner.clone(), spec)
        .await
        .map_err(|e| format!("Could not start {}: {e}", launch.label))?;
    let Spawned {
        stdin,
        stdout,
        stderr,
        mut child,
    } = sp;
    let (Some(stdin), Some(stdout)) = (stdin, stdout) else {
        let _ = child.kill_tree().await;
        return Err(format!("Could not start {}: no pipes", launch.label));
    };

    // The agent's stderr: its last line explains an exit.
    let last_err = Arc::new(Mutex::new(String::new()));
    let pump = stderr.map(|s| {
        let last = last_err.clone();
        tokio::spawn(async move {
            let mut lines = tokio::io::BufReader::new(s).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                if !l.trim().is_empty() {
                    *last.lock().unwrap_or_else(|p| p.into_inner()) = l.trim().to_string();
                }
            }
        })
    });

    let mcp = match mcp_server(&deps.home, &deps.mcp) {
        Ok(m) => m,
        Err(e) => {
            let _ = child.kill_tree().await;
            return Err(e);
        }
    };
    // A stop ends the conversation wherever it is (also while the agent has not answered `initialize` yet).
    let res = tokio::select! {
        r = converse(
            hub.clone(),
            generation,
            dir,
            mcp,
            settings.auto_approve_ovs_tools,
            launch,
            cmd,
            kill.clone(),
            stdin,
            stdout,
        ) => r,
        _ = kill.cancelled() => Ok(()),
    };

    // The whole tree: the adapter starts the agent (and its `ovs mcp`), which would outlive it on Windows.
    let _ = child.kill_tree().await;
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    if let Some(p) = pump {
        let _ = tokio::time::timeout(Duration::from_secs(1), p).await;
    }
    let last = last_err.lock().unwrap_or_else(|p| p.into_inner()).clone();
    match res {
        Ok(()) if last.is_empty() => Ok(()),
        Ok(()) => Err(last),
        Err(e) if last.is_empty() => Err(e.message),
        Err(_) => Err(last),
    }
}

/// The OVS MCP server attached to every session: `ovs mcp`, finding this core through `OVS_HOME`.
fn mcp_server(home: &Path, opts: &crate::mcp_launch::McpLaunchOpts) -> Result<McpServer, String> {
    let l =
        mcp_launch_command_with(opts).map_err(|e| format!("cannot locate the ovs binary: {e}"))?;
    // OVS_MCP_IN_APP: this MCP server edits as Claude in OVS (one editor at a time, see chat::Owner).
    let mut env = vec![
        EnvVariable::new("OVS_HOME", home.to_string_lossy()),
        EnvVariable::new("OVS_MCP_IN_APP", "1"),
    ];
    for (k, v) in l.env.iter().flatten() {
        env.push(EnvVariable::new(k.clone(), v.clone()));
    }
    Ok(McpServer::Stdio(
        McpServerStdio::new("ovs", l.command).args(l.args).env(env),
    ))
}

#[allow(clippy::too_many_arguments)]
async fn converse(
    hub: Arc<ChatHub>,
    generation: u64,
    dir: PathBuf,
    mcp: McpServer,
    auto_approve: bool,
    launch: AcpLaunch,
    mut cmd: mpsc::UnboundedReceiver<Cmd>,
    kill: CancellationToken,
    stdin: crate::process::BoxWrite,
    stdout: crate::process::BoxRead,
) -> Result<(), agent_client_protocol::Error> {
    let on_update = hub.clone();
    let on_perm = hub.clone();
    agent_client_protocol::Client
        .v1()
        .name("open-vfx-studio")
        .on_receive_notification(
            async move |n: SessionNotification, _cx| {
                if let Ok(v) = serde_json::to_value(&n) {
                    on_update.on_update(generation, &v["update"]);
                }
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |req: RequestPermissionRequest, responder, cx: ConnectionTo<Agent>| {
                let v = serde_json::to_value(&req).unwrap_or_default();
                let options: Vec<PermOption> = v["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|o| {
                        Some(PermOption {
                            id: o["optionId"].as_str()?.to_string(),
                            name: o["name"].as_str().unwrap_or("").to_string(),
                            kind: o["kind"].as_str().unwrap_or("").to_string(),
                        })
                    })
                    .collect();
                let selected = |id: String| {
                    RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
                        SelectedPermissionOutcome::new(id),
                    ))
                };
                if auto_approve && is_ovs_tool(&v["toolCall"]) {
                    let allow = ["allow_once", "allow_always"]
                        .iter()
                        .find_map(|k| options.iter().find(|o| o.kind == *k));
                    if let Some(o) = allow {
                        return responder.respond(selected(o.id.clone()));
                    }
                }
                let title = ask_title(&v["toolCall"]);
                let Some(rx) = on_perm.ask_permission(generation, title, options) else {
                    return responder.respond(RequestPermissionResponse::new(
                        RequestPermissionOutcome::Cancelled,
                    ));
                };
                // Wait for the user outside the dispatch loop.
                cx.spawn(async move {
                    let answer = rx.await.ok().flatten();
                    responder.respond(match answer {
                        Some(id) => selected(id),
                        None => RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled),
                    })
                })
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_with(
            ByteStreams::new(stdin.compat_write(), stdout.compat()),
            async move |cx: ConnectionTo<Agent>| {
                session(&hub, generation, &dir, mcp, &launch, &mut cmd, &kill, &cx).await
            },
        )
        .await
}

#[allow(clippy::too_many_arguments)]
async fn session(
    hub: &Arc<ChatHub>,
    generation: u64,
    dir: &Path,
    mcp: McpServer,
    launch: &AcpLaunch,
    cmd: &mut mpsc::UnboundedReceiver<Cmd>,
    kill: &CancellationToken,
    cx: &ConnectionTo<Agent>,
) -> Result<(), agent_client_protocol::Error> {
    let mut caps = ClientCapabilities::new();
    caps.meta = Some(
        json!({"terminal-auth": true})
            .as_object()
            .cloned()
            .unwrap_or_default(),
    );
    let init = cx
        .send_request(
            InitializeRequest::new(ProtocolVersion::V1)
                .client_capabilities(caps)
                .client_info(Implementation::new("open-vfx-studio", crate::VERSION)),
        )
        .block_task()
        .await?;
    let methods =
        parse_auth_methods(&serde_json::to_value(&init).unwrap_or_default()["authMethods"]);
    let can_load = init.agent_capabilities.load_session;
    // OVS's guide, plus the developer-mode note when the user develops OVS itself.
    let guide_text = {
        let home = hub.deps().home.clone();
        let dev = tokio::task::spawn_blocking(move || {
            crate::settings::load_settings(&home).developer_mode
        })
        .await
        .unwrap_or(false);
        if dev {
            format!(
                "{IN_APP_GUIDE}

{}",
                crate::dev::agent_guidance(crate::dev::source_dir().as_deref())
            )
        } else {
            IN_APP_GUIDE.to_string()
        }
    };
    let guide = json!({ "systemPrompt": { "append": guide_text } })
        .as_object()
        .cloned();

    // The project's kept chat: resume the agent's session of it when the agent can, so it remembers.
    let mut resumed = None;
    // Memory that cannot be resumed (another agent made it, or this one cannot load): the conversation goes as text.
    let mut resume = hub.resume_id(generation);
    if resume.is_some() && (!can_load || hub.other_agent(generation)) {
        hub.without_memory(generation);
        resume = None;
    }
    if let (true, Some(old)) = (can_load, resume) {
        hub.set_replaying(generation, true);
        let mut req =
            LoadSessionRequest::new(old.clone(), dir.to_path_buf()).mcp_servers(vec![mcp.clone()]);
        req.meta = guide.clone();
        if cx.send_request(req).block_task().await.is_ok() {
            resumed = Some(SessionId::new(old));
        }
        hub.set_replaying(generation, false);
        // The agent no longer has that session (pruned, or another folder): the conversation goes as text instead.
        if resumed.is_none() {
            hub.without_memory(generation);
        }
    }

    let session_id = if let Some(id) = resumed {
        id
    } else {
        loop {
            match cx
                .send_request({
                    let mut req =
                        NewSessionRequest::new(dir.to_path_buf()).mcp_servers(vec![mcp.clone()]);
                    // Claude's adapter appends `_meta.systemPrompt.append` to its own prompt; other agents ignore it
                    // and read the same rule in the MCP server's instructions.
                    req.meta = json!({ "systemPrompt": { "append": guide_text } })
                        .as_object()
                        .cloned();
                    req
                })
                .block_task()
                .await
            {
                Ok(r) => break r.session_id,
                Err(e) if is_auth_required(&e) => {
                    if !sign_in(hub, generation, &methods, launch, cmd, kill, cx).await? {
                        return Ok(());
                    }
                }
                Err(e) => return Err(e),
            }
        }
    };
    hub.session_started(generation, session_id.to_string());
    hub.ready(generation);

    loop {
        let Some(q) = hub.take_prompt(generation) else {
            tokio::select! {
                _ = hub.wake().notified() => continue,
                c = cmd.recv() => match c {
                    None => return Ok(()),
                    Some(_) => continue,
                },
                _ = kill.cancelled() => return Ok(()),
            }
        };
        let turn = cx
            .send_request(PromptRequest::new(
                session_id.clone(),
                vec![ContentBlock::Text(TextContent::new({
                    let text = match q.origin {
                        // Typed messages carry the open comments; Send to agent already says what to do.
                        super::PromptOrigin::User => hub.attach_comments(generation, &q.text),
                        super::PromptOrigin::Comments { .. } => q.text.clone(),
                    };
                    // A conversation the agent has no memory of goes along once, ahead of the message.
                    match hub.take_handoff(generation) {
                        Some(h) => format!("{h}{text}"),
                        None => text,
                    }
                }))],
            ))
            .block_task();
        tokio::pin!(turn);
        let res = loop {
            tokio::select! {
                r = &mut turn => break r,
                c = cmd.recv() => {
                    if let Some(Cmd::Cancel) = c {
                        cx.send_notification(CancelNotification::new(session_id.clone()))?;
                    }
                }
                _ = kill.cancelled() => return Ok(()),
            }
        };
        match res {
            Ok(r) => hub.end_turn(generation, r.stop_reason == StopReason::Cancelled),
            Err(e) if is_auth_required(&e) => {
                hub.requeue_turn(generation);
                if !sign_in(hub, generation, &methods, launch, cmd, kill, cx).await? {
                    return Ok(());
                }
                hub.ready(generation);
            }
            Err(e) => return Err(e),
        }
    }
}

/// Shows the sign-in methods and waits until one succeeds. `Ok(false)`: the session was stopped meanwhile.
async fn sign_in(
    hub: &Arc<ChatHub>,
    generation: u64,
    methods: &[AuthMethodInfo],
    launch: &AcpLaunch,
    cmd: &mut mpsc::UnboundedReceiver<Cmd>,
    kill: &CancellationToken,
    cx: &ConnectionTo<Agent>,
) -> Result<bool, agent_client_protocol::Error> {
    hub.needs_sign_in(generation, methods.to_vec(), None);
    loop {
        let id = tokio::select! {
            c = cmd.recv() => match c {
                Some(Cmd::SignIn(id)) => id,
                Some(Cmd::Cancel) => continue,
                None => return Ok(false),
            },
            _ = kill.cancelled() => return Ok(false),
        };
        let Some(m) = methods.iter().find(|m| m.id == id) else {
            continue;
        };
        let failed = match &m.kind {
            AuthKind::Agent => match cx
                .send_request(AuthenticateRequest::new(id.clone()))
                .block_task()
                .await
            {
                Ok(_) => None,
                Err(e) => Some(e.message),
            },
            AuthKind::Terminal { command, args } => {
                run_login(hub, command, args, launch, kill).await.err()
            }
            AuthKind::ApiKey { .. } => Some("Save your API key to sign in with it.".to_string()),
        };
        match failed {
            None => return Ok(true),
            Some(err) => hub.needs_sign_in(generation, methods.to_vec(), Some(err)),
        }
    }
}

/// Runs the agent's own login command (it opens the browser) with the agent's environment, to its end.
async fn run_login(
    hub: &Arc<ChatHub>,
    command: &str,
    args: &[String],
    launch: &AcpLaunch,
    kill: &CancellationToken,
) -> Result<(), String> {
    // The adapter names itself as `node <script>`; run it with the same Node the agent runs on.
    let program =
        if command == "node" || Path::new(command).file_stem().is_some_and(|s| s == "node") {
            launch.program.clone()
        } else {
            command.into()
        };
    let mut spec = SpawnSpec::new(program).args(args.iter().cloned());
    spec.env = launch.env.clone();
    let sp = spawn_with(hub.deps().spawner.clone(), spec)
        .await
        .map_err(|e| format!("Could not start the sign-in: {e}"))?;
    let mut last = String::new();
    let ended = crate::process::run_to_end(sp, kill, |kind, line| {
        if kind == crate::process::Stream::Stderr && !line.trim().is_empty() {
            last = line.trim().to_string();
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    match ended {
        crate::process::Ended::Exited(Some(0)) => Ok(()),
        crate::process::Ended::Cancelled => Err("The sign-in was stopped.".into()),
        crate::process::Ended::Exited(_) if !last.is_empty() => Err(last),
        crate::process::Ended::Exited(_) => Err("The sign-in did not finish.".into()),
    }
}
