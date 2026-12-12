//! A fake ACP agent that speaks raw JSON-RPC lines over the spawned process's pipes (so the tests check the wire
//! format the real adapters see), and a [`Spawner`] that starts one in-process per spawn.
#![allow(dead_code)]
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, WriteHalf};
use tokio::sync::{Notify, oneshot};
use tokio_util::sync::CancellationToken;

/// One thing the agent does during a prompt turn.
#[derive(Debug, Clone)]
pub enum Step {
    Chunk(&'static str),
    Thought(&'static str),
    Tool {
        id: &'static str,
        title: &'static str,
        status: &'static str,
    },
    ToolUpdate {
        id: &'static str,
        status: &'static str,
    },
    /// Sends this `session/update` `update` object as is.
    Update(Value),
    /// Asks for permission and waits for the answer (recorded in `outcomes`).
    Permission {
        tool_id: &'static str,
        title: &'static str,
        meta: Value,
    },
    /// Waits until the test calls [`FakeAgent::release`].
    Hold,
    /// Waits for `session/cancel`, then ends the turn with `cancelled`.
    WaitCancel,
    /// Writes `stderr` and exits mid-turn (stdout closes, no reply).
    Die {
        stderr: &'static str,
    },
}

#[derive(Default)]
pub struct FakeAgent {
    /// `authMethods` returned by `initialize`.
    pub auth_methods: Mutex<Value>,
    /// `session/new` fails with `auth_required` until `authenticate` is called.
    pub needs_auth: AtomicBool,
    /// Advertises `loadSession`; `session/load` replays one old reply, then answers.
    pub can_load: AtomicBool,
    /// Steps for each prompt turn, in order (a turn with no script just ends).
    pub turns: Mutex<VecDeque<Vec<Step>>>,
    /// Every message the client sent (requests, notifications and responses), in order, across processes.
    pub received: Mutex<Vec<Value>>,
    /// Permission outcomes the client answered with (`result.outcome`).
    pub outcomes: Mutex<Vec<Value>>,
    pub spawns: Mutex<Vec<SpawnSpec>>,
    /// New sessions made so far: `session/new` answers `s1`, `s2`, ...
    pub sessions: std::sync::atomic::AtomicU64,
    /// `session/load` fails (the agent no longer has that session).
    pub load_fails: AtomicBool,
    pub kills: AtomicU64,
    release: Notify,
}

impl FakeAgent {
    pub fn new() -> Arc<FakeAgent> {
        let a = FakeAgent::default();
        *a.auth_methods.lock().unwrap() = json!([]);
        Arc::new(a)
    }

    pub fn turn(&self, steps: Vec<Step>) {
        self.turns.lock().unwrap().push_back(steps);
    }

    pub fn release(&self) {
        self.release.notify_one();
    }

    /// The `params` of every received message with this method.
    pub fn params_of(&self, method: &str) -> Vec<Value> {
        self.received
            .lock()
            .unwrap()
            .iter()
            .filter(|m| m["method"] == method)
            .map(|m| m["params"].clone())
            .collect()
    }

    /// The text of every prompt received.
    pub fn prompts(&self) -> Vec<String> {
        self.params_of("session/prompt")
            .iter()
            .map(|p| {
                p["prompt"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("")
            })
            .collect()
    }
}

type Out = Arc<tokio::sync::Mutex<WriteHalf<DuplexStream>>>;

async fn send(out: &Out, v: Value) {
    let mut w = out.lock().await;
    let _ = w.write_all(format!("{v}\n").as_bytes()).await;
    let _ = w.flush().await;
}

fn update(session: &str, u: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": u}})
}

struct Conn {
    agent: Arc<FakeAgent>,
    out: Out,
    err: Out,
    /// Replies to our own requests (permission), by id.
    waiting: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    next_id: AtomicU64,
    cancelled: Notify,
    dead: CancellationToken,
}

impl Conn {
    async fn run_turn(self: Arc<Self>, id: Value, session: String) {
        let steps = self
            .agent
            .turns
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_default();
        let text = |t: &str| json!({"type": "text", "text": t});
        let mut stop = "end_turn";
        for step in steps {
            match step {
                Step::Chunk(t) => {
                    send(&self.out, update(&session, json!({"sessionUpdate": "agent_message_chunk", "content": text(t)}))).await
                }
                Step::Thought(t) => {
                    send(&self.out, update(&session, json!({"sessionUpdate": "agent_thought_chunk", "content": text(t)}))).await
                }
                Step::Tool { id, title, status } => {
                    send(
                        &self.out,
                        update(&session, json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": title, "kind": "edit", "status": status})),
                    )
                    .await
                }
                Step::Update(u) => send(&self.out, update(&session, u)).await,
                Step::ToolUpdate { id, status } => {
                    send(&self.out, update(&session, json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": status}))).await
                }
                Step::Permission { tool_id, title, meta } => {
                    let rid = 1000 + self.next_id.fetch_add(1, Ordering::SeqCst);
                    let (tx, rx) = oneshot::channel();
                    self.waiting.lock().unwrap().insert(rid, tx);
                    send(
                        &self.out,
                        json!({"jsonrpc": "2.0", "id": rid, "method": "session/request_permission", "params": {
                            "sessionId": session,
                            "toolCall": {"toolCallId": tool_id, "title": title, "_meta": meta},
                            "options": [
                                {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                {"optionId": "always", "name": "Always allow", "kind": "allow_always"},
                                {"optionId": "reject", "name": "Reject", "kind": "reject_once"}
                            ]
                        }}),
                    )
                    .await;
                    tokio::select! {
                        r = rx => { if let Ok(r) = r { self.agent.outcomes.lock().unwrap().push(r["result"]["outcome"].clone()); } }
                        _ = self.dead.cancelled() => return,
                    }
                }
                Step::Hold => self.agent.release.notified().await,
                Step::WaitCancel => {
                    self.cancelled.notified().await;
                    stop = "cancelled";
                }
                Step::Die { stderr } => {
                    {
                        let mut w = self.err.lock().await;
                        let _ = w.write_all(format!("{stderr}\n").as_bytes()).await;
                        let _ = w.flush().await;
                    }
                    self.dead.cancel();
                    return;
                }
            }
        }
        send(
            &self.out,
            json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": stop}}),
        )
        .await;
    }
}

async fn serve(
    agent: Arc<FakeAgent>,
    input: DuplexStream,
    output: DuplexStream,
    stderr: DuplexStream,
    kill: CancellationToken,
) {
    let (_r, w) = tokio::io::split(output);
    let (_er, ew) = tokio::io::split(stderr);
    let conn = Arc::new(Conn {
        agent: agent.clone(),
        out: Arc::new(tokio::sync::Mutex::new(w)),
        err: Arc::new(tokio::sync::Mutex::new(ew)),
        waiting: Mutex::new(HashMap::new()),
        next_id: AtomicU64::new(0),
        cancelled: Notify::new(),
        dead: kill.clone(),
    });
    let mut lines = BufReader::new(input).lines();
    loop {
        let line = tokio::select! {
            l = lines.next_line() => l,
            _ = kill.cancelled() => break,
        };
        let Ok(Some(line)) = line else { break };
        let Ok(m) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        agent.received.lock().unwrap().push(m.clone());
        let id = m.get("id").cloned();
        match (m["method"].as_str(), id) {
            (None, Some(id)) => {
                if let Some(tx) = id.as_u64().and_then(|i| conn.waiting.lock().unwrap().remove(&i)) {
                    let _ = tx.send(m.clone());
                }
            }
            (Some("initialize"), Some(id)) => {
                let methods = agent.auth_methods.lock().unwrap().clone();
                let load = agent.can_load.load(Ordering::SeqCst);
                send(&conn.out, json!({"jsonrpc": "2.0", "id": id, "result": {
                    "protocolVersion": 1, "agentCapabilities": {"loadSession": load}, "authMethods": methods
                }}))
                .await
            }
            (Some("authenticate"), Some(id)) => {
                agent.needs_auth.store(false, Ordering::SeqCst);
                send(&conn.out, json!({"jsonrpc": "2.0", "id": id, "result": {}})).await
            }
            (Some("session/new"), Some(id)) => {
                if agent.needs_auth.load(Ordering::SeqCst) {
                    send(&conn.out, json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "Authentication required"}})).await
                } else {
                    let n = agent.sessions.fetch_add(1, Ordering::SeqCst) + 1;
                    send(&conn.out, json!({"jsonrpc": "2.0", "id": id, "result": {"sessionId": format!("s{n}")}})).await
                }
            }
            (Some("session/load"), Some(id)) if agent.load_fails.load(Ordering::SeqCst) => {
                send(&conn.out, json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32002, "message": "Session not found"}})).await
            }
            (Some("session/load"), Some(id)) => {
                let session = m["params"]["sessionId"].clone();
                // An agent replays the old conversation while loading it.
                send(&conn.out, json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session,
                    "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "old reply"}}}}))
                .await;
                send(&conn.out, json!({"jsonrpc": "2.0", "id": id, "result": {}})).await
            }
            (Some("session/prompt"), Some(id)) => {
                let session = m["params"]["sessionId"].as_str().unwrap_or("s1").to_string();
                tokio::spawn(conn.clone().run_turn(id, session));
            }
            (Some("session/cancel"), None) => conn.cancelled.notify_one(),
            (Some(_), Some(id)) => {
                send(&conn.out, json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}})).await
            }
            _ => {}
        }
        if conn.dead.is_cancelled() {
            break;
        }
    }
}

