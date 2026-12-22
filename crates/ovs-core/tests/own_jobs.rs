//! `POST /api/jobs/{id}/cancel-own` (the `cancel_job` tool): an agent cancels the jobs it started, queued or running,
//! and no one else's. Who started a job is the connection its request came on (`x-ovs-agent`). The pipeline bench's
//! fake engine plays the models; no Python or GPU is used.
use crate::common;
use crate::pipeline_bench;

use std::time::{Duration, Instant};

use common::*;
use pipeline_bench::*;
use serde_json::{Value, json};

/// A request as the agent on connection `who` sends it (none: the studio).
async fn as_agent(b: &Bench, who: Option<&str>, path: &str, body: Value) -> Resp {
    let bearer = format!("Bearer {}", b.core.token);
    let mut headers = vec![("authorization", bearer.as_str())];
    if let Some(w) = who {
        headers.push(("x-ovs-agent", w));
    }
    b.core.raw("POST", path, &headers, Some(&body)).await
}

/// Queues a pipeline; its job's id.
async fn pipeline(b: &Bench, who: Option<&str>, marks: &str) -> String {
    // Both agents have the same name, as two windows of one client do.
    let actor = if who.is_some() { agent() } else { human() };
    let body = json!({"code": format!("{CODE}{marks}\n"), "models": ["fam-test", "depth-test"],
        "inputs": {"prompt": "x"}, "actor": actor});
    let r = as_agent(b, who, "/api/pipelines/run", body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()["id"].as_str().unwrap().to_string()
}

async fn cancel(b: &Bench, who: Option<&str>, id: &str) -> Resp {
    as_agent(b, who, &format!("/api/jobs/{id}/cancel-own"), json!({})).await
}

async fn state(b: &Bench, id: &str) -> Value {
    b.core.get(&format!("/api/jobs/{id}")).await.json()["state"].clone()
}

#[tokio::test]
async fn an_agent_cancels_its_own_jobs_and_no_one_elses() {
    let b = bench().await;
    let running = pipeline(&b, Some("one"), "#ask:depth-test #hold").await;
    let users = pipeline(&b, None, "#users").await;
    let others = pipeline(&b, Some("two"), "#others").await;
    let queued = pipeline(&b, Some("one"), "#queued").await;
    let from = Instant::now();
    while b.got("generate").is_empty() && from.elapsed() < Duration::from_secs(10) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let folder = b.proj.join("generated").join(&running);
    assert!(folder.is_dir(), "it runs");

    // Not the user's, not the other agent's, and not without saying who asks.
    for (who, id, whose) in [
        (Some("one"), &users, "the user or OVS itself started it"),
        (Some("one"), &others, "another agent started it"),
        (Some("two"), &running, "another agent started it"),
        (None, &running, "another agent started it"),
    ] {
        let r = cancel(&b, who, id).await;
        assert_eq!(r.status, 403, "{}", r.text());
        let e = error(&r);
        assert_eq!(e["code"], "NotYours");
        let words = e["message"].as_str().unwrap();
        assert!(
            words.contains(whose) && words.contains("ask the user"),
            "{e}"
        );
    }
    assert_eq!(state(&b, &users).await, "queued");
    assert_eq!(state(&b, &others).await, "queued");
    assert_eq!(state(&b, &running).await, "running");
    assert_eq!(cancel(&b, Some("one"), "nope").await.status, 404);

    // Its queued one never starts; its running one is stopped and leaves nothing.
    let r = cancel(&b, Some("one"), &queued).await;
    assert_eq!(
        (r.status, r.json()["state"].clone()),
        (200, json!("cancelled"))
    );
    let r = cancel(&b, Some("one"), &running).await;
    assert_eq!(
        (r.status, r.json()["state"].clone()),
        (200, json!("cancelled"))
    );
    assert!(!folder.exists(), "a cancelled job leaves its folder");

    // The others go on as if nothing had been.
    assert_eq!(b.end(&users).await["state"], "done");
    assert_eq!(b.end(&others).await["state"], "done");
    let ran: Vec<Value> = b
        .got("pipeline")
        .iter()
        .map(|j| j["code"].clone())
        .collect();
    assert_eq!(ran.len(), 3, "the cancelled one never ran: {ran:?}");
    // Too late is not an error: the job as it ended.
    let r = cancel(&b, Some("two"), &others).await;
    assert_eq!((r.status, r.json()["state"].clone()), (200, json!("done")));
}

/// What a chain starts is the agent's that sent the chain.
#[tokio::test]
async fn a_chains_jobs_are_its_agents() {
    let b = bench().await;
    let body = json!({"label": "pictures", "actor": agent(), "side": "external", "steps": [
        {"tool": "generate", "args": {"model": "fam-test", "inputs": {"prompt": "x"}}}]});
    let r = as_agent(&b, Some("one"), "/api/chains", body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let chain = r.json()["job"]["id"].as_str().unwrap().to_string();
    let j = b.end(&chain).await;
    assert_eq!(j["state"], "done", "{j}");
    let step = j["result"]["steps"][0]["jobId"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(cancel(&b, Some("two"), &step).await.status, 403);
    assert_eq!(cancel(&b, Some("one"), &step).await.status, 200);
}
