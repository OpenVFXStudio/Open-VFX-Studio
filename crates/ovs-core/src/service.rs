//! The one open project (port of `projectService.ts`): applies versioned ops, records history, manages locks,
//! saves (debounced, only dirty files, history appended) and emits events.
//!
//! State lives behind a `std::sync::Mutex` held only for short, non-blocking sections; the project itself is an
//! `Arc<State>` so readers, saves and renders take a snapshot without copying, and an edit copies it only while such a
//! snapshot is alive (`Arc::make_mut`). Disk IO runs in `spawn_blocking`.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use indexmap::{IndexMap, IndexSet};
use ovs_project::EntrySummary;
use ovs_project::{
    Actor, ActorKind, ApplyOpts, CreateProjectOpts, History, HistoryError, HistoryRecord,
    INTERNAL_OPS, Item, LoadedProject, NewEntry, Run, RunSide, State, Store, StoreError, Touched,
    TrackKind, UndoTarget, apply_json, summarize,
};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::agent_work::{AgentWork, Editing, STOPPED_TEXT, Stopped};
use crate::errors::{ApiError, ApiResult};
use crate::events::{CoreEvent, EventBus};
use crate::frame::{FrameReq, render_frame};
use crate::import::resolve;
use crate::jobs::{Job, JobError, JobSpec, Jobs};
use crate::saving::{SaveProblem, SaveProblemCode, Saved, folder_there};

pub const LOCK_TTL_MS: i64 = 10_000;
pub const SAVE_DELAY: Duration = Duration::from_millis(300);
/// A save that failed is tried again after this many times the save delay.
const SAVE_AGAIN: u32 = 10;
/// How long closing waits for what ran to end: with the 5 s the connections get, still under the 8 s the desktop app
/// waits before it ends the core.
const CLOSE_WAIT: Duration = Duration::from_millis(2500);

/// Actor for edits the core makes by itself (e.g. setting an asset's proxy when its job finishes).
pub fn system_actor() -> Actor {
    Actor {
        kind: ActorKind::Agent,
        name: ovs_project::history::OWN_NAME.into(),
    }
}

/// Actor used when a request names none (undo, import).
pub fn default_actor() -> Actor {
    Actor {
        kind: ActorKind::Human,
        name: "user".into(),
    }
}

/// 400 Invalid when a client-supplied batch contains inverse-only ops (R15) or fields only inverses write (R19): History
/// undo alone may apply them. The place `moveTrack` takes in `index` is public.
pub fn check_public_ops(ops: &Value) -> ApiResult<&Vec<Value>> {
    let Some(list) = ops.as_array() else {
        return Err(ApiError::invalid("ops must be an array"));
    };
    for (i, op) in list.iter().enumerate() {
        let Some(o) = op.as_object() else {
            return Err(ApiError::invalid(format!("op {i} is not an object")));
        };
        let name = o.get("op");
        if let Some(n) = name.and_then(Value::as_str)
            && INTERNAL_OPS.contains(&n)
        {
            return Err(ApiError::invalid(format!(
                "op {i} ({n}) is internal and cannot be applied directly"
            )));
        }
        let track_op = matches!(name.and_then(Value::as_str), Some("addTrack" | "moveTrack"));
        let moves = name.and_then(Value::as_str) == Some("moveTrack");
        let internal = ["index", "after", "before"]
            .into_iter()
            .find(|k| o.contains_key(*k) && if *k == "index" { !moves } else { track_op });
        let internal = internal.or_else(|| {
            let only = ["asIs", "durations"]
                .into_iter()
                .find(|k| o.contains_key(*k));
            only.filter(|_| {
                matches!(
                    name.and_then(Value::as_str),
                    Some("setProject" | "setSequence")
                )
            })
        });
        let internal = internal.or_else(|| {
            let main =
                o.contains_key("main") && name.and_then(Value::as_str) == Some("addSequence");
            main.then_some("main")
        });
        if let Some(field) = internal {
            let shown = match name {
                Some(Value::String(s)) => s.clone(),
                None => "undefined".into(),
                Some(v) => v.to_string(),
            };
            return Err(ApiError::invalid(format!(
                "op {i} ({shown}): the {field} field is internal"
            )));
        }
    }
    Ok(list)
}

fn op_name(op: &Value) -> String {
    match op.get("op") {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => "undefined".into(),
    }
}

/// `addItem ×2, moveItem`.
fn describe_ops(ops: &[Value]) -> String {
    let mut counts: IndexMap<String, usize> = IndexMap::new();
    for o in ops {
        *counts.entry(op_name(o)).or_insert(0) += 1;
    }
    counts
        .iter()
        .map(|(k, n)| {
            if *n > 1 {
                format!("{k} ×{n}")
            } else {
                k.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Debug, Clone)]
struct Lock {
    actor: Actor,
    expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockInfo {
    pub item: String,
    pub actor: Actor,
    pub expires_at: i64,
}

/// A successful `apply`.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    pub touched: Touched,
    /// Absent for an empty batch.
    pub entry_id: Option<String>,
    /// The project revision after the batch.
    pub rev: u64,
    /// The ops as applied, recorded and broadcast: with the ids the core made for those sent without one.
    pub ops: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UndoResult {
    pub undone: usize,
    pub conflicts: Vec<String>,
}

/// An item with its track, from [`ProjectService::find_item`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FoundItem {
    pub item: Item,
    pub track: TrackRef,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrackRef {
    pub id: String,
    pub kind: TrackKind,
    pub name: String,
}

type Now = Arc<dyn Fn() -> i64 + Send + Sync>;
/// item id -> (track index, item index) of one sequence.
type ItemIndex = HashMap<String, (usize, usize)>;

pub struct ServiceOpts {
    /// Clock for lock expiry (ms); default the system clock.
    pub now: Option<Now>,
    pub save_delay: Duration,
    /// The prebuilt scene runtime (P6), for frame previews and scene pages.
    pub scene_runtime: PathBuf,
}

impl ServiceOpts {
    pub fn new(scene_runtime: PathBuf) -> Self {
        ServiceOpts {
            now: None,
            save_delay: SAVE_DELAY,
            scene_runtime,
        }
    }
}

#[derive(Default)]
struct Inner {
    dir: Option<PathBuf>,
    state: Option<Arc<State>>,
    /// The timeline a person looks at (`timelines.rs`); it may be gone since: [`ProjectService::open_sequence`].
    open_seq: Option<String>,
    history: History,
    locks: IndexMap<String, Lock>,
    rev: u64,
    dirty_seqs: IndexSet<String>,
    dirty_project: bool,
    /// History log lines taken from `history` but not yet appended to history/history.jsonl.
    pending_history: Vec<HistoryRecord>,
    /// What a save that was cut off holds and the project's files do not yet ([`LoadedProject::unsaved`]): goes with the first
    /// edit. Not before: an opening alone writes nothing, and another OVS may have ended that save and gone on.
    owed: (Vec<String>, Vec<HistoryRecord>),
    /// A save is waiting for its time (the delay after an edit, or the longer one after a save that failed).
    timer: bool,
    /// The newest revision that is on the disk, and why the last save failed when it did.
    saved_rev: u64,
    save_problem: Option<SaveProblem>,
    /// sequence id -> item id -> (track index, item index); dropped for every sequence a batch dirties.
    index: HashMap<String, Arc<ItemIndex>>,
    /// Runs begun by this core (in progress, not interrupted).
    runs_here: std::collections::HashSet<String>,
    /// When each run of this core began (ms), for how long an agent has been at it.
    run_began: HashMap<String, i64>,
    /// The agent session each run of this core belongs to, when it said.
    run_session: HashMap<String, String>,
    /// The user pressed Stop: agents may not edit until they let them again.
    stopped: Option<Stopped>,
    /// Damaged files put back as the project was opened, until the user has read it.
    restored: Vec<ovs_project::Restored>,
}

/// How long the folder of an export may take to answer. A sleeping disk that needs longer is awake for the next try.
const FOLDER_WAIT: Duration = Duration::from_secs(5);

/// What a disk says, or `TimedOut` when it says nothing for `limit`: Windows waits much longer than that for a network
/// drive that is gone. The question itself cannot be taken back; its thread ends when Windows gives up. Blocking.
pub fn answered_within<T: Send + 'static>(
    limit: Duration,
    ask: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> std::io::Result<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("disk-question".into())
        .spawn(move || {
            let _ = tx.send(ask());
        })?;
    rx.recv_timeout(limit).unwrap_or_else(|_| {
        Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "it does not answer",
        ))
    })
}

