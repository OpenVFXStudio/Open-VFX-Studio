//! Background jobs (port of `jobs.ts`): FIFO lanes with per-lane concurrency, cancel tokens, progress/ETA, a capped
//! log, and pruning of old finished jobs. What a pruned job, or one of an earlier start, came to is in its project's
//! records ([`crate::job_records`]).
//!
//! Lanes are a registry keyed by name (`gpu` 1, `light` 2, `agent` 2 by default), so a new lane (e.g. a local-model
//! lane) is one more [`Lane`] entry, not a code change. A spec names its lane, or gets `gpu`/`light` from its `gpu`
//! flag like the TS queue.
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast;

pub use ovs_media::CancellationToken;

use crate::events::{CoreEvent, EventBus};
use crate::job_records::Records;

pub const LANE_GPU: &str = "gpu";
pub const LANE_LIGHT: &str = "light";
pub const LANE_AGENT: &str = "agent";
/// Model installs (large downloads): one at a time, never holding a slot thumbnails need.
pub const LANE_INSTALL: &str = "install";
/// Chains (spec: agent chains): a chain mostly waits for its steps' jobs, so it holds no gpu or agent slot.
pub const LANE_CHAIN: &str = "chain";
/// Last lines kept per job (R6).
pub const MAX_LOG: usize = 200;
/// I6: finished jobs kept (newest first), of the previews' small ones ([`crate::work::fate`] has none) and of the others
/// apart, so hundreds of proxies push out nobody's render. Queued and running jobs are always kept, and so is a failed
/// one of the others while its project is open: somebody still has to read why.
pub const MAX_FINISHED_JOBS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

impl JobState {
    pub fn is_live(self) -> bool {
        matches!(self, JobState::Queued | JobState::Running)
    }
}

/// The wire job (`GET /api/jobs`, WS `job` events).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub label: String,
    /// What it works on (a file or a model name), so the studio can say the job in the user's language; `label` stays
    /// the English line for agents and logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    pub state: JobState,
    pub progress: f64,
    pub eta_sec: Option<f64>,
    pub error: Option<String>,
    /// A job Hugging Face refused (a model's download): which answer (`NeedsAccount`, `AcceptTerms`), or what this
    /// computer lacks (`NoEncoder`, `MissingTool`); the page to open and the settings section that fixes it, so the
    /// studio and agents need not read `error`'s words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_settings: Option<String>,
    /// Absent until the job finishes with a value (TS `undefined`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    pub gpu: bool,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub log: Vec<String>,
    /// How much work it is (frames for masks), so its time can be guessed from an earlier job of its kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Which earlier jobs its time may be guessed from, when its kind alone does not say (see [`JobSpec::work`]).
    #[serde(skip)]
    pub like: Option<String>,
    /// A queued job's place in its lane, once somebody changed the order ([`Jobs::move_before`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<usize>,
    /// The lane it goes through.
    #[serde(default)]
    pub lane: String,
    /// The agent that asked for it ([`asked`]); absent when the person did, or OVS itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

tokio::task_local! {
    /// The agent whose request is being answered.
    static ASKER: Option<String>;
}

/// The agent a request's body names as its `actor`; `None` for the person.
pub fn asker(body: &Value) -> Option<String> {
    let a = &body["actor"];
    (a["kind"] == "agent").then(|| a["name"].as_str().map(String::from))?
}

/// Answers a request: the jobs it starts say that agent `by` asked for them ([`Job::by`]).
pub async fn asked<F: Future>(by: Option<String>, answer: F) -> F::Output {
    ASKER.scope(by, answer).await
}

/// How a job's run ends badly. `Cancelled` (or any error after a cancel) ends the job `cancelled` with no error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobError {
    Cancelled,
    Failed(String),
    /// Failed because the user has something to do first (see [`Job::error_code`]); `message` is the words for the user.
    Refused {
        code: String,
        message: String,
        url: Option<String>,
        settings: Option<String>,
    },
}

impl JobError {
    /// The words of a failure (`None`: cancelled).
    pub fn message(&self) -> Option<&str> {
        match self {
            JobError::Cancelled => None,
            JobError::Failed(m) | JobError::Refused { message: m, .. } => Some(m),
        }
    }

