//! A stand-in for every agent OVS talks to: it reads and writes the real wire format over the started program's pipes, as
//! Claude Code (`-p` with streaming JSON), as Codex (`app-server`) or as an agent that speaks the Agent Client Protocol,
//! by the arguments it is started with. The same steps play in each, so one test checks the same thing for all three.
#![allow(dead_code)]
use std::collections::{HashMap, VecDeque};
use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ovs_core::agent_link::program::{Maker, Problem, Program, Programs, Source};
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use ovs_core::settings::{AgentChoice, Settings};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, WriteHalf};
use tokio::sync::{Notify, oneshot};
use tokio_util::sync::CancellationToken;

/// The agent a test runs with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Claude,
    Codex,
    /// Google's program: the Agent Client Protocol, started by `agy acp`.
    Antigravity,
    Other,
}

impl Who {
    pub fn choice(self) -> AgentChoice {
        match self {
            Who::Claude => AgentChoice::Claude,
            Who::Codex => AgentChoice::Codex,
            Who::Antigravity => AgentChoice::Antigravity,
            Who::Other => AgentChoice::Custom,
        }
    }

    pub fn settings(self) -> Settings {
        Settings {
            agent: self.choice(),
            custom_command: (self == Who::Other).then(|| "other-agent --talk".to_string()),
            ..Settings::default()
        }
    }

    pub fn speaks_acp(self) -> bool {
        matches!(self, Who::Other | Who::Antigravity)
    }

    /// The answers' ids in the window's question.
    pub fn no(self) -> &'static str {
        match self {
            Who::Other | Who::Antigravity => "reject",
            _ => "reject_once",
        }
    }
    pub fn once(self) -> &'static str {
        match self {
            Who::Other | Who::Antigravity => "allow",
            _ => "allow_once",
        }
    }
    pub fn always(self) -> &'static str {
        match self {
            Who::Other | Who::Antigravity => "always",
            _ => "allow_always",
        }
    }
}