/// Render options (spec 2026-12-12-render-dialog): the output's short side (`None`: the preset's size) and quality, and
/// the part of the video to render (`None`: all of it).
#[derive(Debug, Clone, Copy, Default)]
pub struct RenderOpts {
    pub size: Option<u32>,
    pub quality: ovs_render::Quality,
    pub range: Option<RenderRange>,
    /// The file's name gets the part's times (`ovs_render::part_file`), for a name whose giver did not choose it as
    /// one of a part.
    pub name_part: bool,
    /// What it is saved as, and whether the background stays transparent (stage 6 of the pro editor).
    pub format: ovs_render::Format,
    pub alpha: bool,
    /// Its captions also as a file beside it, with the times of the part that is rendered.
    pub subtitles: bool,
}

/// Where a waiting job goes: among those of its kind, or right before another in its lane (`None`: last).
pub enum MoveTo {
    Place(usize),
    Before(Option<String>),
}

/// Frames `[in, out)` of a sequence, as the API and the render journal write a part of a video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RenderRange {
    pub r#in: i64,
    pub out: i64,
}

pub struct ProjectService {
    inner: Mutex<Inner>,
    jobs: Jobs,
    bus: EventBus,
    /// Serializes saves (FIFO) so history lines are appended in order.
    save_lock: tokio::sync::Mutex<()>,
    /// Serializes update_asset (read the asset, then write it back), so two media jobs finishing together do not
    /// overwrite each other's result (thumbnails and waveform of one video).
    asset_update: Mutex<()>,
    now: Now,
    save_delay: Duration,
    scene_runtime: PathBuf,
    /// The effect rig frame previews share: one browser for a project's frames, closed when idle.
    frame_rig: Arc<ovs_render::effects::FrameRig>,
    old_colours: crate::proxy_colour::OldColours,
    me: Weak<ProjectService>,
}

fn active_locks(locks: &mut IndexMap<String, Lock>, now: i64) -> HashMap<String, Actor> {
    locks.retain(|_, l| l.expires_at > now);
    locks
        .iter()
        .map(|(k, l)| (k.clone(), l.actor.clone()))
        .collect()
}

/// The core's own edits (media jobs filling in an asset) are never held by agent work.
fn is_system(a: &Actor) -> bool {
    a.kind == ActorKind::Agent && a.name == system_actor().name
}

/// Comment ops: the user steers a working agent with comments, so they always go through.
fn only_comments(ops: &[Value]) -> bool {
    ops.iter().all(|o| {
        matches!(
            o["op"].as_str(),
            Some("addComment" | "setComment" | "removeComment")
        )
    })
}

fn editing_of(g: &Inner, now: i64) -> Vec<Editing> {
    g.history
        .runs()
        .iter()
        .filter(|r| {
            r.ended_at.is_none() && r.actor.kind == ActorKind::Agent && g.runs_here.contains(&r.id)
        })
        .map(|r| Editing {
            actor: r.actor.name.clone(),
            run_id: r.id.clone(),
            description: r.description.clone(),
            since_sec: g
                .run_began
                .get(&r.id)
                .map(|t| ((now - t) as f64 / 1000.0).max(0.0))
                .unwrap_or(0.0),
            side: r.side,
        })
        .collect()
}

fn stopped_err() -> ApiError {
    ApiError::new(axum::http::StatusCode::CONFLICT, "Stopped", STOPPED_TEXT)
}

/// Who may change the project now: a person waits while an agent works; an agent waits after Stop.
fn check_agent_work(g: &Inner, actor: &Actor, ops: Option<&[Value]>, now: i64) -> ApiResult<()> {
    if is_system(actor) {
        return Ok(());
    }
    match actor.kind {
        ActorKind::Agent if g.stopped.is_some() => Err(stopped_err()),
        ActorKind::Human if !ops.is_some_and(only_comments) => match editing_of(g, now).first() {
            Some(e) => Err(ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "AgentWorking",
                format!(
                    "{} is editing ({}). Wait, or press Stop.",
                    e.actor, e.description
                ),
            )),
            None => Ok(()),
        },
        _ => Ok(()),
    }
}

/// Whether `dir` is the open project.
fn is_open(g: &Inner, dir: &Path) -> bool {
    (g.dir.as_deref()).is_some_and(|open| crate::recording::same_folder(dir, open))
}

/// The project work was asked in is not the open one: 409 `ProjectChanged` ([`crate::landing`] keeps what was made).
fn not_open() -> ApiError {
    crate::recording::project_changed("Another project is open now.")
}

/// `run_id` must be an open run of `actor` (when given).
fn check_run(g: &Inner, run_id: Option<&str>, actor: &Actor) -> ApiResult<()> {
    if let Some(run_id) = run_id {
        let Some(run) = g.history.runs().iter().find(|r| r.id == run_id) else {
            return Err(ApiError::not_found(format!("run {run_id} not found")));
        };
        let conflict = |m: String| ApiError::new(axum::http::StatusCode::CONFLICT, "Invalid", m);
        if run.ended_at.is_some() {
            return Err(conflict(format!("run {run_id} has ended")));
        }
        if !same_actor(&run.actor, actor) {
            return Err(conflict(format!(
                "run {run_id} belongs to {} {}",
                kind_str(run.actor.kind),
                run.actor.name
            )));
        }
    }
    Ok(())
}

fn same_actor(a: &Actor, b: &Actor) -> bool {
    a.kind == b.kind && a.name == b.name
}

fn kind_str(k: ActorKind) -> &'static str {
    match k {
        ActorKind::Human => "human",
        ActorKind::Agent => "agent",
    }
}

