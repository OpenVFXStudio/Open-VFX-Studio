//! Chains (spec: Open-VFX-Studio-dev specs/2026-12-07-agent-chains-design.md): an agent hands the core several tool
//! calls; the core runs them in order as one run, passes each step's output to the steps that name it
//! (`{"$from": id, "path": "a.0.b"}`), waits for each step's job, and stops at the first failure. It runs in the
//! core, so it outlives the agent's turn and connection. Each step is the tool call itself, through the app's own
//! router: same checks, refusals and answers as the call alone.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use ovs_project::Actor;
use ovs_tools::{NOT_IN_A_CHAIN, READ_TOOLS, TOOLS_JSON, ToolSession};
use serde_json::{Map, Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobCtx, JobError, JobSpec, JobState, Jobs, LANE_CHAIN};
use crate::routes::{Body, Fields};
use crate::self_client::SelfClient;
use crate::server::AppState;

/// Tools that only read but are allowed as steps: they make or write something the chain waits for.
const READS_THAT_MAKE: [&str; 7] = [
    "install_model",
    "install_hf_model",
    "install_addon",
    "render",
    "export_otio",
    "export_captions",
    "export_style",
];

pub fn router() -> Router<AppState> {
    Router::new().route("/api/chains", post(start))
}

#[derive(Debug, Clone)]
struct Step {
    id: Option<String>,
    tool: String,
    args: Map<String, Value>,
}

fn bad(problems: Vec<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "BadChain", problems.join("; "))
}

/// Every `$from` id in `v`.
fn froms(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            if let Some(id) = o.get("$from").and_then(Value::as_str) {
                out.push(id.to_string());
            }
            o.values().for_each(|x| froms(x, out));
        }
        Value::Array(a) => a.iter().for_each(|x| froms(x, out)),
        _ => {}
    }
}

fn parse(steps: &[Value]) -> Result<Vec<Step>, ApiError> {
    if steps.is_empty() {
        return Err(bad(vec!["a chain needs at least one step".into()]));
    }
    let names: HashSet<&str> = TOOLS_JSON
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    let mut problems = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for (i, s) in steps.iter().enumerate() {
        let n = i + 1;
        let tool = s["tool"].as_str().unwrap_or_default().to_string();
        let id = s["id"].as_str().map(str::to_string);
        let args = s["args"].as_object().cloned().unwrap_or_default();
        if !names.contains(tool.as_str()) {
            problems.push(format!("step {n}: there is no tool {tool:?}"));
        } else if NOT_IN_A_CHAIN.contains(&tool.as_str()) {
            problems.push(format!(
                "step {n}: {tool} cannot be a step (the chain is its own run)"
            ));
        } else if READ_TOOLS.contains(&tool.as_str()) && !READS_THAT_MAKE.contains(&tool.as_str()) {
            problems.push(format!(
                "step {n}: {tool} only reads; read after the chain ends"
            ));
        }
        let mut refs = Vec::new();
        froms(&Value::Object(args.clone()), &mut refs);
        for r in refs {
            if !seen_ids.contains(&r) {
                problems.push(format!("step {n}: $from {r} is not an earlier step"));
            }
        }
        if let Some(id) = &id
            && !seen_ids.insert(id.clone())
        {
            problems.push(format!("step {n}: id {id} is used twice"));
        }
        out.push(Step { id, tool, args });
    }
    if problems.is_empty() {
        Ok(out)
    } else {
        Err(bad(problems))
    }
}

