//! Recording: the recorder hub (one recorder registered and bound to its WS connection; the recordings of this core
//! session; commands to the recorder; the source list asked of it; the consent timer), its routes, and the pure parts
//! (state machine, manifest, placement), and saving a stopped recording into media and the timeline (`save`).
pub mod manifest;
pub mod place;
pub mod routes;
pub mod save;
pub mod state;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use axum::http::StatusCode;
use indexmap::IndexMap;
use ovs_project::Actor;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::errors::{ApiError, ApiResult};
use crate::events::{CoreEvent, EventBus};
use crate::process::BoxFuture;
use crate::server::WsListener;
use state::{ASK_TIMEOUT_MS, Phase, Recording, TransitionError};

/// A registration whose recorder has not said hello on its WS connection within this long lapses.
pub const LAPSE_MS: i64 = 10_000;
/// How long `GET /api/recorder/sources` waits for the recorder's reply.
pub const SOURCES_WAIT: Duration = Duration::from_secs(5);
/// How long a live recording waits for a recorder to adopt it after its recorder went away.
pub const GONE_GRACE_MS: i64 = 30_000;
pub const RECORDER_GONE: &str =
    "The recording window closed. What was recorded is kept; OVS offers it when the project opens.";
/// A countdown whose recorder has not said `started` within this long fails (`RecorderLost`): its `start` was lost.
pub const COUNTDOWN_LIMIT_MS: i64 = 30_000;
/// A recording saving whose recorder has not said `saved` within this long fails (`RecorderLost`): its `stop` was
/// lost, or the recorder never finished. Its files stay for recovery.
pub const SAVED_LIMIT_MS: i64 = 5 * 60_000;
pub const RECORDER_LOST: &str = "The recording window did not answer. What was recorded is kept; OVS offers it when the project opens.";

/// The hub's time: ms since epoch, and a wait until a given time. Tests move a manual one.
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> i64;
    fn sleep_until(&self, ms: i64) -> BoxFuture<'static, ()>;
}

/// The system clock.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        crate::jobs::now_ms()
    }

    fn sleep_until(&self, ms: i64) -> BoxFuture<'static, ()> {
        let wait = (ms - crate::jobs::now_ms()).max(0) as u64;
        Box::pin(tokio::time::sleep(Duration::from_millis(wait)))
    }
}

pub fn no_recorder() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "NoRecorder",
        "Recording needs the OVS desktop app.",
    )
}

pub fn busy() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "RecordingBusy",
        "A recording is already running.",
    )
}

/// 409 `ProjectChanged`: the open project is not the one the recording belongs to.
pub fn project_changed(message: &str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "ProjectChanged", message)
}

/// A transition the recording's phase does not allow: 409 `Invalid`, naming the phase.
fn wrong(e: TransitionError) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "Invalid", e.0)
}

/// A recording folder being saved or placed (live save or recovery): no second save, no delete, not offered.
pub struct Claim {
    hub: Weak<RecorderHub>,
    folder: PathBuf,
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Some(hub) = self.hub.upgrade() {
            hub.claims().remove(&self.folder);
        }
    }
}

/// What saving a live recording needs, from [`RecorderHub::save_job`].
pub struct SaveJob {
    /// The project the recording was started in (`None`: adopted with no project open, and none open now).
    pub project: Option<PathBuf>,
    pub dir: String,
    pub by: Actor,
    pub timeline: bool,
    pub sequence: String,
    /// Held while saving (`None` without a project).
    pub claim: Option<Claim>,
}

/// A stopped recording whose project was not open when its files were written: it is saved into that project (and
/// nowhere else) when the project opens next in this core session ([`RecorderHub::take_waiting`]). Its manifest says
/// `stopped`, so after a restart recovery offers it there instead.
#[derive(Debug, Clone)]
pub struct Waiting {
    /// The recording's id.
    pub id: String,
    /// The absolute project folder.
    pub project: PathBuf,
    pub dir: String,
    pub by: Actor,
    pub timeline: bool,
    pub sequence: String,
}

impl Waiting {
    fn folder(&self) -> PathBuf {
        self.project.join(&self.dir)
    }
}

/// A folder as folders are compared: on Windows the same folder whatever its case, separators or a trailing one.
pub fn folder_key(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) {
        s.replace('/', "\\").trim_end_matches('\\').to_lowercase()
    } else {
        s.trim_end_matches('/').to_string()
    }
}

