//! The in-app agent chat (spec §5.4): the core runs the user's own agent in the open project and keeps the
//! conversation — its state, a transcript, a prompt queue and the open permission requests — for the studio, which
//! sees every change as a `chat` event. One session at a time; opening another project ends it.
//!
//! [`ChatHub`] owns the state; [`crate::agent_link::session`] runs the agent and reports into the hub. Every
//! report carries the session's generation, so a late message from an ended session changes nothing.
pub mod conversations;
pub mod routes;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::agent_link::program::{Maker, Programs, Reason};
use crate::agent_link::{Event, ToolStep, session};
use crate::errors::{ApiError, ApiResult};
use crate::events::CoreEvent;
use crate::mcp_launch::McpLaunchOpts;
use crate::process::Spawner;
use crate::secrets::Secrets;
use crate::service::ProjectService;
use crate::settings::{AgentChoice, Settings, load_settings};
use conversations::{Index, Kept, Scope};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ChatState {
    /// No agent running.
    Idle,
    /// Installing or starting the agent.
    Starting,
    /// The agent needs the user to sign in ([`ChatStatus::auth_methods`]).
    NeedsSignIn,
    /// Waiting for a prompt.
    Ready,
    /// A turn is running.
    Working,
    /// The agent stopped or failed ([`ChatStatus::error`]); the next prompt starts it again.
    Error,
}

