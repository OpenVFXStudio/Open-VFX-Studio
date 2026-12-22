//! Connected agents (MCP servers announce themselves over WS), the prompt for pending edits, and command splitting
//! (port of `agents.ts`). The in-app agent itself is [`crate::chat`].
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Duration;

use indexmap::IndexMap;
use serde_json::{Value, json};

use crate::events::{AgentInfo, CoreEvent, EventBus};
use crate::jobs::random_uuid;
use crate::server::WsListener;

pub const AGENT_PROMPT: &str = "Open VFX Studio has pending edit requests from the user. Call get_pending_edits, then call begin_run with a one-line description, make the edits with the ovs tools, call resolve_pending_edit for each one with what you did, and finish with end_run. Do not render unless a request asks for it.";

#[derive(Default)]
struct Reg {
    agents: IndexMap<String, AgentInfo>,
    /// WS connection -> the agent it registered.
    by_conn: HashMap<u64, String>,
    /// WS connection -> the session its agent named in the hello (the same when it connects again).
    sessions: HashMap<u64, String>,
}

/// A session whose connection closed may come back (its server connects again within a second); after this long it is
/// taken as gone.
const GONE_AFTER: Duration = Duration::from_secs(5);

/// Told when an agent's session has gone without a word: its name for itself, if it gave one, and whether any agent in
/// its own app is still connected.
pub type OnGone = Arc<dyn Fn(Option<&str>, bool) + Send + Sync>;

/// The connected agents. Every change broadcasts `{ type: 'agents', agents }` on the bus (in change order).
pub struct AgentRegistry {
    reg: Mutex<Reg>,
    bus: Option<EventBus>,
    me: Weak<AgentRegistry>,
    on_gone: OnceLock<OnGone>,
}

impl AgentRegistry {
    pub fn new(bus: Option<EventBus>) -> Arc<Self> {
        Arc::new_cyclic(|me| AgentRegistry {
            reg: Mutex::new(Reg::default()),
            bus,
            me: me.clone(),
            on_gone: OnceLock::new(),
        })
    }

    /// What to do when a session has gone (set once, by the core).
    pub fn on_gone(&self, f: OnGone) {
        let _ = self.on_gone.set(f);
    }

    /// `session`'s connection closed: unless it is back after [`GONE_AFTER`], says it has gone.
    fn watch_gone(&self, session: Option<String>) {
        let (me, Ok(rt)) = (self.me.clone(), tokio::runtime::Handle::try_current()) else {
            return;
        };
        rt.spawn(async move {
            tokio::time::sleep(GONE_AFTER).await;
            let Some(me) = me.upgrade() else { return };
            let (back, outside) = {
                let r = me.lock();
                (
                    session.is_some() && r.sessions.values().any(|s| Some(s) == session.as_ref()),
                    r.agents.values().any(|a| !a.in_app),
                )
            };
            if !back && let Some(f) = me.on_gone.get() {
                f(session.as_deref(), outside);
            }
        });
    }

    fn lock(&self) -> MutexGuard<'_, Reg> {
        self.reg.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn changed(&self, r: &Reg) {
        if let Some(bus) = &self.bus {
            bus.emit(&CoreEvent::Agents {
                agents: r.agents.values().cloned().collect(),
            });
        }
    }

    pub fn register(&self, info: AgentInfo) {
        let mut r = self.lock();
        r.agents.insert(info.id.clone(), info);
        self.changed(&r);
    }

    pub fn unregister(&self, id: &str) {
        let mut r = self.lock();
        if r.agents.shift_remove(id).is_some() {
            self.changed(&r);
        }
    }

    pub fn list(&self) -> Vec<AgentInfo> {
        self.lock().agents.values().cloned().collect()
    }
}

impl WsListener for AgentRegistry {
    /// Only MCP servers (`hello` with `role: 'agent'` and a client name) are connected agents; the studio UI and
    /// other listeners are not (C1). One registration per connection.
    fn on_text(&self, conn: u64, text: &str) {
        let Ok(m) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let client = match m.get("client") {
            Some(Value::String(c)) if !c.is_empty() => c.clone(),
            _ => return,
        };
        if m.get("type") != Some(&json!("hello")) || m.get("role") != Some(&json!("agent")) {
            return;
        }
        let mut r = self.lock();
        if r.by_conn.contains_key(&conn) {
            return;
        }
        let id = random_uuid();
        r.by_conn.insert(conn, id.clone());
        if let Some(s) = m.get("session").and_then(Value::as_str) {
            r.sessions.insert(conn, s.to_string());
        }
        r.agents.insert(
            id.clone(),
            AgentInfo {
                id,
                client,
                connected_at: ovs_project::history::now_iso(),
                in_app: m.get("side") == Some(&json!("inApp")),
            },
        );
        self.changed(&r);
    }

    fn on_close(&self, conn: u64) {
        let mut r = self.lock();
        let session = r.sessions.remove(&conn);
        if let Some(id) = r.by_conn.remove(&conn)
            && r.agents.shift_remove(&id).is_some()
        {
            self.changed(&r);
            self.watch_gone(session);
        }
    }
}

/// Whitespace split honoring double quotes (no shell).
pub fn split_command(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut in_quote, mut has) = (false, false);
    for ch in cmd.chars() {
        if ch == '"' {
            in_quote = !in_quote;
            has = true;
        } else if !in_quote && ch.is_whitespace() {
            if has {
                out.push(std::mem::take(&mut cur));
            }
            cur.clear();
            has = false;
        } else {
            cur.push(ch);
            has = true;
        }
    }
    if has {
        out.push(cur);
    }
    out
}