/// One thing the agent does during a turn.
#[derive(Debug, Clone)]
pub enum Step {
    Chunk(&'static str),
    Thought(&'static str),
    Tool {
        id: &'static str,
        title: &'static str,
    },
    ToolDone {
        id: &'static str,
        ok: bool,
    },
    /// Asks before running one of OVS's tools, and waits for the answer (kept in `answers`).
    AskOvs {
        tool: &'static str,
        input: Value,
    },
    /// Asks before running a command.
    AskCommand(&'static str),
    /// Claude Code asks before one of its own tools, for the reason it names (`decision_reason_type`).
    AskTool {
        tool: &'static str,
        input: Value,
        reason: &'static str,
    },
    /// Sends this line as it is.
    Raw(String),
    /// Waits until the test calls [`FakeAgent::release`].
    Hold,
    /// Waits for the stop, then ends the turn as stopped.
    WaitStop,
    /// Never ends the turn, whatever it is told.
    Deaf,
    /// The turn ends for want of a sign-in; from now on [`FakeAgent::needs_auth`] holds.
    SignedOut,
    /// The turn ends with an error.
    Fail(&'static str),
    /// Writes to stderr and exits in the middle of the turn.
    Die {
        stderr: &'static str,
    },
}

/// A conversation the agent began, or took up again.
#[derive(Debug, Clone)]
pub struct Start {
    pub who: Who,
    /// The conversation it was to go on with.
    pub resume: Option<String>,
    pub cwd: PathBuf,
    /// What it is told about OVS.
    pub guide: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
}

pub struct FakeAgent {
    /// It takes no message until somebody signs in.
    pub needs_auth: AtomicBool,
    /// An agent of the Agent Client Protocol can say that it takes no conversation up again.
    pub can_load: AtomicBool,
    /// The conversation to go on with is gone.
    pub load_fails: AtomicBool,
    /// `authMethods` of an agent of the Agent Client Protocol.
    pub auth_methods: Mutex<Value>,
    /// What it says of its models: Codex's answer to `model/list`, Claude Code's `models`.
    pub models: Mutex<Value>,
    /// The `configOptions` of an agent of the Agent Client Protocol: what can be chosen of it, as it is now.
    pub options: Mutex<Value>,
    /// Steps for each turn, in order (a turn with no script just ends).
    pub turns: Mutex<VecDeque<Vec<Step>>>,
    /// Every message the client sent, in order, across processes.
    pub received: Mutex<Vec<Value>>,
    /// `once`, `always` or `no`, in order.
    pub answers: Mutex<Vec<&'static str>>,
    pub starts: Mutex<Vec<Start>>,
    pub asked: Mutex<Vec<String>>,
    /// The programs started to talk with.
    pub spawns: Mutex<Vec<SpawnSpec>>,
    /// The commands run to their end (sign-in, its state, a page to open).
    pub commands: Mutex<Vec<SpawnSpec>>,
    /// The sign-in command waits for this many releases (`login`).
    pub login_waits: AtomicBool,
    pub login_fails: AtomicBool,
    pub login: Notify,
    pub sessions: AtomicU64,
    pub stops: AtomicU64,
    pub kills: AtomicU64,
    release: Notify,
}

impl FakeAgent {
    pub fn new() -> Arc<FakeAgent> {
        Arc::new(FakeAgent {
            needs_auth: AtomicBool::new(false),
            can_load: AtomicBool::new(true),
            load_fails: AtomicBool::new(false),
            auth_methods: Mutex::new(json!([{ "id": "own", "name": "Its own" }])),
            models: Mutex::default(),
            options: Mutex::new(Value::Null),
            turns: Mutex::default(),
            received: Mutex::default(),
            answers: Mutex::default(),
            starts: Mutex::default(),
            asked: Mutex::default(),
            spawns: Mutex::default(),
            commands: Mutex::default(),
            login_waits: AtomicBool::new(false),
            login_fails: AtomicBool::new(false),
            login: Notify::new(),
            sessions: AtomicU64::new(0),
            stops: AtomicU64::new(0),
            kills: AtomicU64::new(0),
            release: Notify::new(),
        })
    }

    pub fn turn(&self, steps: Vec<Step>) {
        self.turns.lock().unwrap().push_back(steps);
    }

    pub fn release(&self) {
        self.release.notify_one();
    }

    /// The text of every message it got.
    pub fn prompts(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    pub fn starts(&self) -> Vec<Start> {
        self.starts.lock().unwrap().clone()
    }

    /// The conversations it was to take up again.
    pub fn resumed(&self) -> Vec<String> {
        self.starts().into_iter().filter_map(|s| s.resume).collect()
    }

    /// How many conversations it began anew.
    pub fn fresh(&self) -> usize {
        self.starts().iter().filter(|s| s.resume.is_none()).count()
    }

    pub fn answers(&self) -> Vec<&'static str> {
        self.answers.lock().unwrap().clone()
    }

    pub fn spawned(&self) -> usize {
        self.spawns.lock().unwrap().len()
    }
}

type Out = Arc<tokio::sync::Mutex<WriteHalf<DuplexStream>>>;

async fn write(out: &Out, line: &str) {
    let mut w = out.lock().await;
    let _ = w.write_all(format!("{line}\n").as_bytes()).await;
    let _ = w.flush().await;
}

struct Conn {
    who: Who,
    agent: Arc<FakeAgent>,
    out: Out,
    err: Out,
    /// Our own open questions, by id.
    waiting: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    next: AtomicU64,
    session: Mutex<String>,
    stopped: Notify,
    dead: CancellationToken,
    /// Claude Code: the text block being written (message id, text so far).
    block: Mutex<Option<(String, String)>>,
    titles: Mutex<HashMap<&'static str, &'static str>>,
}

impl Conn {
    async fn send(&self, mut v: Value) {
        if self.who.speaks_acp() {
            v["jsonrpc"] = json!("2.0");
        }
        write(&self.out, &v.to_string()).await;
    }

    fn number(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn session(&self) -> String {
        self.session.lock().unwrap().clone()
    }

    async fn update(&self, u: Value) {
        let s = self.session();
        self.send(json!({ "method": "session/update", "params": { "sessionId": s, "update": u } }))
            .await;
    }

    async fn event(&self, e: Value) {
        self.send(json!({ "type": "stream_event", "event": e, "parent_tool_use_id": null }))
            .await;
    }

    async fn notify(&self, method: &str, mut params: Value) {
        params["threadId"] = json!(self.session());
        params["turnId"] = json!("turn");
        self.send(json!({ "method": method, "params": params }))
            .await;
    }

    async fn chunk(&self, t: &str) {
        if self.who.speaks_acp() {
            return self
                .update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": t } }))
                .await;
        }
        let open = self.block.lock().unwrap().as_ref().map(|b| b.0.clone());
        let id = match open {
            Some(id) => id,
            None => {
                let id = format!("msg-{}", self.number());
                *self.block.lock().unwrap() = Some((id.clone(), String::new()));
                if self.who == Who::Claude {
                    self.event(json!({ "type": "message_start", "message": { "id": id } }))
                        .await;
                    self.event(json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }))
                        .await;
                } else {
                    self.notify(
                        "item/started",
                        json!({ "item": { "type": "agentMessage", "id": id, "text": "" } }),
                    )
                    .await;
                }
                id
            }
        };
        if let Some(b) = self.block.lock().unwrap().as_mut() {
            b.1.push_str(t);
        }
        if self.who == Who::Claude {
            self.event(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": t } }))
                .await;
        } else {
            self.notify(
                "item/agentMessage/delta",
                json!({ "itemId": id, "delta": t }),
            )
            .await;
        }
    }

    /// The text block is done: both programs now send it once more as a whole.
    async fn end_block(&self) {
        let Some((id, text)) = self.block.lock().unwrap().take() else {
            return;
        };
        if self.who == Who::Claude {
            self.send(json!({ "type": "assistant", "parent_tool_use_id": null,
                "message": { "id": id, "content": [{ "type": "text", "text": text }] } }))
                .await;
        } else {
            self.notify(
                "item/completed",
                json!({ "item": { "type": "agentMessage", "id": id, "text": text } }),
            )
            .await;
        }
    }

    async fn tool(&self, id: &'static str, title: &'static str) {
        self.titles.lock().unwrap().insert(id, title);
        match self.who {
            Who::Claude => {
                self.send(
                    json!({ "type": "assistant", "parent_tool_use_id": null, "message": {
                    "id": format!("msg-{}", self.number()),
                    "content": [{ "type": "tool_use", "id": id, "name": title, "input": {} }],
                } }),
                )
                .await;
            }
            Who::Codex => {
                self.notify("item/started", json!({ "item": { "type": "dynamicToolCall", "id": id, "tool": title, "status": "inProgress" } }))
                    .await;
            }
            Who::Other | Who::Antigravity => {
                self.update(json!({ "sessionUpdate": "tool_call", "toolCallId": id, "title": title, "kind": "edit", "status": "in_progress" }))
                    .await;
            }
        }
    }

    async fn tool_done(&self, id: &'static str, ok: bool) {
        let title = self
            .titles
            .lock()
            .unwrap()
            .get(id)
            .copied()
            .unwrap_or("Tool");
        let status = if ok { "completed" } else { "failed" };
        match self.who {
            Who::Claude => {
                self.send(json!({ "type": "user", "parent_tool_use_id": null, "message": { "role": "user",
                    "content": [{ "type": "tool_result", "tool_use_id": id, "is_error": !ok, "content": "x" }] } }))
                    .await;
            }
            Who::Codex => {
                self.notify("item/completed", json!({ "item": { "type": "dynamicToolCall", "id": id, "tool": title, "status": status } }))
                    .await;
            }
            Who::Other | Who::Antigravity => {
                self.update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": id, "status": status }))
                    .await;
            }
        }
    }

    /// Asks and waits. False: the program ended meanwhile.
    async fn ask(&self, ovs: Option<&str>, input: Value, command: &str) -> bool {
        let id = format!("{}", 1000 + self.number());
        let number: u64 = id.parse().unwrap();
        let (session, turn) = (self.session(), "turn");
        let msg = match (self.who, ovs) {
            (Who::Claude, _) => {
                let (name, input) = match ovs {
                    Some(t) => (format!("mcp__ovs__{t}"), input),
                    None => ("Bash".to_string(), json!({ "command": command })),
                };
                json!({ "type": "control_request", "request_id": id, "request": {
                    "subtype": "can_use_tool", "tool_name": name, "input": input, "tool_use_id": "u1",
                    "permission_suggestions": [{ "type": "addRules", "behavior": "allow", "destination": "localSettings",
                        "rules": [{ "toolName": name }] }],
                } })
            }
            (Who::Codex, Some(t)) => {
                json!({ "id": number, "method": "mcpServer/elicitation/request", "params": {
                    "threadId": session, "turnId": turn, "serverName": "ovs", "mode": "form",
                    "message": format!("Allow the ovs MCP server to run tool \"{t}\"?"),
                    "requestedSchema": { "type": "object", "properties": {} },
                    "_meta": { "codex_approval_kind": "mcp_tool_call", "persist": ["session", "always"], "tool_name": t, "tool_params": input },
                } })
            }
            (Who::Codex, None) => {
                json!({ "id": number, "method": "item/commandExecution/requestApproval", "params": {
                    "threadId": session, "turnId": turn, "itemId": "c1", "command": command } })
            }
            (Who::Other | Who::Antigravity, _) => {
                let call = match ovs {
                    // As `agy acp` 1.6.4 asks.
                    Some(t) if self.who == Who::Antigravity => {
                        json!({ "toolCallId": "u1", "name": "call_mcp_tool", "kind": "execute", "title": format!("MCP Tool {t}"),
                            "rawInput": { "Arguments": input, "ServerName": "ovs_app", "ToolName": t } })
                    }
                    Some(t) => {
                        json!({ "toolCallId": "u1", "title": format!("MCP {t} on ovs"), "rawInput": input })
                    }
                    None => json!({ "toolCallId": "u1", "title": command }),
                };
                json!({ "id": number, "method": "session/request_permission", "params": {
                    "sessionId": session, "toolCall": call, "options": [
                        { "optionId": "allow", "name": "Allow", "kind": "allow_once" },
                        { "optionId": "always", "name": "Always allow", "kind": "allow_always" },
                        { "optionId": "reject", "name": "Reject", "kind": "reject_once" },
                    ] } })
            }
        };
        self.wait_for_answer(id, msg).await
    }

    /// Sends the question `id` and keeps its answer. False: the program ended meanwhile.
    async fn wait_for_answer(&self, id: String, msg: Value) -> bool {
        let (tx, rx) = oneshot::channel();
        self.waiting.lock().unwrap().insert(id, tx);
        self.send(msg).await;
        let answer = tokio::select! {
            r = rx => r.unwrap_or_default(),
            () = self.dead.cancelled() => return false,
        };
        let said = match self.who {
            Who::Claude => match &answer["response"]["response"] {
                r if r["behavior"] != "allow" => "no",
                r if r["updatedPermissions"].is_array() => "always",
                _ => "once",
            },
            Who::Codex => match &answer["result"] {
                r if r["decision"] == "accept" => "once",
                r if r["decision"] == "acceptForSession" => "always",
                r if r["action"] == "accept" && r["_meta"]["persist"] == "session" => "always",
                r if r["action"] == "accept" => "once",
                _ => "no",
            },
            Who::Other | Who::Antigravity => match answer["result"]["outcome"]["optionId"].as_str()
            {
                Some("allow") => "once",
                Some("always") => "always",
                _ => "no",
            },
        };
        self.agent.answers.lock().unwrap().push(said);
        true
    }

    async fn run_turn(self: Arc<Self>, id: Value) {
        let steps = self.agent.turns.lock().unwrap().pop_front();
        let mut stopped = false;
        let mut error: Option<(&str, bool)> = None;
        for step in steps.unwrap_or_default() {
            if !matches!(
                step,
                Step::Chunk(_) | Step::Hold | Step::Deaf | Step::Raw(_)
            ) {
                self.end_block().await;
            }
            match step {
                Step::Chunk(t) => self.chunk(t).await,
                Step::Thought(t) => match self.who {
                    Who::Claude => {
                        self.event(json!({ "type": "content_block_delta", "delta": { "type": "thinking_delta", "thinking": t } }))
                            .await;
                    }
                    Who::Codex => {
                        self.notify(
                            "item/reasoning/summaryTextDelta",
                            json!({ "itemId": "r1", "delta": t, "summaryIndex": 0 }),
                        )
                        .await;
                    }
                    Who::Other | Who::Antigravity => {
                        self.update(json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": t } }))
                            .await;
                    }
                },
                Step::Tool { id, title } => self.tool(id, title).await,
                Step::ToolDone { id, ok } => self.tool_done(id, ok).await,
                Step::AskOvs { tool, input } => {
                    if !self.ask(Some(tool), input, "").await {
                        return;
                    }
                }
                Step::AskCommand(c) => {
                    if !self.ask(None, Value::Null, c).await {
                        return;
                    }
                }
                Step::AskTool {
                    tool,
                    input,
                    reason,
                } => {
                    assert_eq!(self.who, Who::Claude);
                    let id = format!("{}", 1000 + self.number());
                    // As Claude Code 2.1.358 asks.
                    let msg = json!({ "type": "control_request", "request_id": id, "request": {
                        "subtype": "can_use_tool", "tool_name": tool, "input": input, "tool_use_id": "u1",
                        "permission_suggestions": [], "decision_reason_type": reason,
                    } });
                    if !self.wait_for_answer(id, msg).await {
                        return;
                    }
                }
                Step::Raw(line) => write(&self.out, &line).await,
                Step::Hold => self.agent.release.notified().await,
                Step::Deaf => {
                    self.dead.cancelled().await;
                    return;
                }
                Step::WaitStop => {
                    self.stopped.notified().await;
                    stopped = true;
                }
                Step::SignedOut => {
                    self.agent.needs_auth.store(true, Ordering::SeqCst);
                    error = Some(("Please sign in", true));
                }
                Step::Fail(why) => error = Some((why, false)),
                Step::Die { stderr } => {
                    write(&self.err, stderr).await;
                    self.dead.cancel();
                    return;
                }
            }
        }
        self.end_block().await;
        self.end_turn(id, stopped, error).await;
    }

    async fn end_turn(&self, id: Value, stopped: bool, error: Option<(&str, bool)>) {
        match self.who {
            Who::Claude => {
                if let Some((why, auth)) = error {
                    let kind = if auth {
                        "authentication_failed"
                    } else {
                        "rate_limit"
                    };
                    self.send(
                        json!({ "type": "assistant", "parent_tool_use_id": null, "error": kind,
                        "message": { "id": "err", "content": [{ "type": "text", "text": why }] } }),
                    )
                    .await;
                }
                let subtype = if stopped {
                    "error_during_execution"
                } else {
                    "success"
                };
                self.send(json!({ "type": "result", "subtype": subtype, "is_error": stopped || error.is_some(),
                    "result": error.map(|e| e.0), "session_id": self.session() }))
                    .await;
            }
            Who::Codex => {
                let status = match (stopped, error) {
                    (true, _) => "interrupted",
                    (_, Some(_)) => "failed",
                    _ => "completed",
                };
                let error = error.map(|(why, auth)| {
                    json!({ "message": why, "codexErrorInfo": if auth { "unauthorized" } else { "usageLimitExceeded" } })
                });
                self.notify(
                    "turn/completed",
                    json!({ "turn": { "id": "turn", "status": status, "error": error } }),
                )
                .await;
            }
            Who::Other | Who::Antigravity => {
                let m = match error {
                    Some((why, auth)) => {
                        json!({ "id": id, "error": { "code": if auth { -32000 } else { -32603 }, "message": why } })
                    }
                    None => {
                        json!({ "id": id, "result": { "stopReason": if stopped { "cancelled" } else { "end_turn" } } })
                    }
                };
                self.send(m).await;
            }
        }
    }

    fn new_session(&self) -> String {
        let n = self.agent.sessions.fetch_add(1, Ordering::SeqCst) + 1;
        let id = format!("s{n}");
        *self.session.lock().unwrap() = id.clone();
        id
    }

    async fn result(&self, id: &Value, r: Value) {
        self.send(json!({ "id": id, "result": r })).await;
    }

    async fn error(&self, id: &Value, code: i64, message: &str) {
        self.send(json!({ "id": id, "error": { "code": code, "message": message } }))
            .await;
    }

    /// One message as Claude Code. `resume`: what it was started with.
    async fn claude(self: &Arc<Self>, m: &Value, start: &Start) {
        match m["type"].as_str().unwrap_or("") {
            "control_request" => {
                let id = &m["request_id"];
                let ok = |r: Value| json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": r } });
                match m["request"]["subtype"].as_str().unwrap_or("") {
                    "initialize" => {
                        if start.resume.is_some() && self.agent.load_fails.load(Ordering::SeqCst) {
                            self.agent.starts.lock().unwrap().push(start.clone());
                            self.send(json!({ "type": "result", "subtype": "error_during_execution", "is_error": true,
                                "errors": ["No conversation found with session ID: x"] }))
                                .await;
                            self.dead.cancel();
                            return;
                        }
                        let out = self.agent.needs_auth.load(Ordering::SeqCst);
                        if !out {
                            self.agent.starts.lock().unwrap().push(start.clone());
                        }
                        let account = if out {
                            json!({ "tokenSource": "none", "apiProvider": "firstParty" })
                        } else {
                            json!({ "subscriptionType": "max", "apiProvider": "firstParty" })
                        };
                        self.send(ok(json!({ "account": account, "commands": [], "models": *self.agent.models.lock().unwrap() })))
                            .await;
                    }
                    "interrupt" => {
                        self.agent.stops.fetch_add(1, Ordering::SeqCst);
                        self.stopped.notify_one();
                        self.send(ok(json!({}))).await;
                    }
                    _ => {
                        self.send(json!({ "type": "control_response", "response": {
                            "subtype": "error", "request_id": id, "error": "Unsupported control request subtype" } }))
                            .await;
                    }
                }
            }
            "control_response" => {
                let id = m["response"]["request_id"].as_str().unwrap_or("");
                self.got_answer(id, m);
            }
            "user" => {
                let id = match (&start.resume, self.session()) {
                    (_, s) if !s.is_empty() => s,
                    (Some(r), _) => {
                        *self.session.lock().unwrap() = r.clone();
                        r.clone()
                    }
                    (None, _) => self.new_session(),
                };
                self.send(json!({ "type": "system", "subtype": "init", "session_id": id, "apiKeySource": "none", "model": "claude-stand-in" }))
                    .await;
                self.asked_for(&m["message"]["content"]);
                tokio::spawn(self.clone().run_turn(Value::Null));
            }
            _ => {}
        }
    }

    fn asked_for(&self, blocks: &Value) {
        let text = blocks
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| b["text"].as_str())
            .collect();
        self.agent.asked.lock().unwrap().push(text);
    }

    fn got_answer(&self, id: &str, m: &Value) {
        if let Some(tx) = self.waiting.lock().unwrap().remove(id) {
            let _ = tx.send(m.clone());
        }
    }

    async fn codex(self: &Arc<Self>, m: &Value) {
        let (id, p) = (&m["id"], &m["params"]);
        match m["method"].as_str() {
            None => self.got_answer(&id.to_string(), m),
            Some("initialize") => self.result(id, json!({ "userAgent": "codex" })).await,
            Some("initialized") => {}
            Some("account/read") => {
                let out = self.agent.needs_auth.load(Ordering::SeqCst);
                let account = (!out).then(|| json!({ "type": "chatgpt", "planType": "plus" }));
                self.result(
                    id,
                    json!({ "account": account, "requiresOpenaiAuth": true }),
                )
                .await;
            }
            Some("model/list") => {
                let models = self.agent.models.lock().unwrap().clone();
                self.result(id, models).await;
            }
            Some("account/login/start") => {
                let device = p["type"] == "chatgptDeviceCode";
                self.result(
                    id,
                    if device {
                        json!({ "type": "chatgptDeviceCode", "loginId": "l1",
                            "verificationUrl": "https://auth.openai.com/codex/device", "userCode": "ABCD-1234" })
                    } else {
                        json!({ "type": "chatgpt", "loginId": "l1", "authUrl": "https://auth.openai.com/oauth/authorize?x=1" })
                    },
                )
                .await;
                let me = self.clone();
                tokio::spawn(async move {
                    let ok = me.agent.log_in().await;
                    me.send(json!({ "method": "account/login/completed", "params": {
                        "loginId": "l1", "success": ok, "error": (!ok).then_some("The sign-in was refused.") } }))
                        .await;
                });
            }
            Some(method @ ("thread/start" | "thread/resume")) => {
                let resume = p["threadId"].as_str().map(str::to_string);
                let ovs = &p["config"]["mcp_servers.ovs"];
                self.agent.starts.lock().unwrap().push(Start {
                    who: Who::Codex,
                    resume: resume.clone(),
                    cwd: PathBuf::from(p["cwd"].as_str().unwrap_or("")),
                    guide: p["developerInstructions"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                    command: ovs["command"].as_str().unwrap_or("").to_string(),
                    args: strings(&ovs["args"]),
                    env: serde_json::from_value(ovs["env"].clone()).unwrap_or_default(),
                });
                if method == "thread/resume" && self.agent.load_fails.load(Ordering::SeqCst) {
                    return self.error(id, -32600, "no rollout found").await;
                }
                let thread = match resume {
                    Some(r) => {
                        *self.session.lock().unwrap() = r.clone();
                        r
                    }
                    None => self.new_session(),
                };
                self.result(id, json!({ "thread": { "id": thread } })).await;
            }
            Some("turn/start") => {
                self.asked_for(&p["input"]);
                self.result(
                    id,
                    json!({ "turn": { "id": "turn", "status": "inProgress" } }),
                )
                .await;
                self.notify("turn/started", json!({ "turn": { "id": "turn" } }))
                    .await;
                tokio::spawn(self.clone().run_turn(Value::Null));
            }
            Some("turn/interrupt") => {
                self.agent.stops.fetch_add(1, Ordering::SeqCst);
                self.result(id, json!({})).await;
                self.stopped.notify_one();
            }
            Some(_) => self.error(id, -32601, "Method not found").await,
        }
    }

    async fn other(self: &Arc<Self>, m: &Value) {
        let (id, p) = (&m["id"], &m["params"]);
        let start = |resume: Option<String>| {
            let ovs = &p["mcpServers"][0];
            let env = ovs["env"].as_array().into_iter().flatten();
            Start {
                who: self.who,
                resume,
                cwd: PathBuf::from(p["cwd"].as_str().unwrap_or("")),
                guide: p["_meta"]["antigravity"]["systemPrompt"]["append"]
                    .as_str()
                    .or_else(|| p["_meta"]["systemPrompt"]["append"].as_str())
                    .unwrap_or("")
                    .to_string(),
                command: ovs["command"].as_str().unwrap_or("").to_string(),
                args: strings(&ovs["args"]),
                env: env
                    .map(|e| {
                        let s = |k: &str| e[k].as_str().unwrap_or("").to_string();
                        (s("name"), s("value"))
                    })
                    .collect(),
            }
        };
        match m["method"].as_str() {
            None => self.got_answer(&id.to_string(), m),
            Some("initialize") => {
                let methods = self.agent.auth_methods.lock().unwrap().clone();
                let load = self.agent.can_load.load(Ordering::SeqCst);
                self.result(id, json!({ "protocolVersion": 1, "agentCapabilities": { "loadSession": load }, "authMethods": methods }))
                    .await;
            }
            Some("authenticate") => {
                if self.agent.log_in().await {
                    self.result(id, json!({})).await;
                } else {
                    self.error(id, -32603, "The sign-in was refused.").await;
                }
            }
            Some("session/new") if self.agent.needs_auth.load(Ordering::SeqCst) => {
                self.error(id, -32000, "Authentication required").await;
            }
            Some("session/new") => {
                self.agent.starts.lock().unwrap().push(start(None));
                let s = self.new_session();
                let options = self.agent.options.lock().unwrap().clone();
                self.result(id, json!({ "sessionId": s, "configOptions": options }))
                    .await;
            }
            Some("session/load") => {
                let old = p["sessionId"].as_str().unwrap_or("").to_string();
                self.agent
                    .starts
                    .lock()
                    .unwrap()
                    .push(start(Some(old.clone())));
                if self.agent.load_fails.load(Ordering::SeqCst) {
                    return self.error(id, -32002, "Session not found").await;
                }
                *self.session.lock().unwrap() = old;
                // An agent shows the old conversation again while loading it.
                self.update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "old reply" } }))
                    .await;
                let options = self.agent.options.lock().unwrap().clone();
                self.result(id, json!({ "configOptions": options })).await;
            }
            Some("session/set_config_option") => {
                let all = {
                    let mut all = self.agent.options.lock().unwrap();
                    let known = all.as_array_mut().into_iter().flatten().find(|o| {
                        o["id"] == p["configId"]
                            && o["options"]
                                .as_array()
                                .is_some_and(|v| v.iter().any(|x| x["value"] == p["value"]))
                    });
                    if let Some(o) = known {
                        o["currentValue"] = p["value"].clone();
                    }
                    all.clone()
                };
                self.result(id, json!({ "configOptions": all })).await;
            }
            Some("session/prompt") => {
                self.asked_for(&p["prompt"]);
                tokio::spawn(self.clone().run_turn(id.clone()));
            }
            Some("session/cancel") => {
                self.agent.stops.fetch_add(1, Ordering::SeqCst);
                self.stopped.notify_one();
            }
            Some(_) => self.error(id, -32601, "Method not found").await,
        }
    }
}

impl FakeAgent {
    /// A sign-in: waits when told to, then works or not.
    async fn log_in(&self) -> bool {
        if self.login_waits.load(Ordering::SeqCst) {
            self.login.notified().await;
        }
        let ok = !self.login_fails.load(Ordering::SeqCst);
        if ok {
            self.needs_auth.store(false, Ordering::SeqCst);
        }
        ok
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a.as_str().map(str::to_string))
        .collect()
}

async fn serve(conn: Arc<Conn>, input: DuplexStream, start: Start) {
    let mut lines = BufReader::new(input).lines();
    loop {
        let line = tokio::select! {
            l = lines.next_line() => l,
            () = conn.dead.cancelled() => break,
        };
        let Ok(Some(line)) = line else { break };
        let m: Value = serde_json::from_str(&line).expect("every line sent is JSON");
        conn.agent.received.lock().unwrap().push(m.clone());
        match conn.who {
            Who::Claude => conn.claude(&m, &start).await,
            Who::Codex => conn.codex(&m).await,
            Who::Other | Who::Antigravity => conn.other(&m).await,
        }
        if conn.dead.is_cancelled() {
            break;
        }
    }
}

struct FakeChild {
    kill: CancellationToken,
    done: Option<oneshot::Receiver<i32>>,
    agent: Arc<FakeAgent>,
    counts: bool,
}

impl ChildProc for FakeChild {
    fn wait(&mut self) -> BoxFuture<'_, std::io::Result<Option<i32>>> {
        Box::pin(async move {
            let Some(d) = self.done.as_mut() else {
                return Ok(Some(1));
            };
            let code = tokio::select! {
                c = d => c.unwrap_or(1),
                () = self.kill.cancelled() => 1,
            };
            self.done = None;
            Ok(Some(code))
        })
    }
    fn start_kill(&mut self) -> std::io::Result<()> {
        if self.counts {
            self.agent.kills.fetch_add(1, Ordering::SeqCst);
        }
        self.kill.cancel();
        Ok(())
    }
}

