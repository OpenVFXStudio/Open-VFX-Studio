//! A one-shot model kept loaded between a pipeline's calls (a recipe's `keepLoaded`; spec
//! 2026-12-22-keep-model-loaded-design.md in Open-VFX-Studio-dev). `python -m ovs_engine keep` loads the adapter
//! once and runs its `generate` per job line; a model that does not say `keepLoaded` runs in a process per call
//! (`run_step`), as ever.
//!
//! One process at a time, for one pipeline run. It ends when any other model runs (another one-shot model, or a family:
//! the kit asks first), when the pipeline ends in any way, after a call that failed, and when the model's code, files or
//! environment are not those it was started with. What its being kept can break is not the pipeline's error: a kept
//! process that died, or ran out of GPU memory, is started again once and the call run again, the reason in the job's
//! log. A process that fails its first call fails as a model that is not kept does.
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

use crate::jobs::{JobCtx, JobError};
use crate::models::Models;
use crate::models::install::parse_engine_line;
use crate::models::recipe::Recipe;
use crate::process::{BoxWrite, ChildProc, SpawnSpec, Spawned, Stream, pump, spawn_with};

/// How long a process may take to exit once told (or killed).
const EXIT_LIMIT: Duration = Duration::from_secs(5);
/// How long its last lines may take after it exited or failed a call.
const LAST_LINES: Duration = Duration::from_secs(2);
/// Log lines kept to say why it stopped (as `run_step` keeps).
const TAIL: usize = 12;

/// The model kept for a pipeline run, if any.
#[derive(Default)]
pub(super) struct Keeper {
    live: Option<Live>,
}

/// What a process was started with: a call with anything else gets a fresh one.
#[derive(PartialEq)]
struct Same {
    spec: SpawnSpec,
    /// The job without its inputs and folder: the recipe's folder, the files' commits.
    job: Value,
    /// `adapter.py` and `recipe.json` (its packages: a new version's environment takes the same folder).
    code: [Option<Vec<u8>>; 2],
}

struct Live {
    name: String,
    same: Same,
    stdin: BoxWrite,
    lines: mpsc::UnboundedReceiver<(Stream, String)>,
    child: Box<dyn ChildProc>,
    tail: Vec<String>,
    /// Calls sent; each answer carries its number.
    calls: u64,
}

/// How a call ended without a result.
enum Ended {
    Cancelled,
    /// The model's own error.
    Failed(String),
    /// The process exited without an answer: its last words.
    Died(String),
}

impl Keeper {
    /// Runs `job` in the process kept for it, or a fresh one that is then kept.
    pub async fn run(
        &mut self,
        m: &Models,
        ctx: &JobCtx,
        r: &Recipe,
        spec: SpawnSpec,
        job: &Value,
        out: &Path,
    ) -> Result<Value, JobError> {
        let same = Same {
            spec: spec.clone(),
            job: {
                let mut j = job.clone();
                if let Some(o) = j.as_object_mut() {
                    o.remove("inputs");
                    o.remove("out");
                }
                j
            },
            code: ["adapter.py", "recipe.json"].map(|f| std::fs::read(r.dir.join(f)).ok()),
        };
        if self.live.as_ref().is_some_and(|l| l.same != same) {
            self.end(ctx).await;
        }
        let before = names(out);
        let mut same = Some(same);
        loop {
            let reused = self.live.is_some();
            if let Some(same) = same.take()
                && !reused
            {
                self.live = Some(Live::start(m, r, spec.clone(), same).await?);
            }
            let Some(live) = self.live.as_mut() else {
                return Err(JobError::failed("the model is not running"));
            };
            let why = match live.call(ctx, job).await {
                Ok(v) => return Ok(v),
                Err(why) => why,
            };
            let gone = self.live.take();
            let again = match (why, reused) {
                (Ended::Cancelled, _) => {
                    if let Some(l) = gone {
                        l.stop(ctx).await;
                    }
                    return Err(JobError::Cancelled);
                }
                (Ended::Died(words), true) => format!("{} stopped ({words})", r.name),
                (Ended::Failed(e), true) if e.to_lowercase().contains("out of memory") => {
                    format!("{} ran out of memory while it was kept loaded", r.name)
                }
                (Ended::Failed(e), _) => {
                    if let Some(l) = gone {
                        l.stop(ctx).await;
                    }
                    return Err(JobError::failed(e));
                }
                (Ended::Died(words), _) => {
                    let what = spec.program_name();
                    return Err(JobError::failed(format!("{what} failed: {words}")));
                }
            };
            ctx.log(format!("{again}; starting it again…"));
            if let Some(l) = gone {
                same = Some(l.stop(ctx).await);
            }
            // The next try finds the folder as the first one did.
            for f in names(out).difference(&before) {
                let p = out.join(f);
                let _ = std::fs::remove_file(&p).or_else(|_| std::fs::remove_dir_all(&p));
            }
        }
    }