/// Whether two absolute folders are the same folder ([`folder_key`]).
pub fn same_folder(a: &Path, b: &Path) -> bool {
    folder_key(a) == folder_key(b)
}

/// The name in a project folder's `project.json`, when it can be read.
pub fn project_name(project: &Path) -> Option<String> {
    let bytes = std::fs::read(project.join("project.json")).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    v.get("name")?.as_str().map(str::to_string)
}

/// What the hub keeps next to a recording, outside its public view.
#[derive(Default)]
struct Extra {
    /// The absolute project folder it was started (or adopted) in.
    project: Option<PathBuf>,
    /// When its recorder went away, while waiting for another to adopt it.
    gone_at: Option<i64>,
    /// When it entered Countdown or Saving: the recorder must answer (`started`, `saved`) in time.
    entered: Option<(Phase, i64)>,
}

/// What happens to a recording (the routes' transitions).
pub enum Action {
    Answer(bool),
    Started,
    Pause,
    Resume,
    Stop,
    Fail {
        code: String,
        message: String,
    },
    /// A voice: the timeline began to play at this time (epoch ms).
    Played(f64),
}

struct Registration {
    key: String,
    /// The WS connection that said hello with the key; `None` until then.
    conn: Option<u64>,
    at: i64,
    /// What the recorder says it is capturing (its hello's `live`, then `recorder_live` messages).
    live: Option<Live>,
}

/// A recording a recorder says it is capturing: its id and project-relative folder.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Live {
    id: String,
    dir: String,
}

impl Live {
    /// `{id, dir}` (both strings), else none.
    fn of(v: Option<&Value>) -> Option<Live> {
        let v = v?;
        Some(Live {
            id: v.get("id")?.as_str()?.to_string(),
            dir: v.get("dir")?.as_str()?.to_string(),
        })
    }
}

#[derive(Default)]
struct Inner {
    reg: Option<Registration>,
    /// Every recording of this core session, oldest first.
    recordings: IndexMap<String, Recording>,
    /// The live one, else the last one.
    current: Option<String>,
    extra: HashMap<String, Extra>,
}

impl Inner {
    fn current(&self) -> Option<&Recording> {
        self.current.as_ref().and_then(|id| self.recordings.get(id))
    }

    /// The absolute folder of recording `id`, when its project is known.
    fn folder(&self, id: &str) -> Option<PathBuf> {
        let r = self.recordings.get(id)?;
        let project = self.extra.get(id)?.project.as_ref()?;
        Some(project.join(&r.dir))
    }

    fn active(&self) -> Option<&Recording> {
        self.current().filter(|r| r.phase.is_live())
    }

    fn bound(&self) -> bool {
        self.reg.as_ref().is_some_and(|r| r.conn.is_some())
    }

    /// The connected recorder says it is capturing recording `id` into `dir`.
    fn recorder_claims(&self, id: &str, dir: &str) -> bool {
        self.reg.as_ref().is_some_and(|r| {
            r.conn.is_some() && r.live.as_ref().is_some_and(|l| l.id == id && l.dir == dir)
        })
    }
}

/// The recorder and the recordings. Every change broadcasts `{type: "recording", recording, recorder}` (in change
/// order: emitted under the lock); commands to the recorder go out as `{type: "recorder_command", command}`.
pub struct RecorderHub {
    me: Weak<RecorderHub>,
    bus: EventBus,
    inner: Mutex<Inner>,
    clock: Mutex<Arc<dyn Clock>>,
    /// Source-list requests waiting for the recorder's reply, by request id.
    pending: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    /// Absolute recording folders being saved or placed now. Locked after `inner` when both are needed.
    claims: Mutex<HashSet<PathBuf>>,
    /// Tests: awaited by saving between the remux and the import.
    after_remux: Mutex<Option<SaveHook>>,
    /// Stopped recordings waiting for their project to open. Locked before `claims` when both are needed.
    waiting: Mutex<Vec<Waiting>>,
}

/// A step tests run inside saving (see [`RecorderHub::set_after_remux`]).
pub type SaveHook = Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>;