struct FakeChild {
    kill: CancellationToken,
    done: Option<oneshot::Receiver<()>>,
    agent: Arc<FakeAgent>,
}

impl ChildProc for FakeChild {
    fn wait(&mut self) -> BoxFuture<'_, std::io::Result<Option<i32>>> {
        Box::pin(async move {
            if let Some(d) = self.done.take() {
                let _ = d.await;
            }
            Ok(Some(if self.kill.is_cancelled() { 1 } else { 0 }))
        })
    }
    fn start_kill(&mut self) -> std::io::Result<()> {
        self.agent.kills.fetch_add(1, Ordering::SeqCst);
        self.kill.cancel();
        Ok(())
    }
}

/// Starts a [`FakeAgent`] connection per spawn (all sharing one script and log).
pub struct FakeAcpSpawner(pub Arc<FakeAgent>);

impl Spawner for FakeAcpSpawner {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Spawned> {
        self.0.spawns.lock().unwrap().push(spec.clone());
        let (client_in, agent_out) = tokio::io::duplex(1 << 20); // agent -> client (stdout)
        let (agent_in, client_out) = tokio::io::duplex(1 << 20); // client -> agent (stdin)
        let (client_err, agent_err) = tokio::io::duplex(1 << 16);
        let kill = CancellationToken::new();
        let (done_tx, done_rx) = oneshot::channel();
        let (a, k) = (self.0.clone(), kill.clone());
        tokio::spawn(async move {
            serve(a, agent_in, agent_out, agent_err, k).await;
            let _ = done_tx.send(());
        });
        Ok(Spawned {
            stdin: Some(Box::new(client_out)),
            stdout: Some(Box::new(client_in)),
            stderr: Some(Box::new(client_err)),
            child: Box::new(FakeChild {
                kill,
                done: Some(done_rx),
                agent: self.0.clone(),
            }),
        })
    }
}
