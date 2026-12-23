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
        json!({ "outFile": "a.mp4", "format": "prores", "alpha": true, "quality": "high", "subtitles": true }),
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
    assert_eq!(list[0]["subtitles"], true);
    let plain = list[1].as_object().unwrap();
    assert!(!plain.contains_key("subtitles"));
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
/// A folder that cannot be made (a drive that is gone, a file in its place) is said at once: not after the whole video is
/// made, and by its name.
#[tokio::test]
async fn a_folder_that_cannot_be_made_is_said_before_anything_is_rendered() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    std::fs::write(dir.join("a file"), "x").unwrap();
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut nowhere = vec![("a file/in it.mp4".to_string(), "a file".to_string())];
    // The top of a drive that is not there.
    #[cfg(windows)]
    nowhere.extend(
        ('D'..='Z')
            .map(|d| format!("{d}:\\"))
            .find(|d| std::fs::metadata(d).is_err_and(|e| e.raw_os_error() == Some(3)))
            .map(|d| (format!("{d}x.mp4"), d)),
    );
    for (file, names) in nowhere {
        let r = core.post("/api/render", json!({ "outFile": file })).await;
        assert!(matches!(r.status, 400 | 404), "{} {}", r.status, r.text());
        let said = r.json()["error"]["message"].as_str().unwrap().to_string();
        assert!(said.contains(&names), "{said}");
    }
    assert_eq!(queued(&core).await, []);
    assert!(journal(&dir).is_empty());
}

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

