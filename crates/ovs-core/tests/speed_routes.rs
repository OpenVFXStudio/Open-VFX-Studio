//! `/api/speed/reversed` and `/api/speed/sound` (clip speed, stage 2, task 11): the reversed preview proxy and the
//! speed WAV the studio plays, made by jobs and served from the project's cache. Open-VFX-Studio-dev plan
//! 2026-12-17-clip-speed, Task 11.
use crate::common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::*;
use serde_json::{Value, json};

struct Speed {
    core: Core,
    dir: PathBuf,
    seq: String,
    v1: String,
    asset: String,
}

/// A project (Korean folder name, spaces) with a 64-frame source of frame-coded pictures and a tone, imported as
/// asset `a`, and clip `half` (0.5x over source 0..32, 64 timeline frames) and clip `plain` (no speed).
async fn setup() -> Speed {
    let ffmpeg = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let dir = core.tmp.path().join("내 영상 프로젝트").join("속도 Speed");
    let c = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "Speed" }),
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
        .arg("color=black:s=320x180:r=30,format=gray,geq=lum='if(bitand(N,pow(2,floor(Y/30))),235,40)'")
        .args(["-f", "lavfi", "-i", "sine=f=440:r=48000:d=3"])
        .args(["-frames:v", "64", "-c:v", "mpeg4", "-q:v", "2", "-pix_fmt", "yuv420p"])
        .args(["-c:a", "aac", "-shortest"])
        .arg(vd.join("코드 coded.mp4"))
        .status()
        .unwrap();
    assert!(ok.success());
    let imp = core
        .post(
            "/api/import",
            json!({ "paths": ["generated/v/코드 coded.mp4"] }),
        )
        .await;
    assert_eq!(imp.status, 200, "{}", imp.text());
    let aid = imp.json()["assets"][0]["id"].as_str().unwrap().to_string();
    let item = |id: &str, speed: bool| {
        let mut c = json!({ "id": id, "type": "clip", "start": 0, "asset": aid, "in": 0, "out": 32,
            "volumeDb": 0, "transform": transform() });
        if speed {
            c["speed"] = json!(0.5);
            c["speedFrom"] = json!(0);
            c["duration"] = json!(64);
        }
        c
    };
    let mut plain = item("plain", false);
    plain["start"] = json!(100);
    let add = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [
                { "op": "addItem", "sequence": seq, "track": v1, "item": item("half", true) },
                { "op": "addItem", "sequence": seq, "track": v1, "item": plain },
            ] }),
        )
        .await;
    assert_eq!(add.status, 200, "{}", add.text());
    Speed {
        core,
        dir,
        seq,
        v1,
        asset: aid,
    }
}

