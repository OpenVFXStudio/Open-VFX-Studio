//! The long-lived engine the core keeps (spec 2026-12-09-model-engine-design.md, § The engine process): one
//! `python -m ovs_engine engine` in the shared environment runs every family recipe's generation and keeps its loaded
//! parts between runs (protocol: `engine/ovs_engine/engine.py`).
//!
//! - Each run gets its pick here: every part's installed variant and place for the GPU memory free now plus what the
//!   engine itself holds, less a margin ([`vram_budget`]), and a share of system RAM (the user's memory share).
//! - Work that changes what it has loaded (pip into its environment, removing a family's files) stops it first
//!   ([`Engines::stop_for`], [`Engines::try_hold_stopped`]).
//! - A dead engine fails its job with its last error line; the next job starts a new one.
//! - Cancel asks the engine; if it has not answered in [`CANCEL_LIMIT`] (a part still loading) it is killed.
//! - Other GPU work calls [`Engines::make_room`] first: the engine parks its parts in RAM.
//! - A pipeline ([`Engines::pipeline`], stage 3c) runs agent code with several models; when it asks for a one-shot
//!   model the engine parks its parts and the core runs that model inline in the same job, the slot still held.
//! - A pipeline whose answer says `changed` (its code may have changed the engine's Python state) leaves the engine
//!   marked: once it sits unused for [`QUIET`], a fresh one replaces it and `warm` loads the parts the old one held
//!   into RAM again ([`Inner::refresh`]). A job that needs the engine meanwhile cancels the warm and goes on; a marked
//!   engine itself takes no other job (a run or pipeline that finds it restarts it first).
//! - It stops after the user's idle time unused (never when it is 0), and on [`Engines::free`].
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::Models;
use super::family::Family;
use super::install::Runs;
use super::recipe::Recipe;
use super::variants::{Budget, PickError, Place, RunPick, Vram, on, pick_run, vram_budget};
use crate::jobs::{JobCtx, JobError};
use crate::process::{
    BoxFuture, BoxRead, BoxWrite, ChildProc, SpawnSpec, Spawned, Spawner, Stream, spawn_with,
};

/// How long the engine may take to start, or to answer `park`, `unload` and a run's `status` (moving a part takes
/// seconds).
const ASK_LIMIT: Duration = Duration::from_secs(120);
/// How long [`Engines::status`] waits for an answer before saying what the engine said last (the studio asks often).
const STATUS_LIMIT: Duration = Duration::from_secs(10);
/// How long a run may take to stop after a cancel before the engine is killed.
pub const CANCEL_LIMIT: Duration = Duration::from_secs(5);
/// How long `quit` may take before the engine is killed.
const QUIT_LIMIT: Duration = Duration::from_secs(5);
/// How often the idle timer looks at the settings while the engine is set never to stop.
const RECHECK: Duration = Duration::from_secs(5 * 60);
/// Log lines kept to say why an engine stopped.
const TAIL: usize = 12;
/// The part of a generate job's progress the run fills (the rest is importing its files).
const SPAN: (f64, f64) = (0.0, 0.95);
/// How long a changed engine must sit unused (no run holding it, none waiting for it) before it is refreshed: pipelines
/// in a row restart it once, after the last.
pub const QUIET: Duration = Duration::from_secs(2);

/// The engine slot, held (empty) while work changes the environment or files an engine would load: a run that wants
/// the engine waits for it to drop.
pub struct EngineHold {
    _slot: tokio::sync::OwnedMutexGuard<Option<Live>>,
    inner: Arc<Inner>,
    installing: bool,
}

