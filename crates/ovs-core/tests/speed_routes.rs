//! `/api/speed/reversed` and `/api/speed/sound` (clip speed, stage 2, task 11): the reversed preview proxy and the
//! speed WAV the studio plays, made by jobs and served from the project's cache. Open-VFX-Studio-dev plan
//! 2026-12-17-clip-speed, Task 11.
use crate::common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::*;
use ovs_core::JobSpec;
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
    // Backwards over source 0..32 (speed frame 0 shows source frame 31).
    let mut back = item("back", false);
    back["start"] = json!(200);
    back["speed"] = json!(-1);
    back["speedFrom"] = json!(32);
    back["duration"] = json!(32);
    let add = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [
                { "op": "addItem", "sequence": seq, "track": v1, "item": item("half", true) },
                { "op": "addItem", "sequence": seq, "track": v1, "item": plain },
                { "op": "addItem", "sequence": seq, "track": v1, "item": back },
                { "op": "addAsset", "asset": { "id": "alpha1", "path": "generated/v/코드 coded.mp4", "kind": "video", "durationFrames": 64,
                    "srcFps": 30, "width": 320, "height": 180, "hasAudio": false, "alpha": true, "vfr": false, "proxy": null, "meta": {} } },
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
    // 30 frames at 30 fps, no sound, at the height normal proxies have: the project's (1080), never above the
    // source's (180).
    let p = ovs_media::probe(&file).await.unwrap();
    assert!((p.duration_sec - 1.0).abs() < 0.1, "{}", p.duration_sec);
    assert_eq!(
        p.height,
        Some(ovs_core::import::proxy_height(1080, Some(180.0)))
    );
    assert_eq!(p.height, Some(180));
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
    // The Jobs panel names the clip's file (as for a proxy), not the hashed cache file.
    assert_eq!(j["subject"], "코드 coded.mp4", "{j}");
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

/// A clip with a tone and no speed has a sound of its own too; asked for as the studio plays the clip, an edit still on
/// its way (either way) is waited for, never answered with the other sound.
#[tokio::test(flavor = "multi_thread")]
async fn a_clips_tone_is_made_and_an_older_one_is_not_taken_for_it() {
    let s = setup().await;
    let set = async |sound: Value| {
        let r = s
            .core
            .post(
                "/api/ops",
                json!({ "actor": human(), "ops": [{ "op": "setItem", "sequence": s.seq, "item": "plain", "patch": { "sound": sound } }] }),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
    };
    let url = format!(
        "/api/speed/sound?sequence={}&item=plain&in=0&out=32&duration=32&speed=null",
        s.seq
    );
    let toned = format!("{url}&tone=%7B%22low%22:3%7D");
    assert_eq!(
        s.core.get(&toned).await.json(),
        json!({ "state": "making" })
    );
    set(json!({ "low": 3, "pan": -0.5 })).await;
    let r = s.core.get(&toned).await.json();
    let j = job_done(&s, r["job"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let ready = s.core.get(&toned).await.json();
    assert_eq!(ready["state"], "ready", "{ready}");
    let p = ovs_media::probe(&s.dir.join(ready["path"].as_str().unwrap()))
        .await
        .unwrap();
    assert!((p.duration_sec - 32.0 / 30.0).abs() < 1e-3, "{p:?}");
    // The studio took the tone off, the clip here has it still.
    let off = s.core.get(&format!("{url}&tone=null")).await.json();
    assert_eq!(off, json!({ "state": "making" }));
    let speed_off = s
        .core
        .get(&format!(
            "/api/speed/sound?sequence={}&item=half&speed=null&tone=%7B%22low%22:3%7D",
            s.seq
        ))
        .await
        .json();
    assert_eq!(speed_off, json!({ "state": "making" }));
    // Before and after: without the noise tools the clip is asked for as it is besides.
    set(json!({ "denoise": 0.5 })).await;
    let both = format!("{url}&tone=%7B%22low%22:3,%22denoise%22:0.5%7D");
    let r = s.core.get(&both).await.json();
    assert_ne!(r["path"], ready["path"]);
    let j = job_done(&s, r["job"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let before = s.core.get(&format!("{toned}&without=noise")).await.json();
    assert_eq!(before, ready);
    // The noise was measured on the way; three seconds are too short to say it comes and goes.
    let noise = format!("/api/noise?sequence={}&item=plain", s.seq);
    assert_eq!(s.core.get(&noise).await.json(), json!({ "unsteady": false }));
    let half = format!("/api/noise?sequence={}&item=nope", s.seq);
    assert_eq!(s.core.get(&half).await.status, 404);
}

/// The preview plays the very file the render makes for the clip (same request, same cache key).
#[tokio::test(flavor = "multi_thread")]
async fn the_preview_sound_is_the_renders_cached_file() {
    let s = setup().await;
    let url = format!("/api/speed/sound?sequence={}&item=half", s.seq);
    let r = s.core.get(&url).await.json();
    let path = r["path"].as_str().unwrap().to_string();
    let p = s.core.get("/api/project").await.json();
    let src = asset_src(
        &s,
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

/// The media file as the render names it (forward slashes), which its cache keys are made from.
fn asset_src(s: &Speed, asset_path: &str) -> PathBuf {
    PathBuf::from(ovs_render::join_path(&s.dir.to_string_lossy(), asset_path))
}

fn age(path: &std::path::Path, secs: u64) {
    let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_modified(std::time::SystemTime::now() - Duration::from_secs(secs))
        .unwrap();
}

/// `n` old fake files `<name><i>.<ext>` in `dir`, all older than the pruning grace.
fn fakes(dir: &std::path::Path, ext: &str, n: usize) -> Vec<PathBuf> {
    std::fs::create_dir_all(dir).unwrap();
    (0..n)
        .map(|i| {
            let p = dir.join(format!("fake{i:02}.{ext}"));
            std::fs::write(&p, b"x").unwrap();
            age(&p, 5000 + i as u64);
            p
        })
        .collect()
}

fn count(dir: &std::path::Path, ext: &str) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == ext))
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn two_requests_at_once_start_one_job() {
    let s = setup().await;
    let ru = reversed_url(&s.asset, "2", "30");
    let (a, b) = tokio::join!(s.core.get(&ru), s.core.get(&ru),);
    let (a, b) = (a.json(), b.json());
    assert_eq!(
        (a["state"].as_str(), b["state"].as_str()),
        (Some("making"), Some("making"))
    );
    assert_eq!(a["job"], b["job"]);
    let url = format!("/api/speed/sound?sequence={}&item=half", s.seq);
    let (c, d) = tokio::join!(s.core.get(&url), s.core.get(&url));
    assert_eq!(c.json()["job"], d.json()["job"]);
    assert_eq!(speed_jobs(&s).await, 2);
}

/// No H.264 encoder cannot be made up here, so the transparent source branch of `unavailable` is the one tried.
#[tokio::test(flavor = "multi_thread")]
async fn a_clip_with_transparency_has_no_reversed_preview() {
    let s = setup().await;
    let r = s.core.get(&reversed_url("alpha1", "0", "30")).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = r.json();
    assert_eq!(r["state"], "unavailable", "{r}");
    assert!(r["message"].as_str().unwrap().ends_with('.'));
    assert_eq!(speed_jobs(&s).await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn pruning_leaves_what_a_speed_clip_of_the_project_uses() {
    let s = setup().await;
    let svc = s.core.handle().service().clone();
    let (speed, rev) = (s.dir.join("cache/speed"), s.dir.join("cache/reversed"));
    // The sound of clip `half`, the reversed proxy and the render's reversed intermediate of clip `back`.
    let sound = s
        .core
        .get(&format!("/api/speed/sound?sequence={}&item=half", s.seq))
        .await
        .json();
    job_done(&s, sound["job"].as_str().unwrap()).await;
    let proxy = s.core.get(&reversed_url(&s.asset, "0", "32")).await.json();
    job_done(&s, proxy["job"].as_str().unwrap()).await;
    let p = s.core.get("/api/project").await.json();
    let src = asset_src(
        &s,
        p["project"]["assets"][&s.asset]["path"].as_str().unwrap(),
    );
    let mkv = ovs_render::speed_media::reversed_path(&src, (0, 32), 30.0, false, &s.dir)
        .await
        .unwrap();
    std::fs::write(&mkv, b"x").unwrap();
    let wav = s.dir.join(sound["path"].as_str().unwrap());
    let mp4 = s.dir.join(proxy["path"].as_str().unwrap());
    // Each of them the oldest of 30 others of its kind.
    fakes(&speed, "wav", 30);
    fakes(&speed, "mkv", 30);
    fakes(&rev, "mp4", 30);
    for f in [&wav, &mkv, &mp4] {
        age(f, 100_000);
    }
    // While a render runs nothing is pruned.
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let render = svc.jobs().add(JobSpec::new(
        "render",
        "Render",
        true,
        move |_| async move {
            let _ = rx.await;
            Ok(json!({}))
        },
    ));
    ovs_core::speed_routes::prune_caches(&svc).await;
    assert_eq!(
        (
            count(&speed, "wav"),
            count(&speed, "mkv"),
            count(&rev, "mp4")
        ),
        (31, 31, 31)
    );
    tx.send(()).unwrap();
    job_done(&s, &render.id).await;
    // Afterwards: the newest 24 others of each kind, and what the project's clips use.
    ovs_core::speed_routes::prune_caches(&svc).await;
    assert_eq!(
        (
            count(&speed, "wav"),
            count(&speed, "mkv"),
            count(&rev, "mp4")
        ),
        (25, 25, 25)
    );
    assert!(wav.is_file() && mkv.is_file() && mp4.is_file());
    // A clip that no longer has speed no longer protects its sound.
    let del = s
        .core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [{ "op": "deleteItem", "sequence": s.seq, "item": "half" }] }),
        )
        .await;
    assert_eq!(del.status, 200, "{}", del.text());
    ovs_core::speed_routes::prune_caches(&svc).await;
    assert!(!wav.is_file(), "an unused old file goes");
    assert!(mkv.is_file() && mp4.is_file());
}

/// How many of the [`fakes`] are left in `dir`.
fn fakes_left(dir: &std::path::Path, ext: &str) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with("fake") && n.ends_with(&format!(".{ext}"))
        })
        .count()
}

/// Waits (up to 30 s) until `dir` holds no more than `n` of the fakes.
async fn until_fakes(dir: &std::path::Path, ext: &str, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while fakes_left(dir, ext) > n {
        assert!(
            Instant::now() < deadline,
            "{} fake .{ext} files left in {}, wanted {n}",
            fakes_left(dir, ext),
            dir.display()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A render makes a speed clip's WAV and reversed intermediate with no preview job at all (a constant forward clip,
/// an agent-only session), so the render's end prunes too, once it is no longer live; what it used stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_render_that_ends_prunes_the_speed_caches() {
    let s = setup().await;
    let speed = s.dir.join("cache/speed");
    fakes(&speed, "wav", 30);
    fakes(&speed, "mkv", 30);
    let r = s
        .core
        .post(
            "/api/render",
            json!({ "outFile": s.dir.join("out 출력.mp4"), "size": 360 }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = job_done(&s, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    until_fakes(&speed, "wav", 24).await;
    until_fakes(&speed, "mkv", 24).await;
    // The render's own files (the sound of `half` and `back`, the reversed intermediate of `back`) are in use.
    assert!(count(&speed, "wav") > 24, "the render's WAVs stay");
    assert!(count(&speed, "mkv") > 24, "the render's intermediate stays");
    assert_eq!(speed_jobs(&s).await, 0, "no preview job did it");
}

/// Opening a project prunes its speed caches (whatever earlier sessions left).
#[tokio::test(flavor = "multi_thread")]
async fn opening_a_project_prunes_its_speed_caches() {
    let s = setup().await;
    let (speed, rev) = (s.dir.join("cache/speed"), s.dir.join("cache/reversed"));
    fakes(&speed, "wav", 30);
    fakes(&rev, "mp4", 30);
    let o = s
        .core
        .post("/api/project/open", json!({ "dir": s.dir }))
        .await;
    assert_eq!(o.status, 200, "{}", o.text());
    until_fakes(&speed, "wav", 24).await;
    until_fakes(&rev, "mp4", 24).await;
}

/// Asking for a file that is cached counts as using it: its modification time moves up.
#[tokio::test(flavor = "multi_thread")]
async fn a_cache_hit_marks_the_file_used() {
    let s = setup().await;
    let url = format!("/api/speed/sound?sequence={}&item=half", s.seq);
    let r = s.core.get(&url).await.json();
    job_done(&s, r["job"].as_str().unwrap()).await;
    let wav = s.dir.join(r["path"].as_str().unwrap());
    age(&wav, 100_000);
    assert_eq!(s.core.get(&url).await.json()["state"], "ready");
    let age_now = std::fs::metadata(&wav)
        .unwrap()
        .modified()
        .unwrap()
        .elapsed()
        .unwrap();
    assert!(age_now < Duration::from_secs(60), "{age_now:?}");
}

/// Overwrites the imported source with bytes that are no media, so a job reading it fails.
fn spoil_source(s: &Speed) {
    std::fs::write(
        s.dir.join("generated").join("v").join("코드 coded.mp4"),
        b"not a video at all",
    )
    .unwrap();
}

/// A failed job is not started again on every poll: the next ask answers `unavailable` with why, and starts nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_sound_is_unavailable_not_made_again() {
    let s = setup().await;
    spoil_source(&s);
    let url = format!("/api/speed/sound?sequence={}&item=half", s.seq);
    let r = s.core.get(&url).await.json();
    assert_eq!(r["state"], "making", "{r}");
    let j = job_done(&s, r["job"].as_str().unwrap()).await;
    assert_eq!(j["state"], "failed", "{j}");
    for _ in 0..3 {
        let again = s.core.get(&url).await.json();
        assert_eq!(again["state"], "unavailable", "{again}");
        assert!(
            again["message"].as_str().is_some_and(|m| !m.is_empty()),
            "{again}"
        );
    }
    assert_eq!(speed_jobs(&s).await, 1, "no second job");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_reversed_proxy_is_unavailable_not_made_again() {
    let s = setup().await;
    spoil_source(&s);
    let url = reversed_url(&s.asset, "0", "32");
    let r = s.core.get(&url).await.json();
    if r["state"] == "unavailable" {
        return; // no H.264 encoder on this machine: nothing is made at all
    }
    assert_eq!(r["state"], "making", "{r}");
    let j = job_done(&s, r["job"].as_str().unwrap()).await;
    assert_eq!(j["state"], "failed", "{j}");
    let again = s.core.get(&url).await.json();
    assert_eq!(again["state"], "unavailable", "{again}");
    assert_eq!(speed_jobs(&s).await, 1, "no second job");
}

/// The studio sends the clip's map it plays; until the core's clip is that map (an edit on its way), it answers
/// `making` and starts nothing, so the studio never keeps an older clip's WAV under the newer map.
#[tokio::test(flavor = "multi_thread")]
async fn a_sound_asked_for_another_map_waits_for_the_clip() {
    let s = setup().await;
    let base = format!("/api/speed/sound?sequence={}&item=half", s.seq);
    let other = format!("{base}&speed=0.25&from=0&cut=0&duration=128&in=0&out=32");
    let r = s.core.get(&other).await.json();
    assert_eq!(r["state"], "making", "{r}");
    assert!(r.get("job").is_none(), "{r}");
    assert!(r.get("path").is_none(), "{r}");
    assert_eq!(speed_jobs(&s).await, 0);
    // The clip's own map is made as usual (speed as JSON, keys too).
    let same = format!("{base}&speed=0.5&from=0&cut=0&duration=64&in=0&out=32");
    let r = s.core.get(&same).await.json();
    assert_eq!(r["state"], "making", "{r}");
    assert!(r["job"].is_string(), "{r}");
    job_done(&s, r["job"].as_str().unwrap()).await;
    let keys = format!(
        "{base}&speed={}&from=0&cut=0&duration=64&in=0&out=32",
        urlencode(r#"{"keys":[{"f":0,"v":0.5}]}"#)
    );
    let r = s.core.get(&keys).await.json();
    assert_eq!(r["state"], "making", "{r}");
    assert!(
        r.get("job").is_none(),
        "a ramp is not the clip's plain 0.5: {r}"
    );
    // A bad map field is refused by name.
    let bad = s.core.get(&format!("{base}&speed=fast")).await;
    assert_eq!(bad.status, 400, "{}", bad.text());
    assert!(
        bad.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("speed")
    );
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
