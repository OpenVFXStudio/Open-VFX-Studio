//! `/api/track/steady` and `/api/track/steadied`: a shaken clip is measured once, steadied as one edit, and the file the
//! preview plays it from is made by the render's own code.
use crate::common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::*;
use serde_json::{Value, json};

struct Shaken {
    core: Core,
    dir: PathBuf,
    seq: String,
    asset: String,
}

/// A project (Korean folder name, spaces) with 24 frames of a still pattern the camera shakes over, as clip `c`, and a
/// tone under it.
async fn setup() -> Shaken {
    let ffmpeg = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let dir = core
        .tmp
        .path()
        .join("내 영상 프로젝트")
        .join("흔들림 Steady");
    let c = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "Steady" }),
        )
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    let seq = c.json()["project"]["mainSequence"]
        .as_str()
        .unwrap()
        .to_string();
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    let v1 = s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "video")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let vd = dir.join("generated").join("v");
    std::fs::create_dir_all(&vd).unwrap();
    let ok = std::process::Command::new(&ffmpeg)
        .args(["-nostdin", "-y", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg("testsrc2=s=400x260:r=30:d=0.03,loop=-1:1,setpts=N/30/TB,crop=320:180:x='40-round(6*sin(n*1.3))':y='40-round(4*cos(n*2.1))':exact=1")
        .args(["-f", "lavfi", "-i", "sine=f=440:r=48000:d=2"])
        .args(["-frames:v", "24", "-c:v", "mpeg4", "-q:v", "2", "-pix_fmt", "yuv420p"])
        .args(["-c:a", "aac", "-shortest"])
        .arg(vd.join("흔들린 shaky.mp4"))
        .status()
        .unwrap();
    assert!(ok.success());
    let imp = core
        .post(
            "/api/import",
            json!({ "paths": ["generated/v/흔들린 shaky.mp4"] }),
        )
        .await;
    assert_eq!(imp.status, 200, "{}", imp.text());
    let asset = imp.json()["assets"][0]["id"].as_str().unwrap().to_string();
    let item = json!({ "id": "c", "type": "clip", "start": 0, "asset": asset, "in": 2, "out": 22,
        "volumeDb": 0, "transform": transform() });
    let add = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [{ "op": "addItem", "sequence": seq, "track": v1, "item": item }] }),
        )
        .await;
    assert_eq!(add.status, 200, "{}", add.text());
    Shaken {
        core,
        dir,
        seq,
        asset,
    }
}