impl RecorderHub {
    pub fn new(bus: EventBus) -> Arc<Self> {
        Arc::new_cyclic(|me| RecorderHub {
            me: me.clone(),
            bus,
            inner: Mutex::new(Inner::default()),
            clock: Mutex::new(Arc::new(SystemClock)),
            pending: Mutex::new(HashMap::new()),
            claims: Mutex::new(HashSet::new()),
            after_remux: Mutex::new(None),
            waiting: Mutex::new(Vec::new()),
        })
    }

    fn waiting(&self) -> MutexGuard<'_, Vec<Waiting>> {
        self.waiting.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Recording `id` (Saving) was written while its project is not open: it is Done, its result says which project
    /// it waits for (`waitingFor`, its folder; `waitingForName`, its name when known), and it is saved there when
    /// that project opens ([`Self::take_waiting`]).
    /// `claim`, the folder's claim while it was being saved, goes once it waits (never neither claimed nor waiting,
    /// so recovery never offers it meanwhile), before the change is seen.
    pub fn wait(&self, id: &str, w: Waiting, claim: Option<Claim>) -> ApiResult<Value> {
        let result = json!({
            "assets": [], "tracks": [], "clips": [], "skipped": [],
            "waitingFor": w.project.to_string_lossy(),
            "waitingForName": project_name(&w.project),
        });
        self.waiting().push(w);
        drop(claim);
        self.saved(id, Ok(result));
        self.view(id)
    }

    /// A waiting recording whose placing could not finish because another project became the open one: it waits
    /// again (its claim goes once it waits).
    pub fn wait_again(&self, w: Waiting, claim: Claim) {
        self.waiting().push(w);
        drop(claim);
    }

    /// [`Self::wait`] for a save job.
    pub fn wait_for_project(&self, id: &str, job: SaveJob) -> ApiResult<Value> {
        let SaveJob {
            project,
            dir,
            by,
            timeline,
            sequence,
            claim,
        } = job;
        let project = project.ok_or_else(ApiError::no_project)?;
        self.wait(
            id,
            Waiting {
                id: id.to_string(),
                project,
                dir,
                by,
                timeline,
                sequence,
            },
            claim,
        )
    }

    /// Whether the absolute recording folder is waiting for its project to open (recovery leaves it alone).
    pub fn is_waiting(&self, folder: &Path) -> bool {
        self.waiting()
            .iter()
            .any(|w| same_folder(&w.folder(), folder))
    }

    /// The recordings waiting for `project` (absolute), each with its folder claimed for saving; they wait no more.
    /// One whose folder is claimed already (being placed) stays waiting.
    pub fn take_waiting(&self, project: &Path) -> Vec<(Waiting, Claim)> {
        let mut list = self.waiting();
        let mut out = Vec::new();
        let mut i = 0;
        while i < list.len() {
            if same_folder(&list[i].project, project)
                && let Ok(c) = self.claim(list[i].folder())
            {
                out.push((list.remove(i), c));
            } else {
                i += 1;
            }
        }
        out
    }

    /// Tests: a step saving awaits after the remux, before the import (to switch projects or fail in between).
    pub fn set_after_remux(&self, hook: Option<SaveHook>) {
        *self.after_remux.lock().unwrap_or_else(|p| p.into_inner()) = hook;
    }

