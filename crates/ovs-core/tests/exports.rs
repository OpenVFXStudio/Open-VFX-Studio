//! Exports (pro editor stage 6): what `POST /api/render` takes for a format, and the queue: its order, and what is
//! left of it after OVS closed.
use crate::common::{Core, human};
use serde_json::{Value, json};
use std::path::Path;

async fn render(core: &Core, body: Value) -> Value {
    let r = core.post("/api/render", body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

/// Holds the lane renders run in, so what is queued stays queued.
fn hold(core: &Core) -> ovs_core::jobs::Job {
    core.handle()
        .service()
        .jobs()
        .add(ovs_core::jobs::JobSpec::new(
            "mask",
            "holds the lane",
            true,
            |ctx| async move {
                ctx.cancel_token().cancelled().await;
                Err(ovs_core::jobs::JobError::Cancelled)
            },
        ))
}

fn journal(dir: &Path) -> Vec<Value> {
    std::fs::read(dir.join("cache/renders.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
fn files(list: &[Value]) -> Vec<String> {
    let name = |v: &Value| {
        Path::new(v["outFile"].as_str().unwrap())
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    };
    list.iter().map(name).collect()
}
async fn queued(core: &Core) -> Vec<(String, Value)> {
    let jobs = core.get("/api/jobs").await.json();
    let list = jobs["jobs"].as_array().unwrap().iter();
    list.filter(|j| j["kind"] == "render" && j["state"] == "queued")
        .map(|j| {
            (
                j["subject"].as_str().unwrap().to_string(),
                j["place"].clone(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_format_names_the_file_and_is_kept_for_a_render_taken_up_again() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let _held = hold(&core);
    let j = render(
        &core,
        json!({ "outFile": "a.mp4", "format": "prores", "alpha": true, "quality": "high" }),
    )
    .await;
    assert!(
        j["label"].as_str().unwrap().contains("(youtube, prores)"),
        "{j}"
    );
    assert_eq!(j["subject"], "a.mov");
    render(&core, json!({ "outFile": "b.mp4" })).await;
    let list = journal(&dir);
    assert_eq!(
        (&list[0]["format"], &list[0]["alpha"]),
        (&json!("prores"), &json!(true))
    );
    let plain = list[1].as_object().unwrap();
    assert!(
        !plain.contains_key("format") && !plain.contains_key("alpha"),
        "written as before: {plain:?}"
    );
}

#[tokio::test]
async fn what_cannot_be_made_is_said() {
    let core = Core::boot().await;
    core.with_project().await;
    for (body, says) in [
        (
            json!({ "outFile": "a.mp4", "format": "avi" }),
            "h264, h265, prores, gif, wav, m4a",
        ),
        (
            json!({ "outFile": "a.mp4", "alpha": true }),
            "prores or gif",
        ),
        (
            json!({ "outFile": "a.wav", "format": "wav", "alpha": true }),
            "prores or gif",
        ),
    ] {
        let r = core.post("/api/render", body).await;
        assert_eq!(r.status, 400);
        assert!(r.text().contains(says), "{}", r.text());
    }
}

/// With `OVS_ENCODERS=software` no card is asked, so this PC has no H.265 encoder.
#[tokio::test]
async fn h265_is_offered_and_taken_only_where_a_card_makes_it() {
    let core = Core::boot().await;
    core.with_project().await;
    let _held = hold(&core);
    let can = ovs_media::detect_hevc().await.is_ok();
    let formats = core.get("/api/render/formats").await.json()["formats"].clone();
    let mut want = vec!["h264", "h265", "prores", "gif", "wav", "m4a"];
    want.retain(|f| can || *f != "h265");
    assert_eq!(formats, json!(want));
    let body = json!({ "outFile": "a.mp4", "format": "h265" });
    let r = core.post("/api/render", body).await;
    if can {
        assert_eq!(r.status, 200);
        return;
    }
    assert_eq!(r.status, 409);
    assert_eq!(r.json()["error"]["code"], "NoH265");
    assert!(r.text().contains("graphics card"), "{}", r.text());
    assert!(queued(&core).await.is_empty(), "nothing waits to fail");
}

#[tokio::test]
async fn queued_exports_change_places_and_the_running_one_stays() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let held = hold(&core);
    let mut ids = vec![];
    for f in ["a.mp4", "b.mp4", "c.mp4"] {
        ids.push(
            render(&core, json!({ "outFile": f })).await["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let mv = |id: String, to: i64| {
        let core = &core;
        async move {
            core.post(&format!("/api/jobs/{id}/move"), json!({ "to": to }))
                .await
        }
    };
    assert_eq!(mv(ids[2].clone(), 0).await.status, 200);
    let order: Vec<String> = queued(&core).await.into_iter().map(|q| q.0).collect();
    assert_eq!(order, ["c.mp4", "a.mp4", "b.mp4"]);
    assert_eq!(queued(&core).await[1].1, 1, "each says its place");
    assert_eq!(
        files(&journal(&dir)),
        ["c.mp4", "a.mp4", "b.mp4"],
        "and it is kept"
    );
    // Past the end is the end.
    assert_eq!(mv(ids[2].clone(), 9).await.status, 200);
    assert_eq!(queued(&core).await[2].0, "c.mp4");
    // Only an export that waits can be moved.
    assert_eq!(mv(held.id, 0).await.status, 409);
    assert_eq!(mv("nope".into(), 0).await.status, 404);
}

#[tokio::test]
async fn the_queue_is_there_after_ovs_was_closed_in_its_order() {
    let mut first = Core::boot().await;
    let (dir, _, _) = first.with_project().await;
    hold(&first);
    let mut ids = vec![];
    for f in ["a.mp4", "b.mp4", "c.mp4"] {
        ids.push(
            render(&first, json!({ "outFile": f, "format": "wav" })).await["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    first
        .post(&format!("/api/jobs/{}/move", ids[2]), json!({ "to": 0 }))
        .await;
    // One the user took out is not offered again.
    first
        .post(&format!("/api/jobs/{}/cancel", ids[0]), json!({}))
        .await;
    first.close().await;

    let second = Core::boot().await;
    let r = second
        .post("/api/project/open", json!({ "dir": dir, "actor": human() }))
        .await;
    assert_eq!(r.status, 200);
    let left = second.get("/api/recovery").await.json()["renders"].clone();
    assert_eq!(files(left.as_array().unwrap()), ["c.wav", "b.wav"]);
    hold(&second);
    let r = second
        .post(
            &format!(
                "/api/recovery/renders/{}/resume",
                left[0]["jobId"].as_str().unwrap()
            ),
            json!({}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(
        r.json()["label"].as_str().unwrap().contains("wav"),
        "{}",
        r.text()
    );
}

/// One that was running when OVS closed goes on too, not only those that waited.
#[tokio::test]
async fn a_render_cut_off_by_closing_is_kept() {
    let mut first = Core::boot().await;
    let (dir, _, _) = first.with_project().await;
    let id = "running-1".to_string();
    ovs_core::render_journal::upsert(&dir, serde_json::from_value(json!({
        "jobId": id, "sequence": "s", "preset": "youtube", "outFile": "a.mp4", "startedAt": "", "progress": 0.4
    })).unwrap());
    ovs_core::render_journal::closing(std::slice::from_ref(&id));
    ovs_core::render_journal::cut_off(&dir, &id);
    assert_eq!(journal(&dir).len(), 1);
    // Cancelled by the user while OVS is open: gone.
    ovs_core::render_journal::upsert(&dir, serde_json::from_value(json!({
        "jobId": "other", "sequence": "s", "preset": "youtube", "outFile": "b.mp4", "startedAt": "", "progress": 0.4
    })).unwrap());
    ovs_core::render_journal::cut_off(&dir, "other");
    assert_eq!(files(&journal(&dir)), ["a.mp4"]);
    first.close().await;
}

/// Closing waits for what runs to put its things away (the render's Chrome ends with OVS), but not for ever.
#[tokio::test]
async fn closing_lets_a_running_job_put_its_things_away() {
    let mut core = Core::boot().await;
    let away = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done = away.clone();
    core.handle()
        .service()
        .jobs()
        .add(ovs_core::jobs::JobSpec::new(
            "render",
            "closes its browser",
            true,
            move |ctx| async move {
                ctx.cancel_token().cancelled().await;
                tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                done.store(true, std::sync::atomic::Ordering::SeqCst);
                Err(ovs_core::jobs::JobError::Cancelled)
            },
        ));
    core.handle()
        .service()
        .jobs()
        .add(ovs_core::jobs::JobSpec::new(
            "hung",
            "never ends",
            false,
            |_| async move { std::future::pending().await },
        ));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let t = std::time::Instant::now();
    core.close().await;
    assert!(away.load(std::sync::atomic::Ordering::SeqCst));
    assert!(t.elapsed() < std::time::Duration::from_secs(6));
}