    pub fn failed(e: impl std::fmt::Display) -> Self {
        JobError::Failed(e.to_string())
    }
}

/// What the computer lacks keeps its code, so the studio says it in the user's language with the way to mend it.
impl From<ovs_media::MediaError> for JobError {
    fn from(e: ovs_media::MediaError) -> Self {
        use ovs_media::MediaError;
        let (code, url) = match &e {
            MediaError::Cancelled => return JobError::Cancelled,
            MediaError::MissingTool { .. } => ("MissingTool", None),
            MediaError::NoEncoder => ("NoEncoder", Some(ovs_media::MEDIA_FEATURE_PACK.into())),
            _ => return JobError::failed(e),
        };
        JobError::Refused {
            code: code.into(),
            message: e.to_string(),
            url,
            settings: None,
        }
    }
}

pub type JobFuture = Pin<Box<dyn Future<Output = Result<Value, JobError>> + Send>>;
pub type JobRun = Box<dyn FnOnce(JobCtx) -> JobFuture + Send>;

pub struct JobSpec {
    pub kind: String,
    pub label: String,
    pub gpu: bool,
    /// The lane; `None` = `gpu` when `gpu` is set, else `light`.
    pub lane: Option<String>,
    pub run: JobRun,
    pub size: Option<f64>,
    pub like: Option<String>,
    /// Its progress is that of one step of it at a time, not of the whole job (see [`JobSpec::bar_of_a_step`]).
    pub step_bar: bool,
    pub subject: Option<String>,
    /// See [`JobSpec::beside_a_model`].
    pub beside: bool,
}

impl JobSpec {
    pub fn new<F, Fut>(kind: &str, label: impl Into<String>, gpu: bool, run: F) -> Self
    where
        F: FnOnce(JobCtx) -> Fut + Send + 'static,
        Fut: Future<Output = Result<Value, JobError>> + Send + 'static,
    {
        JobSpec {
            kind: kind.to_string(),
            label: label.into(),
            gpu,
            lane: None,
            run: Box::new(move |ctx| Box::pin(run(ctx))),
            size: None,
            like: None,
            step_bar: false,
            subject: None,
            beside: false,
        }
    }

    /// How much work it is (frames), for time guesses.
    pub fn with_size(mut self, size: f64) -> Self {
        self.size = Some(size);
        self
    }

    /// The work it does: its time is guessed only from jobs that were `like` it and of about this size, never from
    /// another job of its kind.
    pub fn work(mut self, w: crate::models::work::Work) -> Self {
        self.like = Some(w.like);
        self.size = Some(w.size);
        self
    }

    /// Its bar starts again with each step (a pipeline's models), so it says nothing of the time the job has left.
    pub fn bar_of_a_step(mut self) -> Self {
        self.step_bar = true;
        self
    }

    /// It can do without the graphics card: while a model's job ([`crate::work::holds_the_card`]) has its lane, it does
    /// not wait for it but runs beside it, one at a time, and [`JobCtx::off_the_card`] tells it to leave the card alone.
    pub fn beside_a_model(mut self) -> Self {
        self.beside = true;
        self
    }

    /// What it works on (a file or a model name): the studio builds the job's line from its kind and this.
    pub fn about(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    pub fn in_lane(mut self, lane: &str) -> Self {
        self.lane = Some(lane.to_string());
        self
    }
}

/// A lane: jobs in it run FIFO, at most `concurrency` at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lane {
    pub name: String,
    pub concurrency: usize,
}

impl Lane {
    pub fn new(name: &str, concurrency: usize) -> Self {
        Lane {
            name: name.to_string(),
            concurrency,
        }
    }
}

/// `gpu` (1: renders, proxies, OTIO exports never overlap), `light` (2: thumbnails, waveforms), `agent` (2: background
/// agents, so they never hold a light slot).
pub fn default_lanes() -> Vec<Lane> {
    vec![
        Lane::new(LANE_GPU, 1),
        Lane::new(LANE_LIGHT, 2),
        Lane::new(LANE_AGENT, 2),
        Lane::new(LANE_INSTALL, 1),
        Lane::new(LANE_CHAIN, 4),
    ]
}

/// What a running job gets: its cancel token, and progress/log reporters.
#[derive(Clone)]
pub struct JobCtx {
    id: String,
    cancel: CancellationToken,
    jobs: Jobs,
    off_card: bool,
}