async fn job_done(s: &Shaken, id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let j = s.core.get(&format!("/api/jobs/{id}")).await.json();
        if matches!(j["state"].as_str(), Some("done" | "failed" | "cancelled")) {
            return j;
        }
        assert!(Instant::now() < deadline, "job {id} did not finish: {j}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn steady_of(s: &Shaken) -> Value {
    let q = s.core.get(&format!("/api/sequence/{}", s.seq)).await.json();
    q["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["items"].as_array().unwrap())
        .find(|i| i["id"] == "c")
        .unwrap()["steady"]
        .clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clip_is_measured_once_and_steadied_as_one_edit() {
    let s = setup().await;
    let set = async |amount: Value| {
        s.core
            .post(
                "/api/track/steady",
                json!({ "item": "c", "sequence": s.seq, "amount": amount, "actor": human() }),
            )
            .await
    };
    // Not known yet: a job measures it, then makes the edit.
    let r = set(json!(1)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = job_done(&s, r.json()["job"]["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(j["subject"], "흔들린 shaky.mp4", "{j}");
    let full = steady_of(&s).await;
    assert_eq!(full["amount"], json!(1), "{full}");
    let zoom = full["zoom"].as_f64().unwrap();
    assert!(zoom > 1.01 && zoom <= 1.4, "{zoom}");
    // Known now: at once, and half the steadying needs less room.
    let r = set(json!(0.5)).await.json();
    assert!(r["job"].is_null(), "{r}");
    assert!(steady_of(&s).await["zoom"].as_f64().unwrap() < zoom);
    // One undo gives back what was there before.
    let undo = json!({ "entryId": r["entryId"], "actor": human() });
    let u = s.core.post("/api/undo", undo).await;
    assert_eq!(u.status, 200, "{}", u.text());
    assert_eq!(steady_of(&s).await, full);
    // None takes it off.
    assert_eq!(set(Value::Null).await.status, 200);
    assert_eq!(steady_of(&s).await, Value::Null);
    assert_eq!(set(json!(3)).await.status, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_preview_plays_a_steadied_file_made_once() {
    let s = setup().await;
    let url = format!(
        "/api/track/steadied?asset={}&from=2&to=22&amount=1&zoom=1.1",
        s.asset
    );
    let r = s.core.get(&url).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = r.json();
    assert_eq!(r["state"], "making", "{r}");
    let j = job_done(&s, r["job"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let ready = s.core.get(&url).await.json();
    assert_eq!(ready["state"], "ready", "{ready}");
    let p = ovs_media::probe(&s.dir.join(ready["path"].as_str().unwrap()))
        .await
        .unwrap();
    // The stretch asked for, its sound with it, no taller than the source.
    assert!((p.duration_sec - 20.0 / 30.0).abs() < 0.05, "{p:?}");
    assert_eq!((p.width, p.height), (Some(320), Some(180)), "{p:?}");
    assert!(p.has_audio, "{p:?}");
    // Another zoom is another file; a stretch past the file's end, or an unknown file, is refused.
    let other = s.core.get(&url.replace("1.1", "1.2")).await.json();
    assert_eq!(other["state"], "making", "{other}");
    job_done(&s, other["job"].as_str().unwrap()).await;
    let bad = s
        .core
        .get(&url.replace("from=2&to=22", "from=90&to=99"))
        .await;
    assert_eq!(bad.status, 400, "{}", bad.text());
    let none = s.core.get(&url.replace(&s.asset, "nope")).await;
    assert_eq!(none.status, 404, "{}", none.text());
}

/// What is pinned to something in a steadied clip goes with it as the clip shows it: here it stands still.
#[tokio::test(flavor = "multi_thread")]
async fn what_follows_something_in_a_steadied_clip_stands_still_with_it() {
    let s = setup().await;
    let mut t = transform();
    t["scale"] = json!(0.2);
    let pinned = json!({ "id": "p", "type": "clip", "start": 0, "asset": s.asset, "in": 0, "out": 20, "volumeDb": 0, "transform": t });
    let ops = json!({ "actor": human(), "ops": [
        { "op": "addTrack", "sequence": s.seq, "id": "over", "kind": "video", "name": "V9" },
        { "op": "addItem", "sequence": s.seq, "track": "over", "item": pinned },
    ] });
    let r = s.core.post("/api/ops", ops).await;
    assert_eq!(r.status, 200, "{}", r.text());
    // How far apart the places of the pinned clip are, in pixels of the 1920 wide picture.
    let apart = async || {
        let ask = json!({ "item": "p", "sequence": s.seq, "clip": "c", "box": { "x": 0.1, "y": 0.1, "w": 0.8, "h": 0.8 },
            "method": "area", "atSec": 10.0 / 30.0, "actor": human() });
        let r = s.core.post("/api/track/follow", ask).await;
        assert_eq!(r.status, 200, "{}", r.text());
        let j = job_done(&s, r.json()["id"].as_str().unwrap()).await;
        assert_eq!(j["state"], "done", "{j}");
        let q = s.core.get(&format!("/api/sequence/{}", s.seq)).await.json();
        let items = q["tracks"].as_array().unwrap().iter();
        let p = items
            .flat_map(|t| t["items"].as_array().unwrap())
            .find(|i| i["id"] == "p")
            .unwrap();
        let x: ovs_project::Keyed = serde_json::from_value(p["transform"]["x"].clone()).unwrap();
        let at = (2..18).map(|f| x.at(f64::from(f)));
        at.clone().fold(f64::MIN, f64::max) - at.fold(f64::MAX, f64::min)
    };
    let shaking = apart().await;
    assert!(shaking > 40.0, "{shaking}");
    let ask = json!({ "item": "c", "sequence": s.seq, "amount": 1, "actor": human() });
    let r = s.core.post("/api/track/steady", ask).await.json();
    let j = job_done(&s, r["job"]["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let steadied = apart().await;
    // Six is one pixel of the clip's own 320.
    assert!(steadied < 4.0, "{steadied}, unsteadied {shaking}");
}

/// Asked in one project, done while a copy of it is open: the edit waits for its own project.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_steadying_and_its_preview_belong_to_the_project_they_were_asked_in() {
    let s = setup().await;
    let held = s.core.hold_the_queue().await;
    let ask = json!({ "item": "c", "sequence": s.seq, "amount": 1, "actor": human() });
    let r = s.core.post("/api/track/steady", ask).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let url = format!(
        "/api/track/steadied?asset={}&from=2&to=22&amount=1&zoom=1.1",
        s.asset
    );
    let shown = s.core.get(&url).await.json();
    assert_eq!(shown["state"], "making", "{shown}");
    let copy = s.core.open_a_copy(&s.dir).await;
    let before = s.core.contents().await;
    held.let_go();
    let j = job_done(&s, r.json()["job"]["id"].as_str().unwrap()).await;
    s.core.waits_for(&j, &s.dir, &copy, &before).await;
    let p = job_done(&s, shown["job"].as_str().unwrap()).await;
    assert_eq!(p["state"], "done", "{p}");
    let file = shown["path"].as_str().unwrap();
    assert!(s.dir.join(file).is_file() && !copy.join(file).exists());
    s.core.lands_in(&s.dir, &before).await;
    assert_eq!(steady_of(&s).await["amount"], json!(1));
}

/// An agent need not wait for the job before it ends its run: what was asked is done all the same, outside the run.
#[tokio::test(flavor = "multi_thread")]
async fn a_clip_is_steadied_after_the_run_it_was_asked_in() {
    let s = setup().await;
    let run = s.core.run_of(agent()).await;
    let held = s.core.hold_the_queue().await;
    let ask =
        json!({ "item": "c", "sequence": s.seq, "amount": 1, "actor": agent(), "runId": run });
    let r = s.core.post("/api/track/steady", ask).await;
    assert_eq!(r.status, 200, "{}", r.text());
    s.core.end_run(&run).await;
    held.let_go();
    let j = job_done(&s, r.json()["job"]["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(steady_of(&s).await["amount"], json!(1));
}
