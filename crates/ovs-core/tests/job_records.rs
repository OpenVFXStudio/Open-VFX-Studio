//! What became of a job is told after the queue forgot it and after a restart (`generated/<job>.json`), and an agent
//! hears of the failure of a job it started without asking.
use crate::common::{Core, agent, human, until};
use ovs_core::jobs::{JobError, JobSpec, started_by};
use serde_json::{Value, json};
use std::path::Path;

fn failing(kind: &str) -> JobSpec {
    JobSpec::new(kind, format!("Pipeline: {kind}"), true, |ctx| async move {
        for i in 0..100 {
            ctx.log(format!("line {i}"));
        }
        ctx.log("downloading with hf_abcdefghijkl0123456789");
        Err(JobError::failed("pipeline.py line 3: no module named x"))
    })
}

fn record(dir: &Path, id: &str) -> Option<Value> {
    let b = std::fs::read(dir.join("generated").join(format!("{id}.json"))).ok()?;
    serde_json::from_slice(&b).ok()
}

async fn wait_for_state(dir: &Path, id: &str, state: &str) -> Value {
    until("the record", || {
        record(dir, id).is_some_and(|r| r["state"] == state)
    })
    .await;
    record(dir, id).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_is_answered_from_its_record_after_a_restart() {
    let mut core = Core::boot().await;
    let (dir, ..) = core.with_project().await;
    let jobs = core.handle().service().jobs().clone();
    let failed = jobs.add(failing("pipeline")).id;
    let proxy = jobs.add(failing("proxy")).id;
    let r = wait_for_state(&dir, &failed, "failed").await;
    let log = r["log"].as_array().unwrap();
    assert_eq!(log.len(), 60, "its last lines");
    assert_eq!(log[59], "downloading with …", "no secret goes to the disk");
    // Two that OVS closes on: one runs, one waits.
    let hold = |kind: &str| {
        JobSpec::new(kind, kind, true, |ctx| async move {
            ctx.cancel_token().cancelled().await;
            Err(JobError::Cancelled)
        })
    };
    let (running, waiting) = (jobs.add(hold("generate")).id, jobs.add(hold("render")).id);
    wait_for_state(&dir, &waiting, "queued").await;
    core.close().await;
    assert_eq!(record(&dir, &running).unwrap()["state"], "cancelled");
    assert!(record(&dir, &proxy).is_none());
    // One a crash cut off: its record still says it runs.
    let crashed = ovs_core::jobs::random_uuid();
    let mut r = record(&dir, &failed).unwrap();
    (r["id"], r["state"], r["error"]) = (json!(crashed), json!("running"), Value::Null);
    let file = dir.join("generated").join(format!("{crashed}.json"));
    std::fs::write(file, r.to_string()).unwrap();

    let next = Core::boot().await;
    let ask = async |id: &str| next.get(&format!("/api/jobs/{id}")).await;
    assert_eq!(ask(&failed).await.status, 404, "no project is open");
    let r = next.post("/api/project/open", json!({ "dir": dir })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = ask(&failed).await.json();
    assert_eq!(j["state"], "failed", "{j}");
    assert_eq!(j["error"], "pipeline.py line 3: no module named x");
    assert_eq!(ask(&waiting).await.json()["state"], "cancelled");
    let j = ask(&crashed).await.json();
    assert_eq!(
        (&j["state"], &j["errorCode"]),
        (&json!("failed"), &json!("Interrupted"))
    );
    assert_eq!(ask(&proxy).await.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_hears_of_the_failure_of_a_job_it_started() {
    let core = Core::boot().await;
    let (_dir, seq, _) = core.with_project().await;
    let jobs = core.handle().service().jobs().clone();
    let id = started_by(Some("one".into()), async {
        jobs.add(failing("pipeline")).id
    })
    .await;
    started_by(Some("one".into()), async { jobs.add(failing("proxy")) }).await;
    until("they fail", || {
        !jobs.list().iter().any(|j| j.state.is_live())
    })
    .await;
    let bearer = format!("Bearer {}", core.token);
    let send = async |who: Option<&str>, method: &str, path: &str, body: Option<&Value>| {
        let mut h = vec![("authorization", bearer.as_str())];
        h.extend(who.map(|w| ("x-ovs-agent", w)));
        let r = core.raw(method, path, &h, body).await;
        assert_eq!(r.status, 200, "{}", r.text());
        r
    };
    let mark = json!({ "actor": agent(), "ops": [{ "op": "addMarker", "sequence": seq,
        "marker": { "at": 1, "label": "", "kind": "marker" } }] });
    let edit = send(Some("one"), "POST", "/api/ops", Some(&mark)).await;
    assert_eq!(edit.header("x-ovs-failed-jobs").as_deref(), Some(&*id));
    let s = send(Some("one"), "GET", "/api/status", None).await.json();
    assert_eq!(s["failed"].as_array().unwrap().len(), 1, "{s}");
    assert_eq!(s["failed"][0]["id"], id);
    assert_eq!(
        s["failed"][0]["error"],
        "pipeline.py line 3: no module named x"
    );
    // Not another agent, nor the studio.
    let r = send(Some("two"), "GET", "/api/status", None).await;
    assert_eq!(r.header("x-ovs-failed-jobs"), None);
    assert_eq!(r.json()["failed"], json!([]));
    let mark = json!({ "actor": human(), "ops": mark["ops"] });
    let r = send(None, "POST", "/api/ops", Some(&mark)).await;
    assert_eq!(r.header("x-ovs-failed-jobs"), None);
    let r = send(None, "GET", "/api/status", None).await.json();
    assert!(r.get("failed").is_none());
}