fn history_err(e: HistoryError) -> ApiError {
    match e {
        HistoryError::RunNotFound(id) => ApiError::not_found(format!("run {id} not found")),
        HistoryError::EntryNotFound(id) => ApiError::not_found(format!("entry {id} not found")),
        HistoryError::Op(o) => ApiError::from_op(o),
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

/// What a render of `state` is made as: its size, format and quality.
fn made_as(state: &State, preset_id: &str, opts: &RenderOpts) -> ApiResult<ovs_render::Preset> {
    let Some(base) = ovs_render::preset(preset_id) else {
        let ids: Vec<&str> = ovs_render::PRESETS.iter().map(|p| p.id).collect();
        return Err(ApiError::invalid(format!(
            "unknown preset {preset_id} (use {})",
            ids.join(", ")
        )));
    };
    let (pw, ph) = (
        state.project.width.max(1) as u32,
        state.project.height.max(1) as u32,
    );
    let saved = ovs_render::saved_as(base, opts.format, opts.alpha);
    Ok(ovs_render::sized(&saved, opts.size, pw, ph, opts.quality))
}

/// Reads the project in `abs` ([`ProjectService::open`] says what its refusals are).
async fn read_project(abs: &Path) -> ApiResult<LoadedProject> {
    let d = abs.to_path_buf();
    read(abs, blocking(move || Store::new(d).open()).await?)
}

/// The project in `dir` as it is on disk; nothing is written there. Blocking.
pub(crate) fn read_project_file(dir: &Path) -> ApiResult<State> {
    Ok(read(dir, Store::new(dir).load())?.state)
}

fn read(abs: &Path, got: Result<LoadedProject, StoreError>) -> ApiResult<LoadedProject> {
    match got {
        Ok(l) => Ok(l),
        Err(StoreError::Io { path, source })
            if source.kind() == std::io::ErrorKind::NotFound
                && path == abs.join("project.json") =>
        {
            Err(ApiError::not_found(format!(
                "no project at {}",
                abs.display()
            )))
        }
        Err(e @ StoreError::Newer { .. }) => Err(ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "ProjectNewer",
            e.to_string(),
        )),
        Err(e @ StoreError::Damaged { .. }) => {
            let message = e.to_string();
            let StoreError::Damaged { path, .. } = e else {
                unreachable!()
            };
            Err(
                ApiError::new(axum::http::StatusCode::CONFLICT, "ProjectDamaged", message)
                    .with_fields(json!({ "file": path })),
            )
        }
        Err(e) => Err(ApiError::internal(e.to_string())),
    }
}

/// Whether the open project has edits (or history lines) that are not written yet.
fn has_unsaved(g: &mut Inner) -> bool {
    let more = g.history.drain();
    g.pending_history.extend(more);
    g.dir.is_some()
        && (g.dirty_project || !g.dirty_seqs.is_empty() || !g.pending_history.is_empty())
}

/// How often opening or closing a project writes what came in meanwhile and looks again. After that it does the last
/// write with the project held.
const TURNS: u32 = 4;

/// Edits taken out of the open project to be written.
struct Unsaved {
    dir: PathBuf,
    state: Arc<State>,
    rev: u64,
    seqs: Vec<String>,
    proj: bool,
    lines: Vec<HistoryRecord>,
}

impl Unsaved {
    /// Blocking.
    fn write(&self) -> Result<(), StoreError> {
        folder_there(&self.dir)?;
        let store = Store::new(&self.dir);
        if self.proj || !self.seqs.is_empty() {
            return store.save_with(&self.state, &self.seqs, &self.lines);
        }
        store.append_history(&self.lines)
    }
}

/// The open project's edits that are not written yet; none are left in `g`.
fn take_unsaved(g: &mut Inner) -> Option<Unsaved> {
    let (dir, state) = (g.dir.clone()?, g.state.clone()?);
    if !has_unsaved(g) {
        return None;
    }
    let (owed, mut lines) = std::mem::take(&mut g.owed);
    let proj = std::mem::take(&mut g.dirty_project) || !owed.is_empty() || !lines.is_empty();
    lines.append(&mut g.pending_history);
    g.dirty_seqs.extend(owed);
    Some(Unsaved {
        dir,
        state,
        rev: g.rev,
        seqs: std::mem::take(&mut g.dirty_seqs).into_iter().collect(),
        proj,
        lines,
    })
}

impl ProjectService {
    pub fn new(bus: EventBus, opts: ServiceOpts) -> Arc<Self> {
        let now = opts.now.unwrap_or_else(|| Arc::new(crate::jobs::now_ms));
        Arc::new_cyclic(|me| ProjectService {
            inner: Mutex::new(Inner::default()),
            jobs: Jobs::new(Some(bus.clone())),
            bus,
            save_lock: tokio::sync::Mutex::new(()),
            asset_update: Mutex::new(()),
            now,
            save_delay: opts.save_delay,
            scene_runtime: opts.scene_runtime,
            frame_rig: ovs_render::effects::FrameRig::shared(),
            old_colours: Default::default(),
            me: me.clone(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    pub fn bus(&self) -> &EventBus {
        &self.bus
    }

    pub fn scene_runtime(&self) -> &Path {
        &self.scene_runtime
    }

    /// Broadcasts an event to WS clients.
    pub fn emit(&self, e: &CoreEvent) {
        self.bus.emit(e);
    }

    pub fn dir(&self) -> Option<PathBuf> {
        self.lock().dir.clone()
    }

    pub fn rev(&self) -> u64 {
        self.lock().rev
    }

    /// The open project (folder and a state snapshot), or 400 NoProject.
    pub fn require(&self) -> ApiResult<(PathBuf, Arc<State>)> {
        let g = self.lock();
        match (&g.dir, &g.state) {
            (Some(d), Some(s)) => Ok((d.clone(), s.clone())),
            _ => Err(ApiError::no_project()),
        }
    }

    /// [`require`](Self::require) for work asked in the project `dir`: 409 `ProjectChanged` when that is not the open one.
    pub fn require_in(&self, dir: &Path) -> ApiResult<(PathBuf, Arc<State>)> {
        let g = self.lock();
        match (&g.dir, &g.state) {
            (Some(d), Some(s)) if is_open(&g, dir) => Ok((d.clone(), s.clone())),
            _ => Err(not_open()),
        }
    }

    /// The timeline that is open: what everything works on that names none. The main one while none was opened, or
    /// when that one is gone.
    pub fn open_sequence(&self) -> ApiResult<String> {
        let g = self.lock();
        let state = g.state.as_ref().ok_or_else(ApiError::no_project)?;
        Ok(match &g.open_seq {
            Some(id) if state.sequences.contains_key(id) => id.clone(),
            _ => state.project.main_sequence.clone(),
        })
    }

    /// Opens timeline `id` in every window, and remembers it with the project. No edit: undo does not know of it.
    pub fn open_timeline(&self, id: &str) -> ApiResult<()> {
        let mut g = self.lock();
        let (Some(dir), Some(state)) = (g.dir.clone(), g.state.clone()) else {
            return Err(ApiError::no_project());
        };
        if !state.sequences.contains_key(id) {
            return Err(ApiError::not_found(format!("timeline {id} not found")));
        }
        if g.open_seq.as_deref() == Some(id) {
            return Ok(());
        }
        g.open_seq = Some(id.to_string());
        // A few bytes, in the order they were opened in.
        crate::timelines::remember(&dir, id);
        self.bus.emit(&CoreEvent::Timeline {
            sequence: id.to_string(),
        });
        Ok(())
    }

    /// What a person takes back or does again is shown: when it is all in other timelines, the first of them opens; one
    /// that comes back opens in any case.
    fn show_changed(&self, ops: &[Value]) {
        let Ok(open) = self.open_sequence() else {
            return;
        };
        let back = (ops.iter())
            .filter(|o| o["op"] == "addSequence")
            .find_map(|o| o["sequence"]["id"].as_str());
        // An op names its timeline, `restoreItems` one for each item.
        let mut about = (ops.iter()).flat_map(|o| {
            let items = o["items"].as_array().into_iter().flatten();
            std::iter::once(o).chain(items)
        });
        let of = |o: &Value| o["sequence"].as_str().map(str::to_string);
        let show = match back {
            Some(id) => Some(id.to_string()),
            None if about.clone().filter_map(of).any(|s| s == open) => None,
            None => about.find_map(of),
        };
        if let Some(id) = show {
            // One that is gone (its making was undone) leaves the main one open.
            let _ = self.open_timeline(&id);
        }
    }

    /// The timeline item `id` lies in (an item's id is unique in a project).
    pub fn sequence_of(&self, id: &str) -> ApiResult<String> {
        let (_, state) = self.require()?;
        let holds = |s: &&ovs_project::Sequence| {
            s.tracks
                .iter()
                .any(|t| t.items.iter().any(|i| i.id() == id))
        };
        let found = state.sequences.values().find(holds);
        Ok(match found {
            Some(s) => s.id.clone(),
            None => self.open_sequence()?,
        })
    }

    /// Like [`require`](Self::require), with the revision of that snapshot.
    pub fn snapshot(&self) -> ApiResult<(PathBuf, Arc<State>, u64)> {
        let g = self.lock();
        match (&g.dir, &g.state) {
            (Some(d), Some(s)) => Ok((d.clone(), s.clone(), g.rev)),
            _ => Err(ApiError::no_project()),
        }
    }

    /// Whether the open project's edits have reached its folder.
    pub fn saved(&self) -> Saved {
        let g = self.lock();
        Saved {
            saved_rev: g.saved_rev,
            save_problem: g.save_problem.clone(),
        }
    }

    /// Opens the project in `dir`. A project or sequence file a power cut emptied is put back from the history
    /// ([`Store::open`]; [`restored`](Self::restored) says so); one that cannot be is 409 `ProjectDamaged` with its
    /// `file`, and nothing is written. One saved by a later OVS is 409 `ProjectNewer`.
    pub async fn open(&self, dir: &Path) -> ApiResult<()> {
        let abs = resolve(Path::new("."), dir);
        // The damaged files put back, by whichever turn of the loop read them first.
        let mut restored = Vec::new();
        for turn in 1.. {
            // Write pending changes first: reopening the same folder must see them.
            self.flush().await?;
            let mut loaded = read_project(&abs).await?;
            let d = abs.clone();
            let open_seq = blocking(move || crate::timelines::remembered(&d)).await?;
            restored.append(&mut loaded.restored);
            // No save under way: one that failed now could not keep what it took any more.
            let _turn = self.save_lock.lock().await;
            let mut g = self.lock();
            // An edit of the project that is open (an agent's, a job's result) that came in meanwhile: written first.
            if has_unsaved(&mut g) {
                if turn < TURNS {
                    continue;
                }
                let same = g.dir.as_deref() == Some(abs.as_path());
                self.write_now(&mut g)?;
                if same {
                    loaded = read(&abs, Store::new(&abs).open())?;
                    restored.append(&mut loaded.restored);
                }
            }
            g.restored = restored;
            self.jobs.project_is(Some(&abs));
            g.dir = Some(abs);
            g.state = Some(Arc::new(loaded.state));
            g.open_seq = open_seq;
            g.rev += 1; // a different project state: bump so no client mistakes it for the previous one
            g.history = loaded.history;
            // Runs of this core belong to the project they were begun in: one left there was cut short, not in progress.
            g.runs_here.clear();
            g.run_session.clear();
            g.run_began.clear();
            self.agent_work_changed(&g);
            g.locks.clear();
            g.index.clear();
            g.dirty_seqs.clear();
            g.dirty_project = false;
            g.pending_history.clear();
            g.owed = loaded.unsaved;
            g.saved_rev = g.rev;
            g.save_problem = None;
            let rev = g.rev;
            self.bus.emit(&CoreEvent::Project { rev });
            self.bus.emit(&CoreEvent::History {
                entries: None,
                runs: None,
            });
            break;
        }
        // Speed caches earlier sessions left (the newest and the files the project's clips use stay).
        if let Some(me) = self.me.upgrade() {
            tokio::spawn(async move { crate::speed_routes::prune_caches(&me).await });
        }
        Ok(())
    }

    /// The damaged files put back when the open project was opened, until [`seen_restored`](Self::seen_restored).
    pub fn restored(&self) -> Vec<ovs_project::Restored> {
        self.lock().restored.clone()
    }

    pub fn seen_restored(&self) {
        self.lock().restored.clear();
    }

    /// Closes the open project (the welcome screen): its pending changes are written first (a failed write keeps it
    /// open), then nothing is open. False when nothing was. Jobs are not touched: callers decide what may still run.
    pub async fn close_project(&self) -> ApiResult<bool> {
        for turn in 1.. {
            self.flush().await?;
            let _turn = self.save_lock.lock().await;
            let mut g = self.lock();
            if g.dir.is_none() {
                return Ok(false);
            }
            // An edit (or a run's history line) that came in during the write: write again before closing.
            if has_unsaved(&mut g) {
                if turn < TURNS {
                    continue;
                }
                self.write_now(&mut g)?;
            }
            self.jobs.project_is(None);
            g.dir = None;
            g.state = None;
            g.owed = Default::default();
            g.open_seq = None;
            g.restored.clear();
            g.rev += 1;
            g.saved_rev = g.rev;
            g.save_problem = None;
            g.history = History::default();
            g.runs_here.clear();
            g.run_session.clear();
            g.run_began.clear();
            g.locks.clear();
            g.index.clear();
            self.agent_work_changed(&g);
            let rev = g.rev;
            self.bus.emit(&CoreEvent::Project { rev });
            self.bus.emit(&CoreEvent::History {
                entries: None,
                runs: None,
            });
            return Ok(true);
        }
        unreachable!("the last turn waits for nobody")
    }

    pub async fn create(&self, dir: &Path, name: &str, opts: CreateProjectOpts) -> ApiResult<()> {
        let abs = resolve(Path::new("."), dir);
        if tokio::fs::try_exists(abs.join("project.json"))
            .await
            .unwrap_or(false)
        {
            return Err(ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "Exists",
                format!("a project already exists at {}", abs.display()),
            ));
        }
        let (d, n) = (abs.clone(), name.to_string());
        blocking(move || Store::new(d).init(&n, opts))
            .await?
            .map_err(|e| ApiError::internal(e.to_string()))?;
        self.open(&abs).await
    }

    /// Applies a batch of wire ops (all-or-nothing), records it in history, schedules a save and broadcasts.
    /// Op-level failures are 409 with the op's code.
    pub fn apply(
        &self,
        ops: &[Value],
        actor: &Actor,
        run_id: Option<&str>,
        description: Option<&str>,
        client_batch_id: Option<&str>,
    ) -> ApiResult<Applied> {
        self.apply_to(None, ops, actor, run_id, description, client_batch_id)
    }

    /// [`apply`](Self::apply), only while `into` is the open project (checked under the same lock as the edit): else
    /// 409 `ProjectChanged`. For work begun in one project that ends later, when another may be open.
    pub fn apply_in(
        &self,
        into: &Path,
        ops: &[Value],
        actor: &Actor,
        run_id: Option<&str>,
        description: Option<&str>,
    ) -> ApiResult<Applied> {
        self.apply_to(Some(into), ops, actor, run_id, description, None)
    }

    fn apply_to(
        &self,
        into: Option<&Path>,
        ops: &[Value],
        actor: &Actor,
        run_id: Option<&str>,
        description: Option<&str>,
        client_batch_id: Option<&str>,
    ) -> ApiResult<Applied> {
        let now = (self.now)();
        let mut g = self.lock();
        if into.is_some_and(|into| !is_open(&g, into)) {
            return Err(not_open());
        }
        if g.state.is_none() || g.dir.is_none() {
            return Err(ApiError::no_project());
        }
        check_run(&g, run_id, actor)?;
        // After the run checks, so a wrong run still says so.
        // Only Stop is checked here: a person's hold is on their direct edits (`may_edit`), so jobs they started
        // still land while an agent works.
        if actor.kind == ActorKind::Agent && !is_system(actor) && g.stopped.is_some() {
            return Err(stopped_err());
        }
        // Ids the engine would make are made here, once: what is recorded and broadcast carries them, so the studio
        // replaying the event (and a redo) makes the same items.
        let filled = ovs_project::with_ids(ops);
        let ops = filled.as_slice();
        let locks = active_locks(&mut g.locks, now);
        let st = Arc::make_mut(g.state.as_mut().expect("checked"));
        let r = apply_json(
            st,
            actor,
            ops,
            ApplyOpts {
                locks: Some(&locks),
            },
        )
        .map_err(ApiError::from_op)?;
        if ops.is_empty() {
            return Ok(Applied {
                touched: r.touched,
                entry_id: None,
                rev: g.rev,
                ops: Vec::new(),
            });
        }
        let entry = g
            .history
            .record(NewEntry {
                actor: actor.clone(),
                run_id: run_id.map(str::to_string),
                description: description
                    .map(str::to_string)
                    .unwrap_or_else(|| describe_ops(ops)),
                ops: ops.to_vec(),
                inverse: r
                    .inverse
                    .iter()
                    .map(|o| serde_json::to_value(o).unwrap_or(Value::Null))
                    .collect(),
                touched: r.touched.clone(),
                undo_of: None,
            })
            .map_err(history_err)?;
        self.commit(&mut g, &r.dirty_sequences);
        let rev = g.rev;
        self.bus.emit(&CoreEvent::Ops {
            actor: actor.clone(),
            ops: ops.to_vec(),
            touched: r.touched.clone(),
            client_batch_id: client_batch_id.map(str::to_string),
            rev,
        });
        self.bus.emit(&CoreEvent::History {
            entries: Some(vec![summarize(&entry)]),
            runs: None,
        });
        self.emit_comments(ops);
        Ok(Applied {
            touched: r.touched,
            entry_id: Some(entry.id),
            rev,
            ops: filled,
        })
    }

    fn commit(&self, g: &mut Inner, dirty: &[String]) {
        g.rev += 1;
        for id in dirty {
            g.dirty_seqs.insert(id.clone());
            g.index.remove(id);
        }
        g.dirty_project = true;
        self.schedule_save(g);
    }

    fn emit_comments(&self, ops: &[Value]) {
        let mut seqs: IndexSet<String> = IndexSet::new();
        for op in ops {
            let name = op.get("op").and_then(Value::as_str).unwrap_or_default();
            if matches!(name, "addComment" | "setComment" | "removeComment")
                && let Some(s) = op.get("sequence").and_then(Value::as_str)
            {
                seqs.insert(s.to_string());
            }
        }
        for sequence in seqs {
            self.bus.emit(&CoreEvent::Comments { sequence });
        }
    }

    pub fn begin_run(&self, actor: &Actor, description: &str) -> ApiResult<Run> {
        self.begin_run_checked(actor, description, true, None, None)
    }

    /// [`Self::begin_run`] of an agent that says where it is (`side`) and which of its sessions this is.
    pub fn begin_run_of(
        &self,
        actor: &Actor,
        description: &str,
        side: Option<RunSide>,
        session: Option<&str>,
    ) -> ApiResult<Run> {
        self.begin_run_checked(actor, description, true, side, session)
    }

    /// An agent's session has gone: its open runs end. What they did stays, each run one undo step.
    pub fn end_runs_of(&self, session: &str) {
        self.end_open_runs(|g, e| g.run_session.get(&e.run_id).is_some_and(|s| s == session));
    }

    /// The user stopped the agents on one side: their open runs end, kept as in [`Self::end_runs_of`].
    pub fn end_runs_on(&self, side: RunSide) {
        self.end_open_runs(|_, e| e.side == Some(side));
    }

    fn end_open_runs(&self, which: impl Fn(&Inner, &Editing) -> bool) {
        let open: Vec<String> = {
            let g = self.lock();
            editing_of(&g, (self.now)())
                .into_iter()
                .filter(|e| which(&g, e))
                .map(|e| e.run_id)
                .collect()
        };
        for id in open {
            let _ = self.end_run(&id);
        }
    }

    /// A run for the result of work the user started (a recording being saved): like [`Self::begin_run`] without the
    /// holds on direct edits (a person's while an agent works, an agent's after Stop). The caller picks the actor.
    pub fn begin_job_run(&self, actor: &Actor, description: &str) -> ApiResult<Run> {
        self.begin_run_checked(actor, description, false, None, None)
    }

    fn begin_run_checked(
        &self,
        actor: &Actor,
        description: &str,
        held: bool,
        side: Option<RunSide>,
        session: Option<&str>,
    ) -> ApiResult<Run> {
        let mut g = self.lock();
        if g.state.is_none() {
            return Err(ApiError::no_project());
        }
        if held {
            check_agent_work(&g, actor, None, (self.now)())?;
        }
        let run = g.history.begin_run_of(actor, description, side);
        g.runs_here.insert(run.id.clone());
        if let Some(s) = session {
            g.run_session.insert(run.id.clone(), s.to_string());
        }
        let now = (self.now)();
        g.run_began.insert(run.id.clone(), now);
        self.history_changed(&mut g, vec![], vec![run.clone()]);
        self.agent_work_changed(&g);
        Ok(run)
    }

    /// Whether `actor` may make a direct edit now (`ops`, when known, lets comments through): a person waits while
    /// an agent works (`AgentWorking`); an agent waits after Stop (`Stopped`). Routes call it for edits a person or
    /// agent asks for directly; results of jobs are applied without the person's hold.
    /// `run_id`, when given, is checked first, so a wrong run still says so.
    pub fn may_edit(
        &self,
        actor: &Actor,
        ops: Option<&[Value]>,
        run_id: Option<&str>,
    ) -> ApiResult<()> {
        let g = self.lock();
        check_run(&g, run_id, actor)?;
        check_agent_work(&g, actor, ops, (self.now)())
    }

    /// After Stop, an agent may not start work on the project (`Stopped`); people and the core may.
    pub fn check_stopped(&self, actor: &Actor) -> ApiResult<()> {
        let g = self.lock();
        if actor.kind == ActorKind::Agent && !is_system(actor) && g.stopped.is_some() {
            return Err(stopped_err());
        }
        Ok(())
    }

    /// Agents at work now, and whether the user has stopped them.
    pub fn agent_work(&self) -> AgentWork {
        let g = self.lock();
        AgentWork {
            editing: editing_of(&g, (self.now)()),
            stopped: g.stopped.clone(),
        }
    }

    fn agent_work_changed(&self, g: &Inner) {
        self.bus.emit(&CoreEvent::AgentWork {
            editing: editing_of(g, (self.now)()),
            stopped: g.stopped.clone(),
        });
    }

    /// Stop: ends every agent run of this core and holds agents until [`Self::resume_agents`].
    pub fn stop_agents(&self, by: &str) -> ApiResult<Stopped> {
        let now = (self.now)();
        // Stopped first, under the same lock as the list: nothing an agent begins after this point gets through.
        let s = {
            let mut g = self.lock();
            let s = Stopped {
                by: by.to_string(),
                at: now,
                runs: editing_of(&g, now).into_iter().map(|e| e.run_id).collect(),
            };
            g.stopped = Some(s.clone());
            s
        };
        // Every run is ended even if one cannot be (the rest of Stop must still happen).
        for id in &s.runs {
            let _ = self.end_run(id);
        }
        let g = self.lock();
        self.agent_work_changed(&g);
        Ok(s)
    }

    /// Lets agents edit again after Stop.
    pub fn resume_agents(&self) {
        let mut g = self.lock();
        if g.stopped.take().is_some() {
            self.agent_work_changed(&g);
        }
    }

    /// `run_id` when it names a run that is still open; else `None` (work that outlived its run lands outside it).
    pub fn open_run(&self, run_id: Option<&str>) -> Option<String> {
        let id = run_id?;
        let g = self.lock();
        g.history
            .runs()
            .iter()
            .find(|r| r.id == id && r.ended_at.is_none())
            .map(|r| r.id.clone())
    }

    pub fn end_run(&self, run_id: &str) -> ApiResult<Run> {
        let mut g = self.lock();
        if g.state.is_none() {
            return Err(ApiError::no_project());
        }
        g.history
            .end_run(run_id)
            .map_err(|_| ApiError::not_found(format!("run {run_id} not found")))?;
        let run = g
            .history
            .runs()
            .iter()
            .find(|r| r.id == run_id)
            .cloned()
            .ok_or_else(|| ApiError::not_found(format!("run {run_id} not found")))?;
        self.history_changed(&mut g, vec![], vec![run.clone()]);
        self.agent_work_changed(&g);
        Ok(run)
    }

    fn history_changed(&self, g: &mut Inner, entries: Vec<EntrySummary>, runs: Vec<Run>) {
        self.schedule_save(g);
        self.bus.emit(&CoreEvent::History {
            entries: (!entries.is_empty()).then_some(entries),
            runs: (!runs.is_empty()).then_some(runs),
        });
    }

    /// Undoes a run or entry. With conflicts and no `force`, nothing is applied. Otherwise the non-conflicting part
    /// is applied as a new entry `Undo: <description>` with `undoOf` set.
    pub fn undo(&self, target: &UndoTarget, force: bool, actor: &Actor) -> ApiResult<UndoResult> {
        let now = (self.now)();
        let mut g = self.lock();
        if g.state.is_none() {
            return Err(ApiError::no_project());
        }
        check_agent_work(&g, actor, None, now)?;
        g.history.target_description(target).map_err(history_err)?;
        let locks = active_locks(&mut g.locks, now);
        let inner = &mut *g;
        let st = Arc::make_mut(inner.state.as_mut().expect("checked"));
        let out = inner
            .history
            .undo(
                st,
                target,
                force,
                actor,
                ApplyOpts {
                    locks: Some(&locks),
                },
            )
            .map_err(history_err)?;
        if !out.conflicts.is_empty() && !force {
            return Ok(UndoResult {
                undone: 0,
                conflicts: out.conflicts,
            });
        }
        if let Some(r) = &out.result {
            self.commit(inner, &r.dirty_sequences);
            self.bus.emit(&CoreEvent::Ops {
                actor: actor.clone(),
                ops: out.ops.clone(),
                touched: r.touched.clone(),
                client_batch_id: None,
                rev: inner.rev,
            });
            self.emit_comments(&out.ops);
        }
        self.history_changed(inner, out.changed, vec![]);
        drop(g);
        if actor.kind == ActorKind::Human {
            self.show_changed(&out.ops);
        }
        Ok(UndoResult {
            undone: out.undone,
            conflicts: out.conflicts,
        })
    }

    /// Full history (`HistoryJson`) as JSON.
    pub fn history_json(&self) -> ApiResult<Value> {
        let g = self.lock();
        if g.state.is_none() {
            return Err(ApiError::no_project());
        }
        Ok(serde_json::to_value(g.history.to_json()).unwrap_or(Value::Null))
    }

    /// I6: entry summaries and runs.
    pub fn history_summary(&self) -> ApiResult<Value> {
        let g = self.lock();
        if g.state.is_none() {
            return Err(ApiError::no_project());
        }
        Ok(json!({ "entries": g.history.summaries(), "runs": g.history.runs() }))
    }

    fn locked_err(item: &str, held: &Actor) -> ApiError {
        ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "Locked",
            format!(
                "item {item} is locked by {} {}",
                kind_str(held.kind),
                held.name
            ),
        )
        .with_item(Some(item.to_string()))
    }

    /// Takes or renews a lock; locks expire LOCK_TTL_MS after the last renewal.
    pub fn lock_item(&self, item: &str, actor: &Actor) -> ApiResult<LockInfo> {
        let now = (self.now)();
        let mut g = self.lock();
        if g.state.is_none() {
            return Err(ApiError::no_project());
        }
        if let Some(held) = g.locks.get(item)
            && held.expires_at > now
            && !same_actor(&held.actor, actor)
        {
            return Err(Self::locked_err(item, &held.actor));
        }
        let lock = Lock {
            actor: actor.clone(),
            expires_at: now + LOCK_TTL_MS,
        };
        g.locks.insert(item.to_string(), lock.clone());
        Ok(LockInfo {
            item: item.to_string(),
            actor: lock.actor,
            expires_at: lock.expires_at,
        })
    }

    pub fn unlock_item(&self, item: &str, actor: &Actor) -> ApiResult<()> {
        let now = (self.now)();
        let mut g = self.lock();
        if g.state.is_none() {
            return Err(ApiError::no_project());
        }
        let Some(held) = g.locks.get(item) else {
            return Ok(());
        };
        if held.expires_at > now && !same_actor(&held.actor, actor) {
            return Err(Self::locked_err(item, &held.actor));
        }
        g.locks.shift_remove(item);
        Ok(())
    }

    /// Unexpired locks (expired ones are dropped).
    pub fn list_locks(&self) -> Vec<LockInfo> {
        let now = (self.now)();
        let mut g = self.lock();
        active_locks(&mut g.locks, now);
        g.locks
            .iter()
            .map(|(item, l)| LockInfo {
                item: item.clone(),
                actor: l.actor.clone(),
                expires_at: l.expires_at,
            })
            .collect()
    }

    /// One item by id with its track. The id -> location index is built once per sequence and dropped whenever a
    /// batch touches that sequence, so a stale index is never consulted.
    pub fn find_item(&self, sequence_id: &str, item_id: &str) -> ApiResult<FoundItem> {
        let mut g = self.lock();
        let Some(state) = g.state.clone() else {
            return Err(ApiError::no_project());
        };
        let Some(seq) = state.sequences.get(sequence_id) else {
            return Err(ApiError::not_found(format!(
                "sequence {sequence_id} not found"
            )));
        };
        let idx = g
            .index
            .entry(sequence_id.to_string())
            .or_insert_with(|| {
                let mut m = HashMap::new();
                for (ti, t) in seq.tracks.iter().enumerate() {
                    for (ii, it) in t.items.iter().enumerate() {
                        m.insert(it.id().to_string(), (ti, ii));
                    }
                }
                Arc::new(m)
            })
            .clone();
        drop(g);
        let Some(&(ti, ii)) = idx.get(item_id) else {
            return Err(ApiError::not_found(format!(
                "item {item_id} not found in sequence {sequence_id}"
            )));
        };
        let track = &seq.tracks[ti];
        Ok(FoundItem {
            item: track.items[ii].clone(),
            track: TrackRef {
                id: track.id.clone(),
                kind: track.kind,
                name: track.name.clone(),
            },
        })
    }

    /// A sequence (as JSON, with `rev`) with only the items intersecting `[start, end)`.
    pub fn sequence(&self, id: &str, start: Option<i64>, end: Option<i64>) -> ApiResult<Value> {
        let (_, state, rev) = self.snapshot()?;
        let Some(seq) = state.sequences.get(id) else {
            return Err(ApiError::not_found(format!("sequence {id} not found")));
        };
        let lo = start.unwrap_or(0);
        let mut v = if lo == 0 && end.is_none() {
            serde_json::to_value(seq)
        } else {
            let hi = end.unwrap_or(i64::MAX);
            let mut s = ovs_project::Sequence {
                id: seq.id.clone(),
                name: seq.name.clone(),
                tracks: Vec::with_capacity(seq.tracks.len()),
                markers: seq.markers.clone(),
                comments: seq.comments.clone(),
                master_db: seq.master_db,
                size: seq.size,
            };
            for t in &seq.tracks {
                let shown = t.items.iter().filter(|it| it.start() < hi && it.end() > lo);
                s.tracks.push(t.with_items(shown.cloned().collect()));
            }
            serde_json::to_value(&s)
        }
        .map_err(|e| ApiError::internal(e.to_string()))?;
        if let Value::Object(m) = &mut v {
            m.insert("rev".into(), json!(rev));
        }
        Ok(v)
    }

    /// Applies a patch to an asset as the core itself, if the same project is still open and the asset exists. A null
    /// patch changes nothing (the asset is not the one the work was for any more).
    pub fn update_asset(
        &self,
        dir: &Path,
        asset_id: &str,
        patch: impl FnOnce(&ovs_project::Asset) -> Value,
    ) {
        let _one_at_a_time = self.asset_update.lock().unwrap_or_else(|e| e.into_inner());
        let (p, name) = {
            let g = self.lock();
            if g.dir.as_deref() != Some(dir) {
                return;
            }
            let Some(a) = g
                .state
                .as_ref()
                .and_then(|s| s.project.assets.get(asset_id))
            else {
                return;
            };
            let name = Path::new(&a.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            (patch(a), name)
        };
        if p.is_null() {
            return;
        }
        let op = json!({ "op": "setAsset", "asset": asset_id, "patch": p });
        let _ = self.apply_in(
            dir,
            &[op],
            &system_actor(),
            None,
            Some(&format!("Media ready: {name}")),
        );
    }

    /// The proxies with old colours that the preview asked for ([`crate::proxy_colour`]).
    pub(crate) fn old_colours(&self) -> &crate::proxy_colour::OldColours {
        &self.old_colours
    }

    /// Lets the frame previews' shared browser go now (`FrameRig::shut`): a core dropped without `close`.
    pub fn shut_frame_rig(&self) {
        self.frame_rig.shut();
    }

    /// One composited frame of `state` as pixels, about `width` wide (the colour tools read them).
    pub(crate) async fn frame_rgb(
        &self,
        project_dir: &Path,
        state: Arc<State>,
        sequence_id: &str,
        at: i64,
        width: i64,
    ) -> ApiResult<Vec<[u8; 3]>> {
        if !state.sequences.contains_key(sequence_id) {
            return Err(ApiError::not_found(format!(
                "sequence {sequence_id} not found"
            )));
        }
        crate::frame::render_frame_rgb(FrameReq {
            project_dir: project_dir.to_path_buf(),
            state,
            sequence_id: sequence_id.to_string(),
            at,
            width: Some(width),
            scene_runtime: self.scene_runtime.clone(),
            effect_rig: self.frame_rig.clone(),
        })
        .await
    }

    /// One composited frame of `state` as PNG bytes.
    pub(crate) async fn frame_png(
        &self,
        project_dir: PathBuf,
        state: Arc<State>,
        sequence_id: &str,
        at: i64,
    ) -> ApiResult<Vec<u8>> {
        render_frame(FrameReq {
            project_dir,
            state,
            sequence_id: sequence_id.to_string(),
            at,
            width: None,
            scene_runtime: self.scene_runtime.clone(),
            effect_rig: self.frame_rig.clone(),
        })
        .await
    }

    /// Frame `at` of a sequence of `state`, to draw.
    pub(crate) fn frame_of(&self, dir: &Path, state: Arc<State>, seq: &str, at: i64) -> FrameReq {
        FrameReq {
            project_dir: dir.to_path_buf(),
            state,
            sequence_id: seq.to_string(),
            at,
            width: None,
            scene_runtime: self.scene_runtime.clone(),
            effect_rig: self.frame_rig.clone(),
        }
    }

    /// One composited frame as PNG bytes.
    pub async fn frame(
        &self,
        sequence_id: &str,
        at: i64,
        width: Option<i64>,
    ) -> ApiResult<Vec<u8>> {
        let (dir, state) = self.require()?;
        if !state.sequences.contains_key(sequence_id) {
            return Err(ApiError::not_found(format!(
                "sequence {sequence_id} not found"
            )));
        }
        render_frame(FrameReq {
            project_dir: dir,
            state,
            sequence_id: sequence_id.to_string(),
            at,
            width,
            scene_runtime: self.scene_runtime.clone(),
            effect_rig: self.frame_rig.clone(),
        })
        .await
    }

    /// The frames `at` side by side on one JPEG ([`crate::frame_sheet`]).
    pub async fn frame_sheet(&self, sequence_id: &str, at: &[i64]) -> ApiResult<Vec<u8>> {
        let (dir, state) = self.require()?;
        if !state.sequences.contains_key(sequence_id) {
            return Err(ApiError::not_found(format!(
                "sequence {sequence_id} not found"
            )));
        }
        let of = FrameReq {
            project_dir: dir,
            state: state.shaped(sequence_id),
            sequence_id: sequence_id.to_string(),
            at: 0,
            width: None,
            scene_runtime: self.scene_runtime.clone(),
            effect_rig: self.frame_rig.clone(),
        };
        crate::frame_sheet::render_sheet(of, at).await
    }

    /// The folder an export goes to: made, and seen to be there, before the work and not when the video is done.
    /// Blocking, for `FOLDER_WAIT` at most.
    pub fn ready_folder(&self, out_file: &str) -> ApiResult<()> {
        let out = resolve(&self.require()?.0, out_file);
        let Some(folder) = out.parent().map(Path::to_path_buf) else {
            return Ok(());
        };
        let name = folder.display().to_string();
        answered_within(FOLDER_WAIT, move || {
            std::fs::create_dir_all(&folder)?;
            // Asked for: for the top of a drive or a share, the line above says yes without looking.
            std::fs::metadata(&folder).map(|_| ())
        })
        .map_err(|e| {
            let said = format!("the folder {name} cannot be made: {e}");
            if e.kind() == std::io::ErrorKind::NotFound {
                ApiError::not_found(said)
            } else {
                ApiError::invalid(said)
            }
        })
    }

    /// How large the picture of a render of this sequence with these options is.
    pub fn render_size(
        &self,
        sequence_id: &str,
        preset_id: &str,
        opts: &RenderOpts,
    ) -> ApiResult<(u32, u32)> {
        let state = self.require()?.1.shaped(sequence_id);
        let preset = made_as(&state, preset_id, opts)?;
        Ok((preset.width, preset.height))
    }

    /// Queues a render of a sequence (GPU lane). The job's result is `{ outFile, chunks, resumed }`. Its folder:
    /// [`Self::ready_folder`] first.
    pub fn render(
        &self,
        sequence_id: &str,
        preset_id: &str,
        out_file: &str,
        opts: RenderOpts,
    ) -> ApiResult<Job> {
        let (dir, state) = self.require()?;
        let state = state.shaped(sequence_id);
        let preset = &made_as(&state, preset_id, &opts)?;
        let Some(seq) = state.sequences.get(sequence_id) else {
            return Err(ApiError::not_found(format!(
                "sequence {sequence_id} not found"
            )));
        };
        let mut out = opts.format.named(&resolve(&dir, out_file));
        // The part to render, when it is one: a range that covers the video is the video.
        let total = ovs_render::sequence_length(&state, sequence_id);
        let part = match opts.range {
            Some(r) if total > 0 => {
                let asked = ovs_render::Range {
                    start: r.r#in,
                    end: r.out,
                };
                let part = ovs_render::part_of(asked, total).map_err(ApiError::invalid)?;
                (part.start > 0 || part.end < total).then_some(part)
            }
            _ => None,
        };
        let fps = state.project.fps;
        // How long the made video is, for "it is done".
        let seconds = part.map_or(total, |p| p.end - p.start) as f64 / fps.max(1.0);
        if let (Some(p), true) = (part, opts.name_part) {
            out = ovs_render::part_file(&out, p, fps);
        }
        // As they are now, like all of the video.
        let subtitles = if opts.subtitles {
            let part = part.map(|p| (p.start, p.end));
            crate::subtitles::of_video(&state, sequence_id, part)?
        } else {
            None
        };
        if subtitles.is_some() {
            out = crate::subtitles::free_pair(&out);
        }
        let subject = out
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let label = format!(
            "Render {} ({}{}{}) → {}",
            seq.name,
            preset.id,
            match opts.format {
                ovs_render::Format::H264 => String::new(),
                f => format!(", {}", f.id()),
            },
            part.map(|p| format!(", {}", ovs_render::part_times(p, fps)))
                .unwrap_or_default(),
            out.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
        let frames = part.map_or(total, |p| p.end - p.start).max(1);
        let pixels = frames as f64 * f64::from(preset.width) * f64::from(preset.height);
        let (seq_id, preset, runtime_js) =
            (sequence_id.to_string(), *preset, self.scene_runtime.clone());
        // Kept in <project>/cache/renders.json until it ends, so a crash leaves something to resume (render_journal).
        let jdir = dir.clone();
        let entry = crate::render_journal::PendingRender {
            job_id: String::new(),
            sequence: seq_id.clone(),
            preset: preset.id.to_string(),
            out_file: out.to_string_lossy().into_owned(),
            started_at: ovs_project::history::now_iso(),
            progress: 0.0,
            size: opts.size,
            quality: (opts.quality != ovs_render::Quality::Standard)
                .then(|| opts.quality.id().into()),
            range: part.map(|p| RenderRange {
                r#in: p.start,
                out: p.end,
            }),
            format: (opts.format != ovs_render::Format::H264).then(|| opts.format.id().into()),
            alpha: opts.alpha,
            subtitles: opts.subtitles,
        };
        let job_dir = jdir.clone();
        let job = self.jobs.add(
            JobSpec::new("render", label, true, move |ctx| async move {
                let (jd, jid) = (job_dir.clone(), ctx.id().to_string());
                // P31: progress is advisory (try_send); a generous buffer drained promptly by its own task.
                let (tx, mut rx) = mpsc::channel::<ovs_render::Progress>(1024);
                let c = ctx.clone();
                let drain = tokio::spawn(async move {
                    while let Some(p) = rx.recv().await {
                        // The whole render's progress by the work each part is (scene frames, video frames,
                        // audio), so the time estimate holds whether the render is mostly scenes or mostly video.
                        let f = p.overall;
                        c.progress(f);
                        let (d, i) = (jd.clone(), jid.clone());
                        tokio::task::spawn_blocking(move || {
                            crate::render_journal::progress(&d, &i, f)
                        });
                    }
                });
                let r = ovs_render::render_timeline(ovs_render::TimelineRenderReq {
                    project_dir: dir,
                    state,
                    seq_id,
                    preset,
                    out_file: out,
                    chunk_sec: None,
                    cancel: ctx.cancel_token(),
                    progress: tx,
                    // P35: the same P6-resolved runtime the frame preview and the scene page use.
                    runtime_js,
                    range: part,
                })
                .await;
                let _ = drain.await;
                // Before the journal lets go of it: a render cut off here is taken up again.
                let beside = match (&r, subtitles) {
                    (Ok(o), Some(text)) => {
                        let file = crate::subtitles::beside_video(&o.out_file);
                        Some(crate::export_otio::write_unique(&file, &text).await)
                    }
                    _ => None,
                };
                let (d, i) = (job_dir.clone(), ctx.id().to_string());
                let cut = matches!(r, Err(ovs_render::RenderError::Cancelled));
                let _ = tokio::task::spawn_blocking(move || {
                    if cut {
                        crate::render_journal::cut_off(&d, &i);
                    } else {
                        crate::render_journal::ended(&d, &i);
                    }
                })
                .await;
                match r {
                    Ok(o) => {
                        let mut done = json!({
                            "outFile": o.out_file.to_string_lossy(),
                            "chunks": o.chunks,
                            "resumed": o.resumed,
                            "seconds": seconds,
                        });
                        if let Some(l) = o.loudness {
                            done["loudness"] = json!(l);
                            // More than anyone hears: said, never kept quiet.
                            if l.target - l.lufs >= 0.5 {
                                done["quieterBy"] = json!(((l.target - l.lufs) * 10.0).round() / 10.0);
                            }
                        }
                        match beside {
                            Some(Ok(file)) => done["subtitles"] = json!(file.to_string_lossy()),
                            Some(Err(e)) => {
                                return Err(JobError::failed(format!(
                                    "The video is made ({}), but its subtitle file could not be written: {e}",
                                    o.out_file.display()
                                )));
                            }
                            None => {}
                        }
                        Ok(done)
                    }
                    Err(ovs_render::RenderError::Cancelled) => Err(JobError::Cancelled),
                    Err(ovs_render::RenderError::Media(e)) => Err(e.into()),
                    Err(e) => Err(JobError::failed(e)),
                }
            })
            .with_size(pixels)
            .about(subject),
        );
        let job_id = job.id.clone();
        if let Some(me) = self.me.upgrade() {
            crate::speed_routes::prune_when_ended(&me, job_id.clone());
        }
        crate::render_journal::upsert(
            &jdir,
            crate::render_journal::PendingRender { job_id, ..entry },
        );
        Ok(job)
    }

    /// Renders a crash interrupted: journal entries (render_journal) whose job this core never ran. Entries of jobs
    /// this core ran and that ended without a word in the journal (cancelled while queued) are dropped here.
    pub fn interrupted_renders(&self) -> Vec<crate::render_journal::PendingRender> {
        let Some(dir) = self.dir() else {
            return Vec::new();
        };
        let known: Vec<crate::jobs::Job> = self.jobs.list();
        crate::render_journal::load(&dir)
            .into_iter()
            .filter(|e| match known.iter().find(|j| j.id == e.job_id) {
                None => true,
                Some(j) if j.state.is_live() => false,
                Some(_) => {
                    crate::render_journal::remove(&dir, &e.job_id);
                    false
                }
            })
            .collect()
    }

    /// Starts an interrupted render again (finished chunks are reused) and drops its old entry.
    pub fn resume_render(&self, job_id: &str) -> ApiResult<Job> {
        let e = self
            .interrupted_renders()
            .into_iter()
            .find(|e| e.job_id == job_id)
            .ok_or_else(|| ApiError::not_found(format!("no interrupted render {job_id}")))?;
        let opts = RenderOpts {
            size: e.size,
            quality: e
                .quality
                .as_deref()
                .and_then(ovs_render::Quality::parse)
                .unwrap_or_default(),
            range: e.range,
            // (The file is named already.)
            name_part: false,
            format: e
                .format
                .as_deref()
                .and_then(ovs_render::Format::parse)
                .unwrap_or_default(),
            alpha: e.alpha,
            subtitles: e.subtitles,
        };
        self.ready_folder(&e.out_file)?;
        let job = self.render(&e.sequence, &e.preset, &e.out_file, opts)?;
        if let Some(dir) = self.dir() {
            crate::render_journal::remove(&dir, job_id);
        }
        Ok(job)
    }

    /// Changes when a queued job of the graphics card's lane starts, here and (its exports) in the queue on disk.
    pub fn move_job(&self, job_id: &str, to: MoveTo) -> ApiResult<Job> {
        let job = self
            .jobs
            .get(job_id)
            .ok_or_else(|| ApiError::not_found(format!("job {job_id} not found")))?;
        let ids = (job.lane == crate::jobs::LANE_GPU)
            .then(|| match &to {
                MoveTo::Place(n) => self.jobs.move_queued(job_id, *n),
                MoveTo::Before(b) => self.jobs.move_before(job_id, b.as_deref()),
            })
            .flatten()
            .ok_or_else(|| {
                ApiError::new(
                    axum::http::StatusCode::CONFLICT,
                    "NotQueued",
                    "Only a job that is still waiting can be moved, and only among those that wait.",
                )
            })?;
        crate::render_journal::order(&ids);
        Ok(self.jobs.get(job_id).unwrap_or(job))
    }

    /// The user cancelled a job: a render that was still waiting has nothing that takes it out of the queue on disk
    /// (one that runs does so itself).
    pub fn cancelled(&self, job_id: &str) {
        let waited = self
            .jobs
            .get(job_id)
            .is_some_and(|j| j.kind == "render" && j.state == crate::jobs::JobState::Cancelled);
        if waited {
            crate::render_journal::cancelled(job_id);
        }
    }

    /// Forgets an interrupted render.
    pub fn dismiss_render(&self, job_id: &str) -> ApiResult<()> {
        let dir = self.dir().ok_or_else(ApiError::no_project)?;
        if crate::render_journal::remove(&dir, job_id) {
            Ok(())
        } else {
            Err(ApiError::not_found(format!(
                "no interrupted render {job_id}"
            )))
        }
    }

    /// Agent runs a crash interrupted: never ended, and not begun by this core. Each with the steps it got done.
    pub fn interrupted_runs(&self) -> Vec<serde_json::Value> {
        let g = self.lock();
        if g.state.is_none() {
            return Vec::new();
        }
        g.history
            .runs()
            .iter()
            .filter(|r| r.ended_at.is_none() && !g.runs_here.contains(&r.id))
            .map(|r| {
                let steps: Vec<&str> = g
                    .history
                    .entries()
                    .iter()
                    .filter(|e| e.run_id.as_deref() == Some(r.id.as_str()) && !e.undone)
                    .map(|e| e.description.as_str())
                    .collect();
                json!({ "id": r.id, "actor": r.actor, "description": r.description, "startedAt": r.started_at, "steps": steps })
            })
            .collect()
    }

    fn schedule_save(&self, g: &mut Inner) {
        self.save_in(g, self.save_delay);
    }

    fn save_in(&self, g: &mut Inner, delay: Duration) {
        if g.timer {
            return;
        }
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return; // no runtime (plain unit use): saved on flush/close
        };
        g.timer = true;
        let me = self.me.clone();
        rt.spawn(async move {
            tokio::time::sleep(delay).await;
            if let Some(s) = me.upgrade() {
                s.lock().timer = false;
                // One that fails says so and sets the next try itself.
                let _ = s.flush().await;
            }
        });
    }

    /// Writes pending changes now (saves are serialized, history lines appended in order). One that fails keeps them,
    /// tells the clients why ([`CoreEvent::Save`]) and is tried again by itself. It runs to its end when its caller
    /// goes away (a request whose client left), as the changes are out of the state until it has.
    pub async fn flush(&self) -> ApiResult<()> {
        let Some(me) = self.me.upgrade() else {
            return self.write_pending().await;
        };
        tokio::spawn(async move { me.write_pending().await })
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
    }

    async fn write_pending(&self) -> ApiResult<()> {
        let _turn = self.save_lock.lock().await;
        let Some(work) = take_unsaved(&mut self.lock()) else {
            return Ok(());
        };
        let work = Arc::new(work);
        let w = work.clone();
        let res = blocking(move || w.write()).await;
        self.written(&mut self.lock(), &work, res)
    }

    /// The same with the project held, for edits that leave no moment without one: nobody reads or edits it until it is
    /// written. The caller has the turn to save.
    fn write_now(&self, g: &mut Inner) -> ApiResult<()> {
        match take_unsaved(g) {
            Some(work) => self.written(g, &work, Ok(work.write())),
            None => Ok(()),
        }
    }

    /// What follows a write: it is told, and one that failed keeps its work for the next.
    fn written(
        &self,
        g: &mut Inner,
        work: &Unsaved,
        res: ApiResult<Result<(), StoreError>>,
    ) -> ApiResult<()> {
        let Unsaved {
            dir,
            rev,
            seqs,
            proj,
            lines,
            ..
        } = work;
        let still_open = g.dir.as_deref() == Some(dir.as_path());
        let (problem, failed) = match res {
            Ok(Ok(())) => {
                if still_open {
                    self.save_told(g, *rev, None);
                }
                return Ok(());
            }
            Ok(Err(e)) => (SaveProblem::of(dir, &e), format!("save failed: {e}")),
            // The write itself broke off.
            Err(e) => (
                SaveProblem {
                    code: SaveProblemCode::Other,
                    message: e.message.clone(),
                },
                e.message,
            ),
        };
        // Keep the work marked dirty so the next save retries it.
        if still_open {
            g.dirty_seqs.extend(seqs.iter().cloned());
            g.dirty_project |= proj;
            let mut all = lines.clone();
            all.append(&mut g.pending_history);
            g.pending_history = all;
            let saved = g.saved_rev;
            self.save_told(g, saved, Some(problem));
            self.save_in(g, self.save_delay * SAVE_AGAIN);
        }
        Err(ApiError::internal(failed))
    }

    /// Keeps how the save went and tells the clients. The tries that fail like the last one are not told again.
    fn save_told(&self, g: &mut Inner, rev: u64, problem: Option<SaveProblem>) {
        if problem.is_some() && problem == g.save_problem {
            return;
        }
        g.saved_rev = rev;
        g.save_problem = problem.clone();
        self.bus.emit(&CoreEvent::Save { rev, problem });
    }

    /// Cancels queued/running jobs, flushes pending saves and gives what ran a moment to put its things away: the
    /// process ends right after, and a render's Chrome would stay behind.
    pub async fn close(&self) -> ApiResult<()> {
        // The frame previews' browser ends with the core, not 30 s later.
        self.frame_rig.shut();
        let live = self.jobs.list().into_iter().filter(|j| j.state.is_live());
        let live: Vec<String> = live.map(|j| j.id).collect();
        // Exports cut off by this are offered again when the project opens.
        crate::render_journal::closing(&live);
        for id in &live {
            self.jobs.cancel(id);
        }
        let saved = self.flush().await;
        self.jobs.ended(&live, CLOSE_WAIT).await;
        let records = self.jobs.records().clone();
        let _ = tokio::task::spawn_blocking(move || records.settled(CLOSE_WAIT)).await;
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The last write, with the project held: one that fails leaves it open with its edits, and the next one writes them.
    #[tokio::test]
    async fn a_last_write_that_fails_keeps_the_project_open_with_its_edits() {
        let root = std::env::temp_dir().join(format!("ovs-last-write-{}", std::process::id()));
        let (dir, away) = (root.join("project"), root.join("away"));
        let svc = ProjectService::new(EventBus::new(), ServiceOpts::new(PathBuf::new()));
        svc.create(&dir, "p", CreateProjectOpts::default())
            .await
            .unwrap();
        svc.flush().await.unwrap();
        let _turn = svc.save_lock.lock().await;
        std::fs::rename(&dir, &away).unwrap();
        {
            let mut g = svc.lock();
            g.dirty_project = true;
            assert!(svc.write_now(&mut g).is_err());
            assert_eq!(g.dir.as_deref(), Some(dir.as_path()));
            assert!(g.state.is_some() && has_unsaved(&mut g));
            assert!(g.save_problem.is_some());
        }
        std::fs::rename(&away, &dir).unwrap();
        let mut g = svc.lock();
        svc.write_now(&mut g).unwrap();
        assert!(!has_unsaved(&mut g) && g.save_problem.is_none());
        drop(g);
        let _ = std::fs::remove_dir_all(root);
    }
}
