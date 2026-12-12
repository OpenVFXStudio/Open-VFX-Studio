//! Connected agents (MCP servers announce themselves over WS), the prompt for pending edits, and command splitting
//! (port of `agents.ts`). The in-app agent itself is [`crate::chat`].
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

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
}

/// The connected agents. Every change broadcasts `{ type: 'agents', agents }` on the bus (in change order).
pub struct AgentRegistry {
    reg: Mutex<Reg>,
    bus: Option<EventBus>,
}

impl AgentRegistry {
    pub fn new(bus: Option<EventBus>) -> Arc<Self> {
        Arc::new(AgentRegistry {
            reg: Mutex::new(Reg::default()),
            bus,
        })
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
        r.agents.insert(
            id.clone(),
            AgentInfo {
                id,
                client,
                connected_at: ovs_project::history::now_iso(),
            },
        );
        self.changed(&r);
    }

    fn on_close(&self, conn: u64) {
        let mut r = self.lock();
        if let Some(id) = r.by_conn.remove(&conn)
            && r.agents.shift_remove(&id).is_some()
        {
            self.changed(&r);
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
