//! WS events (`CoreEvent` of `projectService.ts`) and the bus that fans them out to `/api/events` clients.
use std::sync::Arc;

use ovs_project::{Actor, EntrySummary, Run, Touched};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::broadcast;

use crate::jobs::Job;

/// A connected MCP agent (`agents.ts` `AgentInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    pub id: String,
    pub client: String,
    pub connected_at: String,
    /// The tools of the chat in OVS (its own `ovs mcp`), not an agent in its own app.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_app: bool,
}

/// How a `styles` event's style changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StyleChange {
    Created,
    Edited,
    Copied,
    Renamed,
    Removed,
    Imported,
}

/// One event, serialized as `{ "type": "<name>", ... }`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CoreEvent {
    Ops {
        actor: Actor,
        ops: Vec<Value>,
        touched: Touched,
        /// Echo of the sender's correlation id (R29), when it gave one.
        #[serde(rename = "clientBatchId", skip_serializing_if = "Option::is_none")]
        client_batch_id: Option<String>,
        /// Project revision after this batch (R30).
        rev: u64,
    },
    Job {
        job: Job,
    },
    Comments {
        sequence: String,
    },
    Agents {
        agents: Vec<AgentInfo>,
    },
    PendingEdits {
        count: usize,
    },
    /// Who is editing changed (Claude in OVS or the desktop app), or the desktop app asked to take over.
    Control {
        owner: crate::chat::Owner,
        request: Option<crate::chat::HandoverRequest>,
    },
    /// The in-app agent chat changed: its status, and/or one transcript entry to add or replace (by id).
    Chat {
        #[serde(skip_serializing_if = "Option::is_none")]
        status: Option<crate::chat::ChatStatus>,
        #[serde(skip_serializing_if = "Option::is_none")]
        entry: Option<crate::chat::ChatEntry>,
    },
    /// Agents at work changed: a run began or ended, the user pressed Stop or let agents edit again.
    AgentWork {
        editing: Vec<crate::agent_work::Editing>,
        stopped: Option<crate::agent_work::Stopped>,
    },
    /// History changed (I6). With `entries`/`runs`: the new or changed entry summaries and runs, to merge by id.
    /// Without either: reload `GET /api/history?summary=1` (another project was opened).
    History {
        #[serde(skip_serializing_if = "Option::is_none")]
        entries: Option<Vec<EntrySummary>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        runs: Option<Vec<Run>>,
    },
    /// The agents' requests to install models OVS has not verified, waiting for the user (the whole list).
    ModelApprovals {
        approvals: Vec<crate::models::store::Approval>,
    },
    /// The in-app agent's conversations of the open project (or the welcome screen), and the open one (`None`: new).
    ChatConversations {
        current: Option<String>,
        conversations: Vec<crate::chat::conversations::ConversationMeta>,
    },
    /// Masks made by jobs that could not be applied, for the user to apply or dismiss (the whole list).
    VfxOffers {
        offers: Vec<Value>,
    },
    /// A scene file was written, changed on disk or removed (`src` project-relative, e.g. `scenes/title.tsx`;
    /// `write_scene` or `scene_watch`); `version` changes with the file, so a preview showing it reloads.
    Scene {
        src: String,
        version: String,
    },
    /// The effects to choose from changed (an effect page written or copied into the project, an effect kept or a
    /// kept one removed): the studio reads `GET /api/effects` again.
    Effects {},
    /// A file of an effect page was written, changed on disk or removed (`path` project-relative, e.g.
    /// `effects/glow.html` or `effects/glow/main.js`; `write_effect` or `scene_watch`); `version` changes with the
    /// file, so a preview running that effect reloads it.
    Effect {
        path: String,
        version: String,
    },
    /// The account with another service changed (`provider`: `huggingface`): a sign-in ended, a token was saved, the
    /// account was disconnected, or a check found it changed. `sign_in` (only when a sign-in ended): `connected` |
    /// `failed` | `timedOut`; `account`: the account as `GET /api/accounts/<provider>` answers it; `error`:
    /// `{code, message}` when a sign-in did not connect. Never a token.
    Account {
        provider: String,
        #[serde(rename = "signIn", skip_serializing_if = "Option::is_none")]
        sign_in: Option<String>,
        account: Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<Value>,
    },
    /// The recording changed, or a recorder came or went. `recording`: the live recording's view, else the last one
    /// of this core session, else `None`; `recorder`: whether a recorder is connected.
    Recording {
        recording: Option<Value>,
        recorder: bool,
    },
    /// A recording that waited for its project (stopped while that project was not open) was added to it now.
    #[serde(rename_all = "camelCase")]
    RecordingAdded {
        id: String,
        project: String,
        project_name: Option<String>,
    },
    /// For the recorder: `command.do` is `ask | start | pause | resume | stop` (with `recording`, the view) or
    /// `listSources` (with `requestId`, answered on `POST /api/recorder/reply`).
    RecorderCommand {
        command: Value,
    },
    /// The user's looks changed (one saved, renamed or removed, by anyone): the studio reads `GET /api/looks` again.
    Looks {},
    /// The user's techniques changed (one saved, renamed or removed, by anyone): the studio reads
    /// `GET /api/techniques` again.
    Techniques {},
    /// The user's styles changed (one saved, edited, copied, renamed, imported or removed): the studio reads
    /// `GET /api/styles` again. `actor` is who changed them (an agent's change brings a toast), `style` the id of the
    /// style touched and `what` how, so a client names the right style however close two writes are (both left out
    /// when unknown).
    Styles {
        actor: Option<Actor>,
        #[serde(skip_serializing_if = "Option::is_none")]
        style: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        what: Option<StyleChange>,
    },
    /// A save ended: every edit up to `rev` is in the project's folder (`problem` null), or it failed: `rev` is still
    /// the newest one there, the edits after it are kept in memory, and OVS tries again by itself. A try that fails
    /// like the one before is not told again.
    Save {
        rev: u64,
        problem: Option<crate::saving::SaveProblem>,
    },
    /// The recent projects changed (one removed or found again), or a drive answered whether its projects are still
    /// there: the home screen reads `GET /api/recent` again.
    Recent {},
    /// Another timeline is the open one (`timelines.rs`), by whoever opened it.
    Timeline {
        sequence: String,
    },
    /// A project was opened/created: clients must re-sync (R30).
    Project {
        rev: u64,
    },
}

/// How many serialized events a slow WS client may fall behind before it starts missing some.
pub const BUS_CAPACITY: usize = 8192;

/// Broadcasts serialized events. `emit` never blocks, so it may be called while holding a lock (which is how event
/// order matches state-change order).
#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<Arc<str>>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        EventBus {
            tx: broadcast::channel(BUS_CAPACITY).0,
        }
    }

    pub fn emit(&self, e: &CoreEvent) {
        if let Ok(s) = serde_json::to_string(e) {
            let _ = self.tx.send(s.into());
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<str>> {
        self.tx.subscribe()
    }
}