impl JobCtx {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// A model holds the graphics card and its memory: this job works on the processor.
    pub fn off_the_card(&self) -> bool {
        self.off_card
    }

    pub fn cancel_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// 0..1; the ETA appears with the first progress after 5%, from the pace since then: what came before the bar moved
    /// (a model being loaded) is over and does not come again with every step.
    pub fn progress(&self, frac: f64) {
        self.progress_and(frac, None);
    }

    /// The job's progress now (0..1): a step that reports none of its own keeps the bar where it is.
    pub fn progress_now(&self) -> f64 {
        self.jobs
            .lock()
            .entries
            .get(&self.id)
            .map_or(0.0, |e| e.job.progress)
    }

    /// Progress and the result shown while running (a chain's steps), in one job event.
    pub fn progress_with_result(&self, frac: f64, v: Value) {
        self.progress_and(frac, Some(v));
    }

    fn progress_and(&self, frac: f64, result: Option<Value>) {
        let mut g = self.jobs.lock();
        let Some(e) = g.entries.get_mut(&self.id) else {
            return;
        };
        if e.job.state != JobState::Running {
            return;
        }
        let p = if frac.is_nan() {
            0.0
        } else {
            frac.clamp(0.0, 1.0)
        };
        let back = p < e.job.progress;
        e.job.progress = p;
        if let Some(v) = result {
            e.job.result = Some(v);
        }
        if back {
            e.pace = None;
            e.job.eta_sec = None;
        }
        if p >= 0.05 && !e.step_bar {
            let now = now_ms();
            let (at, from) = *e.pace.get_or_insert((now, p));
            if now > at && p > from {
                let sec = (now - at) as f64 / 1000.0;
                e.job.eta_sec = Some((1.0 - p) * sec / (p - from));
            }
        }
        let snap = e.job.clone();
        self.jobs.emit(snap);
    }

    /// Shows `v` as the job's result while it runs (a chain's steps); the end value replaces it.
    pub fn set_result(&self, v: Value) {
        let mut g = self.jobs.lock();
        let Some(e) = g.entries.get_mut(&self.id) else {
            return;
        };
        e.job.result = Some(v);
        let snap = e.job.clone();
        self.jobs.emit(snap);
    }

    pub fn log(&self, line: impl Into<String>) {
        let mut g = self.jobs.lock();
        let Some(e) = g.entries.get_mut(&self.id) else {
            return;
        };
        e.job.log.push(line.into());
        if e.job.log.len() > MAX_LOG {
            let cut = e.job.log.len() - MAX_LOG;
            e.job.log.drain(..cut);
        }
        let snap = e.job.clone();
        self.jobs.emit(snap);
    }
}

struct Entry {
    job: Job,
    lane: String,
    run: Option<JobRun>,
    cancel: CancellationToken,
    /// The agent that started it ([`starter`]).
    starter: Option<String>,
    step_bar: bool,
    beside: bool,
    /// When its progress first passed 5%, and what it was then: its pace is counted from there.
    pace: Option<(i64, f64)>,
    /// The project that was open when it was asked for: its record is kept there.
    project: Option<PathBuf>,
}

struct LaneState {
    max: usize,
    running: usize,
    /// A job runs beside the lane's own ([`JobSpec::beside_a_model`]).
    beside: bool,
}

struct Inner {
    entries: HashMap<String, Entry>,
    order: Vec<String>,
    lanes: IndexMap<String, LaneState>,
    /// The open project's folder.
    project: Option<PathBuf>,
}

/// The job queue. Cheap to clone (shared state).
#[derive(Clone)]
pub struct Jobs {
    inner: Arc<Mutex<Inner>>,
    bus: Option<EventBus>,
    subs: broadcast::Sender<Job>,
    times: Arc<Mutex<Times>>,
    records: Records,
}

/// How long the last finished jobs took, by kind or, where the kind says too little, by the work ([`JobSpec::work`]);
/// kept in `<home>/job-times.json` when set.
#[derive(Default)]
struct Times {
    file: Option<std::path::PathBuf>,
    /// The one measured last at the end.
    done: IndexMap<String, Vec<Took>>,
}