    /// The kept process, if any, is told to go and has gone.
    pub async fn end(&mut self, ctx: &JobCtx) {
        if let Some(l) = self.live.take() {
            ctx.log(format!("Unloading {}…", l.name));
            l.stop(ctx).await;
        }
    }
}

/// What is in a folder.
fn names(dir: &Path) -> BTreeSet<OsString> {
    std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default()
}

impl Live {
    async fn start(m: &Models, r: &Recipe, spec: SpawnSpec, same: Same) -> Result<Live, JobError> {
        let spec = m.paths.apply_env(spec).stdin_piped();
        let what = spec.program_name();
        let Spawned {
            stdin,
            stdout,
            stderr,
            child,
        } = spawn_with(m.spawner.clone(), spec)
            .await
            .map_err(|e| JobError::failed(format!("{what}: {e}")))?;
        let (tx, lines) = mpsc::unbounded_channel();
        if let Some(s) = stdout {
            pump(s, Stream::Stdout, tx.clone());
        }
        if let Some(s) = stderr {
            pump(s, Stream::Stderr, tx);
        }
        Ok(Live {
            name: r.name.clone(),
            same,
            stdin: stdin
                .ok_or_else(|| JobError::failed(format!("{what} could not start: no pipes")))?,
            lines,
            child,
            tail: Vec::new(),
            calls: 0,
        })
    }

    /// Sends `job` and waits for its answer. The model's own progress is not the pipeline's: its bar stays.
    async fn call(&mut self, ctx: &JobCtx, job: &Value) -> Result<Value, Ended> {
        self.calls += 1;
        let mut line = job.clone();
        line["call"] = json!(self.calls);
        // A write that fails means it is gone: the wait below says how.
        let _ = self.stdin.write_all(format!("{line}\n").as_bytes()).await;
        let _ = self.stdin.flush().await;
        let cancel = ctx.cancel_token();
        let code = loop {
            let l = tokio::select! {
                Some((_, l)) = self.lines.recv() => l,
                c = self.child.wait() => break c.ok().flatten(),
                () = cancel.cancelled() => return Err(Ended::Cancelled),
            };
            if let Some(answer) = self.heard(ctx, l) {
                return answer;
            }
        };
        // It exited; its answer may still be in the pipe.
        let deadline = tokio::time::Instant::now() + LAST_LINES;
        while let Ok(Some((_, l))) = tokio::time::timeout_at(deadline, self.lines.recv()).await {
            if let Some(answer) = self.heard(ctx, l) {
                return answer;
            }
        }
        Err(Ended::Died(if self.tail.is_empty() {
            match code {
                Some(c) => format!("exit code {c}"),
                None => "it gave no reason".to_string(),
            }
        } else {
            self.tail.join(" | ")
        }))
    }

    /// One line it printed: to the job's log, or the answer to the running call.
    fn heard(&mut self, ctx: &JobCtx, l: String) -> Option<Result<Value, Ended>> {
        let Some(e) = parse_engine_line(&l) else {
            if !l.trim().is_empty() {
                ctx.log(l.clone());
                self.tail.push(l);
                if self.tail.len() > TAIL {
                    self.tail.remove(0);
                }
            }
            return None;
        };
        if let Some(msg) = e.message {
            ctx.log(msg);
        }
        // Only the running call's number: a line the model's own code printed is not an answer.
        let call = serde_json::from_str::<Value>(l.trim())
            .ok()
            .and_then(|v| v["call"].as_u64());
        if call != Some(self.calls) {
            return None;
        }
        match (e.error, e.result) {
            (Some(e), _) => Some(Err(Ended::Failed(e))),
            (None, Some(v)) => Some(Ok(v)),
            _ => None,
        }
    }

    /// Ends it and waits until it is gone (its GPU memory is free then): told by the end of its stdin, killed when the
    /// job was cancelled or it does not go. Its last lines still reach the log. What it was started with.
    async fn stop(mut self, ctx: &JobCtx) -> Same {
        let mut left = false;
        if !ctx.is_cancelled() {
            let _ = self.stdin.shutdown().await;
            drop(self.stdin);
            left = tokio::time::timeout(EXIT_LIMIT, self.child.wait())
                .await
                .is_ok();
        }
        if !left {
            let _ = self.child.kill_tree().await;
            let _ = tokio::time::timeout(EXIT_LIMIT, self.child.wait()).await;
        }
        let deadline = tokio::time::Instant::now() + LAST_LINES;
        while let Ok(Some((_, l))) = tokio::time::timeout_at(deadline, self.lines.recv()).await {
            if parse_engine_line(&l).is_none() && !l.trim().is_empty() {
                ctx.log(l);
            }
        }
        self.same
    }
}
