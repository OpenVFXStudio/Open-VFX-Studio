//! What OVS is doing and for how long (`GET /api/status`, the `get_status` tool; spec: agent chains). A running
//! job's time comes from its progress; a queued one's is a guess from earlier jobs on this PC that did the same work
//! (marked `guess: true`), or unknown: `null`, with `noEstimate` saying why. Nothing is made up.
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Map, Value, json};

use crate::errors::ApiResult;
use crate::jobs::{Job, JobState, Jobs, LANE_GPU, now_ms};
use crate::server::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/status", get(status))
}

async fn status(State(app): State<AppState>) -> ApiResult<Json<Value>> {
    let mut v = status_of(&app);
    // What this PC is using now (CPU, RAM, GPU), so an agent sees when the GPU is full.
    v["usage"] = crate::usage::now().await;
    // Which model parts are loaded, and where (the engine, spec: model engine).
    v["engine"] = app.models.engines.status().await;
    // Only when the models cannot be used now: their drive is not there, or they are being moved.
    let home = app.home.clone();
    let closed = tokio::task::spawn_blocking(move || crate::models::folder::use_in(&home).err());
    if let Ok(Some(why)) = closed.await {
        v["modelsFolder"] = json!({ "state": why.code(), "note": why.to_string() });
    }
    // What the agent that asks started and what became of it badly: it may not have waited for it.
    if let Some(agent) = crate::jobs::starter() {
        let failed = app.svc.jobs().failed_of(&agent);
        let last = failed.iter().rev().take(FAILED_SHOWN);
        let one = |j: &Job| json!({ "id": j.id, "kind": j.kind, "label": j.label, "state": "failed", "error": j.error });
        v["failed"] = last.map(one).collect();
    }
    Ok(Json(v))
}

/// The most of an agent's failed jobs `get_status` lists, the newest first.
const FAILED_SHOWN: usize = 10;

/// The whole answer (also what `get_status` returns).
pub fn status_of(app: &AppState) -> Value {
    let work = app.svc.agent_work();
    let jobs = app.svc.jobs();
    let (lanes, free_in) = lanes_status(jobs);
    json!({
        "stopped": work.stopped,
        "editing": work.editing,
        "lanes": lanes,
        "chains": crate::chains::status(jobs),
        "freeInSec": free_in,
        "developerMode": crate::settings::load_settings(&app.home).developer_mode,
        "style": style_of(app),
    })
}

/// The style the open project is made in: `{id, name, version}` (its last name when it was deleted), or null.
fn style_of(app: &AppState) -> Value {
    match crate::styles::routes::pin_view(&app.models.paths.home, &app.svc) {
        Value::Null => Value::Null,
        p => json!({ "id": p["id"], "name": p["name"], "version": p["version"] }),
    }
}

/// Every lane's running and queued jobs with their times, and when the GPU lane is expected to be empty.
pub fn lanes_status(jobs: &Jobs) -> (Value, Option<f64>) {
    let all = jobs.list();
    let now = now_ms();
    let mut lanes = Map::new();
    let mut free_in = Some(0.0);
    for (name, concurrency) in jobs.lanes() {
        let mine: Vec<Job> = all
            .iter()
            .filter(|j| jobs.lane_of(&j.id).as_deref() == Some(name.as_str()))
            .cloned()
            .collect();
        let (v, free) = lane_status(concurrency, &mine, |j| jobs.guess(j), now);
        if name == LANE_GPU {
            free_in = free;
        }
        lanes.insert(name, grouped(v, concurrency));
    }
    (Value::Object(lanes), free_in)
}

/// Seconds until queued job `id` is expected to start (0 when it runs; `None` when unknown or not found).
pub fn starts_in(jobs: &Jobs, id: &str) -> Option<f64> {
    let lane = jobs.lane_of(id)?;
    let conc = jobs.lanes().into_iter().find(|(n, _)| *n == lane)?.1;
    let mine: Vec<Job> = jobs
        .list()
        .into_iter()
        .filter(|j| jobs.lane_of(&j.id).as_deref() == Some(lane.as_str()))
        .collect();
    if mine
        .iter()
        .any(|j| j.id == id && j.state == JobState::Running)
    {
        return Some(0.0);
    }
    let (v, _) = lane_status(conc, &mine, |j| jobs.guess(j), now_ms());
    v["queued"].as_array()?.iter().find(|q| q["id"] == id)?["startsInSec"].as_f64()
}

const NOT_MEASURED: &str = "no estimate: OVS has not finished a job like this one on this PC yet";
const OVERDUE: &str = "no estimate: it has run longer than the jobs like it before";
const BEHIND: &str = "no estimate: a job in front of it has none";

/// Seconds a running job has left: from its progress, else (`true`) from `takes`, what such a job took before. `None`
/// when nothing says, also once it has run longer than that.
pub fn left_of(j: &Job, takes: Option<f64>, now: i64) -> (Option<f64>, bool) {
    if j.eta_sec.is_some() {
        return (j.eta_sec, false);
    }
    let elapsed = j.started_at.map_or(0.0, |s| (now - s) as f64 / 1000.0);
    (takes.map(|t| t - elapsed).filter(|l| *l > 0.0), true)
}