/// One finished job: its seconds and its size.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Took {
    sec: f64,
    size: Option<f64>,
}

/// Runs kept of each work: the middle one is the guess, so one that had to load its model first, or found it loaded,
/// does not decide alone.
const RUNS: usize = 5;
/// Works kept (every change of a pipeline's code is a new one).
const WORKS: usize = 300;
/// A model's time grows with the size only roughly (loading does not, attention grows faster), so a run more than this
/// many times bigger or smaller says nothing.
const NEAR: f64 = 2.0;
/// Kinds always timed by their work: what an older OVS kept under the kind alone is not used.
const BY_WORK: [&str; 2] = ["generate", "pipeline"];

impl Jobs {
    /// A queue with [`default_lanes`]; job snapshots go to `bus` as `job` events when given.
    pub fn new(bus: Option<EventBus>) -> Self {
        Self::with_lanes(default_lanes(), bus)
    }

    pub fn with_lanes(lanes: Vec<Lane>, bus: Option<EventBus>) -> Self {
        let lanes = lanes
            .into_iter()
            .map(|l| {
                (
                    l.name,
                    LaneState {
                        max: l.concurrency.max(1),
                        running: 0,
                        beside: false,
                    },
                )
            })
            .collect();
        Jobs {
            inner: Arc::new(Mutex::new(Inner {
                entries: HashMap::new(),
                order: Vec::new(),
                lanes,
                project: None,
            })),
            bus,
            subs: broadcast::channel(4096).0,
            times: Arc::new(Mutex::new(Times::default())),
            records: Records::default(),
        }
    }

    /// Another project is open now, or none. What failed in the one before no longer has to stay.
    pub fn project_is(&self, dir: Option<&Path>) {
        let mut g = self.lock();
        g.project = dir.map(Path::to_path_buf);
        Self::prune(&mut g);
    }

    /// The jobs' records in their projects ([`crate::job_records`]).
    pub fn records(&self) -> &Records {
        &self.records
    }

    /// The failed jobs agent `id` started, the newest last; of the previews' small ones none.
    pub fn failed_of(&self, id: &str) -> Vec<Job> {
        let g = self.lock();
        let mine = g.order.iter().map(|i| &g.entries[i]).filter(|e| {
            e.job.state == JobState::Failed
                && e.starter.as_deref() == Some(id)
                && crate::work::fate(&e.job.kind).is_some()
        });
        mine.map(|e| e.job.clone()).collect()
    }