async fn job_done(s: &Speed, id: &str) -> Value {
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

async fn speed_jobs(s: &Speed) -> usize {
    s.core.get("/api/jobs").await.json()["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|j| j["kind"] == "speed-preview")
        .count()
}

fn reversed_url(a: &str, i: &str, o: &str) -> String {
    format!("/api/speed/reversed?asset={a}&in={i}&out={o}")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reversed_proxy_is_made_once_then_served() {
    let s = setup().await;
    let url = reversed_url(&s.asset, "4", "34");
    let r = s.core.get(&url).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = r.json();
    assert_eq!(r["state"], "making", "{r}");
    // The same request while it is made starts no second job.
    let again = s.core.get(&url).await.json();
    assert_eq!(again["state"], "making", "{again}");
    assert_eq!(again["path"], r["path"]);
    assert_eq!(speed_jobs(&s).await, 1);
    let j = job_done(&s, r["job"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let ready = s.core.get(&url).await.json();
    assert_eq!(ready["state"], "ready", "{ready}");
    let path = ready["path"].as_str().unwrap().to_string();
    assert!(
        path.starts_with("cache/reversed/") && path.ends_with(".mp4"),
        "{path}"
    );
    let file = s.dir.join(&path);
    assert!(file.is_file());
    // 30 frames at 30 fps, 540 p, no sound.
    let p = ovs_media::probe(&file).await.unwrap();
    assert!((p.duration_sec - 1.0).abs() < 0.1, "{}", p.duration_sec);
    assert_eq!(p.height, Some(540));
    assert!(!p.has_audio);
    assert_eq!(s.core.get(&format!("/media/{path}")).await.status, 200);
    assert_eq!(speed_jobs(&s).await, 1, "a ready proxy starts no job");
    // Another range is another file.
    let other = s.core.get(&reversed_url(&s.asset, "4", "20")).await.json();
    assert_eq!(other["state"], "making");
    assert_ne!(other["path"], ready["path"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_reversed_request_names_its_field() {
    let s = setup().await;
    let bad = |url: String, field: &'static str| {
        let s = &s;
        async move {
            let r = s.core.get(&url).await;
            assert_eq!(r.status, 400, "{url}: {}", r.text());
            let j = r.json();
            assert_eq!(j["error"]["code"], "Invalid", "{j}");
            let m = j["error"]["message"].as_str().unwrap().to_string();
            assert!(m.contains(field), "{url}: {m}");
        }
    };
    bad("/api/speed/reversed?in=0&out=8".into(), "asset").await;
    bad(format!("/api/speed/reversed?asset={}&out=8", s.asset), "in").await;
    bad(format!("/api/speed/reversed?asset={}&in=0", s.asset), "out").await;
    bad(reversed_url(&s.asset, "x", "8"), "in").await;
    bad(reversed_url(&s.asset, "-1", "8"), "in").await;
    bad(reversed_url(&s.asset, "8", "8"), "out").await;
    bad(reversed_url(&s.asset, "9", "8"), "out").await;
    bad(reversed_url(&s.asset, "0", "65"), "out").await;
    let none = s.core.get(&reversed_url("nope", "0", "8")).await;
    assert_eq!(none.status, 404, "{}", none.text());
    assert_eq!(speed_jobs(&s).await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_speed_clips_sound_is_made_once_then_served() {
    let s = setup().await;
    let url = format!("/api/speed/sound?sequence={}&item=half", s.seq);
    let r = s.core.get(&url).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = r.json();
    assert_eq!(r["state"], "making", "{r}");
    let again = s.core.get(&url).await.json();
    assert_eq!(again["state"], "making");
    assert_eq!(speed_jobs(&s).await, 1);
    let j = job_done(&s, r["job"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let ready = s.core.get(&url).await.json();
    assert_eq!(ready["state"], "ready", "{ready}");
    let path = ready["path"].as_str().unwrap().to_string();
    assert!(
        path.starts_with("cache/speed/") && path.ends_with(".wav"),
        "{path}"
    );
    // Exactly the clip's timeline length: 64 frames at 30 fps.
    let p = ovs_media::probe(&s.dir.join(&path)).await.unwrap();
    assert!(
        (p.duration_sec - 64.0 / 30.0).abs() < 0.01,
        "{}",
        p.duration_sec
    );
    assert_eq!(s.core.get(&format!("/media/{path}")).await.status, 200);
    assert_eq!(speed_jobs(&s).await, 1);
}

/// The preview plays the very file the render makes for the clip (same request, same cache key).
#[tokio::test(flavor = "multi_thread")]
async fn the_preview_sound_is_the_renders_cached_file() {
    let s = setup().await;
    let url = format!("/api/speed/sound?sequence={}&item=half", s.seq);
    let r = s.core.get(&url).await.json();
    let path = r["path"].as_str().unwrap().to_string();
    let p = s.core.get("/api/project").await.json();
    let src = ovs_core::import::resolve(
        &s.dir,
        p["project"]["assets"][&s.asset]["path"].as_str().unwrap(),
    );
    let req = ovs_render::speed_sound::SoundReq {
        src,
        map: ovs_project::SpeedMap {
            speed: ovs_project::Keyed::Num(0.5),
            from: 0,
            cut: 0,
        },
        len: 64,
        fps: 30.0,
        sample_rate: 48000,
        range: (0, 32),
    };
    let render = ovs_render::speed_sound::speed_sound_path(&req, &s.dir).unwrap();
    assert_eq!(s.dir.join(&path), render);
    job_done(&s, r["job"].as_str().unwrap()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_sound_request_names_its_field() {
    let s = setup().await;
    let seq = &s.seq;
    let bad = |url: String, status: u16, field: &'static str| {
        let s = &s;
        async move {
            let r = s.core.get(&url).await;
            assert_eq!(r.status, status, "{url}: {}", r.text());
            let m = r.json()["error"]["message"].as_str().unwrap().to_string();
            assert!(m.contains(field), "{url}: {m}");
        }
    };
    bad("/api/speed/sound?item=half".to_string(), 400, "sequence").await;
    bad(format!("/api/speed/sound?sequence={seq}"), 400, "item").await;
    // A clip without speed has no speed sound.
    bad(
        format!("/api/speed/sound?sequence={seq}&item=plain"),
        400,
        "item",
    )
    .await;
    bad(
        format!("/api/speed/sound?sequence={seq}&item=ghost"),
        404,
        "ghost",
    )
    .await;
    bad(
        "/api/speed/sound?sequence=nope&item=half".into(),
        404,
        "nope",
    )
    .await;
    assert_eq!(speed_jobs(&s).await, 0);
    let _ = &s.v1;
}