/// How many small jobs of one kind wait before they are told as one.
const GROUP: usize = 3;

/// A lane with the small jobs that wait ([`crate::work::fate`] says none asked for them) told by kind, at the place of
/// the first: `{kind, count, label: "75 proxy jobs", startsInSec, etaSec, guess, noEstimate?}`, `etaSec` for all of them.
/// Hundreds of proxies and thumbnails would hide the few jobs somebody waits for.
fn grouped(mut lane: Value, concurrency: usize) -> Value {
    let Some(all) = lane["queued"].as_array_mut().map(std::mem::take) else {
        return lane;
    };
    let small = |j: &Value| crate::work::fate(j["kind"].as_str().unwrap_or_default()).is_none();
    let mut told: Vec<&Value> = Vec::new();
    let mut out = Vec::new();
    for j in &all {
        let same: Vec<&Value> = all.iter().filter(|o| o["kind"] == j["kind"]).collect();
        let count = same.len();
        if !small(j) || count < GROUP {
            out.push(j.clone());
            continue;
        }
        if told.contains(&&j["kind"]) {
            continue;
        }
        told.push(&j["kind"]);
        let sec: Option<f64> = same.iter().map(|j| j["etaSec"].as_f64()).sum();
        let sec = sec.map(|s| (s / concurrency.max(1) as f64).ceil());
        let mut v = json!({ "kind": j["kind"], "count": count,
            "label": format!("{count} {} jobs", j["kind"].as_str().unwrap_or_default()),
            "startsInSec": j["startsInSec"], "etaSec": sec, "guess": sec.is_some() });
        if let Some(why) = j.get("noEstimate") {
            v["noEstimate"] = why.clone();
        }
        out.push(v);
    }
    lane["queued"] = Value::Array(out);
    lane
}

/// One lane: `running[{id,kind,label,progress,etaSec,guess,noEstimate?}]`,
/// `queued[{id,kind,label,startsInSec,etaSec,guess,noEstimate?}]`, and when its last job is expected to end (`None` when any part is unknown). Queued jobs take the first slot to free
/// up, in queue order; proxies do not wait for a model's job ([`crate::jobs::JobSpec::beside_a_model`]) but for the one
/// that runs beside it.
pub fn lane_status(
    concurrency: usize,
    jobs: &[Job],
    guess: impl Fn(&Job) -> Option<f64>,
    now: i64,
) -> (Value, Option<f64>) {
    let mut slots: Vec<Option<f64>> = Vec::new();
    let model = jobs
        .iter()
        .any(|j| j.state == JobState::Running && crate::work::holds_the_card(&j.kind));
    let mut beside = Some(0.0);
    let mut running = Vec::new();
    for j in jobs.iter().filter(|j| j.state == JobState::Running) {
        let takes = guess(j);
        let (left, guessed) = left_of(j, takes, now);
        match model && j.kind == "proxy" {
            true => beside = left,
            false => slots.push(left),
        }
        let mut v = json!({ "id": j.id, "kind": j.kind, "label": j.label, "progress": j.progress,
            "etaSec": left, "guess": guessed && left.is_some() });
        if left.is_none() {
            v["noEstimate"] = json!(if takes.is_some() {
                OVERDUE
            } else {
                NOT_MEASURED
            });
        }
        running.push(v);
    }
    while slots.len() < concurrency.max(1) {
        slots.push(Some(0.0));
    }
    let mut queued = Vec::new();
    for j in jobs.iter().filter(|j| j.state == JobState::Queued) {
        let i = earliest(&slots);
        let slot = match model && j.kind == "proxy" {
            true => &mut beside,
            false => &mut slots[i],
        };
        let starts = *slot;
        let takes = guess(j);
        *slot = match (starts, takes) {
            (Some(s), Some(t)) => Some(s + t),
            _ => None,
        };
        let mut v = json!({ "id": j.id, "kind": j.kind, "label": j.label, "startsInSec": starts,
            "etaSec": takes, "guess": takes.is_some() });
        if let Some(why) = match (takes, starts) {
            (None, _) => Some(NOT_MEASURED),
            (_, None) => Some(BEHIND),
            _ => None,
        } {
            v["noEstimate"] = json!(why);
        }
        queued.push(v);
    }
    let end = slots.iter().try_fold(0.0_f64, |m, s| s.map(|s| m.max(s)));
    (json!({ "running": running, "queued": queued }), end)
}