    /// Keeps job times in `file` (read now, written as jobs finish).
    pub fn set_times_file(&self, file: std::path::PathBuf) {
        let read: IndexMap<String, Vec<Took>> = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str::<IndexMap<String, Value>>(&t).ok())
            .map(|m| {
                m.into_iter()
                    .filter(|(k, _)| !BY_WORK.contains(&k.as_str()))
                    .filter_map(|(k, v)| {
                        // (An older OVS kept one run: `{sec, size}`.)
                        let runs = serde_json::from_value(v.clone())
                            .or_else(|_| serde_json::from_value(v).map(|t| vec![t]))
                            .ok()?;
                        Some((k, runs))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut t = self.times.lock().unwrap_or_else(|p| p.into_inner());
        t.done.extend(read);
        t.file = Some(file);
    }

    /// A guess at how long a job of `kind` takes: the middle one of the last finished ones, each scaled by size when
    /// both have one. `None` when none was measured, and for the kinds whose time depends on more ([`guess`](Self::guess)).
    pub fn guess_sec(&self, kind: &str, size: Option<f64>) -> Option<f64> {
        self.guess_from(kind, size, f64::INFINITY)
    }

    /// A guess at how long `job` takes from start to end, from earlier jobs that did the same work; `None` when none was
    /// measured (another pipeline's time says nothing of this one's).
    pub fn guess(&self, job: &Job) -> Option<f64> {
        match &job.like {
            Some(like) => self.guess_from(like, job.size, NEAR),
            None => self.guess_sec(&job.kind, job.size),
        }
    }

    fn guess_from(&self, key: &str, size: Option<f64>, near: f64) -> Option<f64> {
        let t = self.times.lock().unwrap_or_else(|p| p.into_inner());
        let mut secs: Vec<f64> = t
            .done
            .get(key)?
            .iter()
            .filter_map(|r| match (size, r.size) {
                (Some(s), Some(l)) if l > 0.0 => {
                    let by = s / l;
                    (by <= near && by >= 1.0 / near).then_some(r.sec * by)
                }
                _ => Some(r.sec),
            })
            .collect();
        secs.sort_by(f64::total_cmp);
        let mid = secs.len() / 2;
        match secs.len() {
            0 => None,
            n if n % 2 == 1 => Some(secs[mid]),
            _ => Some((secs[mid - 1] + secs[mid]) / 2.0),
        }
    }

    fn record_time(&self, job: &Job) {
        let (Some(start), Some(end)) = (job.started_at, job.ended_at) else {
            return;
        };
        let sec = (end - start).max(0) as f64 / 1000.0;
        let mut t = self.times.lock().unwrap_or_else(|p| p.into_inner());
        let key = job.like.as_ref().unwrap_or(&job.kind);
        let mut runs = t.done.shift_remove(key).unwrap_or_default();
        runs.push(Took {
            sec,
            size: job.size,
        });
        if runs.len() > RUNS {
            runs.remove(0);
        }
        t.done.insert(key.clone(), runs);
        if t.done.len() > WORKS {
            t.done.shift_remove_index(0);
        }
    }

    /// Writes the job times to their file (called without the jobs lock held: it is disk I/O).
    fn save_times(&self) {
        let t = self.times.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(file) = &t.file {
            // Not flushed: guesses at how long a job takes; without them the first job of a kind shows none.
            let _ = std::fs::write(file, serde_json::json!(t.done).to_string());
        }
    }

    /// Every job snapshot, in emit order (the TS `jobs.on('job')`).
    pub fn subscribe(&self) -> broadcast::Receiver<Job> {
        self.subs.subscribe()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Called with the lock held, so snapshots go out in state-change order.
    fn emit(&self, job: Job) {
        if let Some(bus) = &self.bus {
            bus.emit(&CoreEvent::Job { job: job.clone() });
        }
        let _ = self.subs.send(job);
    }

    /// Queues a job (it starts at once when its lane has room) and returns its queued snapshot. Must be called
    /// inside a tokio runtime.
    pub fn add(&self, spec: JobSpec) -> Job {
        self.add_with(spec, false).0
    }

    /// [`add`](Self::add), unless a live (queued or running) job of the same kind and label exists: that job comes
    /// back with `false`. The check and the add happen under one lock, so two requests for the same file at once start
    /// one job.
    pub fn add_unique(&self, spec: JobSpec) -> (Job, bool) {
        self.add_with(spec, true)
    }

    fn add_with(&self, spec: JobSpec, unique: bool) -> (Job, bool) {
        let lane = spec.lane.clone().unwrap_or_else(|| {
            if spec.gpu {
                LANE_GPU.to_string()
            } else {
                LANE_LIGHT.to_string()
            }
        });
        let job = Job {
            id: random_uuid(),
            kind: spec.kind,
            label: spec.label,
            subject: spec.subject,
            state: JobState::Queued,
            progress: 0.0,
            eta_sec: None,
            error: None,
            error_code: None,
            error_url: None,
            error_settings: None,
            result: None,
            gpu: spec.gpu,
            created_at: now_ms(),
            started_at: None,
            ended_at: None,
            log: Vec::new(),
            size: spec.size,
            like: spec.like,
            place: None,
            lane: lane.clone(),
            by: ASKER.try_with(Clone::clone).ok().flatten(),
        };
        let snapshot = job.clone();
        let mut g = self.lock();
        if unique
            && let Some(e) = g.entries.values().find(|e| {
                e.job.kind == snapshot.kind
                    && e.job.label == snapshot.label
                    && e.job.state.is_live()
            })
        {
            return (e.job.clone(), false);
        }
        let known = g.lanes.contains_key(&lane);
        let project = g.project.clone();
        if let Some(p) = &project {
            self.records.write(p, &job);
        }
        g.entries.insert(
            job.id.clone(),
            Entry {
                job: job.clone(),
                lane: lane.clone(),
                run: Some(spec.run),
                cancel: CancellationToken::new(),
                starter: starter(),
                step_bar: spec.step_bar,
                beside: spec.beside,
                pace: None,
                project,
            },
        );
        g.order.push(job.id.clone());
        self.emit(job);
        if known {
            self.pump(&mut g);
        } else {
            let e = g.entries.get_mut(&snapshot.id).expect("just added");
            e.run = None;
            e.job.error = Some(format!("unknown job lane {lane}"));
            self.finish(&mut g, &snapshot.id, JobState::Failed, false);
        }
        (snapshot, true)
    }

    /// A queued job ends `cancelled` without running; a running one gets its token cancelled.
    pub fn cancel(&self, id: &str) {
        self.cancel_in(&mut self.lock(), id);
    }

    /// [`cancel`](Self::cancel), when the agent `agent` started the job.
    pub fn cancel_own(&self, id: &str, agent: &str) -> CancelOwn {
        let mut g = self.lock();
        match g.entries.get(id).map(|e| e.starter.as_deref()) {
            None => CancelOwn::Missing,
            Some(None) => CancelOwn::NotAnAgents,
            Some(Some(s)) if s != agent => CancelOwn::AnotherAgents,
            Some(Some(_)) => {
                self.cancel_in(&mut g, id);
                CancelOwn::Yes
            }
        }
    }

    /// The agent that started a job ([`starter`]).
    pub fn starter_of(&self, id: &str) -> Option<String> {
        self.lock().entries.get(id)?.starter.clone()
    }

    fn cancel_in(&self, g: &mut Inner, id: &str) {
        let Some(e) = g.entries.get_mut(id) else {
            return;
        };
        match e.job.state {
            JobState::Queued => {
                e.run = None;
                self.finish(g, id, JobState::Cancelled, false);
            }
            JobState::Running => e.cancel.cancel(),
            _ => {}
        }
    }

    /// Puts queued job `id` at place `to` (0 first) among the queued jobs of its kind; jobs of other kinds keep their
    /// places in the lane. The lane's waiting jobs in their new order; `None` when it is not waiting (any more).
    pub fn move_queued(&self, id: &str, to: usize) -> Option<Vec<String>> {
        self.reorder(id, |ids, kind_of| {
            let kind = kind_of(id);
            let slots: Vec<usize> = (0..ids.len())
                .filter(|&k| kind_of(&ids[k]) == kind)
                .collect();
            let mut own: Vec<String> = slots.iter().map(|&k| ids[k].clone()).collect();
            let from = own.iter().position(|i| i == id)?;
            let moved = own.remove(from);
            own.insert(to.min(own.len()), moved);
            for (k, i) in slots.into_iter().zip(own) {
                ids[k] = i;
            }
            Some(())
        })
    }

    /// Puts queued job `id` right before `before` in its lane, or last (`None`), whatever kinds they are: what a job
    /// makes was settled when it was asked for, so their order changes only when each is ready. `None` when one of the
    /// two is not waiting (any more).
    pub fn move_before(&self, id: &str, before: Option<&str>) -> Option<Vec<String>> {
        self.reorder(id, |ids, _| {
            ids.retain(|i| i != id);
            let at = match before {
                Some(b) => ids.iter().position(|i| i == b)?,
                None => ids.len(),
            };
            ids.insert(at, id.to_string());
            Some(())
        })
    }

    /// Changes the order of what waits in the lane of `id`. What the previews need ([`crate::work::readies`]) keeps
    /// its turn: the user never sees it wait.
    fn reorder(
        &self,
        id: &str,
        change: impl FnOnce(&mut Vec<String>, &dyn Fn(&str) -> String) -> Option<()>,
    ) -> Option<Vec<String>> {
        let mut g = self.lock();
        let lane = g.entries.get(id)?.lane.clone();
        let slots: Vec<usize> = (0..g.order.len())
            .filter(|&k| {
                let e = &g.entries[&g.order[k]];
                e.job.state == JobState::Queued
                    && e.lane == lane
                    && !crate::work::readies(&e.job.kind)
            })
            .collect();
        let mut ids: Vec<String> = slots.iter().map(|&k| g.order[k].clone()).collect();
        if !ids.iter().any(|i| i == id) {
            return None;
        }
        change(&mut ids, &|i| g.entries[i].job.kind.clone())?;
        for (n, (&slot, i)) in slots.iter().zip(&ids).enumerate() {
            g.order[slot] = i.clone();
            if let Some(e) = g.entries.get_mut(i)
                && e.job.place != Some(n)
            {
                e.job.place = Some(n);
                self.emit(e.job.clone());
            }
        }
        Some(ids)
    }

    /// The lanes and how many jobs each runs at once, in order.
    pub fn lanes(&self) -> Vec<(String, usize)> {
        self.lock()
            .lanes
            .iter()
            .map(|(n, l)| (n.clone(), l.max))
            .collect()
    }

    /// The lane a job is in.
    pub fn lane_of(&self, id: &str) -> Option<String> {
        self.lock().entries.get(id).map(|e| e.lane.clone())
    }

    /// Cancels every live job of `kind` (Stop ends all chains).
    pub fn cancel_kind(&self, kind: &str) {
        let ids: Vec<String> = self
            .list()
            .into_iter()
            .filter(|j| j.kind == kind && j.state.is_live())
            .map(|j| j.id)
            .collect();
        for id in ids {
            self.cancel(&id);
        }
    }

    /// Waits until none of `ids` is live any more, `most` at the longest.
    pub async fn ended(&self, ids: &[String], most: std::time::Duration) {
        let live = |id: &String| self.get(id).is_some_and(|j| j.state.is_live());
        let all = async {
            while ids.iter().any(live) {
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        };
        let _ = tokio::time::timeout(most, all).await;
    }

    pub fn list(&self) -> Vec<Job> {
        let g = self.lock();
        g.order.iter().map(|id| g.entries[id].job.clone()).collect()
    }

    pub fn get(&self, id: &str) -> Option<Job> {
        self.lock().entries.get(id).map(|e| e.job.clone())
    }

    /// `timed`: how long it took says how long the next one takes.
    fn finish(&self, g: &mut Inner, id: &str, state: JobState, timed: bool) {
        if let Some(e) = g.entries.get_mut(id) {
            e.job.state = state;
            e.job.ended_at = Some(now_ms());
            e.job.eta_sec = None;
            if state == JobState::Done {
                e.job.progress = 1.0;
            }
            let snap = e.job.clone();
            if state == JobState::Done && timed {
                self.record_time(&snap);
            }
            if let Some(p) = &e.project {
                self.records.write(p, &snap);
            }
            self.emit(snap);
        }
        Self::prune(g);
    }

    fn prune(g: &mut Inner) {
        // Of the small ones, and of the others.
        let mut finished = [0, 0];
        let mut drop: Vec<String> = Vec::new();
        for id in g.order.iter().rev() {
            let e = &g.entries[id];
            if e.job.state.is_live() {
                continue;
            }
            let other = crate::work::fate(&e.job.kind).is_some();
            if other && e.job.state == JobState::Failed && e.project == g.project {
                continue;
            }
            let n = &mut finished[usize::from(other)];
            *n += 1;
            if *n > MAX_FINISHED_JOBS {
                drop.push(id.clone());
            }
        }
        if drop.is_empty() {
            return;
        }
        for id in &drop {
            g.entries.remove(id);
        }
        g.order.retain(|id| g.entries.contains_key(id));
    }

    fn pump(&self, g: &mut Inner) {
        let ids: Vec<String> = g.order.clone();
        for id in ids {
            let e = &g.entries[&id];
            if e.job.state != JobState::Queued {
                continue;
            }
            let (lane, can) = (e.lane.clone(), e.beside);
            let model = can
                && g.entries.values().any(|o| {
                    o.lane == lane
                        && o.job.state == JobState::Running
                        && crate::work::holds_the_card(&o.job.kind)
                });
            let Some(ls) = g.lanes.get_mut(&lane) else {
                continue;
            };
            let off_card = ls.running >= ls.max;
            match off_card {
                false => ls.running += 1,
                true if model && !ls.beside => ls.beside = true,
                true => continue,
            }
            let e = g.entries.get_mut(&id).expect("listed");
            let Some(run) = e.run.take() else {
                continue;
            };
            e.job.state = JobState::Running;
            e.job.started_at = Some(now_ms());
            let snap = e.job.clone();
            let ctx = JobCtx {
                id: id.clone(),
                cancel: e.cancel.clone(),
                jobs: self.clone(),
                off_card,
            };
            self.emit(snap);
            let jobs = self.clone();
            tokio::spawn(async move {
                // The job runs in its own task: a panic (or an abort) surfaces as a JoinError here, so settle()
                // always runs and the lane slot is always freed (jobs.ts turns any throw into `failed`).
                let out = match tokio::spawn(run(ctx.clone())).await {
                    Ok(out) => out,
                    Err(e) if e.is_panic() => Err(JobError::Failed(panic_message(e.into_panic()))),
                    Err(_) => Err(JobError::Cancelled),
                };
                jobs.settle(&ctx, &lane, out);
            });
        }
    }

    fn settle(&self, ctx: &JobCtx, lane: &str, out: Result<Value, JobError>) {
        let mut g = self.lock();
        let aborted = ctx.cancel.is_cancelled();
        let state = match out {
            Ok(v) => {
                // `Value::Null` stands for a run that returns nothing (TS `undefined`): `result` stays absent.
                if !v.is_null()
                    && let Some(e) = g.entries.get_mut(&ctx.id)
                {
                    e.job.result = Some(v);
                }
                if aborted {
                    JobState::Cancelled
                } else {
                    JobState::Done
                }
            }
            Err(JobError::Cancelled) => JobState::Cancelled,
            Err(JobError::Failed(_) | JobError::Refused { .. }) if aborted => JobState::Cancelled,
            Err(JobError::Failed(m)) => {
                if let Some(e) = g.entries.get_mut(&ctx.id) {
                    e.job.error = Some(m);
                }
                JobState::Failed
            }
            Err(JobError::Refused {
                code,
                message,
                url,
                settings,
            }) => {
                if let Some(e) = g.entries.get_mut(&ctx.id) {
                    e.job.error = Some(message);
                    e.job.error_code = Some(code);
                    e.job.error_url = url;
                    e.job.error_settings = settings;
                }
                JobState::Failed
            }
        };
        self.finish(&mut g, &ctx.id, state, !ctx.off_card);
        if let Some(ls) = g.lanes.get_mut(lane) {
            match ctx.off_card {
                true => ls.beside = false,
                false => ls.running = ls.running.saturating_sub(1),
            }
        }
        self.pump(&mut g);
        drop(g);
        if state == JobState::Done {
            self.save_times();
        }
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// The request header a tool connection names itself with: a random id for as long as the connection lives, so a job
/// knows which agent started it. Two agents may have the same name; no two have the same id.
pub const AGENT_HEADER: &str = "x-ovs-agent";

tokio::task_local! {
    static STARTER: Option<String>;
}

/// Runs `f` with the jobs it adds marked as started by the agent `id` (none: the user, or OVS itself).
pub async fn started_by<F: Future>(id: Option<String>, f: F) -> F::Output {
    STARTER.scope(id, f).await
}

/// The answer header that names an agent's failed jobs (their ids, the newest last), so it hears of one it does not wait
/// for with whatever it does next.
pub const FAILED_HEADER: &str = "x-ovs-failed-jobs";

/// The agent whose request runs now, by its [`AGENT_HEADER`].
pub fn starter() -> Option<String> {
    STARTER.try_with(Clone::clone).ok().flatten()
}

/// What [`Jobs::cancel_own`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelOwn {
    /// It is the agent's: cancelled, or it had ended already.
    Yes,
    /// The user started it, or OVS itself.
    NotAnAgents,
    /// Another agent did (or this one, on an earlier connection).
    AnotherAgents,
    Missing,
}

/// `n` random bytes from the OS (tokens).
pub fn random_bytes(n: usize) -> std::io::Result<Vec<u8>> {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(b)
}

pub fn hex(b: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

/// A v4 UUID like `crypto.randomUUID()`.
pub fn random_uuid() -> String {
    // Job/agent ids are not secrets: fall back to fastrand if the OS RNG is unavailable.
    let mut b = random_bytes(16).unwrap_or_else(|_| (0..16).map(|_| fastrand::u8(..)).collect());
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex(&b);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// `job panicked: <message>`. Only the panic payload (what `panic!` was given) is used: the source location the panic
/// hook prints to stderr is never part of the job's error.
fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    let msg = payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string());
    format!("job panicked: {msg}")
}
