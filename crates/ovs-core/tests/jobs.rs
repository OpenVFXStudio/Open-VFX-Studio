//! Port of `packages/core/test/jobs.test.ts`, plus the lane registry.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ovs_core::jobs::{JobError, LANE_AGENT, Lane};
use ovs_core::{Job, JobSpec, JobState, Jobs};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::common::{Tmp, until};

async fn tick(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

/// A gate jobs wait on until `open()`.
#[derive(Clone)]
struct Gate(watch::Sender<bool>);

impl Gate {
    fn new() -> Gate {
        Gate(watch::channel(false).0)
    }
    fn open(&self) {
        // Also before the job got as far as waiting (`send` does nothing without one that waits).
        self.0.send_replace(true);
    }
    async fn wait(&self) {
        let mut rx = self.0.subscribe();
        let _ = rx.wait_for(|v| *v).await;
    }
}

fn gated(kind: &str, label: &str, gpu: bool, g: &Gate) -> JobSpec {
    let g = g.clone();
    JobSpec::new(kind, label, gpu, move |_| async move {
        g.wait().await;
        Ok(Value::Null)
    })
}

fn quick(kind: &str, label: &str, gpu: bool) -> JobSpec {
    JobSpec::new(kind, label, gpu, |_| async { Ok(Value::Null) })
}

fn state(q: &Jobs, j: &Job) -> Option<JobState> {
    q.get(&j.id).map(|j| j.state)
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_jobs_run_in_their_own_lane_and_never_take_a_light_slot() {
    let q = Jobs::new(None);
    let g = Gate::new();
    let a1 = q.add(gated("agent", "a1", false, &g).in_lane(LANE_AGENT));
    let a2 = q.add(gated("agent", "a2", false, &g).in_lane(LANE_AGENT));
    let t1 = q.add(quick("thumbs", "t1", false));
    let t2 = q.add(quick("waveform", "t2", false));
    tick(50).await;
    assert_eq!(state(&q, &a1), Some(JobState::Running));
    assert_eq!(state(&q, &a2), Some(JobState::Running));
    assert_eq!(state(&q, &t1), Some(JobState::Done));
    assert_eq!(state(&q, &t2), Some(JobState::Done));
    g.open();
    tick(50).await;
    assert_eq!(state(&q, &a1), Some(JobState::Done));
}

#[tokio::test(flavor = "multi_thread")]
async fn i6_keeps_only_the_newest_200_finished_jobs_queued_and_running_ones_are_never_pruned() {
    let q = Jobs::new(None);
    let g = Gate::new();
    let running = q.add(gated("render", "long", true, &g));
    let ids: Vec<String> = (0..230)
        .map(|i| q.add(quick("thumbs", &i.to_string(), false)).id)
        .collect();
    for _ in 0..200 {
        if !q.list().iter().any(|j| j.state == JobState::Queued) {
            break;
        }
        tick(5).await;
    }
    let list = q.list();
    assert_eq!(
        list.iter().filter(|j| j.state == JobState::Done).count(),
        200
    );
    assert!(q.get(&ids[0]).is_none());
    assert_eq!(q.get(&ids[229]).map(|j| j.state), Some(JobState::Done));
    assert_eq!(state(&q, &running), Some(JobState::Running));
    g.open();
}

fn failing(kind: &str) -> JobSpec {
    JobSpec::new(kind, kind, true, |_| async {
        Err(JobError::failed("out of memory"))
    })
}

async fn all_ended(q: &Jobs) {
    until("the queue is empty", || {
        !q.list().iter().any(|j| j.state.is_live())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn small_media_jobs_do_not_push_out_the_others_and_a_failure_stays_with_its_project() {
    let q = Jobs::new(None);
    q.project_is(Some(std::path::Path::new("one")));
    let failed = q.add(failing("pipeline"));
    let made = q.add(quick("generate", "a fox", true));
    let small = q.add(failing("proxy"));
    for i in 0..230 {
        q.add(quick("thumbs", &i.to_string(), false));
    }
    all_ended(&q).await;
    assert_eq!(
        q.get(&failed.id).unwrap().error.as_deref(),
        Some("out of memory")
    );
    assert_eq!(state(&q, &made), Some(JobState::Done));
    assert_eq!(state(&q, &small), None);
    // As many of the others push out one that worked, not one that failed.
    for i in 0..200 {
        q.add(quick("render", &i.to_string(), true));
    }
    all_ended(&q).await;
    assert_eq!(state(&q, &made), None);
    assert_eq!(state(&q, &failed), Some(JobState::Failed));
    // With its project it goes, like any other.
    q.project_is(Some(std::path::Path::new("one")));
    assert_eq!(state(&q, &failed), Some(JobState::Failed));
    q.project_is(None);
    assert_eq!(state(&q, &failed), None);
}

/// While a model's job has the graphics card, proxies are made beside it on the processor, one at a time; behind any
/// other job they wait their turn and use the card.
#[tokio::test(flavor = "multi_thread")]
async fn a_proxy_does_not_wait_for_a_models_job() {
    let q = Jobs::new(None);
    let on: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
    let proxy = |label: &str, gate: &Gate| {
        let (on, gate, name) = (on.clone(), gate.clone(), label.to_string());
        let spec = JobSpec::new("proxy", label, true, move |ctx| async move {
            on.lock().unwrap().push((name, ctx.off_the_card()));
            gate.wait().await;
            Ok(Value::Null)
        });
        q.add(spec.beside_a_model())
    };
    let (long, free, film) = (Gate::new(), Gate::new(), Gate::new());
    let pipeline = q.add(gated("pipeline", "long", true, &long));
    let one = proxy("one", &free);
    let two = proxy("two", &free);
    let after = q.add(quick("generate", "after", true));
    until("the first proxy runs", || on.lock().unwrap().len() == 1).await;
    assert_eq!(state(&q, &pipeline), Some(JobState::Running));
    assert_eq!(state(&q, &two), Some(JobState::Queued), "one at a time");
    free.open();
    until("both are made", || state(&q, &two) == Some(JobState::Done)).await;
    assert_eq!(state(&q, &one), Some(JobState::Done));
    assert_eq!(state(&q, &pipeline), Some(JobState::Running));
    assert_eq!(state(&q, &after), Some(JobState::Queued));
    assert_eq!(
        q.guess_sec("proxy", None),
        None,
        "the card's time is not known from it"
    );
    long.open();
    all_ended(&q).await;
    let render = q.add(gated("render", "film", true, &film));
    let three = proxy("three", &free);
    assert_eq!(state(&q, &three), Some(JobState::Queued));
    film.open();
    all_ended(&q).await;
    assert_eq!(state(&q, &render), Some(JobState::Done));
    let on: Vec<bool> = on.lock().unwrap().iter().map(|x| x.1).collect();
    assert_eq!(on, [true, true, false]);
}

#[tokio::test(flavor = "multi_thread")]
async fn never_overlaps_two_gpu_jobs_and_runs_them_fifo() {
    let q = Jobs::new(None);
    let log = Arc::new(Mutex::new(Vec::<&str>::new()));
    let g1 = Gate::new();
    let (l, g) = (log.clone(), g1.clone());
    q.add(JobSpec::new("proxy", "a", true, move |_| async move {
        l.lock().unwrap().push("a+");
        g.wait().await;
        l.lock().unwrap().push("a-");
        Ok(Value::Null)
    }));
    let l = log.clone();
    let b = q.add(JobSpec::new("render", "b", true, move |_| async move {
        l.lock().unwrap().push("b+");
        l.lock().unwrap().push("b-");
        Ok(Value::Null)
    }));
    tick(20).await;
    assert_eq!(*log.lock().unwrap(), vec!["a+"]);
    assert_eq!(b.state, JobState::Queued);
    g1.open();
    tick(50).await;
    assert_eq!(*log.lock().unwrap(), vec!["a+", "a-", "b+", "b-"]);
    assert_eq!(state(&q, &b), Some(JobState::Done));
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_a_non_gpu_job_while_a_gpu_job_runs_max_2_light() {
    let q = Jobs::new(None);
    let g = Gate::new();
    let light = Gate::new();
    let gpu_job = q.add(gated("render", "g", true, &g));
    let l1 = q.add(gated("thumbs", "l1", false, &light));
    let l2 = q.add(gated("waveform", "l2", false, &light));
    let l3 = q.add(gated("thumbs", "l3", false, &light));
    tick(20).await;
    assert_eq!(state(&q, &gpu_job), Some(JobState::Running));
    assert_eq!(state(&q, &l1), Some(JobState::Running));
    assert_eq!(state(&q, &l2), Some(JobState::Running));
    assert_eq!(state(&q, &l3), Some(JobState::Queued));
    light.open();
    g.open();
    tick(50).await;
    assert!(q.list().iter().all(|j| j.state == JobState::Done));
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_aborts_the_running_signal_and_ends_cancelled_abort_error_rejection() {
    let q = Jobs::new(None);
    let aborted = Arc::new(Mutex::new(false));
    let a = aborted.clone();
    let j = q.add(JobSpec::new("render", "c", true, move |ctx| async move {
        ctx.cancel_token().cancelled().await;
        *a.lock().unwrap() = true;
        Err(JobError::Cancelled)
    }));
    let next = q.add(JobSpec::new("render", "n", true, |_| async {
        Ok(json!(1))
    }));
    tick(20).await;
    q.cancel(&j.id);
    tick(50).await;
    assert!(*aborted.lock().unwrap());
    let got = q.get(&j.id).unwrap();
    assert_eq!(got.state, JobState::Cancelled);
    assert_eq!(got.error, None);
    assert_eq!(state(&q, &next), Some(JobState::Done));
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_queued_job_never_runs_it() {
    let q = Jobs::new(None);
    let g = Gate::new();
    let ran = Arc::new(Mutex::new(false));
    q.add(gated("render", "a", true, &g));
    let r = ran.clone();
    let b = q.add(JobSpec::new("render", "b", true, move |_| async move {
        *r.lock().unwrap() = true;
        Ok(Value::Null)
    }));
    q.cancel(&b.id);
    g.open();
    tick(50).await;
    assert!(!*ran.lock().unwrap());
    assert_eq!(state(&q, &b), Some(JobState::Cancelled));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_throwing_job_fails_with_its_message_and_the_next_job_starts() {
    let q = Jobs::new(None);
    let bad = q.add(JobSpec::new("render", "bad", true, |_| async {
        Err(JobError::Failed("boom".into()))
    }));
    let ok = q.add(JobSpec::new("render", "ok", true, |_| async {
        Ok(json!(42))
    }));
    tick(50).await;
    let b = q.get(&bad.id).unwrap();
    assert_eq!(b.state, JobState::Failed);
    assert_eq!(b.error.as_deref(), Some("boom"));
    let o = q.get(&ok.id).unwrap();
    assert_eq!(o.state, JobState::Done);
    assert_eq!(o.result, Some(json!(42)));
    assert_eq!(o.progress, 1.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn emits_snapshot_copies_tracks_progress_and_eta() {
    let q = Jobs::new(None);
    let mut rx = q.subscribe();
    let g = Gate::new();
    let g2 = g.clone();
    let j = q.add(JobSpec::new("proxy", "p", true, move |ctx| async move {
        ctx.progress(0.01);
        tokio::time::sleep(Duration::from_millis(10)).await;
        ctx.progress(0.5);
        tokio::time::sleep(Duration::from_millis(10)).await;
        ctx.progress(0.6);
        g2.wait().await;
        Ok(Value::Null)
    }));
    tick(90).await;
    let live = q.get(&j.id).unwrap();
    assert_eq!(live.progress, 0.6);
    assert!(live.eta_sec.is_some());
    g.open();
    tick(30).await;
    let mut seen: Vec<Job> = Vec::new();
    while let Ok(s) = rx.try_recv() {
        seen.push(s);
    }
    assert!(seen.len() > 2);
    assert_eq!(seen[0].state, JobState::Queued);
    assert_eq!(seen.last().unwrap().state, JobState::Done);
    assert_eq!(
        seen.iter().find(|s| s.progress == 0.01).unwrap().eta_sec,
        None
    );
    // The JSON shape: `result` absent until set, camelCase fields.
    let v = serde_json::to_value(&seen[0]).unwrap();
    assert!(v.get("result").is_none());
    for k in [
        "etaSec",
        "createdAt",
        "startedAt",
        "endedAt",
        "log",
        "gpu",
        "progress",
        "error",
    ] {
        assert!(v.get(k).is_some(), "{k}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn lanes_are_a_registry_a_new_lane_has_its_own_concurrency() {
    let q = Jobs::with_lanes(
        vec![
            Lane::new("gpu", 1),
            Lane::new("light", 2),
            Lane::new("local-model", 1),
        ],
        None,
    );
    let g = Gate::new();
    let m1 = q.add(gated("llm", "m1", false, &g).in_lane("local-model"));
    let m2 = q.add(gated("llm", "m2", false, &g).in_lane("local-model"));
    let t = q.add(quick("thumbs", "t", false));
    let unknown = q.add(quick("x", "x", false).in_lane("nope"));
    tick(30).await;
    assert_eq!(state(&q, &m1), Some(JobState::Running));
    assert_eq!(state(&q, &m2), Some(JobState::Queued));
    assert_eq!(state(&q, &t), Some(JobState::Done));
    let u = q.get(&unknown.id).unwrap();
    assert_eq!(u.state, JobState::Failed);
    assert!(u.error.unwrap().contains("unknown job lane nope"));
    g.open();
    tick(50).await;
    assert_eq!(state(&q, &m2), Some(JobState::Done));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panicking_job_fails_and_frees_its_lane_for_the_next_job() {
    let q = Jobs::new(None);
    let bad = q.add(JobSpec::new("render", "bad", true, |_| async {
        let v: Vec<u8> = Vec::new();
        if v.is_empty() {
            panic!("boom in the renderer");
        }
        Ok(Value::Null)
    }));
    let next = q.add(JobSpec::new("render", "next", true, |_| async {
        Ok(json!(7))
    }));
    // Waits for the ends, not a fixed time: the whole suite runs in one process and may keep the runtime busy.
    until("both jobs to end", || {
        state(&q, &bad) == Some(JobState::Failed) && state(&q, &next) == Some(JobState::Done)
    })
    .await;
    let b = q.get(&bad.id).unwrap();
    assert_eq!(b.state, JobState::Failed);
    assert_eq!(
        b.error.as_deref(),
        Some("job panicked: boom in the renderer")
    );
    assert!(b.ended_at.is_some());
    let n = q.get(&next.id).unwrap();
    assert_eq!(n.state, JobState::Done, "the gpu lane must be free again");
    assert_eq!(n.result, Some(json!(7)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_panics_after_cancel_ends_cancelled_and_frees_its_lane() {
    let q = Jobs::new(None);
    let j = q.add(JobSpec::new("render", "c", true, |ctx| async move {
        ctx.cancel_token().cancelled().await;
        panic!("cleanup failed");
    }));
    let next = q.add(JobSpec::new("render", "n", true, |_| async {
        Ok(json!(1))
    }));
    tick(20).await;
    q.cancel(&j.id);
    until("both jobs to end", || {
        state(&q, &j) == Some(JobState::Cancelled) && state(&q, &next) == Some(JobState::Done)
    })
    .await;
    let got = q.get(&j.id).unwrap();
    assert_eq!(got.state, JobState::Cancelled);
    assert_eq!(got.error, None);
    assert_eq!(state(&q, &next), Some(JobState::Done));
    // Cancelling a finished job is a no-op.
    q.cancel(&j.id);
    assert_eq!(state(&q, &j), Some(JobState::Cancelled));
}

async fn done(jobs: &Jobs, id: &str) {
    for _ in 0..500 {
        if jobs.get(id).is_some_and(|j| !j.state.is_live()) {
            return;
        }
        tick(10).await;
    }
    panic!("job {id} did not end");
}

fn sleepy(kind: &str, ms: u64, size: f64) -> JobSpec {
    JobSpec::new(kind, "x", true, move |_| async move {
        tokio::time::sleep(Duration::from_millis(ms)).await;
        Ok(Value::Null)
    })
    .with_size(size)
}

/// A job of a kind that ran before is guessed from the last one, scaled by size; a new kind is unknown.
#[tokio::test(flavor = "multi_thread")]
async fn guess_scales_by_size() {
    let jobs = Jobs::new(None);
    assert_eq!(jobs.guess_sec("vfx-mask", Some(100.0)), None);
    let j = jobs.add(sleepy("vfx-mask", 120, 100.0));
    done(&jobs, &j.id).await;
    let one = jobs.guess_sec("vfx-mask", Some(100.0)).unwrap();
    assert!((0.1..1.0).contains(&one), "{one}");
    let two = jobs.guess_sec("vfx-mask", Some(200.0)).unwrap();
    assert!((two - 2.0 * one).abs() < 1e-9, "{one} {two}");
    // Without sizes, the last duration as it was.
    let plain = jobs.guess_sec("vfx-mask", None).unwrap();
    assert!((plain - one).abs() < 1e-9, "{plain} {one}");
    assert_eq!(jobs.guess_sec("render", None), None);
}

/// The time left comes from the pace of the work, not from what came before it: a model that loads for long and then
/// draws fast is not said to need its loading time again for every step.
#[tokio::test(flavor = "multi_thread")]
async fn the_time_left_leaves_out_what_came_before_the_bar_moved() {
    let jobs = Jobs::new(None);
    let g = Gate::new();
    let g2 = g.clone();
    let j = jobs.add(JobSpec::new("generate", "x", true, move |ctx| async move {
        ctx.progress(0.02);
        tokio::time::sleep(Duration::from_millis(600)).await;
        ctx.progress(0.1);
        tokio::time::sleep(Duration::from_millis(50)).await;
        ctx.progress(0.2);
        g2.wait().await;
        Ok(Value::Null)
    }));
    until_progress(&jobs, &j.id, 0.2).await;
    // 50 ms for a tenth: 0.4 s left. Counting the loading it would be 2.6 s.
    let eta = jobs.get(&j.id).unwrap().eta_sec.unwrap();
    assert!((0.3..1.6).contains(&eta), "{eta}");
    g.open();
}

/// A pipeline's bar starts again with each model it runs, so the job shows no time from it.
#[tokio::test(flavor = "multi_thread")]
async fn a_bar_of_one_step_gives_no_time_for_the_job() {
    let jobs = Jobs::new(None);
    let g = Gate::new();
    let g2 = g.clone();
    let spec = JobSpec::new("pipeline", "x", true, move |ctx| async move {
        for p in [0.1, 0.5, 0.9, 0.1, 0.2] {
            ctx.progress(p);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        ctx.progress(0.3);
        g2.wait().await;
        Ok(Value::Null)
    });
    let j = jobs.add(spec.bar_of_a_step());
    until_progress(&jobs, &j.id, 0.3).await;
    assert_eq!(jobs.get(&j.id).unwrap().eta_sec, None);
    g.open();
}

async fn until_progress(jobs: &Jobs, id: &str, p: f64) {
    for _ in 0..500 {
        if jobs.get(id).unwrap().progress == p {
            return;
        }
        tick(10).await;
    }
    panic!("{:?}", jobs.get(id));
}

/// A generation or a pipeline is timed by jobs that did the same work, of about its size, and by nothing else.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_is_timed_only_by_the_same_work() {
    let work = |like: &str, size: f64| ovs_core::models::work::Work {
        like: like.into(),
        size,
    };
    let jobs = Jobs::new(None);
    let ran = |ms: u64, w| sleepy("pipeline", ms, 0.0).work(w);
    let j = jobs.add(ran(200, work("a", 10.0)));
    done(&jobs, &j.id).await;
    let g = Gate::new();
    let front = jobs.add(gated("pipeline", "front", true, &g));
    let guess = |w| jobs.guess(&jobs.add(ran(1, w)));
    let one = guess(work("a", 10.0)).unwrap();
    assert!((0.15..1.5).contains(&one), "{one}");
    let two = guess(work("a", 20.0)).unwrap();
    assert!((two - 2.0 * one).abs() < 1e-9, "{one} {two}");
    // Four times the work, or another pipeline: nothing was measured.
    assert_eq!(guess(work("a", 40.0)), None);
    assert_eq!(guess(work("b", 10.0)), None);
    // Not by its kind either: "the last pipeline" says nothing.
    assert_eq!(jobs.guess_sec("pipeline", None), None);
    assert_eq!(jobs.guess(&front), None);
    g.open();
}

/// The middle one of the last runs, so one that had to load its model first does not decide alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_guess_is_the_middle_one_of_the_last_runs() {
    let jobs = Jobs::new(None);
    for ms in [700, 20, 20] {
        let j = jobs.add(sleepy("vfx-mask", ms, 10.0));
        done(&jobs, &j.id).await;
    }
    let g = jobs.guess_sec("vfx-mask", Some(10.0)).unwrap();
    assert!(g < 0.5, "{g}");
}

/// What an older OVS wrote is read; its one time for every generation and every pipeline is not.
#[test]
fn an_older_ovs_times_are_read_but_not_for_generations() {
    let dir = Tmp::new("ovs-times-");
    let file = dir.path().join("job-times.json");
    let old = json!({"render": {"sec": 12.0, "size": null}, "pipeline": {"sec": 337.7, "size": null},
        "generate": {"sec": 666.6, "size": null}});
    std::fs::write(&file, old.to_string()).unwrap();
    let jobs = Jobs::new(None);
    jobs.set_times_file(file);
    assert_eq!(jobs.guess_sec("render", None), Some(12.0));
    assert_eq!(jobs.guess_sec("pipeline", None), None);
    assert_eq!(jobs.guess_sec("generate", None), None);
}

/// Guesses are kept in a file, so they survive a restart.
#[tokio::test(flavor = "multi_thread")]
async fn guesses_survive_a_restart() {
    let dir = std::env::temp_dir().join(format!("ovs-times-{}", ovs_core::jobs::random_uuid()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("job-times.json");
    let jobs = Jobs::new(None);
    jobs.set_times_file(file.clone());
    let j = jobs.add(sleepy("render", 60, 10.0));
    done(&jobs, &j.id).await;
    let before = jobs.guess_sec("render", Some(10.0)).unwrap();
    let again = Jobs::new(None);
    again.set_times_file(file);
    assert_eq!(again.guess_sec("render", Some(10.0)), Some(before));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A failed or cancelled job teaches nothing.
#[tokio::test(flavor = "multi_thread")]
async fn only_finished_jobs_are_guesses() {
    let jobs = Jobs::new(None);
    let j = jobs.add(JobSpec::new("vfx-mask", "x", true, |_| async {
        Err(JobError::failed("no"))
    }));
    done(&jobs, &j.id).await;
    assert_eq!(jobs.guess_sec("vfx-mask", None), None);
}

/// A queued job starts once what is ahead of it in its lane ends: its wait is guessed from the job running there.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_job_knows_its_wait() {
    let jobs = Jobs::new(None);
    let first = jobs.add(sleepy("vfx-mask", 300, 10.0));
    done(&jobs, &first.id).await;
    let guess = jobs.guess_sec("vfx-mask", Some(10.0)).unwrap();
    let g = Gate::new();
    let a = jobs.add(gated("vfx-mask", "a", true, &g).with_size(10.0));
    let b = jobs.add(quick("render", "b", true));
    tick(20).await;
    assert_eq!(jobs.get(&a.id).unwrap().state, JobState::Running);
    let wait = ovs_core::status::starts_in(&jobs, &b.id).unwrap();
    assert!(wait > 0.0 && wait <= guess, "{wait} {guess}");
    assert_eq!(ovs_core::status::starts_in(&jobs, &a.id), Some(0.0));
    g.open();
}

/// A job names what it works on (a file, a model), so the studio can say it in the user's language; the English label
/// stays for agents and logs.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_names_its_subject_for_the_studio() {
    let q = Jobs::new(None);
    let j = q.add(quick("waveform", "Waveform: clip.mp4", false).about("clip.mp4"));
    assert_eq!(j.subject.as_deref(), Some("clip.mp4"));
    let wire = serde_json::to_value(&j).unwrap();
    assert_eq!(wire["subject"], json!("clip.mp4"));
    let plain = q.add(quick("chain", "Tighten the intro", false));
    assert!(
        serde_json::to_value(&plain)
            .unwrap()
            .get("subject")
            .is_none()
    );
}