    pub(crate) fn after_remux(&self) -> Option<SaveHook> {
        self.after_remux
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn pending(&self) -> MutexGuard<'_, HashMap<String, oneshot::Sender<Value>>> {
        self.pending.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn claims(&self) -> MutexGuard<'_, HashSet<PathBuf>> {
        self.claims.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Claims an absolute recording folder for saving or placing; 409 `RecordingBusy` while it is claimed.
    pub fn claim(&self, folder: PathBuf) -> ApiResult<Claim> {
        let folder = PathBuf::from(folder_key(&folder));
        if !self.claims().insert(folder.clone()) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "RecordingBusy",
                "This recording is being saved.",
            ));
        }
        Ok(Claim {
            hub: self.me.clone(),
            folder,
        })
    }

    /// Whether an absolute recording folder is being saved or placed now.
    pub fn claimed(&self, folder: &Path) -> bool {
        self.claims().contains(Path::new(&folder_key(folder)))
    }

    /// Whether any recording folder is being saved or placed now (no project switch meanwhile).
    pub fn any_claimed(&self) -> bool {
        !self.claims().is_empty()
    }

    /// Whether a recorder may still be writing the folder `dir` (project-relative) whose manifest names recording
    /// `id` and says `recording`, so recovery must leave it alone: it is this hub's live recording; or the connected
    /// recorder says it is capturing exactly that; or a recorder registered less than [`LAPSE_MS`] ago has not said
    /// hello yet (a restarted core: it is about to say what it captures, then adopt it). A recording this hub ended
    /// is never held. An idle recorder holds nothing: the shell's recorder is always connected in the desktop app,
    /// and a recording cut off by an app or PC crash must be offered (spec, Goal 4).
    pub fn may_be_capturing(&self, dir: &str, id: &str) -> bool {
        let now = self.now();
        let g = self.lock();
        if let Some(r) = g.recordings.get(id) {
            if !r.phase.is_live() {
                return false;
            }
            if r.dir == dir {
                return true;
            }
        }
        match &g.reg {
            Some(r) if r.conn.is_none() => now - r.at <= LAPSE_MS,
            Some(_) => g.recorder_claims(id, dir),
            None => false,
        }
    }

    /// The live recording's (project, project-relative folder); the project is `None` when it is not known.
    pub fn active_folder(&self) -> Option<(Option<PathBuf>, String)> {
        let g = self.lock();
        let r = g.active()?;
        Some((
            g.extra.get(&r.id).and_then(|x| x.project.clone()),
            r.dir.clone(),
        ))
    }

    /// After a refusal or a failure: removes the recording's folder if it holds nothing, unless the connected
    /// recorder says it is capturing into it and its manifest says `recording` (the shell may be about to write its
    /// first chunk). The file work runs on a blocking thread, outside the hub's lock.
    fn drop_unused_folder(&self, g: &Inner, id: &str) {
        let Some(folder) = g.folder(id) else { return };
        let capturing = g
            .recordings
            .get(id)
            .is_some_and(|r| g.recorder_claims(id, &r.dir));
        let work = move || {
            if !(capturing && manifest::says_recording(&folder)) {
                manifest::remove_if_unused(&folder);
            }
        };
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                rt.spawn_blocking(work);
            }
            Err(_) => work(),
        }
    }

    /// Replaces the clock (tests); recordings started after this use it.
    pub fn set_clock(&self, clock: Arc<dyn Clock>) {
        *self.clock.lock().unwrap_or_else(|p| p.into_inner()) = clock;
    }

    fn clock(&self) -> Arc<dyn Clock> {
        self.clock.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn now(&self) -> i64 {
        self.clock().now_ms()
    }

    fn changed(&self, g: &Inner) {
        let now = self.now();
        self.bus.emit(&CoreEvent::Recording {
            recording: g.current().map(|r| r.view(now)),
            recorder: g.bound(),
        });
    }

    fn command(&self, command: Value) {
        self.bus.emit(&CoreEvent::RecorderCommand { command });
    }

    /// A recorder is registered and connected.
    pub fn available(&self) -> bool {
        self.lock().bound()
    }

    /// The live recording, if any.
    pub fn active(&self) -> Option<Recording> {
        self.lock().active().cloned()
    }

    /// A recording of this core session.
    pub fn get(&self, id: &str) -> Option<Recording> {
        self.lock().recordings.get(id).cloned()
    }

    pub fn view(&self, id: &str) -> ApiResult<Value> {
        let r = self
            .get(id)
            .ok_or_else(|| ApiError::not_found(format!("recording {id} not found")))?;
        Ok(r.view(self.now()))
    }

    /// `{recording: <the live one, else the last one, or null>, recorder}`.
    pub fn current(&self) -> Value {
        let g = self.lock();
        let now = self.now();
        json!({ "recording": g.current().map(|r| r.view(now)), "recorder": g.bound() })
    }

    /// Whether `key` is the registered recorder's (connected, or registered less than [`LAPSE_MS`] ago).
    pub fn is_key(&self, key: Option<&str>) -> bool {
        let now = self.now();
        let g = self.lock();
        g.reg.as_ref().is_some_and(|r| {
            (r.conn.is_some() || now - r.at <= LAPSE_MS) && crate::auth::same_token(key, &r.key)
        })
    }

    /// A new registration; 409 `RecorderTaken` while another recorder is connected. An unconnected one is replaced.
    pub fn register(&self) -> ApiResult<String> {
        let key = crate::jobs::hex(
            &crate::jobs::random_bytes(32).map_err(|e| ApiError::internal(e.to_string()))?,
        );
        let now = self.now();
        let mut g = self.lock();
        if g.bound() {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "RecorderTaken",
                "Another OVS recorder is connected.",
            ));
        }
        g.reg = Some(Registration {
            key: key.clone(),
            conn: None,
            at: now,
            live: None,
        });
        Ok(key)
    }

    /// Asks the recorder for its sources; waits up to [`SOURCES_WAIT`]. `NoRecorder` without a recorder or a reply.
    pub async fn sources(&self) -> ApiResult<Value> {
        if !self.available() {
            return Err(no_recorder());
        }
        let id = crate::jobs::random_uuid();
        let (tx, rx) = oneshot::channel();
        self.pending().insert(id.clone(), tx);
        self.command(json!({ "do": "listSources", "requestId": id }));
        let got = tokio::time::timeout(SOURCES_WAIT, rx).await;
        self.pending().remove(&id);
        match got {
            Ok(Ok(v)) => Ok(v),
            _ => Err(no_recorder()),
        }
    }

    /// The recorder's answer to a source-list request.
    pub fn reply(&self, request_id: &str, result: Value) -> ApiResult<()> {
        let tx = self.pending().remove(request_id).ok_or_else(|| {
            ApiError::not_found(format!(
                "source request {request_id} not found (it may have timed out)"
            ))
        })?;
        let _ = tx.send(result);
        Ok(())
    }

    /// Makes `rec`, recording into `project` (absolute), the current recording and tells the recorder: `ask` when it
    /// is Asking (and starts the consent timer), else `start`. 409 `RecordingBusy` while one is live; 409
    /// `ProjectChanged` when `still_open` (asked under the hub's lock) says `project` is no longer the open one.
    pub fn begin(
        self: &Arc<Self>,
        mut rec: Recording,
        project: PathBuf,
        still_open: impl FnOnce() -> bool,
    ) -> ApiResult<Value> {
        let now = self.now();
        // The recorder opens its files in this folder (the view says it), whatever is open when the countdown ends.
        rec.project = Some(project.to_string_lossy().into_owned());
        let (id, asked_at, asks) = (rec.id.clone(), rec.asked_at, rec.phase == Phase::Asking);
        let view = {
            let mut g = self.lock();
            if g.active().is_some() {
                return Err(busy());
            }
            if !still_open() {
                return Err(project_changed(
                    "Another project was opened while the recording was starting. Start it again.",
                ));
            }
            let view = rec.view(now);
            g.recordings.insert(id.clone(), rec);
            g.extra.insert(
                id.clone(),
                Extra {
                    project: Some(project),
                    gone_at: None,
                    entered: (!asks).then_some((Phase::Countdown, now)),
                },
            );
            g.current = Some(id.clone());
            self.changed(&g);
            self.command(json!({ "do": if asks { "ask" } else { "start" }, "recording": view }));
            view
        };
        if asks {
            self.watch_consent(id, asked_at);
        } else {
            self.watch_answer(id, Phase::Countdown, now);
        }
        Ok(view)
    }

    /// Refuses an unanswered request after [`ASK_TIMEOUT_MS`] (`noAnswer`).
    fn watch_consent(self: &Arc<Self>, id: String, asked_at: i64) {
        let clock = self.clock();
        let hub: Weak<Self> = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                clock.sleep_until(asked_at + ASK_TIMEOUT_MS).await;
                let Some(hub) = hub.upgrade() else { return };
                let mut g = hub.lock();
                let Some(r) = g.recordings.get_mut(&id) else {
                    return;
                };
                if r.phase != Phase::Asking {
                    return;
                }
                // Too early (the clock moved back): wait again.
                if r.time_out(clock.now_ms()).is_ok() {
                    hub.drop_unused_folder(&g, &id);
                    hub.changed(&g);
                    return;
                }
            }
        });
    }

    /// Applies `action` to recording `id`, emits the change and sends the recorder its command (`start` after
    /// Allow, `pause`, `resume`, `stop` when there is something to save). Returns the view.
    pub fn act(&self, id: &str, action: Action) -> ApiResult<Value> {
        let now = self.now();
        let mut g = self.lock();
        let r = g
            .recordings
            .get_mut(id)
            .ok_or_else(|| ApiError::not_found(format!("recording {id} not found")))?;
        let command = match &action {
            Action::Answer(allow) => {
                r.answer(*allow, now).map_err(wrong)?;
                allow.then_some("start")
            }
            Action::Started => r.started(now).map(|_| None).map_err(wrong)?,
            Action::Pause => r.pause(now).map(|_| Some("pause")).map_err(wrong)?,
            Action::Resume => r.resume(now).map(|_| Some("resume")).map_err(wrong)?,
            // Stopped while asking: refused (`cancelled`), nothing was captured.
            Action::Stop => {
                r.stop(now).map_err(wrong)?;
                (r.phase == Phase::Saving).then_some("stop")
            }
            Action::Played(at) => r.played(*at).map(|_| None).map_err(wrong)?,
            Action::Fail { code, message } => {
                r.fail(code, message, now).map(|_| None).map_err(wrong)?
            }
        };
        let view = r.view(now);
        let phase = r.phase;
        // Refused, or failed before anything was written (a camera in use, no permission): no empty folder stays.
        // A failed recording with data keeps its folder for recovery.
        if matches!(phase, Phase::Refused | Phase::Failed) {
            self.drop_unused_folder(&g, id);
        }
        // Allowed (counting down) or stopped (saving): the recorder must answer in time.
        let watch = matches!(
            (&action, phase),
            (Action::Answer(true), Phase::Countdown) | (Action::Stop, Phase::Saving)
        );
        if watch {
            g.extra.entry(id.to_string()).or_default().entered = Some((phase, now));
        }
        self.changed(&g);
        if let Some(c) = command {
            self.command(json!({ "do": c, "recording": view }));
        }
        drop(g);
        if watch {
            self.watch_answer(id.to_string(), phase, now);
        }
        Ok(view)
    }

    /// Fails recording `id` with `RecorderLost` when it is still in `phase` (Countdown or Saving), entered at
    /// `since`, after [`COUNTDOWN_LIMIT_MS`] or [`SAVED_LIMIT_MS`]: the recorder's command was lost (a recorder page
    /// that was not loaded, a link that reconnected as the user pressed Stop) or it never finished. Not while the core
    /// itself is saving it (the recorder said `saved`). Commands to the recorder are fire-and-forget; this is what
    /// keeps a recording from staying live until the app restarts.
    fn watch_answer(&self, id: String, phase: Phase, since: i64) {
        let limit = if phase == Phase::Countdown {
            COUNTDOWN_LIMIT_MS
        } else {
            SAVED_LIMIT_MS
        };
        // Outside a runtime (a unit test of the hub's bookkeeping) there is no one to wait.
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let clock = self.clock();
        let hub = self.me.clone();
        rt.spawn(async move {
            loop {
                clock.sleep_until(since + limit).await;
                let Some(hub) = hub.upgrade() else { return };
                let now = clock.now_ms();
                // Too early (the clock moved back): wait again.
                if now < since + limit {
                    continue;
                }
                let mut g = hub.lock();
                if g.extra.get(&id).and_then(|x| x.entered) != Some((phase, since)) {
                    return;
                }
                if g.folder(&id).is_some_and(|f| hub.claimed(&f)) {
                    return;
                }
                let Some(r) = g.recordings.get_mut(&id) else {
                    return;
                };
                if r.phase != phase {
                    return;
                }
                if r.fail("RecorderLost", RECORDER_LOST, now).is_ok() {
                    hub.drop_unused_folder(&g, &id);
                    hub.changed(&g);
                }
                return;
            }
        });
    }

    /// The recorder's running recording (after a core restart, or after its window came back) becomes the current
    /// one, recording into `project` (the open project, if any). The same recording again is fine (the recorder
    /// reconnected; it is no longer waiting for one); another while one is live is `RecordingBusy`; one of this core
    /// session that has ended is 409 `Invalid`.
    pub fn adopt(&self, mut rec: Recording, project: Option<PathBuf>) -> ApiResult<Value> {
        let now = self.now();
        let mut g = self.lock();
        if let Some(live) = g.active() {
            if live.id == rec.id {
                let id = live.id.clone();
                let x = g.extra.entry(id.clone()).or_default();
                x.gone_at = None;
                if x.project.is_none() {
                    x.project = project;
                }
                let known = x.project.clone();
                let r = g.recordings.get_mut(&id).expect("active");
                if r.project.is_none() {
                    r.project = known.map(|p| p.to_string_lossy().into_owned());
                }
                return Ok(r.view(now));
            }
            return Err(busy());
        }
        // One that already ended (failed, saved, refused) stays ended.
        if let Some(old) = g.recordings.get(&rec.id) {
            return Err(wrong(TransitionError(format!(
                "cannot adopt recording {}: it has ended ({})",
                old.id,
                old.phase.name()
            ))));
        }
        let id = rec.id.clone();
        rec.project = project.as_ref().map(|p| p.to_string_lossy().into_owned());
        let view = rec.view(now);
        g.recordings.insert(id.clone(), rec);
        g.extra.insert(
            id.clone(),
            Extra {
                project,
                gone_at: None,
                entered: None,
            },
        );
        g.current = Some(id);
        self.changed(&g);
        Ok(view)
    }

    /// For `POST /api/recordings/{id}/saved`: the recording must be Saving and not already being saved. Claims its
    /// folder; `fallback` is the open project, used when the recording's project is not known (adopted before one
    /// was open).
    pub fn save_job(&self, id: &str, fallback: Option<PathBuf>) -> ApiResult<SaveJob> {
        let mut g = self.lock();
        let r = g
            .recordings
            .get(id)
            .ok_or_else(|| ApiError::not_found(format!("recording {id} not found")))?;
        if r.phase != Phase::Saving {
            return Err(wrong(TransitionError(format!(
                "cannot save while {}",
                r.phase.name()
            ))));
        }
        let (dir, by, timeline, sequence) =
            (r.dir.clone(), r.by.clone(), r.timeline, r.sequence.clone());
        let x = g.extra.entry(id.to_string()).or_default();
        if x.project.is_none() {
            x.project = fallback;
        }
        let project = x.project.clone();
        if let Some(r) = g.recordings.get_mut(id)
            && r.project.is_none()
        {
            r.project = project.as_ref().map(|p| p.to_string_lossy().into_owned());
        }
        let claim = match &project {
            Some(p) => Some(self.claim(p.join(&dir)).map_err(|_| {
                wrong(TransitionError(
                    "cannot save: it is being saved already".into(),
                ))
            })?),
            None => None,
        };
        Ok(SaveJob {
            project,
            dir,
            by,
            timeline,
            sequence,
            claim,
        })
    }

    /// The end of saving: Done with `result`, or Failed with the error's code and message.
    pub fn saved(&self, id: &str, out: ApiResult<Value>) {
        let now = self.now();
        let mut g = self.lock();
        let Some(r) = g.recordings.get_mut(id) else {
            return;
        };
        let changed = match out {
            Ok(result) => r.saved_ok(result).is_ok(),
            Err(e) => r.fail(&e.code, &e.message, now).is_ok(),
        };
        if changed {
            self.changed(&g);
        }
    }

    /// Fails recording `id` with `RecorderGone` once [`GONE_GRACE_MS`] have passed since `gone_at`, unless a
    /// recorder adopted it, it ended, or the core is saving it by then.
    fn watch_gone(&self, id: String, gone_at: i64) {
        let clock = self.clock();
        let hub = self.me.clone();
        tokio::spawn(async move {
            loop {
                clock.sleep_until(gone_at + GONE_GRACE_MS).await;
                let Some(hub) = hub.upgrade() else { return };
                let now = clock.now_ms();
                // Too early (the clock moved back): wait again.
                if now < gone_at + GONE_GRACE_MS {
                    continue;
                }
                let mut g = hub.lock();
                if g.extra.get(&id).and_then(|x| x.gone_at) != Some(gone_at) {
                    return;
                }
                if g.folder(&id).is_some_and(|f| hub.claimed(&f)) {
                    return;
                }
                let Some(r) = g.recordings.get_mut(&id) else {
                    return;
                };
                if r.fail("RecorderGone", RECORDER_GONE, now).is_ok() {
                    hub.changed(&g);
                }
                return;
            }
        });
    }
}

