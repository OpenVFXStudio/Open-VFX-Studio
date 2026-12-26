//! What closing OVS would stop (`GET /api/work`), and that closing really does what it says of a render.
use crate::common::{Core, agent, until};
use futures::SinkExt;
use ovs_core::agent_work::Editing;
use ovs_core::chat::Owner;
use ovs_core::jobs::{JobError, JobSpec};
use ovs_core::work::{Fate, agent_pieces, fate, job_pieces};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

/// A job that runs until it is cancelled.
fn endless(kind: &str, gpu: bool) -> JobSpec {
    JobSpec::new(kind, format!("{kind} x"), gpu, |ctx| async move {
        ctx.cancel_token().cancelled().await;
        Err(JobError::Cancelled)
    })
    .about("x")
}

async fn work(core: &Core) -> Value {
    let r = core.get("/api/work").await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

fn editing(name: &str) -> Editing {
    Editing {
        actor: name.into(),
        run_id: "r".into(),
        description: "d".into(),
        since_sec: 1.0,
        side: None,
    }
}

#[tokio::test]
async fn nothing_runs() {
    let core = Core::boot().await;
    assert_eq!(
        work(&core).await,
        json!({ "pieces": [], "asks": 0, "recording": false, "stopped": false, "agentFailed": false, "failed": [] })
    );
}

#[tokio::test]
async fn jobs_are_named_with_what_becomes_of_them_and_small_work_is_left_out() {
    let core = Core::boot().await;
    core.with_project().await;
    let jobs = core.handle().service().jobs().clone();
    jobs.add(endless("generate", true));
    jobs.add(endless("thumbs", false));
    core.post("/api/render", json!({ "outFile": "a.mp4" }))
        .await;
    let w = work(&core).await;
    let of = |i: usize| {
        let p = &w["pieces"][i];
        (
            p["kind"].as_str().unwrap().to_string(),
            p["name"].as_str().unwrap().to_string(),
            p["waiting"].as_bool().unwrap(),
            p["fate"].as_str().unwrap().to_string(),
        )
    };
    assert_eq!(of(0), ("generate".into(), "x".into(), false, "lost".into()));
    assert_eq!(
        of(1),
        ("render".into(), "a.mp4".into(), true, "goesOn".into())
    );
    assert_eq!(w["pieces"].as_array().unwrap().len(), 2, "{w}");
}

/// "Close when done" stays open for work that failed, so it hears of each failure, but not of one the user cancelled.
#[tokio::test]
async fn failures_are_listed_and_cancelled_work_is_not() {
    let core = Core::boot().await;
    let jobs = core.handle().service().jobs().clone();
    let bad = |kind: &str, e: JobError| {
        JobSpec::new(kind, kind, false, move |_| async move { Err(e) }).about("clip")
    };
    jobs.add(bad("generate", JobError::Failed("boom".into())));
    jobs.add(bad("thumbs", JobError::Failed("boom".into())));
    jobs.add(bad("pipeline", JobError::Cancelled));
    until("all ended", || {
        jobs.list().iter().all(|j| !j.state.is_live())
    })
    .await;
    let w = work(&core).await;
    assert_eq!(w["failed"].as_array().unwrap().len(), 1, "{w}");
    assert_eq!(w["failed"][0]["kind"], "generate");
    assert_eq!(w["failed"][0]["name"], "clip");
}

#[tokio::test]
async fn a_chain_speaks_for_the_jobs_of_its_steps() {
    let core = Core::boot().await;
    let jobs = core.handle().service().jobs().clone();
    let step = jobs.add(endless("generate", true));
    let id = step.id.clone();
    jobs.add(JobSpec::new("chain", "Chain: c", false, move |ctx| async move {
        ctx.set_result(json!({ "etaSec": 40.0, "steps": [{ "tool": "generate", "state": "running", "jobId": id }] }));
        ctx.cancel_token().cancelled().await;
        Err(JobError::Cancelled)
    }));
    for _ in 0..200 {
        if jobs
            .list()
            .iter()
            .any(|j| j.kind == "chain" && j.result.is_some())
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let p = job_pieces(&jobs.list());
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!((p[0].kind.as_str(), p[0].eta_sec), ("chain", Some(40.0)));
    assert_eq!(p[0].fate, Fate::RestNotMade);
}

#[test]
fn every_kind_has_its_fate() {
    assert_eq!(fate("install-model"), Some(Fate::FilesKept));
    assert_eq!(fate("install-addon"), Some(Fate::StartsOver));
    assert_eq!(fate("try-model"), Some(Fate::StartsOver));
    assert_eq!(fate("pipeline"), Some(Fate::Lost));
    // A kind nobody has told this list about is asked about, as lost.
    assert_eq!(fate("something-new"), Some(Fate::Lost));
    for quiet in [
        "proxy",
        "thumbs",
        "waveform",
        "speed-preview",
        "vfx-preview",
    ] {
        assert_eq!(fate(quiet), None, "{quiet}");
    }
}

#[test]
fn agents_at_work() {
    let names = |v: Vec<ovs_core::work::Piece>| -> Vec<(String, Fate)> {
        v.into_iter().map(|p| (p.label, p.fate)).collect()
    };
    let two = [editing("Codex"), editing("Codex")];
    let on = ["Codex".to_string()];
    // From outside, once per agent however many runs its subagents have.
    assert_eq!(
        names(agent_pieces(None, Owner::External, &two, &on)),
        [("Codex".to_string(), Fate::AgentOutside)]
    );
    // One that left without ending its run is not at work.
    assert!(agent_pieces(None, Owner::External, &two, &[]).is_empty());
    // A run the agent in OVS forgot to end is not an outside agent's, though one of the same name is connected.
    let own = [Editing {
        side: Some(ovs_project::RunSide::InApp),
        ..two[0].clone()
    }];
    assert!(agent_pieces(None, Owner::None, &own, &on).is_empty());
    // The in-app agent's runs are its own, and one it forgot to end is nobody's.
    assert_eq!(
        names(agent_pieces(Some("Claude"), Owner::InApp, &two, &on)),
        [("Claude".to_string(), Fate::AgentStops)]
    );
    assert!(agent_pieces(None, Owner::InApp, &two, &on).is_empty());
}

#[tokio::test]
async fn a_connected_agent_with_a_run_open_is_at_work() {
    let core = Core::boot().await;
    core.with_project().await;
    let who = agent();
    let mut ws = core.events().await;
    let hello = json!({ "type": "hello", "client": who["name"], "role": "agent" });
    ws.ws
        .send(Message::Text(hello.to_string().into()))
        .await
        .unwrap();
    until("the agent", || core.handle().agents().list().len() == 1).await;
    let run = core
        .post("/api/runs", json!({ "actor": who, "description": "Cut" }))
        .await
        .json();
    let w = work(&core).await;
    assert_eq!(w["pieces"][0]["fate"], "agentOutside", "{w}");
    assert_eq!(w["pieces"][0]["name"], who["name"]);
    let id = run["id"].as_str().unwrap();
    core.post(&format!("/api/runs/{id}/end"), json!({})).await;
    assert_eq!(work(&core).await["pieces"], json!([]));
}

/// The dialog says a render goes on next time: after a clean close it is offered, running or waiting.
#[tokio::test]
async fn renders_are_offered_again_after_a_clean_close() {
    let mut first = Core::boot().await;
    let (dir, _, _) = first.with_project().await;
    first
        .handle()
        .service()
        .jobs()
        .add(endless("generate", true));
    for f in ["a.mp4", "b.mp4"] {
        first.post("/api/render", json!({ "outFile": f })).await;
    }
    first.close().await;
    let second = Core::boot().await;
    second
        .post("/api/project/open", json!({ "dir": dir }))
        .await;
    let r = second.get("/api/recovery").await.json();
    assert_eq!(r["renders"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(r["crashes"], json!([]), "a clean close is no crash");
}