/// `{label, steps:[{id?, tool, args}], actor, side: "inApp"|"external", seen?, timeline?}` → `{job, runId}`. `timeline`: the
/// one the steps work on that name none (default: the open one).
async fn start(State(app): State<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let label = f.str("label")?;
    let actor = f.actor("actor")?;
    let (side, run_side): (&'static str, _) = match f.opt_str("side")?.as_deref() {
        Some("inApp") => ("inApp", ovs_project::RunSide::InApp),
        _ => ("external", ovs_project::RunSide::External),
    };
    let steps = parse(f.array("steps")?)?;
    let seen: HashMap<String, Value> = b
        .get("seen")
        .and_then(Value::as_object)
        .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    let timeline = f.opt_str("timeline")?;
    let timeline = timeline.map_or_else(|| app.svc.open_sequence(), Ok)?;
    // Begun now, so the agent gets its id at once (the job may wait in its lane).
    // It names no session: a chain goes on when the agent that began it leaves.
    // A step never runs against another project than the one the chain was asked in.
    let project = app.svc.dir();
    let run = app
        .svc
        .begin_run_of(&actor, &format!("Chain: {label}"), Some(run_side), None)?;
    let run_id = run.id.clone();
    let n = steps.len();
    let a = app.clone();
    // Ends the run however the job ends: run, cancelled while queued (the closure is dropped), or a panic.
    let guard = RunGuard {
        svc: app.svc.clone(),
        run_id: run_id.clone(),
    };
    let job = app.svc.jobs().add(
        JobSpec::new(
            "chain",
            format!("Chain: {label}"),
            false,
            move |ctx| async move {
                let _guard = guard;
                run_chain(a, project, steps, actor, side, seen, timeline, run_id, ctx).await
            },
        )
        .in_lane(LANE_CHAIN)
        .with_size(n as f64)
        .about(label.clone()),
    );
    Ok(Json(json!({ "job": job, "runId": run.id })))
}

/// Ends the chain's run when dropped (it may already be ended, by Stop or by the runner).
struct RunGuard {
    svc: std::sync::Arc<crate::service::ProjectService>,
    run_id: String,
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        if self.svc.open_run(Some(&self.run_id)).is_some() {
            let _ = self.svc.end_run(&self.run_id);
        }
    }
}

/// The value at a dot path (`a.0.b`) in `v`.
fn at_path<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .filter(|p| !p.is_empty())
        .try_fold(v, |v, part| match v {
            Value::Array(a) => part.parse::<usize>().ok().and_then(|i| a.get(i)),
            Value::Object(o) => o.get(part),
            _ => None,
        })
}

/// `v` with every `{"$from", "path"}` replaced by that value of that step's output.
fn resolve(v: &Value, outputs: &HashMap<String, Value>) -> Result<Value, String> {
    match v {
        Value::Object(o) => {
            if let Some(id) = o.get("$from").and_then(Value::as_str) {
                let path = o.get("path").and_then(Value::as_str).unwrap_or("");
                let out = outputs
                    .get(id)
                    .ok_or_else(|| format!("$from {id} has no output"))?;
                return at_path(out, path)
                    .cloned()
                    .ok_or_else(|| format!("$from {id}.{path} is not in its output"));
            }
            let mut m = Map::new();
            for (k, x) in o {
                m.insert(k.clone(), resolve(x, outputs)?);
            }
            Ok(Value::Object(m))
        }
        Value::Array(a) => a
            .iter()
            .map(|x| resolve(x, outputs))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        other => Ok(other.clone()),
    }
}

/// The job kind a tool's job has, for time guesses (`None`: the tool answers at once).
fn job_kind(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "make_mask" | "subject_on_top" | "replace_background" => "vfx-mask",
        "remove_object" => "vfx-remove",
        "upscale_clip" => "vfx-upscale",
        "remove_noise" => crate::noise::KIND,
        "make_control_map" => "control-make",
        "set_pose" => "control-pose",
        "render" => "render",
        "generate" | "make_again" => "generate",
        "export_otio" => "export-otio",
        "install_model" | "install_hf_model" => "install-model",
        "install_addon" => "install-addon",
        _ => return None,
    })
}

/// A tool's answer as JSON: the text of a JSON answer, else `{"text": ...}`.
fn answer_of(r: &ovs_tools::CallToolResult) -> (bool, Value) {
    let text: String = r
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect();
    let err = r.is_error == Some(true);
    let v = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "text": text }));
    (err, v)
}

/// A step's answer that is a job (`id`, `kind`, `state`).
fn job_id(v: &Value) -> Option<String> {
    (v["kind"].is_string() && v["state"].is_string())
        .then(|| v["id"].as_str().map(str::to_string))
        .flatten()
}

struct Progress<'a> {
    ctx: &'a JobCtx,
    jobs: &'a Jobs,
    run_id: &'a str,
    states: Vec<Value>,
    tools: Vec<String>,
}