/// The slot that frees first; an unknown one counts as last.
fn earliest(slots: &[Option<f64>]) -> usize {
    let mut best = 0;
    for (i, s) in slots.iter().enumerate() {
        match (s, slots[best]) {
            (Some(a), Some(b)) if *a < b => best = i,
            (Some(_), None) => best = i,
            _ => {}
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, kind: &str, state: JobState, eta: Option<f64>, started_ago_ms: i64) -> Job {
        Job {
            id: id.into(),
            kind: kind.into(),
            label: id.into(),
            subject: None,
            state,
            progress: if state == JobState::Running { 0.5 } else { 0.0 },
            eta_sec: eta,
            error: None,
            error_code: None,
            error_url: None,
            error_settings: None,
            result: None,
            gpu: true,
            created_at: 0,
            started_at: (state == JobState::Running).then_some(1_000_000 - started_ago_ms),
            ended_at: None,
            log: vec![],
            size: None,
            like: None,
            place: None,
            lane: crate::jobs::LANE_GPU.into(),
            by: None,
        }
    }

    #[test]
    fn running_and_queued_with_times() {
        let jobs = [
            job("a", "vfx-mask", JobState::Running, Some(10.0), 10_000),
            job("b", "render", JobState::Queued, None, 0),
        ];
        let guess = |j: &Job| (j.kind == "render").then_some(20.0);
        let (v, end) = lane_status(1, &jobs, guess, 1_000_000);
        assert_eq!(v["running"][0]["etaSec"], 10.0);
        assert_eq!(v["running"][0]["guess"], false);
        assert_eq!(v["queued"][0]["startsInSec"], 10.0);
        assert_eq!(v["queued"][0]["etaSec"], 20.0);
        assert_eq!(v["queued"][0]["guess"], true);
        assert_eq!(end, Some(30.0));
        assert!(v["queued"][0].get("noEstimate").is_none(), "{v}");
    }

    /// Seventy-five proxies behind a pipeline are one line, and do not wait for it.
    #[test]
    fn small_jobs_that_wait_are_told_together() {
        let mut jobs = vec![
            job("p", "pipeline", JobState::Running, Some(2400.0), 1_000),
            job("m", "vfx-mask", JobState::Queued, None, 0),
        ];
        jobs.extend((0..75).map(|i| job(&format!("x{i}"), "proxy", JobState::Queued, None, 0)));
        jobs.extend(["t1", "t2"].map(|i| job(i, "thumbs", JobState::Queued, None, 0)));
        jobs.push(job("r", "render", JobState::Queued, None, 0));
        let takes = |j: &Job| (j.kind != "thumbs").then_some(0.5);
        let (v, _) = lane_status(1, &jobs, takes, 1_000_000);
        let v = grouped(v, 1);
        let q = v["queued"].as_array().unwrap();
        assert_eq!(q.len(), 5, "{v}");
        assert_eq!(q[0]["id"], "m");
        assert_eq!(
            q[1],
            json!({ "kind": "proxy", "count": 75, "label": "75 proxy jobs", "startsInSec": 0.0, "etaSec": 38.0,
                "guess": true })
        );
        assert_eq!((&q[2]["id"], &q[4]["id"]), (&json!("t1"), &json!("r")));
    }

    #[test]
    fn an_unknown_job_makes_what_follows_unknown() {
        let jobs = [
            job("a", "new-kind", JobState::Running, None, 1_000),
            job("b", "render", JobState::Queued, None, 0),
        ];
        let guess = |j: &Job| (j.kind == "render").then_some(20.0);
        let (v, end) = lane_status(1, &jobs, guess, 1_000_000);
        assert!(v["running"][0]["etaSec"].is_null());
        assert!(v["queued"][0]["startsInSec"].is_null());
        assert_eq!(v["queued"][0]["etaSec"], 20.0);
        assert_eq!(end, None);
        // Said in words, so nobody makes a number up.
        assert_eq!(v["running"][0]["noEstimate"], NOT_MEASURED);
        assert_eq!(v["queued"][0]["noEstimate"], BEHIND);
    }

    #[test]
    fn two_slots_share_the_queue() {
        let jobs = [
            job("a", "thumb", JobState::Running, Some(4.0), 1_000),
            job("b", "thumb", JobState::Queued, None, 0),
            job("c", "thumb", JobState::Queued, None, 0),
        ];
        let (v, end) = lane_status(2, &jobs, |_| Some(3.0), 1_000_000);
        assert_eq!(v["queued"][0]["startsInSec"], 0.0);
        assert_eq!(v["queued"][1]["startsInSec"], 3.0);
        assert_eq!(end, Some(6.0));
    }

    #[test]
    fn a_running_job_without_progress_is_guessed() {
        let jobs = [job("a", "render", JobState::Running, None, 5_000)];
        let (v, _) = lane_status(1, &jobs, |_| Some(20.0), 1_000_000);
        assert_eq!(v["running"][0]["etaSec"], 15.0);
        assert_eq!(v["running"][0]["guess"], true);
        // Past its guess it is not "about to end".
        let (v, end) = lane_status(1, &jobs, |_| Some(4.0), 1_000_000);
        assert!(v["running"][0]["etaSec"].is_null());
        assert_eq!(v["running"][0]["noEstimate"], OVERDUE);
        assert_eq!(end, None);
    }
}