/// How a sign-in method is carried out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AuthKind {
    /// The agent does it (e.g. opens the browser).
    Agent,
    /// The agent's own login command (`_meta["terminal-auth"]`), which the core runs.
    Terminal { command: String, args: Vec<String> },
    /// An API key the user enters (kept in the keychain; the agent is restarted with it).
    ApiKey { provider: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMethodInfo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub kind: AuthKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatStatus {
    pub state: ChatState,
    /// The agent's display name, once one was chosen.
    pub agent: Option<String>,
    /// The name of the model that answers, once the agent's program said so.
    pub model: Option<String>,
    pub auth_methods: Vec<AuthMethodInfo>,
    pub error: Option<String>,
    /// With an error the person can mend: the agent's program is missing, refused or too old.
    pub problem: Option<AgentProblem>,
    /// Prompts waiting for the agent.
    pub queued: usize,
}

/// What is wrong with the agent's program, for the window to offer the way out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProblem {
    /// `missing`, `refused` or `tooOld`.
    pub kind: &'static str,
    /// Why it was refused.
    pub reason: Option<Reason>,
    /// The file that was refused.
    pub path: Option<String>,
    pub agent: Maker,
    /// The maker's own page that helps ([`Problem::page`](crate::agent_link::program::Problem::page)).
    pub install_url: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryRole {
    User,
    Agent,
    Thought,
    Tool,
    Permission,
    Notice,
    /// Where a welcome-screen conversation was handed to the project's (text `welcome`).
    Divider,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub title: String,
    /// The tool's own name when the agent says it. `Agent` / `Task` is
    /// a subagent: the studio shows it as a card holding its steps.
    pub name: Option<String>,
    pub kind: Option<String>,
    /// `pending`, `in_progress`, `completed` or `failed`.
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermOption {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionInfo {
    pub request_id: String,
    pub title: String,
    pub options: Vec<PermOption>,
    /// The chosen option id, or `cancelled`; `None` while open.
    pub outcome: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatEntry {
    pub id: String,
    pub role: EntryRole,
    pub text: String,
    pub tool: Option<ToolInfo>,
    pub permission: Option<PermissionInfo>,
    /// For a step a subagent took: the entry of that subagent's tool call.
    pub parent: Option<String>,
    pub at: String,
}

/// Why a prompt was sent. A turn for comments that ends without finishing hands the comments back to `pending`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptOrigin {
    User,
    Comments { sequence: String, ids: Vec<String> },
}

/// A prompt waiting for the agent: what is sent, what the transcript shows, and why.
#[derive(Debug, Clone)]
pub struct Queued {
    pub text: String,
    pub shown: String,
    pub origin: PromptOrigin,
}

/// What the chat needs from the core.
pub struct ChatDeps {
    pub svc: Arc<ProjectService>,
    pub home: PathBuf,
    pub spawner: Arc<dyn Spawner>,
    pub secrets: Arc<dyn Secrets>,
    /// Finds Claude Code, Codex and Antigravity.
    pub programs: Arc<dyn Programs>,
    /// The Node the scene packages use when one is set (`OVS_NODE`, or a test's); else OVS manages its own.
    pub node: Option<PathBuf>,
    /// Which `ovs` the agent's MCP server runs (default: this binary).
    pub mcp: McpLaunchOpts,
}

/// A command to the running session.
pub(crate) enum Cmd {
    Cancel,
    SignIn(String),
}

struct Session {
    generation: u64,
    dir: PathBuf,
    cmd: mpsc::UnboundedSender<Cmd>,
    kill: CancellationToken,
}

struct Inner {
    /// The open project's id (its conversations are in `<home>/chats/<id>/`); `None`: the welcome screen's desk.
    project_id: Option<String>,
    /// The open conversation; `None`: a new one, not saved until it has a message.
    conv: Option<String>,
    /// The agent the open conversation's session belongs to (`claude`, `codex`, `antigravity`, `custom`).
    conv_agent: Option<String>,
    /// The agent the running session was started with.
    session_agent: Option<String>,
    /// Text the agent gets once, ahead of the next message of a new session: the welcome-screen exchange handed to
    /// this conversation, or the conversation itself when its memory cannot be resumed.
    handoff: Option<String>,
    /// The welcome-screen session goes on in the project's conversation until its turn ends (the agent opened the
    /// project mid-task); then the conversation moves to the project's own session.
    carry: bool,
    /// The open welcome-screen conversation got a message in this run: only such a one is handed to a project that
    /// opens (one the welcome screen merely reopened stays on its list).
    live: bool,
    /// The agent's session of that chat, resumed when the agent can.
    resume: Option<String>,
    status: ChatStatus,
    entries: Vec<ChatEntry>,
    queue: VecDeque<Queued>,
    session: Option<Session>,
    /// The turn running now (its origin), if any.
    turn: Option<Queued>,
    /// The review comments the running turn took (sequence, ids), to hand back if it does not finish.
    turn_comments: Vec<(String, Vec<String>)>,
    /// Open permission requests: id -> the answer's sender (`None` = cancelled).
    perms: HashMap<String, oneshot::Sender<Option<String>>>,
    /// The entry agent text is being appended to (role, id), within the current turn.
    open_text: Option<(EntryRole, String)>,
    /// When the open conversation was last written; streamed text waits until [`AUTOSAVE_EVERY`] after it.
    saved_at: Option<Instant>,
    /// It changed since that write.
    dirty: bool,
    /// A trailing write is scheduled.
    save_due: bool,
    /// Writes that failed in a row.
    save_failures: u32,
    generation: u64,
    next_id: u64,
    /// Which side has the project ([`ChatHub::claim`]), and an outside agent's waiting question to go on.
    owner: Owner,
    request: Option<HandoverRequest>,
    /// The user answered that question with "finish here first": not asked again while the agent in OVS works.
    kept: bool,
}

/// Which side has the project: the agent in OVS (the in-app chat) or an agent in its own app (any agent connected over
/// MCP from outside). `None` when neither has begun, and after the agent in OVS has finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Owner {
    None,
    InApp,
    External,
}

/// Which side asks to edit (`POST /api/control/claim`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    InApp,
    External,
}

/// An agent in its own app asked to edit while the agent in OVS works; the studio asks the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoverRequest {
    pub client: String,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Control {
    pub owner: Owner,
    pub request: Option<HandoverRequest>,
}

/// The folder under the OVS home where the agent works while no project is open.
pub const AGENT_DESK: &str = "agent-desk";

/// What an agent in its own app is told while the agent in OVS works.
pub const NOT_IN_CONTROL: &str = "The agent inside OVS is working on this project right now, so changes from here wait. \
OVS asks the user in its agent window: \"Hand over\" lets you go on at once. Otherwise try again when \
it has finished. Reading the project (timeline, frames, comments) still works.";

/// During a turn, text streamed into an entry is written at most this often (new entries and the end of the turn are
/// written at once), so a crash mid-turn loses at most this much of it.
const AUTOSAVE_EVERY: Duration = Duration::from_secs(2);
/// A failed write is tried again this many times in a row, one window apart (a disk that stays unwritable is not
/// tried forever).
const SAVE_RETRIES: u32 = 5;

pub struct ChatHub {
    /// This hub, for the trailing write's task (which must not keep it alive).
    me: Weak<ChatHub>,
    deps: ChatDeps,
    inner: Mutex<Inner>,
    /// Woken when a prompt is queued (the session takes it when ready).
    wake: Notify,
    /// How many times the open conversation was written (for tests and diagnostics).
    saves: AtomicU64,
}

fn now() -> String {
    ovs_project::history::now_iso()
}

impl ChatHub {
    /// The Node the scene packages use when one is set ([`ChatDeps::node`]).
    pub fn node(&self) -> Option<PathBuf> {
        self.deps.node.clone()
    }

    /// The hub, and a watcher that ends the session when another project is opened.
    pub fn new(deps: ChatDeps) -> Arc<ChatHub> {
        let hub = Arc::new_cyclic(|me| ChatHub {
            me: me.clone(),
            deps,
            inner: Mutex::new(Inner {
                status: ChatStatus {
                    state: ChatState::Idle,
                    agent: None,
                    model: None,
                    auth_methods: Vec::new(),
                    error: None,
                    problem: None,
                    queued: 0,
                },
                entries: Vec::new(),
                project_id: None,
                conv: None,
                conv_agent: None,
                session_agent: None,
                handoff: None,
                carry: false,
                live: false,
                resume: None,
                queue: VecDeque::new(),
                session: None,
                turn: None,
                turn_comments: Vec::new(),
                perms: HashMap::new(),
                open_text: None,
                saved_at: None,
                dirty: false,
                save_due: false,
                save_failures: 0,
                generation: 0,
                next_id: 0,
                owner: Owner::None,
                request: None,
                kept: false,
            }),
            wake: Notify::new(),
            saves: AtomicU64::new(0),
        });
        let mut rx = hub.deps.svc.bus().subscribe();
        let weak = Arc::downgrade(&hub);
        tokio::spawn(async move {
            loop {
                let ev = match rx.recv().await {
                    Ok(ev) => ev,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => return,
                };
                if !ev.starts_with(r#"{"type":"project""#) {
                    continue;
                }
                let Some(hub) = weak.upgrade() else { return };
                hub.on_project_changed();
            }
        });
        // A project already open at start: its kept chat.
        {
            let mut g = hub.lock();
            hub.load_kept(&mut g);
        }
        hub
    }

    /// Whose conversations are open: the project's, or the welcome screen's.
    fn scope(g: &Inner) -> Scope {
        g.project_id
            .clone()
            .map(Scope::Project)
            .unwrap_or(Scope::Desk)
    }

    /// Tells the studio the open scope's conversations and which one is open.
    fn emit_conversations(&self, g: &Inner) {
        let idx = conversations::load_index(&self.deps.home, &Self::scope(g));
        self.emit_index(g, idx);
    }

    fn emit_index(&self, g: &Inner, idx: Index) {
        self.deps.svc.emit(&CoreEvent::ChatConversations {
            current: g.conv.clone(),
            conversations: idx.conversations,
        });
    }

    /// Writes the open conversation (the transcript and the agent's session id). A new one gets its id with its first
    /// message; an empty one is never written.
    /// False when it could not be written (it stays in memory).
    fn keep(&self, g: &mut Inner) -> bool {
        self.write(g, true)
    }

    /// [`Self::keep`]; `announce`: the studio is sent the list as written (the saves during a turn are silent, so the
    /// events stay as they were: the list changes when the turn ends).
    /// A write that fails stays dirty and is tried again when the next window ends (up to [`SAVE_RETRIES`] times in a
    /// row; then the next change or the end of the turn tries again).
    fn write(&self, g: &mut Inner, announce: bool) -> bool {
        g.dirty = false;
        g.saved_at = Some(Instant::now());
        if g.entries.is_empty() {
            return true;
        }
        let scope = Self::scope(g);
        let id = g.conv.get_or_insert_with(conversations::new_id).clone();
        let kept = Kept {
            session_id: g.resume.clone(),
            entries: g.entries.clone(),
        };
        match conversations::save(&self.deps.home, &scope, &id, &kept, g.conv_agent.as_deref()) {
            Ok(Some(idx)) => {
                g.save_failures = 0;
                self.saves.fetch_add(1, Ordering::SeqCst);
                if announce {
                    self.emit_index(g, idx);
                }
                true
            }
            Ok(None) => true,
            Err(_) => {
                // Not on disk (e.g. an antivirus holding the temp file): the next window tries again.
                g.dirty = true;
                g.save_failures += 1;
                if g.save_failures <= SAVE_RETRIES && !g.save_due {
                    self.write_later(g, AUTOSAVE_EVERY);
                }
                false
            }
        }
    }

    /// Mid-turn: a new entry (or a tool step's new state) is written at once, so a crash keeps it.
    fn autosave(&self, g: &mut Inner) {
        self.write(g, false);
    }

    /// Mid-turn: text streamed into an entry. Written at most every [`AUTOSAVE_EVERY`]: now when the last write is that
    /// old, else by a trailing write when its window ends (with the text as it is then).
    fn touch(&self, g: &mut Inner) {
        g.dirty = true;
        if g.save_due {
            return;
        }
        let wait = g.saved_at.map_or(Duration::ZERO, |t| {
            AUTOSAVE_EVERY.saturating_sub(t.elapsed())
        });
        if wait.is_zero() {
            self.autosave(g);
            return;
        }
        self.write_later(g, wait);
    }

    /// Schedules the trailing write in `wait`; it writes only what is still dirty then.
    fn write_later(&self, g: &mut Inner, wait: Duration) {
        // No runtime (never during a turn): the next write takes it.
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        g.save_due = true;
        let me = self.me.clone();
        rt.spawn(async move {
            tokio::time::sleep(wait).await;
            let Some(hub) = me.upgrade() else { return };
            let mut g = hub.lock();
            g.save_due = false;
            // Written since (a new entry, the end of the turn, a switch): nothing left to write.
            if g.dirty {
                hub.autosave(&mut g);
            }
        });
    }

    /// Clears the open conversation: a new one, not saved yet.
    fn clear_conversation(g: &mut Inner) {
        g.entries.clear();
        g.resume = None;
        g.conv = None;
        g.conv_agent = None;
        g.handoff = None;
        g.carry = false;
        g.live = false;
        g.dirty = false;
        g.save_failures = 0;
    }

    /// The welcome-screen exchange (everything after the last divider) as hand-off text.
    fn welcome_handoff(g: &Inner) -> Option<String> {
        let cut = g
            .entries
            .iter()
            .rposition(|e| e.role == EntryRole::Divider)?;
        Some(handoff_text(&[], &g.entries[cut + 1..]))
    }

    /// The welcome-screen session's turn is over: the conversation goes on in the project's own session, which gets
    /// the welcome exchange once with the next message.
    fn finish_carry(&self, g: &mut Inner) {
        g.carry = false;
        g.handoff = Self::welcome_handoff(g);
        if let Some(s) = g.session.take() {
            s.kill.cancel();
        }
        self.cancel_perms(g);
        g.open_text = None;
    }

    /// A welcome-screen conversation meets a project that has its own (spec goal 5): the project's most recently used
    /// conversation opens, then a divider and the welcome exchange. A running turn finishes in the welcome session
    /// (`carry`); otherwise the project's own session takes over at once.
    fn hand_to_project(&self, g: &mut Inner, project: String, idx: &Index, target: &str) {
        let welcome = std::mem::take(&mut g.entries);
        let desk = g.conv.clone();
        g.project_id = Some(project);
        let welcome_next = g.next_id;
        self.load_conversation(g, idx, target);
        renumber(&mut g.entries, "h");
        g.next_id = g.next_id.max(welcome_next).max(max_numbered(&welcome));
        g.next_id += 1;
        g.entries.push(ChatEntry {
            id: format!("e{}", g.next_id),
            role: EntryRole::Divider,
            text: "welcome".into(),
            tool: None,
            permission: None,
            parent: None,
            at: now(),
        });
        g.entries.extend(welcome);
        if Self::busy(g) {
            g.carry = true;
        } else {
            self.finish_carry(g);
            self.set_state(g, ChatState::Idle);
        }
        // The welcome copy goes only once the project's is written.
        if self.keep(g)
            && let Some(id) = desk
        {
            let _ = conversations::delete(&self.deps.home, &Scope::Desk, &id);
        }
        self.emit_conversations(g);
    }

    /// Shows conversation `id` of the open scope (its transcript, its agent session to resume).
    fn load_conversation(&self, g: &mut Inner, idx: &Index, id: &str) {
        Self::clear_conversation(g);
        let Some(kept) = conversations::load(&self.deps.home, &Self::scope(g), id) else {
            return;
        };
        g.resume = kept.session_id;
        g.entries = kept.entries;
        // New entries are numbered after every id in it (a conversation started second in an earlier run holds e41...).
        g.next_id = g
            .next_id
            .max(g.entries.len() as u64 + 1)
            .max(max_numbered(&g.entries));
        g.conv = Some(id.to_string());
        g.conv_agent = idx
            .conversations
            .iter()
            .find(|c| c.id == id)
            .and_then(|c| c.agent.clone());
    }

    /// Takes the open project's (or the welcome screen's) most recently used conversation.
    fn load_kept(&self, g: &mut Inner) {
        g.project_id = self
            .deps
            .svc
            .require()
            .ok()
            .map(|(_, st)| st.project.id.clone());
        Self::clear_conversation(g);
        let idx = conversations::load_index(&self.deps.home, &Self::scope(g));
        let open = idx
            .current
            .clone()
            .or_else(|| idx.conversations.first().map(|c| c.id.clone()));
        if let Some(id) = open {
            self.load_conversation(g, &idx, &id);
        }
        self.emit_conversations(g);
    }

    /// The open scope's conversations, newest used first, and the open one (`None`: a new one).
    pub fn conversations(&self) -> Index {
        let g = self.lock();
        let mut idx = conversations::load_index(&self.deps.home, &Self::scope(&g));
        idx.current = g.conv.clone();
        idx
    }

    /// The open project's conversation `id`, for reading only: its title and entries (the live ones when it is the open
    /// conversation). `None` on the welcome screen, for an unknown id, or for one that is not a plain id (never a path).
    pub fn project_conversation(&self, id: &str) -> Option<(String, Vec<ChatEntry>)> {
        let g = self.lock();
        let scope = Self::scope(&g);
        if !matches!(scope, Scope::Project(_)) || !conversations::is_plain_id(id) {
            return None;
        }
        let entries = if g.conv.as_deref() == Some(id) {
            g.entries.clone()
        } else {
            conversations::load(&self.deps.home, &scope, id)?.entries
        };
        let title = conversations::title_of(&entries);
        Some((title, entries))
    }

    /// Every conversation of the open project, newest used first: `(id, title, entries)`. Empty on the welcome screen.
    pub fn project_conversations(&self) -> Vec<(String, String, Vec<ChatEntry>)> {
        let scope = Self::scope(&self.lock());
        if !matches!(scope, Scope::Project(_)) {
            return Vec::new();
        }
        let ids: Vec<String> = conversations::load_index(&self.deps.home, &scope)
            .conversations
            .into_iter()
            .map(|c| c.id)
            .collect();
        ids.iter()
            .filter_map(|id| {
                self.project_conversation(id)
                    .map(|(t, e)| (id.clone(), t, e))
            })
            .collect()
    }

    /// A turn runs or waits: switching now would stop the agent's work.
    fn busy(g: &Inner) -> bool {
        g.turn.is_some() || !g.queue.is_empty() || g.status.state == ChatState::Working
    }

    /// A turn runs or waits (what [`Self::check_busy`] refuses on).
    pub fn working(&self) -> bool {
        Self::busy(&self.lock())
    }

    /// The agent's questions that wait for the user's answer.
    pub fn asks(&self) -> usize {
        self.lock().perms.len()
    }

    fn check_busy(g: &Inner, force: bool) -> ApiResult<()> {
        if Self::busy(g) && !force {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "AgentWorking",
                "The agent is working. Stop it first, or send force to stop it and switch.",
            ));
        }
        Ok(())
    }

    /// Starts a new conversation: the open one is kept, the agent's session ends (the next message starts a new one).
    /// 409 `AgentWorking` while a turn runs, unless `force` (which stops it; its comments go back to pending).
    pub async fn new_conversation(&self, force: bool) -> ApiResult<()> {
        let mut g = self.lock();
        Self::check_busy(&g, force)?;
        self.keep(&mut g);
        self.end_session(&mut g);
        Self::clear_conversation(&mut g);
        let _ = conversations::set_current(&self.deps.home, &Self::scope(&g), None);
        self.set_state(&mut g, ChatState::Idle);
        self.emit_conversations(&g);
        Ok(())
    }

    /// Opens conversation `id` of the open scope; the next message resumes its agent session when it can. 404 for an
    /// unknown id; the same 409 rule as [`Self::new_conversation`].
    pub async fn open_conversation(&self, id: &str, force: bool) -> ApiResult<()> {
        let mut g = self.lock();
        let scope = Self::scope(&g);
        let idx = conversations::load_index(&self.deps.home, &scope);
        if !idx.conversations.iter().any(|c| c.id == id) {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "NotFound",
                "no conversation with that id",
            ));
        }
        if g.conv.as_deref() == Some(id) {
            return Ok(());
        }
        Self::check_busy(&g, force)?;
        self.keep(&mut g);
        self.end_session(&mut g);
        self.load_conversation(&mut g, &idx, id);
        let _ = conversations::set_current(&self.deps.home, &scope, Some(id));
        self.set_state(&mut g, ChatState::Idle);
        self.emit_conversations(&g);
        Ok(())
    }

    /// Deletes conversation `id` of the open scope. The open one leaves a new, empty conversation (the same 409 rule).
    pub async fn delete_conversation(&self, id: &str, force: bool) -> ApiResult<()> {
        let mut g = self.lock();
        let scope = Self::scope(&g);
        let known = conversations::load_index(&self.deps.home, &scope)
            .conversations
            .iter()
            .any(|c| c.id == id);
        if !known && g.conv.as_deref() != Some(id) {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "NotFound",
                "no conversation with that id",
            ));
        }
        if g.conv.as_deref() == Some(id) {
            Self::check_busy(&g, force)?;
            self.end_session(&mut g);
            Self::clear_conversation(&mut g);
            self.set_state(&mut g, ChatState::Idle);
        }
        conversations::delete(&self.deps.home, &scope, id)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        self.emit_conversations(&g);
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn deps(&self) -> &ChatDeps {
        &self.deps
    }

    pub fn status(&self) -> ChatStatus {
        self.lock().status.clone()
    }

    pub fn transcript(&self) -> Vec<ChatEntry> {
        self.lock().entries.clone()
    }

    /// How many times the open conversation was written to disk since the core started (for tests).
    #[doc(hidden)]
    pub fn saves(&self) -> u64 {
        self.saves.load(Ordering::SeqCst)
    }

    fn emit_status(&self, g: &Inner) {
        self.deps.svc.emit(&CoreEvent::Chat {
            status: Some(g.status.clone()),
            entry: None,
        });
    }

    fn emit_entry(&self, e: &ChatEntry) {
        self.deps.svc.emit(&CoreEvent::Chat {
            status: None,
            entry: Some(e.clone()),
        });
    }

    fn set_state(&self, g: &mut Inner, state: ChatState) {
        if matches!(state, ChatState::Ready | ChatState::Idle | ChatState::Error) {
            self.keep(g);
        }
        g.status.state = state;
        if state == ChatState::Idle {
            g.status.model = None;
        }
        g.status.queued = g.queue.len();
        if state != ChatState::Error {
            g.status.error = None;
            g.status.problem = None;
        }
        if state != ChatState::NeedsSignIn {
            g.status.auth_methods.clear();
        }
        self.emit_status(g);
        self.let_go(g);
    }

    /// The agent in OVS begins (or is about to): it has the project from here, also while an outside run is open (that
    /// agent's next edit asks).
    fn take_up(&self, g: &mut Inner) {
        if g.owner != Owner::InApp && Self::at_work(g) {
            g.owner = Owner::InApp;
            g.request = None;
            self.emit_control(g);
        }
    }

    fn push_entry(&self, g: &mut Inner, role: EntryRole, text: String) -> String {
        g.next_id += 1;
        let id = format!("e{}", g.next_id);
        let e = ChatEntry {
            id: id.clone(),
            role,
            text,
            tool: None,
            permission: None,
            parent: None,
            at: now(),
        };
        self.emit_entry(&e);
        g.entries.push(e);
        if role == EntryRole::Notice {
            // A notice is not written on its own: the next write (a new entry, the end of the turn) takes it.
            g.dirty = true;
        } else {
            self.autosave(g);
        }
        id
    }

    fn update_entry(&self, g: &mut Inner, id: &str, f: impl FnOnce(&mut ChatEntry)) {
        if let Some(e) = g.entries.iter_mut().find(|e| e.id == id) {
            f(e);
            let e = e.clone();
            self.emit_entry(&e);
        }
    }

    /// Queues a prompt and makes sure an agent session will take it (starting one in the open project if needed).
    pub async fn prompt(self: &Arc<Self>, text: String, origin: PromptOrigin) -> ApiResult<()> {
        let shown = match &origin {
            PromptOrigin::User => text.clone(),
            PromptOrigin::Comments { ids, .. } => {
                let n = ids.len();
                format!(
                    "Make my {n} pending edit{} (review comment{}).",
                    if n == 1 { "" } else { "s" },
                    if n == 1 { "" } else { "s" }
                )
            }
        };
        self.enqueue(Queued {
            text,
            shown,
            origin,
        })
        .await
    }

    /// The settings the next session will use, checked: 400 for `custom` without a command. Blocking file read off the
    /// async threads.
    pub async fn usable_settings(&self) -> ApiResult<Settings> {
        let home = self.deps.home.clone();
        let settings = tokio::task::spawn_blocking(move || load_settings(&home))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
        match settings.agent {
            AgentChoice::Custom
                if crate::agents::split_command(
                    settings.custom_command.as_deref().unwrap_or(""),
                )
                .is_empty() =>
            {
                Err(ApiError::invalid(
                    "agent is \"custom\" but no custom command is set",
                ))
            }
            _ => Ok(settings),
        }
    }

    /// Where the agent works with no project open (the welcome screen's chat): OVS's own folder.
    fn desk(&self) -> ApiResult<PathBuf> {
        let d = self.deps.home.join(AGENT_DESK);
        std::fs::create_dir_all(&d)
            .map_err(|e| ApiError::internal(format!("{}: {e}", d.display())))?;
        Ok(d)
    }

    async fn enqueue(self: &Arc<Self>, q: Queued) -> ApiResult<()> {
        // The open project, else the desk: the agent may be asked to make or open one (spec: floating agent).
        let dir = match self.deps.svc.dir() {
            // A conversation that began at the desk keeps its session once a project opens (on_project_changed).
            Some(d) => {
                let g = self.lock();
                match &g.session {
                    Some(sn) if sn.dir.ends_with(AGENT_DESK) && g.project_id.is_some() => {
                        sn.dir.clone()
                    }
                    _ => d,
                }
            }
            None => self.desk()?,
        };
        self.usable_settings().await?;
        {
            let mut g = self.lock();
            // A message on the welcome screen makes its conversation one that goes on into the project that opens.
            if g.project_id.is_none() {
                g.live = true;
            }
            g.queue.push_back(q);
            // Under the lock that queues it, so an outside claim comes before both or after both.
            self.take_up(&mut g);
        }
        self.ensure_session(dir);
        Ok(())
    }

    /// Makes sure a session for `dir` runs (starting one, ending one for another folder) and wakes it.
    fn ensure_session(self: &Arc<Self>, dir: PathBuf) {
        let start = {
            let mut g = self.lock();
            g.status.queued = g.queue.len();
            self.emit_status(&g);
            let running = g.session.as_ref().is_some_and(|s| s.dir == dir);
            if !running {
                if let Some(old) = g.session.take() {
                    old.kill.cancel();
                }
                g.generation += 1;
                let (tx, rx) = mpsc::unbounded_channel();
                let kill = CancellationToken::new();
                g.session = Some(Session {
                    generation: g.generation,
                    dir: dir.clone(),
                    cmd: tx,
                    kill: kill.clone(),
                });
                g.status.agent = None;
                g.status.model = None;
                self.set_state(&mut g, ChatState::Starting);
                Some((g.generation, rx, kill))
            } else {
                None
            }
        };
        match start {
            Some((generation, rx, kill)) => {
                tokio::spawn(session::run(self.clone(), generation, dir, rx, kill));
            }
            None => self.wake.notify_one(),
        }
    }

    /// Restarts the agent so it picks up a new key: the running turn's prompt goes back to the front of the queue,
    /// and a new session starts when anything is waiting. Nothing happens when no session runs.
    pub async fn restart_keeping_queue(self: &Arc<Self>) {
        let dir = {
            let mut g = self.lock();
            let Some(s) = g.session.take() else {
                return;
            };
            s.kill.cancel();
            self.cancel_perms(&mut g);
            self.give_back_turn_comments(&mut g);
            if let Some(q) = g.turn.take() {
                g.queue.push_front(q);
            }
            g.open_text = None;
            // A carried turn (the welcome session in a project's conversation) restarts in the project's own session,
            // so the project's memory is resumed, not overwritten by the welcome session's.
            let dir = match (g.carry, self.deps.svc.dir()) {
                (true, Some(project)) => {
                    g.carry = false;
                    g.handoff = Self::welcome_handoff(&g);
                    project
                }
                _ => s.dir,
            };
            if g.queue.is_empty() {
                self.set_state(&mut g, ChatState::Idle);
                return;
            }
            dir
        };
        self.ensure_session(dir);
    }

    /// The name the studio shows for the configured agent.
    pub fn agent_name(settings: &Settings) -> String {
        match settings.agent {
            AgentChoice::Custom => {
                let parts =
                    crate::agents::split_command(settings.custom_command.as_deref().unwrap_or(""));
                parts
                    .first()
                    .and_then(|p| std::path::Path::new(p).file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Custom agent".into())
            }
            a => crate::agent_install::agent_label(a).to_string(),
        }
    }

    /// Stops the running turn: open permission requests are answered with a no, the agent is told to stop.
    pub async fn cancel(&self) {
        let mut g = self.lock();
        self.cancel_perms(&mut g);
        if let Some(s) = &g.session {
            let _ = s.cmd.send(Cmd::Cancel);
        }
    }

    fn cancel_perms(&self, g: &mut Inner) {
        let open: Vec<String> = g.perms.keys().cloned().collect();
        for id in open {
            if let Some(tx) = g.perms.remove(&id) {
                let _ = tx.send(None);
            }
            self.set_perm_outcome(g, &id, "cancelled");
        }
    }

    fn set_perm_outcome(&self, g: &mut Inner, request_id: &str, outcome: &str) {
        let id = g
            .entries
            .iter()
            .find(|e| {
                e.permission
                    .as_ref()
                    .is_some_and(|p| p.request_id == request_id)
            })
            .map(|e| e.id.clone());
        if let Some(id) = id {
            self.update_entry(g, &id, |e| {
                if let Some(p) = &mut e.permission {
                    p.outcome = Some(outcome.to_string());
                }
            });
        }
    }

    /// Answers an open permission request with one of its options (`None` = cancelled). 404 when it is not open.
    pub async fn answer_permission(
        &self,
        request_id: &str,
        option_id: Option<&str>,
    ) -> ApiResult<()> {
        let mut g = self.lock();
        let Some(tx) = g.perms.remove(request_id) else {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "NotFound",
                "no open permission request with that id",
            ));
        };
        let _ = tx.send(option_id.map(str::to_string));
        self.set_perm_outcome(&mut g, request_id, option_id.unwrap_or("cancelled"));
        self.touch(&mut g);
        Ok(())
    }

    /// Signs in with one of the methods the agent offered. 409 when the chat is not waiting for a sign-in.
    pub async fn sign_in(self: &Arc<Self>, method_id: &str) -> ApiResult<()> {
        let g = self.lock();
        if g.status.state != ChatState::NeedsSignIn {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "NotSigningIn",
                "the agent is not waiting for a sign-in",
            ));
        }
        if !g.status.auth_methods.iter().any(|m| m.id == method_id) {
            return Err(ApiError::invalid(format!(
                "unknown sign-in method {method_id:?}"
            )));
        }
        if let Some(s) = &g.session {
            let _ = s.cmd.send(Cmd::SignIn(method_id.to_string()));
        }
        Ok(())
    }

    /// Which side has the project, and an outside agent's waiting question.
    pub fn control(&self) -> Control {
        let g = self.lock();
        Control {
            owner: g.owner,
            request: g.request.clone(),
        }
    }

    fn emit_control(&self, g: &Inner) {
        self.deps.svc.emit(&CoreEvent::Control {
            owner: g.owner,
            request: g.request.clone(),
        });
    }

    /// The agent in OVS works now or is about to: a turn runs, or a message waits that a session will take. One that
    /// waits for a sign-in or after an error does not count.
    fn at_work(g: &Inner) -> bool {
        !matches!(g.status.state, ChatState::NeedsSignIn | ChatState::Error)
            && (g.turn.is_some() || !g.queue.is_empty())
    }

    /// A side is about to edit. Where the user talks to an agent decides nothing here. An agent in its own app gets the
    /// project unless the agent in OVS works at this moment: then it is refused (409 `NotInControl`) and OVS asks the
    /// user, once per piece of work. The agent in OVS gets it while it works, and otherwise only when nobody has it (a
    /// tool call left over from a session that was handed over or stopped does not take it back).
    pub fn claim(&self, side: Side, client: &str) -> ApiResult<()> {
        let mut g = self.lock();
        let working = Self::at_work(&g);
        let (mine, may) = match side {
            Side::InApp => (Owner::InApp, working || g.owner == Owner::None),
            Side::External => (Owner::External, !working),
        };
        if g.owner == mine {
            return Ok(());
        }
        if may {
            g.owner = mine;
            g.request = None;
            self.emit_control(&g);
            return Ok(());
        }
        if side == Side::External && !g.kept {
            g.request = Some(HandoverRequest {
                client: client.to_string(),
                at: now(),
            });
            self.emit_control(&g);
        }
        Err(ApiError::new(
            StatusCode::CONFLICT,
            "NotInControl",
            match side {
                Side::External => NOT_IN_CONTROL,
                Side::InApp => {
                    "An agent in its own app is editing this project now; the user stopped the work here."
                }
            },
        ))
    }

    /// The user answers an outside agent's question. `External`: the agent in OVS stops and the other goes on.
    /// `InApp`: the agent in OVS finishes first, and the question is not put again until it has.
    pub async fn set_owner(&self, owner: Owner) {
        let mut g = self.lock();
        if owner == Owner::External && g.session.is_some() {
            self.end_session(&mut g);
            self.set_state(&mut g, ChatState::Idle);
        }
        g.owner = match owner {
            // With no work running there is nothing to finish: the project is free.
            Owner::InApp if !Self::at_work(&g) => Owner::None,
            o => o,
        };
        g.kept = g.owner == Owner::InApp;
        g.request = None;
        self.emit_control(&g);
    }

    /// The agent in OVS has finished (or stopped, or failed): it lets go of the project, and an outside agent's question
    /// has answered itself.
    fn let_go(&self, g: &mut Inner) {
        if g.owner == Owner::InApp && !Self::at_work(g) {
            g.owner = Owner::None;
            g.request = None;
            g.kept = false;
            self.emit_control(g);
        }
    }

    /// The last agent in its own app has gone: nobody outside has the project or waits for it any more.
    pub fn outside_gone(&self) {
        let mut g = self.lock();
        if g.owner == Owner::External {
            g.owner = Owner::None;
        } else if g.request.is_none() {
            return;
        }
        g.request = None;
        self.emit_control(&g);
    }

    /// Ends the session (the agent process is stopped); the transcript stays. Comments of the running or queued turns
    /// go back to `pending`.
    pub async fn stop(&self) {
        let mut g = self.lock();
        self.end_session(&mut g);
        self.set_state(&mut g, ChatState::Idle);
    }

    fn end_session(&self, g: &mut Inner) {
        if let Some(s) = g.session.take() {
            s.kill.cancel();
        }
        // A carried turn stopped: the project's own session takes the conversation from here.
        if g.carry {
            g.carry = false;
            g.handoff = Self::welcome_handoff(g);
        }
        self.cancel_perms(g);
        self.give_back(g);
        g.open_text = None;
    }

    /// The comments the running turn took (`attach_comments`) go back to `pending`.
    fn give_back_turn_comments(&self, g: &mut Inner) {
        for (sequence, ids) in g.turn_comments.drain(..) {
            crate::comments::hand_back(&self.deps.svc, &sequence, &ids);
        }
    }

    /// Hands the comments of the running turn and the queued prompts back to `pending`; clears the queue.
    fn give_back(&self, g: &mut Inner) {
        self.give_back_turn_comments(g);
        let mut origins: Vec<PromptOrigin> = g.turn.take().map(|q| q.origin).into_iter().collect();
        origins.extend(g.queue.drain(..).map(|q| q.origin));
        for o in origins {
            if let PromptOrigin::Comments { sequence, ids } = o {
                crate::comments::hand_back(&self.deps.svc, &sequence, &ids);
            }
        }
        g.status.queued = 0;
    }

    /// Another project was opened: end the session and start a new, empty chat.
    pub fn on_project_changed(&self) {
        let mut g = self.lock();
        let now = self
            .deps
            .svc
            .require()
            .ok()
            .map(|(_, st)| st.project.id.clone());
        let same_dir = match (&g.session, self.deps.svc.dir()) {
            (Some(s), Some(d)) => s.dir == d,
            (None, _) => true,
            _ => false,
        };
        let desk_session = g
            .session
            .as_ref()
            .is_some_and(|s| s.dir.ends_with(AGENT_DESK));
        if now == g.project_id && (same_dir || desk_session) {
            return;
        }
        // A conversation started with no project goes on when a project opens: the same session, now this
        // project's chat.
        let from_desk = g.project_id.is_none()
            && now.is_some()
            && ((g.live && !g.entries.is_empty())
                || g.session
                    .as_ref()
                    .is_some_and(|s| s.dir.ends_with(AGENT_DESK)));
        if from_desk && !g.entries.is_empty() {
            // Handed to the project's own conversation when it has one.
            let project = now.clone().unwrap_or_default();
            let idx = conversations::load_index(&self.deps.home, &Scope::Project(project.clone()));
            let target = idx
                .current
                .clone()
                .or_else(|| idx.conversations.first().map(|c| c.id.clone()));
            if let Some(target) = target {
                self.hand_to_project(&mut g, project, &idx, &target);
                return;
            }
        }
        if from_desk {
            // The conversation moves from the welcome screen's list into the project's (the welcome copy goes only
            // once the project's is written).
            let desk = g.conv.clone();
            g.project_id = now;
            if self.keep(&mut g)
                && let Some(id) = desk
            {
                let _ = conversations::delete(&self.deps.home, &Scope::Desk, &id);
            }
            self.emit_conversations(&g);
            return;
        }
        // Keep the chat of the project being left, then show the opened project's own.
        self.keep(&mut g);
        self.end_session(&mut g);
        self.load_kept(&mut g);
        self.set_state(&mut g, ChatState::Idle);
        // The studio reloads the transcript.
        for e in g.entries.clone() {
            self.emit_entry(&e);
        }
    }

    /// The agent session to resume, if this chat has one.
    pub(crate) fn resume_id(&self, generation: u64) -> Option<String> {
        let mut g = self.lock();
        self.current(&mut g, generation)
            .and_then(|g| g.resume.clone())
    }

    /// The agent's session id of this chat (kept with it); the conversation now belongs to this session's agent.
    pub(crate) fn session_started(&self, generation: u64, id: String) {
        let mut g = self.lock();
        if let Some(g) = self.current(&mut g, generation) {
            g.resume = Some(id);
            g.conv_agent = g.session_agent.clone();
            self.keep(g);
        }
    }

    /// The hand-off text for the next message of session `generation` (once).
    pub(crate) fn take_handoff(&self, generation: u64) -> Option<String> {
        let mut g = self.lock();
        self.current(&mut g, generation)
            .and_then(|g| g.handoff.take())
    }

    /// Whether this conversation's memory cannot be resumed by the session starting: another agent made it.
    pub(crate) fn other_agent(&self, generation: u64) -> bool {
        let mut g = self.lock();
        self.current(&mut g, generation)
            .is_some_and(|g| g.conv_agent.is_some() && g.conv_agent != g.session_agent)
    }

    /// The conversation's memory cannot be resumed (another agent, or one that cannot load): the new session gets the
    /// conversation as text with the next message, and the user is told.
    pub(crate) fn without_memory(&self, generation: u64) {
        let mut g = self.lock();
        let Some(g) = self.current(&mut g, generation) else {
            return;
        };
        g.resume = None;
        let cut = g.entries.iter().rposition(|e| e.role == EntryRole::Divider);
        let text = match cut {
            Some(i) => handoff_text(&g.entries[..i], &g.entries[i + 1..]),
            None => handoff_text(&g.entries, &[]),
        };
        g.handoff = Some(text);
        let label = g.status.agent.clone().unwrap_or_else(|| "The agent".into());
        self.push_entry(
            g,
            EntryRole::Notice,
            format!(
                "{label} can't continue this conversation's memory, so it starts again with the conversation as text."
            ),
        );
    }

    /// The agent setting the running session was started with (`claude`, `codex`, `antigravity`, `custom`).
    pub(crate) fn set_session_agent(&self, generation: u64, choice: AgentChoice) {
        let mut g = self.lock();
        if let Some(g) = self.current(&mut g, generation) {
            g.session_agent = serde_json::to_value(choice)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string));
        }
    }

    // --- reports from the session (ignored when `generation` is not the current session's) ---------------------------

    fn current<'a>(&self, g: &'a mut Inner, generation: u64) -> Option<&'a mut Inner> {
        if g.session
            .as_ref()
            .is_some_and(|s| s.generation == generation)
        {
            Some(g)
        } else {
            None
        }
    }

    pub(crate) fn notice(&self, generation: u64, text: String) {
        let mut g = self.lock();
        if let Some(g) = self.current(&mut g, generation) {
            self.push_entry(g, EntryRole::Notice, text);
        }
    }

    pub(crate) fn set_agent(&self, generation: u64, label: &str) {
        let mut g = self.lock();
        if let Some(g) = self.current(&mut g, generation) {
            g.status.agent = Some(label.to_string());
            self.emit_status(g);
        }
    }

    pub(crate) fn set_model(&self, generation: u64, name: String) {
        let mut g = self.lock();
        if let Some(g) = self.current(&mut g, generation) {
            g.status.model = Some(name);
            self.emit_status(g);
        }
    }

    pub(crate) fn needs_sign_in(
        &self,
        generation: u64,
        methods: Vec<AuthMethodInfo>,
        error: Option<String>,
    ) {
        let mut g = self.lock();
        if let Some(g) = self.current(&mut g, generation) {
            g.status.state = ChatState::NeedsSignIn;
            g.status.auth_methods = methods;
            g.status.error = error;
            g.status.problem = None;
            g.status.queued = g.queue.len();
            self.emit_status(g);
            self.let_go(g);
        }
    }

    /// The agent takes messages. With one waiting the chat goes straight to work: it is not said to be ready in between.
    pub(crate) fn ready(&self, generation: u64) {
        let mut g = self.lock();
        if let Some(g) = self.current(&mut g, generation)
            && g.queue.is_empty()
        {
            self.set_state(g, ChatState::Ready);
        }
    }

    /// The next queued prompt for session `generation`, which becomes the running turn (its user entry is added).
    pub(crate) fn take_prompt(&self, generation: u64) -> Option<Queued> {
        let mut g = self.lock();
        let g = self.current(&mut g, generation)?;
        let Some(q) = g.queue.pop_front() else {
            // The waiting message was taken back meanwhile.
            if matches!(g.status.state, ChatState::Starting | ChatState::NeedsSignIn) {
                self.set_state(g, ChatState::Ready);
            }
            return None;
        };
        self.push_entry(g, EntryRole::User, q.shown.clone());
        g.turn = Some(q.clone());
        g.open_text = None;
        self.set_state(g, ChatState::Working);
        self.take_up(g);
        Some(q)
    }

    /// Puts the running turn's prompt back at the front of the queue (it could not be sent: sign-in needed).
    pub(crate) fn requeue_turn(&self, generation: u64) {
        let mut g = self.lock();
        if let Some(g) = self.current(&mut g, generation)
            && let Some(q) = g.turn.take()
        {
            self.give_back_turn_comments(g); // taken again when the prompt goes out
            g.queue.push_front(q);
            g.status.queued = g.queue.len();
        }
    }

    /// Just before a turn's prompt is sent: the project's open review comments (pending, or sent and not resolved)
    /// are the agent's to read with `get_pending_edits`, so the prompt says how many there are. Pending ones become
    /// `sent` and belong to this turn (back to `pending` if it is stopped or fails). Returns the text to send.
    pub(crate) fn attach_comments(&self, generation: u64, text: &str) -> String {
        let Ok((_, state)) = self.deps.svc.require() else {
            return text.to_string();
        };
        let mut open = 0usize;
        let mut pending: Vec<(String, Vec<String>)> = Vec::new();
        for seq in state.sequences.values() {
            let mut ids = Vec::new();
            for c in &seq.comments {
                match c.status {
                    ovs_project::CommentStatus::Pending => {
                        open += 1;
                        ids.push(c.id.clone());
                    }
                    ovs_project::CommentStatus::Sent => open += 1,
                    _ => {}
                }
            }
            if !ids.is_empty() {
                pending.push((seq.id.clone(), ids));
            }
        }
        if open == 0 {
            return text.to_string();
        }
        let mut taken = Vec::new();
        for (sequence, ids) in pending {
            if crate::comments::mark_sent(&self.deps.svc, &sequence, &ids).is_ok() {
                taken.push((sequence, ids));
            }
        }
        let mut g = self.lock();
        let Some(g) = self.current(&mut g, generation) else {
            drop(g);
            for (sequence, ids) in taken {
                crate::comments::hand_back(&self.deps.svc, &sequence, &ids);
            }
            return text.to_string();
        };
        g.turn_comments.extend(taken);
        let s = if open == 1 { "" } else { "s" };
        self.push_entry(
            g,
            EntryRole::Notice,
            format!("Included your {open} comment{s} from the preview."),
        );
        format!(
            "[Open VFX Studio: the user has {open} open review comment{s} on the video. Call get_pending_edits to \
             read them (each with the frame it points at), and do them unless the message below asks for something \
             else; call resolve_pending_edit for each one you finish.]\n\n{text}"
        )
    }

    /// The running turn ended. `cancelled`: the user stopped it (its comments go back to `pending`).
    pub(crate) fn end_turn(&self, generation: u64, cancelled: bool) {
        let mut g = self.lock();
        if let Some(g) = self.current(&mut g, generation) {
            if cancelled {
                self.give_back_turn_comments(g);
                if let Some(Queued {
                    origin: PromptOrigin::Comments { sequence, ids },
                    ..
                }) = g.turn.take()
                {
                    crate::comments::hand_back(&self.deps.svc, &sequence, &ids);
                }
            }
            g.turn_comments.clear();
            g.turn = None;
            g.open_text = None;
            self.cancel_perms(g);
            self.set_state(g, ChatState::Ready);
            // The task that opened the project is done: on to the project's own session (unless more is queued for
            // this one).
            if g.carry && g.queue.is_empty() {
                self.finish_carry(g);
                self.set_state(g, ChatState::Idle);
            }
        }
    }

    /// The session ended on its own (the agent exited, or failed to start or sign in).
    /// `problem`: what is wrong with its program, when that is why.
    pub(crate) fn session_failed(
        &self,
        generation: u64,
        error: String,
        problem: Option<AgentProblem>,
    ) {
        let mut g = self.lock();
        if let Some(g) = self.current(&mut g, generation) {
            g.session = None;
            if g.carry {
                g.carry = false;
                g.handoff = Self::welcome_handoff(g);
            }
            self.cancel_perms(g);
            self.give_back(g);
            g.open_text = None;
            g.status.state = ChatState::Error;
            g.status.error = Some(error);
            g.status.problem = problem;
            g.status.auth_methods.clear();
            self.emit_status(g);
            self.let_go(g);
        }
    }

    /// Text, a thought or a step from the agent; other events are not for the transcript.
    pub(crate) fn on_event(&self, generation: u64, event: Event) {
        let mut g = self.lock();
        let Some(g) = self.current(&mut g, generation) else {
            return;
        };
        let (role, text) = match event {
            Event::Text(t) => (EntryRole::Agent, t),
            Event::Thought(t) => (EntryRole::Thought, t),
            Event::Tool(step) => return self.on_step(g, generation, step),
            _ => return,
        };
        match g.open_text.clone() {
            Some((r, id)) if r == role => {
                self.update_entry(g, &id, |e| e.text.push_str(&text));
                self.touch(g);
            }
            _ => {
                let text = text.trim_start_matches('\n').to_string();
                let id = self.push_entry(g, role, text);
                g.open_text = Some((role, id));
            }
        }
    }

    fn on_step(&self, g: &mut Inner, generation: u64, step: ToolStep) {
        g.open_text = None;
        let id = format!("g{generation}-tool-{}", step.id);
        let ToolStep {
            title,
            name,
            kind,
            status,
            ..
        } = step;
        let parent = step.parent.map(|p| format!("g{generation}-tool-{p}"));
        if let Some(was) = g.entries.iter().find(|e| e.id == id) {
            // A step that starts, finishes or fails is written at once; other changes as streamed text.
            let moved = status.is_some() && was.tool.as_ref().map(|t| &t.status) != status.as_ref();
            self.update_entry(g, &id, |e| {
                if let Some(tool) = &mut e.tool {
                    if let Some(t) = title {
                        tool.title = t;
                    }
                    if let Some(s) = status {
                        tool.status = s;
                    }
                    if kind.is_some() {
                        tool.kind = kind;
                    }
                    if name.is_some() {
                        tool.name = name;
                    }
                }
                // A later update can lose the parent; one it names is kept.
                if parent.is_some() {
                    e.parent = parent;
                }
            });
            if moved {
                self.autosave(g);
            } else {
                self.touch(g);
            }
        } else {
            let e = ChatEntry {
                id,
                role: EntryRole::Tool,
                text: String::new(),
                tool: Some(ToolInfo {
                    title: title.unwrap_or_else(|| "Tool".into()),
                    name,
                    kind,
                    status: status.unwrap_or_else(|| "pending".into()),
                }),
                permission: None,
                parent,
                at: now(),
            };
            self.emit_entry(&e);
            g.entries.push(e);
            self.autosave(g);
        }
    }

    /// A permission request the user must answer: adds its entry; the answer (or `None` = cancelled) arrives on the
    /// returned receiver, with the request's id. `None` when `generation` is not the current session.
    pub(crate) fn ask_permission(
        &self,
        generation: u64,
        title: String,
        options: Vec<PermOption>,
    ) -> Option<(String, oneshot::Receiver<Option<String>>)> {
        let mut g = self.lock();
        let g = self.current(&mut g, generation)?;
        g.next_id += 1;
        let request_id = format!("p{}", g.next_id);
        let (tx, rx) = oneshot::channel();
        g.perms.insert(request_id.clone(), tx);
        g.open_text = None;
        g.next_id += 1;
        let e = ChatEntry {
            id: format!("e{}", g.next_id),
            role: EntryRole::Permission,
            text: String::new(),
            tool: None,
            permission: Some(PermissionInfo {
                request_id: request_id.clone(),
                title,
                options,
                outcome: None,
            }),
            parent: None,
            at: now(),
        };
        self.emit_entry(&e);
        g.entries.push(e);
        self.autosave(g);
        Some((request_id, rx))
    }

    /// The agent no longer waits for an answer: the request closes unanswered.
    pub(crate) fn withdraw_permission(&self, generation: u64, request_id: &str) {
        let mut g = self.lock();
        if let Some(g) = self.current(&mut g, generation)
            && g.perms.remove(request_id).is_some()
        {
            self.set_perm_outcome(g, request_id, "cancelled");
            self.touch(g);
        }
    }

    pub(crate) fn wake(&self) -> &Notify {
        &self.wake
    }
}