/// Starts the [`FakeAgent`] (all processes share one script and log).
pub struct FakeAgentSpawner(pub Arc<FakeAgent>);

fn arg_after(spec: &SpawnSpec, flag: &str) -> Option<String> {
    let i = spec.args.iter().position(|a| a == OsStr::new(flag))?;
    spec.args
        .get(i + 1)
        .map(|a| a.to_string_lossy().into_owned())
}

impl Spawner for FakeAgentSpawner {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Spawned> {
        let agent = self.0.clone();
        let kill = CancellationToken::new();
        let (done_tx, done_rx) = oneshot::channel();
        let args: Vec<String> = spec
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let who = if args.iter().any(|a| a == "stream-json") {
            Who::Claude
        } else if args.last().is_some_and(|a| a == "app-server") {
            Who::Codex
        } else if args == ["acp"] {
            Who::Antigravity
        } else if spec.stdin_piped {
            Who::Other
        } else {
            // A command run to its end.
            agent.commands.lock().unwrap().push(spec.clone());
            let out = agent.needs_auth.load(Ordering::SeqCst);
            let said = match args.join(" ").as_str() {
                "auth status" => {
                    json!({ "loggedIn": !out, "authMethod": if out { "none" } else { "claude.ai" }, "email": "someone@example.com" })
                        .to_string()
                }
                "login status" if out => "Not logged in".into(),
                "login status" => "Logged in using ChatGPT".into(),
                "login --status" if out => "Not signed in.".into(),
                "login --status" => "Signed in as someone@example.com (Google OAuth).".into(),
                "models" => agent.models.lock().unwrap().as_str().unwrap_or("").into(),
                _ => String::new(),
            };
            let login = args.len() > 1 && args[1] == "login";
            let a = agent.clone();
            let (err, mut err_out) = tokio::io::duplex(1 << 16);
            tokio::spawn(async move {
                let asked = args.join(" ") == "login --status";
                let ok = if asked {
                    !out
                } else {
                    !login || a.log_in().await
                };
                if !ok {
                    let _ = err_out.write_all(b"The sign-in was refused.\n").await;
                }
                drop(err_out);
                let _ = done_tx.send(if ok { 0 } else { 1 });
            });
            return Ok(Spawned {
                stdin: None,
                stdout: Some(Box::new(std::io::Cursor::new(said.into_bytes()))),
                stderr: Some(Box::new(err)),
                child: Box::new(FakeChild {
                    kill,
                    done: Some(done_rx),
                    agent,
                    counts: false,
                }),
            });
        };
        agent.spawns.lock().unwrap().push(spec.clone());
        let start = match who {
            Who::Claude => {
                let servers: Value =
                    serde_json::from_str(&arg_after(spec, "--mcp-config").unwrap_or_default())
                        .unwrap_or_default();
                let ovs = &servers["mcpServers"]["ovs"];
                Start {
                    who,
                    resume: arg_after(spec, "--resume"),
                    cwd: spec.cwd.clone().unwrap_or_default(),
                    guide: arg_after(spec, "--append-system-prompt-file")
                        .and_then(|f| std::fs::read_to_string(f).ok())
                        .unwrap_or_default(),
                    command: ovs["command"].as_str().unwrap_or("").to_string(),
                    args: strings(&ovs["args"]),
                    env: serde_json::from_value(ovs["env"].clone()).unwrap_or_default(),
                }
            }
            // The others say it in a message.
            _ => Start {
                who,
                resume: None,
                cwd: PathBuf::new(),
                guide: String::new(),
                command: String::new(),
                args: Vec::new(),
                env: HashMap::new(),
            },
        };
        let (client_in, agent_out) = tokio::io::duplex(1 << 20); // agent -> client (stdout)
        let (agent_in, client_out) = tokio::io::duplex(1 << 20); // client -> agent (stdin)
        let (client_err, agent_err) = tokio::io::duplex(1 << 16);
        let half = |d| Arc::new(tokio::sync::Mutex::new(tokio::io::split(d).1));
        let conn = Arc::new(Conn {
            who,
            agent: agent.clone(),
            out: half(agent_out),
            err: half(agent_err),
            waiting: Mutex::default(),
            next: AtomicU64::new(0),
            session: Mutex::default(),
            stopped: Notify::new(),
            dead: kill.clone(),
            block: Mutex::default(),
            titles: Mutex::default(),
        });
        tokio::spawn(async move {
            serve(conn, agent_in, start).await;
            let _ = done_tx.send(0);
        });
        Ok(Spawned {
            stdin: Some(Box::new(client_out)),
            stdout: Some(Box::new(client_in)),
            stderr: Some(Box::new(client_err)),
            child: Box::new(FakeChild {
                kill,
                done: Some(done_rx),
                agent,
                counts: true,
            }),
        })
    }
}