impl WsListener for RecorderHub {
    /// `{type: "hello", role: "recorder", key, live}` binds the registration with that key to this connection;
    /// `live` (`{id, dir}` or null) is what the recorder is capturing. Then `{type: "recorder_live", live}` on the
    /// bound connection says when that changes.
    fn on_text(&self, conn: u64, text: &str) {
        let Ok(m) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let live = Live::of(m.get("live"));
        if m.get("type") == Some(&json!("recorder_live")) {
            let mut g = self.lock();
            if let Some(r) = g.reg.as_mut().filter(|r| r.conn == Some(conn)) {
                r.live = live;
            }
            return;
        }
        if m.get("type") != Some(&json!("hello")) || m.get("role") != Some(&json!("recorder")) {
            return;
        }
        let key = m.get("key").and_then(Value::as_str);
        let now = self.now();
        let mut g = self.lock();
        let Some(r) = g.reg.as_mut() else { return };
        if r.conn.is_some() || now - r.at > LAPSE_MS || !crate::auth::same_token(key, &r.key) {
            return;
        }
        r.conn = Some(conn);
        r.live = live;
        self.changed(&g);
    }

    /// The recorder's connection closed: it is gone (its source requests fail at once). A request still asking the
    /// user is cancelled; a live recording waits [`GONE_GRACE_MS`] for a recorder to adopt it, then fails
    /// (`RecorderGone`), its files kept for recovery. One the core is saving is not its recorder's any more.
    fn on_close(&self, conn: u64) {
        let now = self.now();
        let mut g = self.lock();
        if g.reg.as_ref().and_then(|r| r.conn) != Some(conn) {
            return;
        }
        g.reg = None;
        self.pending().clear();
        let mut watch = None;
        if let Some(id) = g.active().map(|r| r.id.clone()) {
            let saving = g.folder(&id).is_some_and(|f| self.claimed(&f));
            let r = g.recordings.get_mut(&id).expect("active");
            if r.phase == Phase::Asking {
                let _ = r.stop(now);
                self.drop_unused_folder(&g, &id);
            } else if !saving {
                g.extra.entry(id.clone()).or_default().gone_at = Some(now);
                watch = Some(id);
            }
        }
        self.changed(&g);
        drop(g);
        if let Some(id) = watch {
            self.watch_gone(id, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovs_project::{Actor, ActorKind};
    use state::Sources;
    use std::path::PathBuf;

    fn rec(id: &str) -> Recording {
        Recording::new(
            id.into(),
            Actor {
                kind: ActorKind::Human,
                name: "josh".into(),
            },
            Sources {
                screen: None,
                system_sound: true,
                webcam: None,
                mic: None,
            },
            None,
            true,
            "seq".into(),
            format!("media/recordings/{id}"),
            0,
            1000,
            false,
        )
    }

    #[test]
    fn a_folder_is_the_same_folder_however_it_is_spelled_on_windows() {
        assert!(same_folder(
            Path::new("C:/work/Intro/"),
            Path::new("C:/work/Intro")
        ));
        assert!(!same_folder(
            Path::new("C:/work/Intro"),
            Path::new("C:/work/Outro")
        ));
        if cfg!(windows) {
            assert!(same_folder(
                Path::new(r"C:\Work\INTRO 녹화"),
                Path::new("c:/work/intro 녹화")
            ));
            // A claim is the folder's, whatever its spelling.
            let hub = RecorderHub::new(EventBus::new());
            let _c = hub.claim(PathBuf::from(r"C:\Work\Intro\media")).unwrap();
            assert!(hub.claimed(Path::new("c:/work/intro/media")));
            assert!(hub.claim(PathBuf::from("c:/WORK/intro/media")).is_err());
        }
    }

    #[test]
    fn begin_refuses_when_the_open_project_changed_since_the_start_read_it() {
        let hub = RecorderHub::new(EventBus::new());
        let e = hub
            .begin(rec("a"), PathBuf::from("C:/p/one"), || false)
            .unwrap_err();
        assert_eq!(e.status, StatusCode::CONFLICT);
        assert_eq!(e.code, "ProjectChanged");
        assert!(hub.active().is_none());
        hub.begin(rec("b"), PathBuf::from("C:/p/one"), || true)
            .unwrap();
        assert_eq!(hub.active().unwrap().id, "b");
    }
}