/// Renames entries `<prefix>1`, `<prefix>2`, ... (and their subagent links), so they cannot clash with live ones.
fn renumber(entries: &mut [ChatEntry], prefix: &str) {
    let map: HashMap<String, String> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.clone(), format!("{prefix}{}", i + 1)))
        .collect();
    for e in entries.iter_mut() {
        e.id = map[&e.id].clone();
        if let Some(p) = &e.parent {
            e.parent = Some(map.get(p).cloned().unwrap_or_else(|| p.clone()));
        }
    }
}

/// The highest `e<n>` among the entries (new entries are numbered after it).
fn max_numbered(entries: &[ChatEntry]) -> u64 {
    entries
        .iter()
        .filter_map(|e| e.id.strip_prefix('e').and_then(|n| n.parse().ok()))
        .max()
        .unwrap_or(0)
}

/// What the agent is told about a conversation it has no memory of: `earlier` (held before, by another agent or a
/// session it cannot load) and `welcome` (the welcome-screen exchange handed to this project). One line per message
/// and step; thoughts, notices and permission asks left out. Empty parts are left out.
fn handoff_text(earlier: &[ChatEntry], welcome: &[ChatEntry]) -> String {
    fn lines(out: &mut String, entries: &[ChatEntry]) {
        for e in entries {
            let line = match e.role {
                EntryRole::User => format!("User: {}", e.text),
                EntryRole::Agent => format!("You: {}", e.text),
                EntryRole::Tool => match &e.tool {
                    Some(t) => format!("Step: {} ({})", t.title, t.status),
                    None => continue,
                },
                _ => continue,
            };
            out.push_str(&line);
            out.push('\n');
        }
    }
    let talked = |es: &[ChatEntry]| {
        es.iter()
            .any(|e| matches!(e.role, EntryRole::User | EntryRole::Agent))
    };
    let mut out = String::new();
    if talked(earlier) {
        out.push_str("[Open VFX Studio: you are continuing an earlier conversation whose memory you do not have. It went:]\n");
        lines(&mut out, earlier);
        out.push('\n');
    }
    if talked(welcome) {
        out.push_str("[Open VFX Studio: before this project opened, the user talked with you on the welcome screen. That exchange:]\n");
        lines(&mut out, welcome);
        out.push('\n');
    }
    out
}