/// Programs a test says are installed. The default has none, so no test ever finds, checks or starts what this computer
/// really has.
#[derive(Default)]
pub struct FakePrograms(Mutex<HashMap<&'static str, Result<(), Problem>>>);

pub const CLAUDE_EXE: &str = "C:/프로그램 모음/claude.exe";
pub const CODEX_EXE: &str = "C:/프로그램 모음/codex.exe";
pub const ANTIGRAVITY_EXE: &str = "C:/프로그램 모음/agy.exe";

impl FakePrograms {
    pub fn all() -> Arc<FakePrograms> {
        let p = FakePrograms::default();
        p.set(Maker::Claude, Ok(()));
        p.set(Maker::Codex, Ok(()));
        p.set(Maker::Antigravity, Ok(()));
        Arc::new(p)
    }

    pub fn set(&self, maker: Maker, state: Result<(), Problem>) {
        self.0.lock().unwrap().insert(maker.command(), state);
    }
}

impl Programs for FakePrograms {
    fn find(&self, maker: Maker) -> Result<Program, Problem> {
        match self.0.lock().unwrap().get(maker.command()) {
            None => Err(Problem::Missing),
            Some(Err(p)) => Err(p.clone()),
            Some(Ok(())) => Ok(Program {
                path: PathBuf::from(match maker {
                    Maker::Claude => CLAUDE_EXE,
                    Maker::Codex => CODEX_EXE,
                    Maker::Antigravity => ANTIGRAVITY_EXE,
                }),
                version: "9.8.7".into(),
                source: Source::Installed,
                held: None,
            }),
        }
    }
}