impl Progress<'_> {
    /// Remaining time: the running step's job, then a guess for each step not run yet (answers-at-once count 0).
    fn eta(&self, running: Option<&Job>) -> (Option<f64>, bool) {
        let mut total = 0.0;
        let mut guessed = false;
        for (i, s) in self.states.iter().enumerate() {
            match s["state"].as_str() {
                Some("running") => {
                    if let Some(j) = running.filter(|j| j.state == JobState::Queued) {
                        // Its job waits in its lane: the wait, then the job.
                        match (
                            crate::status::starts_in(self.jobs, &j.id),
                            self.jobs.guess(j),
                        ) {
                            (Some(w), Some(g)) => {
                                guessed = true;
                                total += w + g;
                            }
                            _ => return (None, true),
                        }
                    } else if let Some(j) = running {
                        let takes = self.jobs.guess(j);
                        match crate::status::left_of(j, takes, crate::jobs::now_ms()) {
                            (Some(left), by_guess) => {
                                guessed |= by_guess;
                                total += left;
                            }
                            (None, _) => return (None, true),
                        }
                    }
                }
                Some("waiting") => {
                    if let Some(kind) = job_kind(&self.tools[i]) {
                        match self.jobs.guess_sec(kind, None) {
                            Some(g) => {
                                guessed = true;
                                total += g;
                            }
                            None => return (None, true),
                        }
                    }
                }
                _ => {}
            }
        }
        (Some(total), guessed)
    }

    fn publish(&self, running: Option<&Job>) {
        let (eta, guess) = self.eta(running);
        let done = self.states.iter().filter(|s| s["state"] == "done").count() as f64;
        let share = running.map(|j| j.progress).unwrap_or(0.0);
        self.ctx.progress_with_result(
            (done + share) / self.states.len().max(1) as f64,
            json!({ "runId": self.run_id, "etaSec": eta, "guess": guess, "steps": self.states }),
        );
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_chain(
    app: AppState,
    project: Option<PathBuf>,
    steps: Vec<Step>,
    actor: Actor,
    side: &'static str,
    seen: HashMap<String, Value>,
    timeline: String,
    run_id: String,
    ctx: JobCtx,
) -> Result<Value, JobError> {
    let jobs = app.svc.jobs().clone();
    let moved = || app.svc.dir() != project;
    const MOVED: &str = "another project was opened, so the chain stopped";
    let session = ToolSession::new(side)
        .with_run(run_id.clone())
        .with_timeline(&run_id, timeline)
        .with_seen(seen);
    session.set_actor(serde_json::to_value(&actor).unwrap_or(Value::Null));
    let agent = jobs.starter_of(ctx.id());
    let client = SelfClient::new(app.router.clone(), app.port, app.tokens.api.clone(), agent);
    let mut p = Progress {
        ctx: &ctx,
        jobs: &jobs,
        run_id: &run_id,
        states: steps
            .iter()
            .map(|s| json!({ "id": s.id, "tool": s.tool, "state": "waiting" }))
            .collect(),
        tools: steps.iter().map(|s| s.tool.clone()).collect(),
    };
    p.publish(None);
    let mut outputs: HashMap<String, Value> = HashMap::new();
    let mut failure: Option<(usize, String)> = None;
    let mut cancelled = false;
    for (i, step) in steps.iter().enumerate() {
        if ctx.is_cancelled() {
            cancelled = true;
            break;
        }
        if moved() {
            failure = Some((i, MOVED.to_string()));
            break;
        }
        let args = match resolve(&Value::Object(step.args.clone()), &outputs) {
            Ok(Value::Object(a)) => a,
            Ok(_) => Map::new(),
            Err(e) => {
                failure = Some((i, e));
                break;
            }
        };
        p.states[i]["state"] = json!("running");
        p.publish(None);
        let (err, answer) = answer_of(&session.call(&client, &step.tool, args).await);
        if err {
            let msg = answer["text"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| answer.to_string());
            failure = Some((i, msg));
            break;
        }
        // `set_speed` answers what it did and, beside it, the job that makes the clip smooth.
        let beside = answer["smooth"].is_object();
        let output = match job_id(if beside { &answer["smooth"] } else { &answer }) {
            Some(jid) => {
                p.states[i]["jobId"] = json!(jid);
                match wait_job(&jobs, &jid, &mut p).await {
                    Ok(v) if beside => {
                        let mut all = answer;
                        all["smooth"] = v;
                        all
                    }
                    Ok(v) => v,
                    Err(None) => {
                        cancelled = true;
                        break;
                    }
                    Err(Some(m)) => {
                        failure = Some((i, m));
                        break;
                    }
                }
            }
            None => answer,
        };
        if moved() {
            failure = Some((i, MOVED.to_string()));
            break;
        }
        if output["applied"] == json!(false) {
            let why = output["reason"]
                .as_str()
                .unwrap_or("its result was not applied");
            failure = Some((i, format!("{why} (it waits as an offer for the user)")));
            break;
        }
        if output["waitingForUser"] == json!(true) {
            let m = output["message"]
                .as_str()
                .unwrap_or("it waits for the user");
            failure = Some((i, m.to_string()));
            break;
        }
        if let Some(id) = &step.id {
            outputs.insert(id.clone(), output.clone());
        }
        p.states[i]["state"] = json!("done");
        p.states[i]["output"] = output;
        ctx.log(format!("{}. {}: done", i + 1, step.tool));
        p.publish(None);
    }
    for (k, s) in p.states.iter_mut().enumerate() {
        if s["state"] != "done" {
            let failed_here = failure.as_ref().is_some_and(|(i, _)| *i == k);
            if failed_here {
                s["state"] = json!("failed");
                s["error"] = json!(failure.as_ref().map(|(_, m)| m.clone()));
            } else if s["state"] == "running" && (cancelled || ctx.is_cancelled()) {
                s["state"] = json!("stopped");
            } else {
                s["state"] = json!("notRun");
            }
        }
    }
    // Ended in every case (it may already be, by Stop).
    let _ = app.svc.end_run(&run_id);
    if cancelled || ctx.is_cancelled() {
        let by_stop = app.svc.agent_work().stopped.is_some();
        ctx.log(if by_stop {
            "Stopped by the user".to_string()
        } else {
            "Cancelled".to_string()
        });
        p.publish(None);
        return Err(JobError::Cancelled);
    }
    let result = json!({ "runId": run_id, "etaSec": 0.0, "guess": false, "steps": p.states });
    if let Some((i, m)) = failure {
        ctx.log(format!("{}. {}: failed: {m}", i + 1, steps[i].tool));
        ctx.set_result(result);
        let before = if i == 0 {
            "No step before it was done.".to_string()
        } else if i == 1 {
            format!(
                "Step 1 is done; undo it with undo_run {run_id} (files written and models installed stay)."
            )
        } else {
            format!(
                "Steps 1–{i} are done; undo them with undo_run {run_id} (files written and models installed stay)."
            )
        };
        return Err(JobError::failed(format!(
            "Step {} ({}) failed: {m}. {before}",
            i + 1,
            steps[i].tool
        )));
    }
    Ok(result)
}

/// Waits for a step's job: its result, `Err(Some(why))` when it failed, `Err(None)` when the chain was cancelled
/// (the step's job is cancelled too).
async fn wait_job(jobs: &Jobs, id: &str, p: &mut Progress<'_>) -> Result<Value, Option<String>> {
    // What was last shown: the step job's state, percent and whole seconds left (only a change is published).
    let mut shown: Option<(JobState, i64, Option<i64>)> = None;
    loop {
        if p.ctx.is_cancelled() {
            jobs.cancel(id);
            return Err(None);
        }
        let Some(j) = jobs.get(id) else {
            return Err(Some("its job is gone".into()));
        };
        match j.state {
            JobState::Done => return Ok(j.result.unwrap_or(Value::Null)),
            JobState::Failed => {
                return Err(Some(
                    j.error.unwrap_or_else(|| "its job failed".to_string()),
                ));
            }
            JobState::Cancelled => return Err(Some("its job was cancelled".into())),
            _ => {
                let i = p
                    .states
                    .iter()
                    .position(|s| s["state"] == "running")
                    .unwrap_or(0);
                let now = (
                    j.state,
                    (j.progress * 100.0).round() as i64,
                    j.eta_sec.map(|e| e.round() as i64),
                );
                if shown != Some(now) {
                    shown = Some(now);
                    p.states[i]["etaSec"] = json!(j.eta_sec);
                    p.publish(Some(&j));
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Chains in progress, for `GET /api/status`.
pub fn status(jobs: &Jobs) -> Vec<Value> {
    jobs.list()
        .into_iter()
        .filter(|j| j.kind == "chain" && j.state.is_live())
        .map(|j| {
            let r = j.result.clone().unwrap_or(Value::Null);
            let steps = r["steps"].as_array().cloned().unwrap_or_default();
            let step = steps
                .iter()
                .position(|s| s["state"] == "running")
                .map(|i| i + 1);
            json!({ "id": j.id, "label": j.label, "step": step, "steps": steps.len(),
                "etaSec": r["etaSec"], "guess": r["guess"] })
        })
        .collect()
}