/// Only a card makes H.265, and it refuses very small pictures: said at once, not after the wait in the queue.
#[tokio::test]
async fn h265_of_a_picture_too_small_for_the_card_is_refused_before_it_waits() {
    let core = Core::boot().await;
    core.with_project().await;
    let _held = hold(&core);
    let small = json!([{ "op": "setProject", "patch": { "width": 64, "height": 36 } }]);
    let r = core
        .post("/api/ops", json!({ "ops": small, "actor": human() }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let can = ovs_media::detect_hevc().await.is_ok();
    let fits = ovs_media::hevc_for(64, 36).await.is_ok();
    let body = json!({ "outFile": "a.mp4", "format": "h265", "size": 36 });
    let r = core.post("/api/render", body).await;
    if fits {
        assert_eq!(r.status, 200, "{}", r.text());
        return;
    }
    assert_eq!(r.status, 409);
    let code = if can { "H265TooSmall" } else { "NoH265" };
    assert_eq!(r.json()["error"]["code"], code);
    assert!(r.text().contains("h264"), "{}", r.text());
    assert!(queued(&core).await.is_empty(), "nothing waits to fail");
    let plain = json!({ "outFile": "a.mp4", "size": 36 });
    assert_eq!(core.post("/api/render", plain).await.status, 200);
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

/// What waits for the graphics card has one order, whatever it is: an export goes before a picture that waits, and
/// the other way round. What the player needs (preview copies) keeps its turn.
#[tokio::test]
async fn graphics_card_work_changes_places_whatever_it_is() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let _held = hold(&core);
    let add = |kind: &str| {
        let spec = ovs_core::jobs::JobSpec::new(kind, kind, true, |_| async { Ok(Value::Null) });
        core.handle().service().jobs().add(spec.about(kind)).id
    };
    let export = |f: &'static str| {
        let core = &core;
        async move {
            let j = render(core, json!({ "outFile": f })).await;
            j["id"].as_str().unwrap().to_string()
        }
    };
    let a = export("a.mp4").await;
    let copy = add("proxy");
    let picture = add("generate");
    let b = export("b.mp4").await;
    let mv = |id: String, body: Value| {
        let core = &core;
        async move { core.post(&format!("/api/jobs/{id}/move"), body).await }
    };
    let order = || async {
        let jobs = core.get("/api/jobs").await.json();
        let list = jobs["jobs"].as_array().unwrap().clone();
        let waits = list.into_iter().filter(|j| j["state"] == "queued");
        waits
            .map(|j| j["subject"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let r = mv(picture.clone(), json!({ "before": a })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["place"], 0);
    assert_eq!(r.json()["lane"], "gpu");
    assert_eq!(order().await, ["generate", "proxy", "a.mp4", "b.mp4"]);
    // The last one of all: before nothing.
    let r = mv(a.clone(), json!({ "before": null })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(order().await, ["generate", "proxy", "b.mp4", "a.mp4"]);
    assert_eq!(files(&journal(&dir)), ["b.mp4", "a.mp4"], "and it is kept");
    // An export's place among the exports, as the agent's tool says it.
    let r = mv(a.clone(), json!({ "to": 0 })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(order().await, ["generate", "proxy", "a.mp4", "b.mp4"]);
    // Each that can be moved says its place in the whole line.
    let jobs = core.get("/api/jobs").await.json();
    let place = |id: &str| {
        let list = jobs["jobs"].as_array().unwrap();
        list.iter().find(|j| j["id"] == id).unwrap()["place"].clone()
    };
    assert_eq!(
        [place(&picture), place(&a), place(&b), place(&copy)],
        [json!(0), json!(1), json!(2), Value::Null]
    );
    // Not a preview copy, nor before one, nor before what has ended; and one of the two is said.
    assert_eq!(mv(copy.clone(), json!({ "before": a })).await.status, 409);
    assert_eq!(mv(b.clone(), json!({ "before": copy })).await.status, 409);
    core.post(&format!("/api/jobs/{picture}/cancel"), json!({}))
        .await;
    assert_eq!(
        mv(b.clone(), json!({ "before": picture })).await.status,
        409
    );
    assert_eq!(mv(b, json!({})).await.status, 400);
}

/// A job says which agent asked for it, and nothing when the person did.
#[tokio::test]
async fn a_job_says_which_agent_asked_for_it() {
    let core = Core::boot().await;
    core.with_project().await;
    let _held = hold(&core);
    let agent = json!({ "kind": "agent", "name": "claude-code" });
    let j = render(&core, json!({ "outFile": "a.mp4", "actor": agent })).await;
    assert_eq!(j["by"], "claude-code", "{j}");
    for body in [
        json!({ "outFile": "b.mp4", "actor": human() }),
        json!({ "outFile": "c.mp4" }),
    ] {
        let j = render(&core, body).await;
        assert!(j.get("by").is_none(), "{j}");
    }
}

/// What was moved also starts in that order, one after the other: a generation put before an export, and one put
/// before it and back again.
#[tokio::test]
async fn moved_work_starts_in_its_new_order() {
    let core = Core::boot().await;
    core.with_project().await;
    let held = hold(&core);
    let started = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let add = |kind: &str, name: &'static str| {
        let started = started.clone();
        let spec = ovs_core::jobs::JobSpec::new(kind, name, true, move |_| async move {
            started.lock().unwrap().push(name.to_string());
            Ok(Value::Null)
        });
        core.handle().service().jobs().add(spec).id
    };
    let export = add("render", "export");
    let one = add("generate", "generation");
    let other = add("generate", "other generation");
    let mv = |id: &str, before: Value| {
        let (core, url) = (&core, format!("/api/jobs/{id}/move"));
        async move {
            let r = core.post(&url, json!({ "before": before })).await;
            assert_eq!(r.status, 200, "{}", r.text());
        }
    };
    mv(&one, json!(export)).await;
    mv(&other, json!(one)).await;
    mv(&other, Value::Null).await;
    let jobs = core.handle().service().jobs();
    jobs.cancel(&held.id);
    jobs.ended(&[export, one, other], std::time::Duration::from_secs(5))
        .await;
    assert_eq!(
        *started.lock().unwrap(),
        ["generation", "export", "other generation"]
    );
}

/// The queue holds renders of any project; each one's entry is in its own.
#[tokio::test]
async fn a_waiting_render_of_a_project_that_is_not_open_is_cancelled_and_moved_in_its_own_journal()
{
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let _held = hold(&core);
    let mut ids = vec![];
    for f in ["a.mp4", "b.mp4", "c.mp4"] {
        let j = render(&core, json!({ "outFile": f })).await;
        ids.push(j["id"].as_str().unwrap().to_string());
    }
    assert_eq!(files(&journal(&dir)), ["a.mp4", "b.mp4", "c.mp4"]);
    let (other, _, _) = core.with_project().await;
    let r = core
        .post(&format!("/api/jobs/{}/cancel", ids[1]), json!({}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(files(&journal(&dir)), ["a.mp4", "c.mp4"]);
    let r = core
        .post(&format!("/api/jobs/{}/move", ids[2]), json!({ "to": 0 }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(files(&journal(&dir)), ["c.mp4", "a.mp4"]);
    assert!(journal(&other).is_empty());
}