impl Drop for EngineHold {
    fn drop(&mut self) {
        if self.installing {
            self.inner.installing.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Counts a run while it holds the engine.
struct RunFlag(Arc<Inner>);

impl Drop for RunFlag {
    fn drop(&mut self) {
        self.0.runs.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Counts work waiting for the engine slot, and cancels a refresh's warm as it starts: work never waits for a warm.
struct Want(Arc<Inner>);

impl Want {
    fn new(inner: &Arc<Inner>) -> Want {
        // Counted before the refresh is told: a refresh that starts after this sees the count (both SeqCst).
        inner.wanted.fetch_add(1, Ordering::SeqCst);
        inner.interrupt();
        Want(inner.clone())
    }
}

impl Drop for Want {
    fn drop(&mut self) {
        self.0.wanted.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What starting an engine takes, owned: a refresh starts one outside any job.
#[derive(Clone)]
struct Starter {
    spawner: Arc<dyn Spawner>,
    spec: SpawnSpec,
    /// The parked-parts ceiling (GB) it starts with.
    ram_gb: f64,
    /// The OVS home (the idle timer reads the settings there).
    home: PathBuf,
}

impl Starter {
    fn new(m: &Models, ram_gb: f64) -> Starter {
        let mut spec = super::install::engine_spec(m, "engine", Runs::NoModel).stdin_piped();
        spec = m.paths.apply_env(spec);
        // A run never downloads; PYTHONUTF8 (in env_vars) keeps Korean paths in its output readable.
        spec = spec.env("HF_HUB_OFFLINE", "1");
        if ram_gb > 0.0 {
            spec = spec.env("OVS_ENGINE_RAM_GB", format!("{ram_gb}"));
        }
        Starter {
            spawner: m.spawner.clone(),
            spec,
            ram_gb,
            home: m.paths.home.clone(),
        }
    }
}

/// How a refresh attempt went.
enum Refresh {
    /// Not now (work came, or the engine is held): wait for the next quiet.
    Again,
    /// Done, or nothing left to do.
    Over,
}

/// The core's engines: one for now (the shared environment's), started by the first family run.
pub struct Engines {
    inner: Arc<Inner>,
}

struct Inner {
    /// Held for a whole run, park, status or stop: one exchange with the engine at a time.
    live: Arc<tokio::sync::Mutex<Option<Live>>>,
    /// The start or end of the last run (the idle clock).
    last_used: std::sync::Mutex<Instant>,
    /// Counts engines started, so an old engine's idle timer leaves a new one alone.
    started: AtomicU64,
    /// The last status the engine gave (what [`Engines::status`] says while a run holds the engine).
    last_status: std::sync::Mutex<Value>,
    /// Holds alive that stop the engine for an install (pip).
    installing: std::sync::atomic::AtomicUsize,
    /// Runs (generations) holding the engine now.
    runs: std::sync::atomic::AtomicUsize,
    /// Work waiting for the engine slot now ([`Want`]).
    wanted: AtomicUsize,
    /// The generation of an engine a pipeline changed (0: none): it is refreshed once quiet.
    changed: AtomicU64,
    /// A refresh task is alive (one at a time).
    refresher: AtomicBool,
    /// A refresh holds the engine slot (the status says `refreshing`).
    refreshing: AtomicBool,
    /// Cancels the running refresh's warm (set while a refresh runs).
    interrupt: std::sync::Mutex<Option<CancellationToken>>,
    /// How the next refresh starts its engine (the last changed pipeline's settings).
    starter: std::sync::Mutex<Option<Starter>>,
    /// The last `{family, pick, files}` sent per family id: what a warm loads again.
    sent: std::sync::Mutex<BTreeMap<String, Value>>,
    /// The family ids the last run readied the engine for: a run of another model gets a fresh engine.
    last_families: std::sync::Mutex<Vec<String>>,
}

/// A running engine process.
struct Live {
    generation: u64,
    stdin: BoxWrite,
    /// stdout and stderr lines; closed once both end (the engine is gone).
    lines: mpsc::UnboundedReceiver<(Stream, String)>,
    child: Box<dyn ChildProc>,
    /// Its last log lines (stderr and stdout that is not protocol).
    tail: Vec<String>,
    /// Its last `{"error"}` line that belonged to no run.
    last_error: Option<String>,
    /// The RAM ceiling (GB) it was started with.
    ceiling_gb: f64,
    /// The last run's answer said `changed` (a pipeline's code may have changed its Python state).
    changed: bool,
}

/// Why an exchange with the engine got no answer.
#[derive(Debug, PartialEq)]
enum Unanswered {
    /// Its output ended: it exited or crashed.
    Dead,
    /// No answer in time.
    Slow,
}

/// How a run ended other than with a result.
enum Ended {
    /// The run's own error (the engine goes on).
    Failed(String),
    /// Cancelled and the engine answered.
    Cancelled,
    /// Cancelled, and the engine did not answer in time or died: it must go.
    CancelledGone,
    /// The engine died during the run: its last words.
    Dead(String),
}

/// What a run heard that needs the core.
enum Heard {
    /// Its result.
    Result(Value),
    /// A pipeline's ask (`{id, ask, model, inputs, out}`): a one-shot model to run for it, or (`{id, ask, release}`)
    /// the kept one to end.
    Ask(Map<String, Value>),
}

/// Answers a pipeline's ask (`{id, ask, model, inputs, out}`): the one-shot model's result (`{kind, files, …}`), or
/// why not (its words reach the agent's code as an exception); `Cancelled` when the job was stopped meanwhile. With
/// `{release: true}` instead of a model (from the kit, and once when the run is over) it ends a model kept loaded.
pub type AnswerAsk =
    Box<dyn FnMut(Map<String, Value>) -> BoxFuture<'static, Result<Value, JobError>> + Send>;

enum Idle {
    /// Working (a run holds it): not idle.
    Busy,
    NotYet,
    Stopped,
    /// No engine, or another one than the timer's.
    Gone,
}

/// Reads `\n`-separated lines into `tx` (a trailing `\r` removed, invalid UTF-8 replaced).
fn pump(r: BoxRead, kind: Stream, tx: mpsc::UnboundedSender<(Stream, String)>) {
    tokio::spawn(async move {
        let mut r = BufReader::new(r);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match r.read_until(b'\n', &mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    while matches!(buf.last(), Some(b'\n' | b'\r')) {
                        buf.pop();
                    }
                    if tx
                        .send((kind, String::from_utf8_lossy(&buf).into_owned()))
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    });
}

/// `l` as a protocol object (a JSON object on stdout), else `None` (log output).
fn protocol(kind: Stream, l: &str) -> Option<Map<String, Value>> {
    if kind != Stream::Stdout {
        return None;
    }
    match serde_json::from_str::<Value>(l.trim()) {
        Ok(Value::Object(o)) => Some(o),
        _ => None,
    }
}

impl Live {
    fn new(sp: Spawned, generation: u64) -> Option<Live> {
        let Spawned {
            stdin,
            stdout,
            stderr,
            child,
        } = sp;
        let (tx, rx) = mpsc::unbounded_channel();
        pump(stdout?, Stream::Stdout, tx.clone());
        if let Some(e) = stderr {
            pump(e, Stream::Stderr, tx);
        }
        Some(Live {
            generation,
            stdin: stdin?,
            lines: rx,
            child,
            tail: Vec::new(),
            last_error: None,
            ceiling_gb: 0.0,
            changed: false,
        })
    }

    /// Its output has ended: it is gone.
    fn gone(&self) -> bool {
        self.lines.is_closed() && self.lines.is_empty()
    }

    async fn send(&mut self, v: &Value) -> bool {
        self.stdin
            .write_all(format!("{v}\n").as_bytes())
            .await
            .is_ok()
            && self.stdin.flush().await.is_ok()
    }

    /// A log line: kept for the last words, and in the job's log when there is one.
    fn note(&mut self, line: String, ctx: Option<&JobCtx>) {
        if line.trim().is_empty() {
            return;
        }
        if let Some(ctx) = ctx {
            ctx.log(line.clone());
        }
        self.tail.push(line);
        if self.tail.len() > TAIL {
            self.tail.remove(0);
        }
    }

    /// What it said last that explains a stop: its last error line, else its last log line.
    fn last_words(&self) -> String {
        self.last_error
            .clone()
            .or_else(|| self.tail.last().cloned())
            .unwrap_or_else(|| "it gave no reason".to_string())
    }

    /// Sends `req` (none: only listens) and waits up to `limit` for the line holding `key`; returns its value. Lines of
    /// an earlier run (with an `id`) are skipped.
    async fn ask(
        &mut self,
        req: Option<Value>,
        key: &str,
        limit: Duration,
    ) -> Result<Value, Unanswered> {
        if let Some(req) = req
            && !self.send(&req).await
        {
            return Err(Unanswered::Dead);
        }
        let deadline = Instant::now() + limit;
        loop {
            let Ok(next) = tokio::time::timeout_at(deadline, self.lines.recv()).await else {
                return Err(Unanswered::Slow);
            };
            let Some((kind, line)) = next else {
                return Err(Unanswered::Dead);
            };
            let Some(o) = protocol(kind, &line) else {
                self.note(line, None);
                continue;
            };
            if let Some(v) = o.get(key) {
                return Ok(v.clone());
            }
            if !o.contains_key("id")
                && let Some(e) = o.get("error").and_then(Value::as_str)
            {
                self.last_error = Some(e.to_string());
            }
        }
    }

    /// Runs `req` (a `run` line with `id`) to its end, reporting to `ctx`.
    async fn run(&mut self, ctx: &JobCtx, id: &str, req: &Value) -> Result<Value, Ended> {
        if !self.send(req).await {
            return Err(Ended::Dead(self.last_words()));
        }
        // Set once a cancel was asked: the engine must have answered by then.
        let mut deadline: Option<Instant> = None;
        loop {
            match self.next(ctx, id, &mut deadline).await? {
                Heard::Result(v) => return Ok(v),
                // Only a pipeline asks; an ask from a family run is refused so the engine does not wait.
                Heard::Ask(o) => {
                    let no = json!({"op": "answer", "id": id, "ask": o.get("ask").cloned().unwrap_or(Value::Null),
                        "error": "only a pipeline can ask the core to run a model"});
                    if !self.send(&no).await {
                        return Err(Ended::Dead(self.last_words()));
                    }
                }
            }
        }
    }

    /// Runs `req` (a `pipeline` line with `id`) to its end, reporting to `ctx`: each ask the engine sends is given to
    /// `answer` (a one-shot model run in this job) and its outcome written back. A cancel while `answer` runs stops it
    /// (it ends `Cancelled`) and then asks the engine to stop, as for a run.
    async fn pipeline(
        &mut self,
        ctx: &JobCtx,
        id: &str,
        req: &Value,
        answer: &mut AnswerAsk,
    ) -> Result<Value, Ended> {
        if !self.send(req).await {
            return Err(Ended::Dead(self.last_words()));
        }
        let mut deadline: Option<Instant> = None;
        loop {
            let o = match self.next(ctx, id, &mut deadline).await? {
                Heard::Result(v) => return Ok(v),
                Heard::Ask(o) => o,
            };
            let n = o.get("ask").cloned().unwrap_or(Value::Null);
            let line = match answer(o).await {
                Ok(result) => json!({"op": "answer", "id": id, "ask": n, "result": result}),
                // The job was stopped: the next wait tells the engine.
                Err(JobError::Cancelled) if ctx.is_cancelled() => continue,
                Err(e) => json!({"op": "answer", "id": id, "ask": n,
                    "error": e.message().unwrap_or("the model was stopped")}),
            };
            if !self.send(&line).await {
                return Err(Ended::Dead(self.last_words()));
            }
        }
    }

    /// Waits for the next thing the engine says about run `id` that ends it or needs the core: its result, its error
    /// (as [`Ended`]) or an ask. Progress and messages go to `ctx`; a cancel of the job asks the engine to stop and
    /// sets `deadline`, after which the engine is given [`CANCEL_LIMIT`] to answer (asks are then ignored).
    async fn next(
        &mut self,
        ctx: &JobCtx,
        id: &str,
        deadline: &mut Option<Instant>,
    ) -> Result<Heard, Ended> {
        let (lo, hi) = SPAN;
        let cancel = ctx.cancel_token();
        loop {
            let next = match *deadline {
                None => tokio::select! {
                    l = self.lines.recv() => l,
                    () = cancel.cancelled() => {
                        ctx.log("Stopping…".to_string());
                        let _ = self.send(&json!({"op": "cancel", "id": id})).await;
                        *deadline = Some(Instant::now() + CANCEL_LIMIT);
                        continue;
                    }
                },
                Some(d) => match tokio::time::timeout_at(d, self.lines.recv()).await {
                    Ok(l) => l,
                    Err(_) => {
                        ctx.log(format!(
                            "The engine did not stop within {} s; stopping it.",
                            CANCEL_LIMIT.as_secs()
                        ));
                        return Err(Ended::CancelledGone);
                    }
                },
            };
            let Some((kind, line)) = next else {
                return Err(if deadline.is_some() {
                    Ended::CancelledGone
                } else {
                    Ended::Dead(self.last_words())
                });
            };
            let Some(o) = protocol(kind, &line) else {
                self.note(line, Some(ctx));
                continue;
            };
            if o.get("id").and_then(Value::as_str) != Some(id) {
                if !o.contains_key("id")
                    && let Some(e) = o.get("error").and_then(Value::as_str)
                {
                    self.last_error = Some(e.to_string());
                    ctx.log(e.to_string());
                }
                continue;
            }
            // A pipeline's answer says when its code may have changed the engine: `result.changed`, or `changed`
            // beside its error.
            let yes = Some(&Value::Bool(true));
            if o.get("changed") == yes || o.get("result").and_then(|r| r.get("changed")) == yes {
                self.changed = true;
            }
            if let Some(p) = o.get("progress").and_then(Value::as_f64) {
                ctx.progress(lo + (hi - lo) * p.clamp(0.0, 1.0));
            }
            if let Some(msg) = o.get("message").and_then(Value::as_str) {
                ctx.log(msg.to_string());
            }
            if let Some(e) = o.get("error").and_then(Value::as_str) {
                return Err(if deadline.is_some() {
                    Ended::Cancelled
                } else {
                    Ended::Failed(e.to_string())
                });
            }
            if let Some(result) = o.get("result") {
                if deadline.is_some() {
                    return Err(Ended::Cancelled);
                }
                ctx.progress(hi);
                return Ok(Heard::Result(result.clone()));
            }
            if o.contains_key("ask") && deadline.is_none() {
                return Ok(Heard::Ask(o));
            }
        }
    }

    /// Sends `warm` (`id`, `families`) and waits for its answer: `{loaded, skipped}`, or how it ended. `stop` cancels it
    /// without waiting for the answer (`Ended::Cancelled` at once): the engine stops the warm once the part it is
    /// loading is in, and a run sent meanwhile waits in the engine for that, then runs (the warm's late answer is a
    /// line of another id, which the run skips). A warm still working after [`ASK_LIMIT`] per part (and one more for
    /// the engine's imports) is cancelled the same way and ends `Failed`: a wedged load does not keep the slot.
    async fn warm(
        &mut self,
        id: &str,
        families: Vec<Value>,
        stop: &CancellationToken,
    ) -> Result<Value, Ended> {
        let parts: usize = families
            .iter()
            .map(|f| f["pick"].as_object().map_or(0, Map::len))
            .sum();
        let limit = ASK_LIMIT * u32::try_from(parts + 1).unwrap_or(u32::MAX);
        let deadline = tokio::time::sleep(limit);
        tokio::pin!(deadline);
        if !self
            .send(&json!({"op": "warm", "id": id, "families": families}))
            .await
        {
            return Err(Ended::Dead(self.last_words()));
        }
        loop {
            let next = tokio::select! {
                l = self.lines.recv() => l,
                () = stop.cancelled() => {
                    if !self.send(&json!({"op": "cancel", "id": id})).await {
                        return Err(Ended::Dead(self.last_words()));
                    }
                    return Err(Ended::Cancelled);
                }
                () = &mut deadline => {
                    if !self.send(&json!({"op": "cancel", "id": id})).await {
                        return Err(Ended::Dead(self.last_words()));
                    }
                    return Err(Ended::Failed(format!(
                        "it was still loading after {} s",
                        limit.as_secs()
                    )));
                }
            };
            let Some((kind, line)) = next else {
                return Err(Ended::Dead(self.last_words()));
            };
            let Some(o) = protocol(kind, &line) else {
                self.note(line, None);
                continue;
            };
            if o.get("id").and_then(Value::as_str) != Some(id) {
                if !o.contains_key("id")
                    && let Some(e) = o.get("error").and_then(Value::as_str)
                {
                    self.last_error = Some(e.to_string());
                }
                continue;
            }
            if let Some(e) = o.get("error").and_then(Value::as_str) {
                return Err(Ended::Failed(e.to_string()));
            }
            if let Some(result) = o.get("result") {
                return Ok(result.clone());
            }
        }
    }

    /// Kills it (and what it started) and waits a moment for the exit.
    async fn kill(mut self) {
        let _ = self.child.kill_tree().await;
        let _ = tokio::time::timeout(QUIT_LIMIT, self.child.wait()).await;
    }

    /// Asks it to quit; kills it if it has not within a few seconds.
    async fn quit(mut self) {
        let _ = self.send(&json!({"op": "quit"})).await;
        let _ = self.stdin.shutdown().await;
        if tokio::time::timeout(QUIT_LIMIT, self.child.wait())
            .await
            .is_err()
        {
            self.kill().await;
        }
    }

    /// Drops its parts (`unload`) and quits: GPU and RAM are free, and nothing in the environment is loaded.
    async fn stop(mut self) {
        if !self.gone() {
            let _ = self
                .ask(Some(json!({"op": "unload"})), "unloaded", ASK_LIMIT)
                .await;
        }
        self.quit().await;
    }
}

/// What [`Engines::status`] answers for an engine status `s` (`busy`: a run holds the engine, so `s` is what it said
/// last). `ramGb` is the ceiling for parked parts.
fn status_of(s: &Value, busy: bool) -> Value {
    let mut v = json!({
        "running": true,
        "parts": s.get("parts").cloned().unwrap_or_else(|| json!([])),
        "vramFreeGb": s.get("vramFreeGb").cloned().unwrap_or(Value::Null),
        "ramGb": s.get("ramGb").cloned().unwrap_or(Value::Null),
    });
    if busy {
        v["busy"] = json!(true);
    }
    v
}

/// The `warm` families for an engine status `status`: each family part it held (not add-ons) whose variant is the one
/// last sent for that family (`sent`: family id → `{family, pick, files}`), to load into RAM, with that request's files
/// for those parts and its `shared` folder. The least recently used first, so the fresh engine ends with the same
/// order of use.
fn warm_families(status: &Value, sent: &BTreeMap<String, Value>) -> Vec<Value> {
    let mut order: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for p in status["parts"].as_array().into_iter().flatten().rev() {
        let (Some(fid), Some(part), Some(variant)) = (
            p["family"].as_str(),
            p["part"].as_str(),
            p["variant"].as_str(),
        ) else {
            continue;
        };
        if fid == "addon" {
            continue;
        }
        let at = match order.iter().position(|(f, _)| f == fid) {
            Some(at) => at,
            None => {
                order.push((fid.to_string(), Vec::new()));
                order.len() - 1
            }
        };
        order[at].1.push((part.to_string(), variant.to_string()));
    }
    let mut out = Vec::new();
    for (fid, parts) in order {
        let Some(req) = sent.get(&fid) else { continue };
        let (mut pick, mut files) = (Map::new(), Map::new());
        for (part, variant) in parts {
            if req["pick"][&part]["variant"].as_str() != Some(variant.as_str()) {
                continue;
            }
            let Some(f) = req["files"].get(&part) else {
                continue;
            };
            pick.insert(part.clone(), json!({"variant": variant, "place": "ram"}));
            files.insert(part, f.clone());
        }
        if pick.is_empty() {
            continue;
        }
        if let Some(s) = req["files"].get("shared") {
            files.insert("shared".into(), s.clone());
        }
        out.push(json!({"family": req["family"], "familyId": fid, "pick": pick, "files": files}));
    }
    out
}

/// GPU memory the engine's status says its parts hold.
fn gpu_held(status: &Value) -> f64 {
    status["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["place"] == "gpu")
        .filter_map(|p| p["gb"].as_f64())
        .sum()
}

/// What a run plans with: the GPU's free memory now (`nvidia-smi`) plus `held_gb`, what the engine holds; when
/// nvidia-smi cannot say, the card alone (what the engine holds is on it already).
async fn vram_now(m: &Models, card_gb: f64, held_gb: f64) -> Vram {
    match crate::usage::gpu_usage_with(m.spawner.clone()).await {
        Some(u) => Vram::FreeNow {
            free_gb: (u.vram_total_gb - u.vram_used_gb).max(0.0),
            held_gb,
        },
        None => Vram::FreeNow {
            free_gb: card_gb,
            held_gb: 0.0,
        },
    }
}

/// Each picked part's file (a GGUF's single file, else its folder in the snapshot) and `shared`, the snapshot holding
/// the recipe's own files (configs, tokenizer, scheduler).
fn part_files(
    m: &Models,
    r: &Recipe,
    f: &Family,
    pick: &RunPick,
) -> Result<Map<String, Value>, JobError> {
    let mut files = Map::new();
    let mut first: Option<PathBuf> = None;
    for (part, chosen) in &pick.parts {
        let v = f
            .parts
            .get(part)
            .and_then(|p| p.variants.iter().find(|v| v.id == chosen.variant))
            .ok_or_else(|| {
                JobError::failed(format!(
                    "{}: {part} has no variant {}",
                    f.name, chosen.variant
                ))
            })?;
        let snap = m.snapshot_dir(&v.files);
        let path = match v.file.as_deref() {
            Some(file) => snap.join(file),
            None => snap.join(part),
        };
        first.get_or_insert(snap);
        files.insert(part.clone(), json!(path.to_string_lossy()));
    }
    let shared = r.files.first().map(|s| m.snapshot_dir(s)).or(first);
    if let Some(s) = shared {
        files.insert("shared".into(), json!(s.to_string_lossy()));
    }
    Ok(files)
}

/// The pick, for the job log.
fn describe(pick: &RunPick) -> String {
    let parts: Vec<String> = pick
        .parts
        .iter()
        .map(|(part, c)| {
            let place = match c.place {
                Place::Gpu => "on the GPU",
                Place::RamThenGpu => "in RAM, moved to the GPU when used",
                Place::Offload => "streamed from RAM (slow)",
            };
            format!("{part} {} {place}", c.variant)
        })
        .collect();
    format!("Using {}.", parts.join(", "))
}

/// Part → the variants of `r` a run may load: those installed; only `only`'s for its part (a trial); only the forced
/// one for each part of `force` (each must be installed).
fn installed_for(
    m: &Models,
    r: &Recipe,
    only: Option<&(String, String)>,
    force: Option<&BTreeMap<String, String>>,
) -> Result<BTreeMap<String, Vec<String>>, JobError> {
    let mut installed = m.installed_variants(&r.id);
    if let Some((part, id)) = only {
        installed.insert(part.clone(), vec![id.clone()]);
    }
    for (part, id) in force.into_iter().flatten() {
        if !installed.get(part).is_some_and(|ids| ids.contains(id)) {
            return Err(JobError::failed(format!(
                "{}: the {part} variant {id} is not installed any more.",
                r.name
            )));
        }
        installed.insert(part.clone(), vec![id.clone()]);
    }
    Ok(installed)
}

/// [`pick_run`], its refusal worded for the job.
fn pick_for(
    r: &Recipe,
    family: &Family,
    installed: &BTreeMap<String, Vec<String>>,
    budget: Budget,
    quality: super::variants::Quality,
) -> Result<RunPick, JobError> {
    pick_run(family, installed, budget, quality).map_err(|e| {
        JobError::failed(match e {
            PickError::NotInstalled(e) => {
                format!("{}: {e}. Install it again to fix this.", r.name)
            }
            PickError::NoRoom(e) => format!(
                "{}: {e}. Close other programs, or let models use more memory in Settings.",
                r.name
            ),
        })
    })
}

/// GPU memory add-ons take beside the model (their `bytes`), in GB.
fn addon_gb<'a>(addons: impl Iterator<Item = &'a Value>) -> f64 {
    addons.filter_map(|a| a["bytes"].as_f64()).sum::<f64>() / (1024.0 * 1024.0 * 1024.0)
}

/// What [`Engines::pipeline`] runs.
#[derive(Debug, Clone, Copy)]
pub struct PipelineRun<'a> {
    /// The agent's code (the engine compiles it as `pipeline.py`).
    pub code: &'a str,
    pub name: Option<&'a str>,
    /// The declared models, installed: families run in the engine, the others are one-shot models.
    pub models: &'a [Recipe],
    /// Model → part → variant those parts run with (Make again, exact; a technique's pin); each must be installed.
    pub force: &'a BTreeMap<String, BTreeMap<String, String>>,
    /// The declared add-ons: id → record (`{id, name, kind, dir, bytes, weight?, encoder?, class?, modes?}`).
    pub addons: &'a Map<String, Value>,
    /// Assets already turned into paths, the seed set.
    pub inputs: &'a Map<String, Value>,
    pub out: &'a Path,
}

/// How [`Engines::run_with`] takes a family; the default is what a generation does.
#[derive(Debug, Clone, Copy, Default)]
pub struct RunWith<'a> {
    /// The family to run (one not kept yet: an agent-made family being tried from its `next/` folder); none: the
    /// recipe's, read from disk.
    pub family: Option<&'a Family>,
    /// (part, variant) that part runs with, of those installed (a trial runs the version its install just put in, not
    /// another one installed earlier).
    pub only: Option<&'a (String, String)>,
    /// part → variant those parts run with (Make again, exact: the card's); each must be installed. The other parts
    /// are picked as usual.
    pub force: Option<&'a BTreeMap<String, String>>,
    /// Start a fresh engine for this run: the family's code changed, and the engine keeps a `family.py` once read.
    pub fresh: bool,
    /// The add-ons of this run, resolved (see [`super::generate::prepare`]): they go to the engine in
    /// `inputs["addons"]`, and their bytes count in the GPU memory the run plans.
    pub addons: &'a [Value],
}

impl Default for Engines {
    fn default() -> Self {
        Engines::new()
    }
}

impl Engines {
    pub fn new() -> Engines {
        Engines {
            inner: Arc::new(Inner {
                live: Arc::new(tokio::sync::Mutex::new(None)),
                last_used: std::sync::Mutex::new(Instant::now()),
                started: AtomicU64::new(0),
                last_status: std::sync::Mutex::new(json!({"parts": []})),
                installing: Default::default(),
                runs: Default::default(),
                wanted: Default::default(),
                changed: AtomicU64::new(0),
                refresher: AtomicBool::new(false),
                refreshing: AtomicBool::new(false),
                interrupt: std::sync::Mutex::new(None),
                starter: std::sync::Mutex::new(None),
                sent: std::sync::Mutex::new(BTreeMap::new()),
                last_families: std::sync::Mutex::new(Vec::new()),
            }),
        }
    }

    /// Keeps `req` (`{family, pick, files}`) as the last sent for family `fid`.
    fn keep_sent(&self, fid: &str, req: Value) {
        self.inner.sent.lock().unwrap().insert(fid.to_string(), req);
    }

    fn touch(&self) {
        *self.inner.last_used.lock().unwrap() = Instant::now();
    }

    fn remember(&self, status: &Value) {
        *self.inner.last_status.lock().unwrap() = status.clone();
    }

    /// Runs family recipe `r` with `inputs` into `out` in the engine (started if none runs); its result.
    pub async fn run(
        &self,
        m: &Models,
        ctx: &JobCtx,
        r: &Recipe,
        inputs: &Map<String, Value>,
        out: &Path,
    ) -> Result<Value, JobError> {
        self.run_with(m, ctx, r, inputs, out, RunWith::default())
            .await
    }

    /// [`Engines::run`], taking the family and its parts as `how` says (a trial).
    pub async fn run_with(
        &self,
        m: &Models,
        ctx: &JobCtx,
        r: &Recipe,
        inputs: &Map<String, Value>,
        out: &Path,
        how: RunWith<'_>,
    ) -> Result<Value, JobError> {
        let fid = r
            .family
            .as_deref()
            .ok_or_else(|| JobError::failed(format!("{} is not a model family", r.name)))?;
        let read;
        let family = match how.family {
            Some(f) => f,
            None => {
                read = m.family_of(r).ok_or_else(|| {
                    JobError::failed(format!(
                        "{} needs the model family {fid}, which is missing or unreadable.",
                        r.name
                    ))
                })?;
                &read
            }
        };
        let installed = installed_for(m, r, how.only, how.force)?;
        let sys = m.system().await;
        // The user's settings, read now: a change applies to this run without a restart.
        let settings = m.settings().await;
        let ram_gb = sys.ram_gb * settings.engine_ram_share;
        let (mut slot, _run) = self.lock_run(ctx).await?;
        let ids = how.addons.iter().filter_map(|a| a["id"].as_str());
        super::checked::before_addons(m, ids.map(str::to_string).collect()).await?;
        let held = self
            .ready(m, ctx, &mut slot, ram_gb, how.fresh, &[(r, family)])
            .await?;
        let budget = Budget {
            vram_gb: (vram_budget(vram_now(m, sys.gpu.vram_gb, held).await)
                - addon_gb(how.addons.iter()))
            .max(0.0),
            ram_gb,
        };
        let can = on(family, sys.gpu.backend());
        let pick = pick_for(r, &can, &installed, budget, settings.model_quality)?;
        ctx.log(describe(&pick));
        if pick.slow {
            ctx.log("Not every part fits in GPU memory now, so this run is slower.".to_string());
        }
        let files = part_files(m, r, family, &pick)?;
        if slot.is_none() {
            *slot = Some(self.start(m, ctx, ram_gb).await?);
        }
        let Some(live) = slot.as_mut() else {
            return Err(JobError::failed("the engine is not running"));
        };
        let id = ctx.id().to_string();
        let mut inputs = inputs.clone();
        if !how.addons.is_empty() {
            inputs.insert("addons".into(), Value::Array(how.addons.to_vec()));
        }
        let req = json!({
            "op": "run",
            "id": id,
            "family": family.dir.to_string_lossy(),
            "familyId": family.id,
            "pick": pick.parts,
            "files": files,
            "inputs": inputs,
            "out": out.to_string_lossy(),
        });
        self.keep_sent(
            &family.id,
            json!({"family": req["family"], "familyId": family.id, "pick": req["pick"], "files": req["files"]}),
        );
        let ended = live.run(ctx, &id, &req).await;
        // Only a pipeline's code changes the engine (Decision 2); a family's own run never restarts it.
        live.changed = false;
        self.touch();
        Self::end(&mut slot, ended).await
    }

    /// Runs a pipeline (stage 3c, Decision 1) in the engine (started if none runs): `run.code` with every declared
    /// model (a family's pick and files, chosen as for a run; a one-shot model as `{"oneShot": true}`), the declared
    /// add-ons' records and the inputs. Each ask the engine sends while the code runs goes to `answer`, in this job:
    /// the engine has parked its parts first, and the engine slot stays held (no other run starts meanwhile). Its
    /// result: `{outputs, steps, engine}`.
    pub async fn pipeline(
        &self,
        m: &Models,
        ctx: &JobCtx,
        run: PipelineRun<'_>,
        mut answer: AnswerAsk,
    ) -> Result<Value, JobError> {
        let mut families: Vec<(&Recipe, Family)> = Vec::new();
        for r in run.models {
            if let Some(fid) = r.family.as_deref() {
                let f = m.family_of(r).ok_or_else(|| {
                    JobError::failed(format!(
                        "{} needs the model family {fid}, which is missing or unreadable.",
                        r.name
                    ))
                })?;
                families.push((r, f));
            }
        }
        let mut installed = Vec::new();
        for (r, _) in &families {
            installed.push(installed_for(m, r, None, run.force.get(&r.id))?);
        }
        let sys = m.system().await;
        let settings = m.settings().await;
        let ram_gb = sys.ram_gb * settings.engine_ram_share;
        let (mut slot, _run) = self.lock_run(ctx).await?;
        super::checked::before_addons(m, run.addons.keys().cloned().collect()).await?;
        let refs: Vec<(&Recipe, &Family)> = families.iter().map(|(r, f)| (*r, f)).collect();
        let held = self.ready(m, ctx, &mut slot, ram_gb, false, &refs).await?;
        // Each family is picked for the whole budget: the engine's memory manager moves parts between steps.
        let budget = Budget {
            vram_gb: (vram_budget(vram_now(m, sys.gpu.vram_gb, held).await)
                - addon_gb(run.addons.values()))
            .max(0.0),
            ram_gb,
        };
        let mut models = Map::new();
        for r in run.models {
            let Some(at) = families.iter().position(|(x, _)| x.id == r.id) else {
                let mut one = json!({"oneShot": true});
                if r.kept_loaded() {
                    one["keepLoaded"] = json!(true);
                }
                models.insert(r.id.clone(), one);
                continue;
            };
            let family = &families[at].1;
            let can = on(family, sys.gpu.backend());
            let pick = pick_for(r, &can, &installed[at], budget, settings.model_quality)?;
            ctx.log(format!("{}: {}", r.name, describe(&pick)));
            let files = part_files(m, r, family, &pick)?;
            let sent = json!({"family": family.dir.to_string_lossy(), "familyId": family.id, "pick": pick.parts, "files": files});
            self.keep_sent(&family.id, sent.clone());
            models.insert(r.id.clone(), sent);
        }
        if slot.is_none() {
            *slot = Some(self.start(m, ctx, ram_gb).await?);
        }
        let Some(live) = slot.as_mut() else {
            return Err(JobError::failed("the engine is not running"));
        };
        let id = ctx.id().to_string();
        let mut req = json!({
            "op": "pipeline",
            "id": id,
            "code": run.code,
            "models": models,
            "addons": run.addons,
            "inputs": run.inputs,
            "out": run.out.to_string_lossy(),
        });
        if let Some(n) = run.name {
            req["name"] = json!(n);
        }
        live.changed = false;
        let ended = live.pipeline(ctx, &id, &req, &mut answer).await;
        // However it ended, a one-shot model kept loaded for it goes before anything else gets the engine and the GPU.
        let _ = answer(Map::from_iter([("release".to_string(), json!(true))])).await;
        let changed = std::mem::take(&mut live.changed).then_some(live.generation);
        self.touch();
        let out = Self::end(&mut slot, ended).await;
        // The code may have changed the engine's Python state: a fresh engine takes over once it is idle (one that
        // was killed or died is gone already; the next run starts a new one).
        if let Some(g) = changed
            && slot.as_ref().is_some_and(|l| l.generation == g)
        {
            ctx.log(
                "The code may have changed the engine; a fresh engine takes over when it is free.",
            );
            self.inner.changed.store(g, Ordering::SeqCst);
            Inner::refresh_later(&self.inner, Starter::new(m, ram_gb));
        }
        out
    }

    /// Holds the engine slot for a run (waiting while another holds it, unless the job is cancelled), counted as a
    /// run while held.
    async fn lock_run(
        &self,
        ctx: &JobCtx,
    ) -> Result<(tokio::sync::MutexGuard<'_, Option<Live>>, RunFlag), JobError> {
        let _want = Want::new(&self.inner);
        let slot = match self.inner.live.try_lock() {
            Ok(s) => s,
            Err(_) => {
                ctx.log(self.wait_text().to_string());
                let cancel = ctx.cancel_token();
                tokio::select! {
                    s = self.inner.live.lock() => s,
                    () = cancel.cancelled() => return Err(JobError::Cancelled),
                }
            }
        };
        self.inner.runs.fetch_add(1, Ordering::SeqCst);
        let flag = RunFlag(self.inner.clone());
        self.touch();
        Ok((slot, flag))
    }

    /// Readies the held slot for a run of `families`: a dead engine goes; one started with another memory share (or
    /// any, when `fresh`) stops; packages a family needs that its install did not record go in. What the engine holds
    /// on the GPU now (free for this run: it moves its own parts).
    async fn ready(
        &self,
        m: &Models,
        ctx: &JobCtx,
        slot: &mut Option<Live>,
        ram_gb: f64,
        fresh: bool,
        families: &[(&Recipe, &Family)],
    ) -> Result<f64, JobError> {
        for (r, family) in families {
            super::checked::before_run(m, r, Some(family)).await?;
        }
        if let Some(gone) = slot.take_if(|l| l.gone()) {
            gone.kill().await;
        }
        // A pipeline may have changed this engine's Python state: it takes no other job. This run is the refresh (the
        // fresh engine loads what the run needs; no warm), so the refresh task finds nothing left to do.
        let marked = self.inner.changed.load(Ordering::SeqCst);
        if marked != 0
            && let Some(live) = slot.take_if(|l| l.generation == marked)
        {
            ctx.log("Restarting the engine: the last pipeline may have changed it…".to_string());
            let _ =
                self.inner
                    .changed
                    .compare_exchange(marked, 0, Ordering::SeqCst, Ordering::SeqCst);
            live.quit().await;
        }
        // The memory share changed since the engine started: its ceiling is fixed at start, so a fresh one takes over.
        if let Some(live) = slot.take_if(|l| (l.ceiling_gb - ram_gb).abs() > 1e-6) {
            ctx.log("The memory setting changed; restarting the engine…".to_string());
            live.stop().await;
        }
        // Another model than the engine last ran: a fresh engine. Dropping the previous model's parts inside the engine
        // leaves whatever its own code still references (LTX-2.5 kept 34 GB of RAM alive after its parts were dropped),
        // and the next model then loads on top of it. The same model keeps its engine and its loaded parts.
        let ids: Vec<String> = families.iter().map(|(_, f)| f.id.clone()).collect();
        let last = std::mem::replace(
            &mut *self
                .inner
                .last_families
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
            ids.clone(),
        );
        if !last.is_empty()
            && !ids.iter().all(|id| last.contains(id))
            && let Some(live) = slot.take()
        {
            ctx.log("Restarting the engine for another model, so the last model's memory is all given back…".to_string());
            live.stop().await;
        }
        // The family's code changed: the engine keeps a family.py once read (per folder), so a fresh one reads it.
        if fresh && let Some(live) = slot.take() {
            ctx.log("Restarting the engine to load the new code…".to_string());
            live.stop().await;
        }
        // Packages the family needs that its install did not record go in first. pip cannot replace files a running
        // engine has loaded (Windows refuses), so a live engine stops before it runs; this run starts a fresh one.
        for (r, family) in families {
            if !super::install::missing_family_packages(m, r, family).is_empty() {
                if let Some(live) = slot.take() {
                    ctx.log("Stopping the engine to install packages…".to_string());
                    live.stop().await;
                }
                super::install::add_family_packages(m, ctx, r, family).await?;
            }
        }
        Ok(match slot.as_mut() {
            None => 0.0,
            Some(live) => match live
                .ask(Some(json!({"op": "status"})), "status", ASK_LIMIT)
                .await
            {
                Ok(s) => {
                    self.remember(&s);
                    gpu_held(&s)
                }
                Err(Unanswered::Slow) => {
                    ctx.log("The engine did not say what it holds; planning with the GPU's free memory.".to_string());
                    0.0
                }
                Err(Unanswered::Dead) => {
                    if let Some(l) = slot.take() {
                        l.kill().await;
                    }
                    0.0
                }
            },
        })
    }

    /// What the end of a run means for its job; an engine that did not stop in time, or died, is killed.
    async fn end(slot: &mut Option<Live>, ended: Result<Value, Ended>) -> Result<Value, JobError> {
        match ended {
            Ok(v) => Ok(v),
            Err(Ended::Failed(e)) => Err(JobError::failed(e)),
            Err(Ended::Cancelled) => Err(JobError::Cancelled),
            Err(Ended::CancelledGone) => {
                if let Some(l) = slot.take() {
                    l.kill().await;
                }
                Err(JobError::Cancelled)
            }
            Err(Ended::Dead(words)) => {
                if let Some(l) = slot.take() {
                    l.kill().await;
                }
                Err(JobError::failed(format!("The engine stopped: {words}")))
            }
        }
    }

    /// Starts the engine and waits for its `ready`.
    async fn start(&self, m: &Models, ctx: &JobCtx, ram_gb: f64) -> Result<Live, JobError> {
        ctx.log("Starting the engine…".to_string());
        Inner::launch(&self.inner, &Starter::new(m, ram_gb), &ctx.cancel_token()).await
    }

    /// Other GPU work is about to start: the engine parks its parts in RAM. No engine: nothing. One that does not
    /// answer is stopped (its GPU memory must not stay taken).
    pub async fn make_room(&self) {
        let want = Want::new(&self.inner);
        let slot = self.inner.live.lock().await;
        drop(want);
        self.park(slot).await;
    }

    /// [`Engines::make_room`] that gives up when `cancel` fires while the engine is held (then `false`); `waiting` is
    /// called first when it has to wait.
    pub async fn make_room_for(
        &self,
        cancel: &tokio_util::sync::CancellationToken,
        waiting: impl FnOnce(&str),
    ) -> bool {
        let want = Want::new(&self.inner);
        let slot = match self.inner.live.try_lock() {
            Ok(s) => s,
            Err(_) => {
                waiting(self.wait_text());
                tokio::select! {
                    s = self.inner.live.lock() => s,
                    () = cancel.cancelled() => return false,
                }
            }
        };
        drop(want);
        self.park(slot).await;
        true
    }
}

impl Inner {
    /// Starts an engine as `s` says and waits for its `ready` (`cancel`: gives up, killing it); its idle timer starts.
    async fn launch(
        self: &Arc<Self>,
        s: &Starter,
        cancel: &CancellationToken,
    ) -> Result<Live, JobError> {
        let sp = spawn_with(s.spawner.clone(), s.spec.clone())
            .await
            .map_err(|e| JobError::failed(format!("The engine could not start: {e}")))?;
        let generation = self.started.fetch_add(1, Ordering::SeqCst) + 1;
        let Some(mut live) = Live::new(sp, generation) else {
            return Err(JobError::failed("The engine could not start: no pipes"));
        };
        let ready = tokio::select! {
            r = live.ask(None, "ready", ASK_LIMIT) => r,
            () = cancel.cancelled() => {
                live.kill().await;
                return Err(JobError::Cancelled);
            }
        };
        match ready {
            Ok(_) => {
                live.ceiling_gb = s.ram_gb;
                Inner::spawn_timer(self, generation, s.home.clone());
                Ok(live)
            }
            Err(why) => {
                let words = live.last_words();
                live.kill().await;
                Err(JobError::failed(if why == Unanswered::Slow {
                    format!("The engine did not start within {} s.", ASK_LIMIT.as_secs())
                } else {
                    format!("The engine stopped while starting: {words}")
                }))
            }
        }
    }

    /// Stops engine `generation` once it has sat unused for the user's idle time (`engineIdleMinutes`, read each
    /// time the timer wakes; 0 = never).
    fn spawn_timer(self: &Arc<Self>, generation: u64, home: PathBuf) {
        let weak: Weak<Inner> = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                let minutes = {
                    let home = home.clone();
                    tokio::task::spawn_blocking(move || {
                        crate::settings::load_settings(&home).engine_idle_minutes
                    })
                    .await
                    .unwrap_or(crate::settings::DEFAULT_IDLE_MINUTES)
                };
                let Some(inner) = weak.upgrade() else { return };
                if minutes == 0 {
                    // Until OVS closes: look again later, in case the user changes it.
                    drop(inner);
                    tokio::time::sleep(RECHECK).await;
                    continue;
                }
                let idle = Duration::from_secs(u64::from(minutes) * 60);
                let wait = {
                    let last = *inner.last_used.lock().unwrap();
                    (last + idle).saturating_duration_since(Instant::now())
                };
                drop(inner);
                tokio::time::sleep(wait.max(Duration::from_secs(1))).await;
                let Some(inner) = weak.upgrade() else { return };
                match inner.stop_idle(idle, Some(generation)).await {
                    Idle::Busy | Idle::NotYet => {}
                    Idle::Stopped | Idle::Gone => return,
                }
            }
        });
    }
}

impl Engines {
    async fn park(&self, mut slot: tokio::sync::MutexGuard<'_, Option<Live>>) {
        let Some(live) = slot.as_mut() else { return };
        if !live.gone()
            && live
                .ask(Some(json!({"op": "park"})), "parked", ASK_LIMIT)
                .await
                .is_ok()
        {
            return;
        }
        if let Some(l) = slot.take() {
            l.kill().await;
        }
    }

    /// What is loaded where: `{"running", "parts", "vramFreeGb", "ramGb"}` (`ramGb`: the ceiling for parked parts).
    /// While a run holds the engine, what it said last (with `"busy": true`); while a fresh engine takes over after a
    /// pipeline, also `"refreshing": true`. No engine: `{"running": false, "parts": []}`.
    pub async fn status(&self) -> Value {
        if self.installing() {
            return json!({"running": false, "parts": [], "installing": true});
        }
        let last = || {
            let mut v = status_of(&self.inner.last_status.lock().unwrap(), true);
            if self.inner.refreshing.load(Ordering::SeqCst) {
                v["refreshing"] = json!(true);
            }
            v
        };
        let Ok(mut slot) = self.inner.live.try_lock() else {
            return last();
        };
        if let Some(gone) = slot.take_if(|l| l.gone()) {
            gone.kill().await;
        }
        let Some(live) = slot.as_mut() else {
            return json!({"running": false, "parts": []});
        };
        match live
            .ask(Some(json!({"op": "status"})), "status", STATUS_LIMIT)
            .await
        {
            Ok(s) => {
                self.remember(&s);
                status_of(&s, false)
            }
            Err(Unanswered::Slow) => last(),
            Err(Unanswered::Dead) => {
                if let Some(l) = slot.take() {
                    l.kill().await;
                }
                json!({"running": false, "parts": []})
            }
        }
    }

    /// Frees the GPU and RAM: the engine drops its parts and quits.
    pub async fn free(&self) {
        let want = Want::new(&self.inner);
        let mut slot = self.inner.live.lock().await;
        drop(want);
        if let Some(live) = slot.take() {
            live.stop().await;
        }
    }

    /// [`Engines::free`] unless a run holds the engine: then nothing happens and it says `false` (it never waits for a run).
    pub async fn try_free(&self) -> bool {
        self.try_stop(|| {}).await
    }

    /// [`Engines::try_free`], calling `say` first when there is an engine to stop.
    pub async fn try_stop(&self, say: impl FnOnce()) -> bool {
        self.try_hold_stopped(say).await.is_some()
    }

    /// Stops the engine and keeps the engine slot locked: no run can start an engine until the returned hold is
    /// dropped. Never waits for a run: one that holds the engine gives `None` and nothing is stopped (a refresh is
    /// cancelled and waited for). `say` is called first when there is an engine to stop.
    pub async fn try_hold_stopped(&self, say: impl FnOnce()) -> Option<EngineHold> {
        let mut slot = loop {
            match self.inner.live.clone().try_lock_owned() {
                Ok(s) => break s,
                Err(_) if self.inner.interrupt.lock().unwrap().is_some() => {
                    self.inner.interrupt();
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(_) => return None,
            }
        };
        if let Some(live) = slot.take() {
            say();
            live.stop().await;
        }
        Some(self.hold(slot, false))
    }

    /// Stops the engine before work that changes what it has loaded (pip into its environment) and keeps the engine
    /// slot locked until the returned hold is dropped, so no run starts an engine meanwhile. Waits for a run to end
    /// (`waiting` is called first when it has to), or for `cancel` (then `None`, nothing stopped). `say` is called
    /// first when there is an engine to stop.
    pub async fn stop_for(
        &self,
        cancel: &tokio_util::sync::CancellationToken,
        waiting: impl FnOnce(),
        say: impl FnOnce(),
    ) -> Option<EngineHold> {
        let want = Want::new(&self.inner);
        let live = self.inner.live.clone();
        let mut slot = match live.clone().try_lock_owned() {
            Ok(s) => s,
            Err(_) => {
                waiting();
                tokio::select! {
                    s = live.lock_owned() => s,
                    () = cancel.cancelled() => return None,
                }
            }
        };
        drop(want);
        if let Some(live) = slot.take() {
            say();
            live.stop().await;
        }
        Some(self.hold(slot, true))
    }

    fn hold(
        &self,
        slot: tokio::sync::OwnedMutexGuard<Option<Live>>,
        installing: bool,
    ) -> EngineHold {
        if installing {
            self.inner.installing.fetch_add(1, Ordering::SeqCst);
        }
        EngineHold {
            _slot: slot,
            inner: self.inner.clone(),
            installing,
        }
    }

    /// An install holds the engine slot (it is stopped; its parts are gone).
    pub fn installing(&self) -> bool {
        self.inner.installing.load(Ordering::SeqCst) > 0
    }

    /// A generation holds the engine now.
    pub fn generation_running(&self) -> bool {
        self.inner.runs.load(Ordering::SeqCst) > 0
    }

    /// What to tell while waiting for the engine slot.
    pub fn wait_text(&self) -> &'static str {
        if self.installing() {
            "Waiting for the model install to finish…"
        } else {
            "Waiting for the engine…"
        }
    }

    /// Stops the engine if it has sat unused for `idle` (a run working on it is not idle).
    pub async fn stop_idle(&self, idle: Duration) {
        self.inner.stop_idle(idle, None).await;
    }
}

impl Inner {
    /// [`Engines::stop_idle`]; `generation`: only that engine.
    async fn stop_idle(&self, idle: Duration, generation: Option<u64>) -> Idle {
        let Ok(mut slot) = self.live.try_lock() else {
            return Idle::Busy;
        };
        match slot.as_ref() {
            None => return Idle::Gone,
            Some(l) if generation.is_some_and(|g| g != l.generation) => return Idle::Gone,
            Some(_) => {}
        }
        if self.last_used.lock().unwrap().elapsed() < idle {
            return Idle::NotYet;
        }
        if let Some(l) = slot.take() {
            l.quit().await;
        }
        Idle::Stopped
    }

    /// Cancels a running refresh's warm (nothing when none runs).
    fn interrupt(&self) {
        if let Some(t) = self.interrupt.lock().unwrap().as_ref() {
            t.cancel();
        }
    }

    /// Refreshes the changed engine once it has been quiet for [`QUIET`] (no run holding it, none waiting): one task at a
    /// time, which ends once no engine is marked changed. `starter`: how the fresh engine starts (the latest wins).
    fn refresh_later(inner: &Arc<Inner>, starter: Starter) {
        *inner.starter.lock().unwrap() = Some(starter);
        if inner.refresher.swap(true, Ordering::SeqCst) {
            return;
        }
        let weak = Arc::downgrade(inner);
        tokio::spawn(async move {
            loop {
                let Some(inner) = weak.upgrade() else { return };
                if inner.changed.load(Ordering::SeqCst) == 0 {
                    inner.refresher.store(false, Ordering::SeqCst);
                    // Marked again by a pipeline that still saw this task alive: go on.
                    if inner.changed.load(Ordering::SeqCst) != 0
                        && !inner.refresher.swap(true, Ordering::SeqCst)
                    {
                        continue;
                    }
                    return;
                }
                let since = inner.last_used.lock().unwrap().elapsed();
                let busy = inner.runs.load(Ordering::SeqCst) > 0
                    || inner.wanted.load(Ordering::SeqCst) > 0;
                if busy || since < QUIET {
                    drop(inner);
                    let wait = QUIET.saturating_sub(since);
                    tokio::time::sleep(wait.max(Duration::from_millis(250))).await;
                    continue;
                }
                if let Refresh::Again = inner.refresh().await {
                    drop(inner);
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
        });
    }

    /// One refresh attempt (see [`Inner::refresh_with`]), cancellable by work that wants the engine.
    async fn refresh(self: &Arc<Self>) -> Refresh {
        let stop = CancellationToken::new();
        *self.interrupt.lock().unwrap() = Some(stop.clone());
        let r = self.refresh_with(&stop).await;
        *self.interrupt.lock().unwrap() = None;
        self.refreshing.store(false, Ordering::SeqCst);
        r
    }

    /// With the changed engine idle: reads what it holds, stops it, starts a fresh one and warms those parts into RAM
    /// from the last request sent for each family. Work that wants the engine meanwhile cancels `stop`: before the old
    /// engine stops, the refresh gives way until the next quiet (the work runs in the old engine); during the warm,
    /// the warm is cancelled and the work runs in the fresh engine. Failures are only logged: the next run starts an
    /// engine as usual when none is up.
    async fn refresh_with(self: &Arc<Self>, stop: &CancellationToken) -> Refresh {
        // Work that came after the quiet check is counted here, or has cancelled `stop` (see `Want::new`).
        if self.wanted.load(Ordering::SeqCst) > 0 || self.runs.load(Ordering::SeqCst) > 0 {
            return Refresh::Again;
        }
        let Ok(mut slot) = self.live.clone().try_lock_owned() else {
            return Refresh::Again;
        };
        if stop.is_cancelled() {
            return Refresh::Again;
        }
        let marked = self.changed.load(Ordering::SeqCst);
        let unmark = || {
            let _ = self
                .changed
                .compare_exchange(marked, 0, Ordering::SeqCst, Ordering::SeqCst);
        };
        if let Some(gone) = slot.take_if(|l| l.gone()) {
            gone.kill().await;
        }
        let Some(old) = slot.as_mut().filter(|l| l.generation == marked) else {
            // That engine is gone already (killed, stopped or replaced): the next one starts fresh.
            unmark();
            return Refresh::Over;
        };
        self.refreshing.store(true, Ordering::SeqCst);
        let status = match old
            .ask(Some(json!({"op": "status"})), "status", STATUS_LIMIT)
            .await
        {
            Ok(s) => {
                *self.last_status.lock().unwrap() = s.clone();
                s
            }
            Err(_) => json!({"parts": []}),
        };
        if stop.is_cancelled() {
            return Refresh::Again;
        }
        let families = warm_families(&status, &self.sent.lock().unwrap());
        // Quit, no `unload` first: its exit frees GPU and RAM, and a changed engine may be slow to unload.
        if let Some(old) = slot.take() {
            old.quit().await;
        }
        unmark();
        let Some(starter) = self.starter.lock().unwrap().clone() else {
            return Refresh::Over;
        };
        // Work that came during the quit or the start does not wait for the fresh engine: it is given up (killed if
        // starting) and the slot left empty, so the work goes on (a run starts its own engine, as when none is up).
        if stop.is_cancelled() {
            return Refresh::Over;
        }
        let mut live = match Inner::launch(self, &starter, stop).await {
            Ok(l) => l,
            Err(JobError::Cancelled) => return Refresh::Over,
            Err(e) => {
                eprintln!(
                    "note: a fresh engine did not start after a pipeline ({}); the next run starts one",
                    e.message().unwrap_or("stopped")
                );
                return Refresh::Over;
            }
        };
        // A refreshed engine counts as just used (the idle timer).
        *self.last_used.lock().unwrap() = Instant::now();
        // Sent even with no parts: the engine imports the modules a pipeline's fingerprint watches, while idle.
        if !stop.is_cancelled() {
            let id = format!("warm-{}", live.generation);
            match live.warm(&id, families, stop).await {
                Ok(r) => {
                    for s in r["skipped"].as_array().into_iter().flatten() {
                        eprintln!(
                            "note: the fresh engine did not load {} {} again: {}",
                            s["family"], s["part"], s["why"]
                        );
                    }
                }
                Err(Ended::Failed(e)) => {
                    eprintln!("note: the fresh engine did not load its parts again: {e}");
                }
                Err(Ended::Dead(words)) => {
                    eprintln!(
                        "note: the fresh engine stopped while loading its parts again: {words}"
                    );
                    live.kill().await;
                    return Refresh::Over;
                }
                // Work wants the engine (`Cancelled`; a warm never ends `CancelledGone`): it goes on with the fresh
                // one, the warm stopping in the engine.
                Err(_) => {}
            }
        }
        *slot = Some(live);
        Refresh::Over
    }
}
