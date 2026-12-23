//! The ffmpeg/Chrome cases of `server.test.ts` and `tests/contract/jobs-media.test.ts`, Review Focus 2 (a project dir
//! and imported media outside it under `내 영상 프로젝트`) and Review Focus 4 (a render job running while 20
//! `POST /api/ops` each answer in < 200 ms).
//!
//! Prerequisites (P24: fail loudly, never skip): `OVS_FFMPEG`/`OVS_FFPROBE` (or ffmpeg/ffprobe on PATH), a usable
//! H.264 encoder, the built scene runtime and Chrome (bundled shell in `.cache`).
use crate::common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::*;
use serde_json::{Value, json};

async fn wait_jobs_settled(core: &Core, secs: u64) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let js = core.get("/api/jobs").await.json()["jobs"]
            .as_array()
            .unwrap()
            .clone();
        if js
            .iter()
            .all(|j| matches!(j["state"].as_str(), Some("done" | "failed" | "cancelled")))
        {
            return js;
        }
        assert!(Instant::now() < deadline, "jobs did not settle: {js:?}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn wait_job(core: &Core, id: &str, secs: u64) -> Value {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let j = core.get(&format!("/api/jobs/{id}")).await.json();
        if matches!(j["state"].as_str(), Some("done" | "failed" | "cancelled")) {
            return j;
        }
        assert!(Instant::now() < deadline, "job {id} did not finish: {j}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// One second (30 frames) of a small video with a tone.
fn short_video(out: &Path) {
    let ok = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-nostdin", "-y", "-loglevel", "error"])
        .args(["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=1"])
        .args(["-f", "lavfi", "-i", "sine=f=440:r=48000:d=1"])
        .args(["-c:v", "mpeg4", "-pix_fmt", "yuv420p", "-c:a", "aac"])
        .arg(out)
        .status()
        .unwrap();
    assert!(ok.success());
}

fn ffprobe_duration(file: &Path) -> f64 {
    let probe = ovs_media::ffprobe_path().expect("ffprobe");
    let out = std::process::Command::new(probe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

/// A project in `<tmp>/내 영상 프로젝트/<name>` (Review Focus 2).
pub(crate) async fn korean_project(
    core: &Core,
    name: &str,
    extra: Value,
) -> (PathBuf, String, String) {
    let dir = core.tmp.path().join("내 영상 프로젝트").join(name);
    let mut body = json!({ "dir": dir, "name": name });
    for (k, v) in extra.as_object().unwrap() {
        body[k] = v.clone();
    }
    let c = core.post("/api/project/create", body).await;
    assert_eq!(c.status, 200, "{}", c.text());
    assert_eq!(c.json()["dir"], dir.to_string_lossy().as_ref());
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
    (dir, seq, v1)
}

pub(crate) fn clip(seq: &str, track: &str, id: &str, asset: &str, start: i64, out: i64) -> Value {
    json!({ "op": "addItem", "sequence": seq, "track": track, "item": {
        "id": id, "type": "clip", "start": start, "asset": asset, "in": 0, "out": out, "volumeDb": 0, "transform": transform()
    }})
}

/// A picture is read small in the media list too: its thumbnail job makes a one-tile sheet, PNG when it has alpha
/// (a cut-out stays see-through), JPEG otherwise.
#[tokio::test(flavor = "multi_thread")]
async fn imports_pictures_and_makes_a_small_thumbnail_of_each() {
    let ffmpeg = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, _, _) = korean_project(&core, "Pictures", json!({})).await;
    let src = core.tmp.path().join("내 영상 프로젝트").join("그림 파일");
    std::fs::create_dir_all(&src).unwrap();
    let (cut, photo) = (src.join("오려낸 그림.png"), src.join("사진 1.jpg"));
    for (out, color) in [
        (&cut, "red@0.5:s=1200x800,format=rgba"),
        (&photo, "blue:s=3000x2000"),
    ] {
        let ok = std::process::Command::new(&ffmpeg)
            .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg(format!("color=c={color}"))
            .args(["-frames:v", "1"])
            .arg(out)
            .status()
            .unwrap();
        assert!(ok.success());
    }
    let imp = core
        .post("/api/import", json!({ "paths": [cut, photo] }))
        .await;
    assert_eq!(imp.status, 200, "{}", imp.text());
    let assets = imp.json()["assets"].as_array().unwrap().clone();
    assert!(assets.iter().all(|a| a["kind"] == "image"), "{assets:?}");
    let js = wait_jobs_settled(&core, 60).await;
    assert_eq!(
        js.iter().filter(|j| j["kind"] == "thumbs").count(),
        2,
        "{js:?}"
    );
    let bad: Vec<&Value> = js.iter().filter(|j| j["state"] != "done").collect();
    assert!(bad.is_empty(), "{bad:?}");
    let p = core.get("/api/project").await.json()["project"].clone();
    let (c, f) = (
        assets[0]["id"].as_str().unwrap(),
        assets[1]["id"].as_str().unwrap(),
    );
    assert_eq!(
        p["assets"][c]["meta"]["thumbs"],
        format!("cache/thumbs/{c}.png")
    );
    assert_eq!(
        p["assets"][f]["meta"]["thumbs"],
        format!("cache/thumbs/{f}.jpg")
    );
    let small = std::fs::metadata(dir.join(format!("cache/thumbs/{f}.jpg")))
        .unwrap()
        .len();
    assert!(small < 20_000, "{small} bytes");
}

#[tokio::test(flavor = "multi_thread")]
async fn imports_a_video_runs_proxy_thumbs_jobs_sets_the_proxy_and_renders_a_frame_png() {
    ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, seq, v1) = korean_project(&core, "Import", json!({})).await;
    std::fs::create_dir_all(dir.join("media")).unwrap();
    let inside = dir.join("media").join("바 5s.mp4");
    std::fs::copy(fixtures().join("bars-5s.mp4"), &inside).unwrap();
    // Review Focus 2: the second source lives outside the project, in a folder with spaces and Korean characters.
    let outside_dir = core.tmp.path().join("내 영상 프로젝트").join("소스 파일");
    std::fs::create_dir_all(&outside_dir).unwrap();
    let outside = outside_dir.join("bars clip.mp4");
    std::fs::copy(fixtures().join("bars-5s.mp4"), &outside).unwrap();
    let wav = outside_dir.join("톤 3s.wav");
    std::fs::copy(fixtures().join("tone-3s.wav"), &wav).unwrap();

    let imp = core
        .post("/api/import", json!({ "paths": [inside, outside, wav] }))
        .await;
    assert_eq!(imp.status, 200, "{}", imp.text());
    let assets = imp.json()["assets"].as_array().unwrap().clone();
    assert_eq!(assets[0]["path"], "media/바 5s.mp4");
    assert_eq!(assets[1]["path"], outside.to_string_lossy().as_ref());
    assert_eq!(assets[0]["kind"], "video");
    assert_eq!(assets[0]["durationFrames"], 150);
    assert_eq!(assets[2]["kind"], "audio");
    assert_eq!(assets[2]["hasAudio"], true);
    assert_eq!(assets[2]["durationFrames"], 90);

    let jobs = core.get("/api/jobs").await.json()["jobs"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(jobs.iter().filter(|j| j["kind"] == "proxy").count(), 2);
    assert_eq!(
        jobs.iter().find(|j| j["kind"] == "proxy").unwrap()["gpu"],
        true
    );
    assert_eq!(jobs.iter().filter(|j| j["kind"] == "thumbs").count(), 2);
    assert!(jobs.iter().any(|j| j["kind"] == "waveform"));

    let js = wait_jobs_settled(&core, 120).await;
    let bad: Vec<&Value> = js.iter().filter(|j| j["state"] != "done").collect();
    assert!(bad.is_empty(), "{bad:?}");
    let p = core.get("/api/project").await.json()["project"].clone();
    let a = assets[0]["id"].as_str().unwrap();
    let b = assets[1]["id"].as_str().unwrap();
    let w = assets[2]["id"].as_str().unwrap();
    assert_eq!(p["assets"][a]["proxy"], format!("cache/proxies/{a}.mp4"));
    assert!(dir.join(format!("cache/proxies/{a}.mp4")).exists());
    assert_eq!(
        p["assets"][b]["meta"]["thumbs"],
        format!("cache/thumbs/{b}.jpg")
    );
    assert_eq!(
        p["assets"][w]["meta"]["waveform"],
        format!("cache/waveforms/{w}.json")
    );
    // The proxy of the outside asset is served by id.
    let via_id = core.get(&format!("/media/asset/{b}?variant=proxy")).await;
    assert_eq!(via_id.status, 200);
    assert_eq!(via_id.header("content-type").unwrap(), "video/mp4");
    let orig = core
        .raw(
            "GET",
            &format!("/media/asset/{b}?mt={}", core.media_token),
            &[("range", "bytes=0-3")],
            None,
        )
        .await;
    assert_eq!(orig.status, 206);

    // GET /api/jobs/:id: a finished job's full shape.
    let first = &js[0];
    let one = core
        .get(&format!("/api/jobs/{}", first["id"].as_str().unwrap()))
        .await
        .json();
    assert_eq!(one["state"], "done");
    assert_eq!(one["progress"], 1.0);
    assert!(
        one["error"].is_null()
            && one["log"].is_array()
            && one["createdAt"].is_number()
            && one["endedAt"].is_number()
    );

    let add = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [clip(&seq, &v1, "f1", a, 0, 150)] }),
        )
        .await;
    assert_eq!(add.status, 200, "{}", add.text());
    let f = core.get(&format!("/api/frame?sequence={seq}&at=10")).await;
    assert_eq!(f.status, 200, "{}", f.text());
    assert_eq!(f.header("content-type").unwrap(), "image/png");
    assert_eq!(&f.body[1..4], b"PNG");
    let small = core.get("/api/frame?at=10&width=160").await;
    assert_eq!(small.status, 200);
    assert_eq!(
        u32::from_be_bytes(small.body[16..20].try_into().unwrap()),
        160
    );
    assert_eq!(core.get("/api/frame?at=-1").await.status, 400);
    assert_eq!(core.get("/api/frame").await.status, 400);
    assert_eq!(core.get("/api/frame?sequence=nope&at=0").await.status, 404);
    // Several moments on one JPEG, as wide as the sheet's limit lets it be, with a strip for the time under each.
    let sheet = core.get("/api/frame/sheet?at=0,40,80,149").await;
    assert_eq!(sheet.status, 200, "{}", sheet.text());
    assert_eq!(sheet.header("content-type").unwrap(), "image/jpeg");
    let file = dir.join("sheet.jpg");
    std::fs::write(&file, &sheet.body).unwrap();
    let p = ovs_media::probe(&file).await.unwrap();
    let (w, h) = (p.width.unwrap(), p.height.unwrap());
    assert!((600..=1920).contains(&w) && h > 0 && h <= 1200, "{w}x{h}");
    for (query, status) in [
        ("at=0,x", 400),
        ("at=-1", 400),
        ("", 400),
        ("at=0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16", 400),
        ("sequence=nope&at=0", 404),
    ] {
        let r = core.get(&format!("/api/frame/sheet?{query}")).await;
        assert_eq!(r.status, status, "{query}");
    }
    // Unreadable media is 400 Invalid; an empty list imports nothing.
    let nope = core
        .post("/api/import", json!({ "paths": [dir.join("nope.mp4")] }))
        .await;
    assert_eq!(nope.status, 400);
    assert_eq!(nope.json()["error"]["code"], "Invalid");
    assert_eq!(
        core.post("/api/import", json!({ "paths": [] }))
            .await
            .json(),
        json!({ "assets": [] })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn get_api_frame_with_a_scene_lays_the_scene_out_at_the_project_size_at_any_width_rendering_only_the_frame_shown()
 {
    ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    ovs_render::scene::chrome_path().expect("chrome (run pnpm fetch:chrome)");
    let core = Core::boot().await;
    let (dir, seq, v1) = korean_project(
        &core,
        "frame-scene",
        json!({ "width": 1280, "height": 720 }),
    )
    .await;
    std::fs::write(
        dir.join("scenes").join("box.tsx"),
        "import { useFrame } from '@ovs/scene'
export default function Scene() {
  const f = useFrame() // 0 is the mount; frames 1..49 must never be seeked
  if (f > 0 && f < 40) throw new Error('early frames must not be rendered')
  return <div style={{ position: 'absolute', left: 200, top: 300, width: 100, height: 100, background: '#f00' }} />
}
",
    )
    .unwrap();
    let item = json!({ "type": "scene", "start": 0, "src": "scenes/box.tsx", "duration": 100, "props": {}, "transform": transform() });
    let add = core
        .post("/api/ops", json!({ "actor": human(), "ops": [{ "op": "addItem", "sequence": seq, "track": v1, "item": item }] }))
        .await;
    assert_eq!(add.status, 200, "{}", add.text());
    let r = core
        .get(&format!("/api/frame?sequence={seq}&at=50&width=320"))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let png = dir.join("f.png");
    std::fs::write(&png, &r.body).unwrap();
    let px = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(&png)
        .args(["-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"])
        .output()
        .unwrap()
        .stdout;
    assert_eq!(px.len(), 320 * 180 * 3);
    let at = |x: usize, y: usize| px[(y * 320 + x) * 3];
    assert!(at(62, 87) > 200, "inside the box scaled by 1/4");
    assert!(at(90, 87) < 50, "a 320 px layout would put the box here");
}

#[tokio::test(flavor = "multi_thread")]
async fn renders_an_mp4_cancels_queued_renders_and_validates_preset_and_sequence() {
    ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, seq, v1) =
        korean_project(&core, "Render", json!({ "width": 640, "height": 360 })).await;
    let src = core.tmp.path().join("내 영상 프로젝트").join("bars 5s.mp4");
    short_video(&src);
    let a = core
        .post("/api/import", json!({ "paths": [src] }))
        .await
        .json()["assets"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    core.post(
        "/api/ops",
        json!({ "actor": human(), "ops": [clip(&seq, &v1, "c1", &a, 0, 15)] }),
    )
    .await;
    wait_jobs_settled(&core, 120).await;
    let job = core
        .post(
            "/api/render",
            json!({ "preset": "youtube", "outFile": "out/final.mp4", "size": 360 }),
        )
        .await;
    assert_eq!(job.status, 200, "{}", job.text());
    let j = job.json();
    assert_eq!(j["kind"], "render");
    assert_eq!(j["gpu"], true);
    assert!(j["label"].as_str().unwrap().contains("final.mp4"));
    let done = wait_job(&core, j["id"].as_str().unwrap(), 180).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["progress"], 1.0);
    let out = dir.join("out").join("final.mp4");
    assert_eq!(done["result"]["outFile"], out.to_string_lossy().as_ref());
    assert!(done["result"]["chunks"].is_number());
    assert!((ffprobe_duration(&out) - 0.5).abs() < 0.1);
    assert_eq!(
        core.post(
            "/api/render",
            json!({ "preset": "nope", "outFile": "x.mp4" })
        )
        .await
        .status,
        400
    );
    assert_eq!(
        core.post(
            "/api/render",
            json!({ "sequence": "nope", "outFile": "x.mp4" })
        )
        .await
        .status,
        404
    );
    assert_eq!(core.post("/api/render", json!({})).await.status, 400);

    // Cancel: the running one is aborted (RenderError::Cancelled -> 'cancelled', error null), queued ones never run.
    let mut ids = Vec::new();
    for n in ["c1", "c2", "c3"] {
        let r = core
            .post(
                "/api/render",
                json!({ "preset": "youtube", "outFile": format!("out/{n}.mp4") }),
            )
            .await;
        ids.push(r.json()["id"].as_str().unwrap().to_string());
    }
    let cancel = core
        .post(&format!("/api/jobs/{}/cancel", ids[2]), json!({}))
        .await;
    assert_eq!(cancel.status, 200);
    assert_eq!(cancel.json()["id"], ids[2].as_str());
    assert_eq!(cancel.json()["state"], "cancelled");
    core.post(&format!("/api/jobs/{}/cancel", ids[1]), json!({}))
        .await;
    core.post(&format!("/api/jobs/{}/cancel", ids[0]), json!({}))
        .await;
    let js = wait_jobs_settled(&core, 60).await;
    for id in &ids {
        let j = js.iter().find(|j| j["id"] == id.as_str()).unwrap();
        assert_eq!(j["state"], "cancelled", "{j}");
        assert!(j["error"].is_null());
    }
    assert!(!dir.join("out").join("c3.mp4").exists());
}

/// Render options (spec 2026-12-12-render-dialog): the short side and a quality; nonsense is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_render_takes_a_size_and_a_quality() {
    ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, seq, v1) = korean_project(&core, "RO", json!({})).await;
    let src = core.tmp.path().join("내 영상 프로젝트").join("bars 5s.mp4");
    short_video(&src);
    let a = core
        .post("/api/import", json!({ "paths": [src] }))
        .await
        .json()["assets"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    core.post(
        "/api/ops",
        json!({ "actor": human(), "ops": [clip(&seq, &v1, "c1", &a, 0, 5)] }),
    )
    .await;
    wait_jobs_settled(&core, 120).await;
    let job = core
        .post(
            "/api/render",
            json!({ "outFile": "out/small.mp4", "size": 720, "quality": "small" }),
        )
        .await;
    assert_eq!(job.status, 200, "{}", job.text());
    let done = wait_job(&core, job.json()["id"].as_str().unwrap(), 180).await;
    assert_eq!(done["state"], "done", "{done}");
    let probe = std::process::Command::new(ovs_media::ffprobe_path().unwrap())
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0",
        ])
        .arg(dir.join("out").join("small.mp4"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "1280,720");
    for bad in [
        json!({ "outFile": "x.mp4", "size": 100 }),
        json!({ "outFile": "x.mp4", "size": 5000 }),
        json!({ "outFile": "x.mp4", "quality": "best" }),
    ] {
        assert_eq!(
            core.post("/api/render", bad.clone()).await.status,
            400,
            "{bad}"
        );
    }
}

/// The project's own short side as the size gives the project's size, in every shape (what the dialog's "Project"
/// sends), also one smaller than the sizes to choose from; an odd side gets one pixel more, as H.264 needs.
#[tokio::test(flavor = "multi_thread")]
async fn the_projects_own_size_is_rendered_exactly() {
    ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    for (w, h, want) in [
        (1280, 720, "1280,720"),
        (1080, 1920, "1080,1920"),
        (1080, 1080, "1080,1080"),
        (641, 363, "642,364"),
        (320, 180, "320,180"),
    ] {
        let (dir, seq, _) = korean_project(
            &core,
            &format!("Size {w}x{h}"),
            json!({ "width": w, "height": h }),
        )
        .await;
        let tl = core.get(&format!("/api/sequence/{seq}")).await.json();
        let caption = json!({ "type": "caption", "id": "k", "start": 0, "duration": 2, "text": "hi", "style": "default" });
        let op = json!({ "op": "addItem", "sequence": seq, "track": tl["tracks"][2]["id"], "item": caption });
        let r = core
            .post("/api/ops", json!({ "actor": human(), "ops": [op] }))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        let job = core
            .post(
                "/api/render",
                json!({ "outFile": "own.mp4", "size": w.min(h) }),
            )
            .await;
        assert_eq!(job.status, 200, "{}", job.text());
        let done = wait_job(&core, job.json()["id"].as_str().unwrap(), 180).await;
        assert_eq!(done["state"], "done", "{done}");
        let p = ovs_media::probe(&dir.join("own.mp4")).await.unwrap();
        assert_eq!(
            format!("{},{}", p.width.unwrap(), p.height.unwrap()),
            want,
            "{w}x{h}"
        );
    }
}

/// A part of the video: frames `[in, out)`, an end past the video's being its end; the file is named as given, or with
/// the part's times when the caller asks for that.
#[tokio::test(flavor = "multi_thread")]
async fn a_render_takes_a_part_of_the_video() {
    ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, seq, v1) =
        korean_project(&core, "Part", json!({ "width": 640, "height": 360 })).await;
    let src = core.tmp.path().join("내 영상 프로젝트").join("bars 5s.mp4");
    short_video(&src);
    let a = core
        .post("/api/import", json!({ "paths": [src] }))
        .await
        .json()["assets"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    core.post(
        "/api/ops",
        json!({ "actor": human(), "ops": [clip(&seq, &v1, "c1", &a, 0, 30)] }),
    )
    .await;
    wait_jobs_settled(&core, 120).await;
    let fps = core.get("/api/project").await.json()["project"]["fps"]
        .as_f64()
        .unwrap();
    for (body, file, frames, times) in [
        (
            json!({ "outFile": "out/teaser.mp4", "range": { "in": 5, "out": 15 } }),
            "teaser.mp4".to_string(),
            10.0,
            Some(ovs_render::part_times(
                ovs_render::Range { start: 5, end: 15 },
                fps,
            )),
        ),
        (
            json!({ "outFile": "out/final.mp4", "range": { "in": 20 }, "namePart": true }),
            format!(
                "final-part-{}.mp4",
                ovs_render::part_times(ovs_render::Range { start: 20, end: 30 }, fps)
            ),
            10.0,
            Some(ovs_render::part_times(
                ovs_render::Range { start: 20, end: 30 },
                fps,
            )),
        ),
        // The whole video as a range is the whole video.
        (
            json!({ "outFile": "out/all.mp4", "range": { "out": 5000 }, "namePart": true }),
            "all.mp4".to_string(),
            30.0,
            None,
        ),
    ] {
        let mut small = body.clone();
        small["size"] = json!(360);
        let job = core.post("/api/render", small).await;
        assert_eq!(job.status, 200, "{}", job.text());
        let label = job.json()["label"].as_str().unwrap().to_string();
        match &times {
            Some(t) => assert!(label.contains(&format!("(youtube, {t})")), "{label}"),
            None => assert!(label.contains("(youtube)"), "{label}"),
        }
        let done = wait_job(&core, job.json()["id"].as_str().unwrap(), 180).await;
        assert_eq!(done["state"], "done", "{done}");
        let out = dir.join("out").join(&file);
        assert_eq!(done["result"]["outFile"], out.to_string_lossy().as_ref());
        assert!(
            (ffprobe_duration(&out) - frames / fps).abs() < 0.06,
            "{body}: {}",
            ffprobe_duration(&out)
        );
    }
    for bad in [
        json!({ "in": 30, "out": 40 }),
        json!({ "in": 20, "out": 20 }),
        json!({ "in": -1, "out": 20 }),
        json!({ "in": 1.5, "out": 20 }),
        json!([1, 20]),
    ] {
        let r = core
            .post("/api/render", json!({ "outFile": "x.mp4", "range": bad }))
            .await;
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
    }
}

/// Review Focus 4: long renders don't freeze edits.
#[tokio::test(flavor = "multi_thread")]
async fn review_focus_4_a_render_job_running_while_20_post_api_ops_each_answer_under_200_ms() {
    ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (_dir, seq, v1) = korean_project(&core, "RF4", json!({})).await;
    let src = core.tmp.path().join("내 영상 프로젝트").join("bars 5s.mp4");
    std::fs::copy(fixtures().join("bars-5s.mp4"), &src).unwrap();
    let a = core
        .post("/api/import", json!({ "paths": [src] }))
        .await
        .json()["assets"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_jobs_settled(&core, 120).await;
    // 1080p, 5 s, three placements: long enough that the edits below land while it runs; it is cancelled after them.
    let ops: Vec<Value> = (0..3)
        .map(|i| clip(&seq, &v1, &format!("b{i}"), &a, i * 150, 150))
        .collect();
    core.post("/api/ops", json!({ "actor": human(), "ops": ops }))
        .await;
    let job = core
        .post(
            "/api/render",
            json!({ "preset": "youtube", "outFile": "out/rf4.mp4" }),
        )
        .await
        .json();
    let id = job["id"].as_str().unwrap().to_string();
    let deadline = Instant::now() + Duration::from_secs(30);
    while core.get(&format!("/api/jobs/{id}")).await.json()["state"] != "running" {
        assert!(Instant::now() < deadline, "render never started");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let mut timings = Vec::new();
    let mut during = 0;
    for i in 0..20 {
        let t0 = Instant::now();
        let r = core
            .post("/api/ops", json!({ "actor": human(), "ops": [clip(&seq, &v1, &format!("e{i}"), &a, 1000 + i * 40, 30)] }))
            .await;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(r.status, 200, "{}", r.text());
        timings.push(ms);
        if core.handle().service().jobs().get(&id).unwrap().state == ovs_core::JobState::Running {
            during += 1;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let max = timings.iter().cloned().fold(0.0, f64::max);
    println!(
        "RF4 ops round-trips (ms): {}; max {max:.1}; {during}/20 answered while the render was running",
        timings
            .iter()
            .map(|t| format!("{t:.1}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    assert!(timings.iter().all(|&t| t < 200.0), "{timings:?}");
    assert!(
        during >= 15,
        "the render ended too early to prove anything ({during}/20 during it)"
    );
    core.post(&format!("/api/jobs/{id}/cancel"), json!({}))
        .await;
    let done = wait_job(&core, &id, 60).await;
    assert_eq!(done["state"], "cancelled", "{done}");
    // The edits are all in the project.
    assert_eq!(
        ids_of(&core.get(&format!("/api/sequence/{seq}")).await.json()).len(),
        23
    );
}

/// P35: a timeline render's scenes use the scene runtime the core resolved (the one frames and the scene page use),
/// passed in through `TimelineRenderReq::runtime_js`; ovs-render does no lookup of its own.
#[tokio::test(flavor = "multi_thread")]
async fn renders_use_the_cores_scene_runtime_path() {
    ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    ovs_render::scene::chrome_path().expect("chrome (run pnpm fetch:chrome)");
    let bogus = Tmp::new("ovs-no-runtime-");
    let runtime = bogus.path().join("내 런타임").join("scene-runtime.js");
    let core = Core::boot_with(Boot {
        scene_runtime: Some(runtime.clone()),
        ..Default::default()
    })
    .await;
    let (dir, seq, v1) = korean_project(&core, "P35", json!({ "width": 320, "height": 180 })).await;
    std::fs::write(
        dir.join("scenes").join("t.tsx"),
        "export default function S() { return null }\n",
    )
    .unwrap();
    let item = json!({ "type": "scene", "start": 0, "src": "scenes/t.tsx", "duration": 10, "props": {}, "transform": transform() });
    let add = core
        .post("/api/ops", json!({ "actor": human(), "ops": [{ "op": "addItem", "sequence": seq, "track": v1, "item": item }] }))
        .await;
    assert_eq!(add.status, 200, "{}", add.text());
    let job = core
        .post(
            "/api/render",
            json!({ "preset": "preview", "outFile": "out/p35.mp4" }),
        )
        .await
        .json();
    let done = wait_job(&core, job["id"].as_str().unwrap(), 120).await;
    assert_eq!(done["state"], "failed", "{done}");
    let e = done["error"].as_str().unwrap();
    assert!(e.contains("scene runtime not found"), "{e}");
    assert!(
        e.contains(&runtime.display().to_string()),
        "the error names the core's path: {e}"
    );
    // The frame preview and the scene page use the same path.
    let f = core.get(&format!("/api/frame?sequence={seq}&at=1")).await;
    assert_eq!(f.json()["error"]["code"], "MissingTool", "{}", f.text());
    assert!(f.text().contains("scene runtime"));
    let p = core.get("/media/scene-page?src=scenes/t.tsx").await;
    assert_eq!(p.json()["error"]["code"], "MissingTool", "{}", p.text());
}

/// VFX spec: a transparent video is marked `alpha` and its proxy keeps the transparency (VP9 alpha WebM).
#[tokio::test(flavor = "multi_thread")]
async fn imports_a_transparent_video_with_an_alpha_proxy() {
    let ff = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, _seq, _v1) = korean_project(&core, "Alpha", json!({})).await;
    std::fs::create_dir_all(dir.join("media")).unwrap();
    let src = dir.join("media").join("투명 컷.webm");
    let ok = std::process::Command::new(&ff)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=red@0.5:s=64x64:r=30:d=1,format=rgba",
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            "yuva420p",
            "-auto-alt-ref",
            "0",
        ])
        .arg(&src)
        .status()
        .unwrap();
    assert!(ok.success());
    let imp = core.post("/api/import", json!({ "paths": [src] })).await;
    assert_eq!(imp.status, 200, "{}", imp.text());
    let a = imp.json()["assets"][0].clone();
    assert_eq!(a["alpha"], true, "{a}");
    let js = wait_jobs_settled(&core, 120).await;
    assert!(js.iter().all(|j| j["state"] == "done"), "{js:?}");
    let id = a["id"].as_str().unwrap();
    let p = core.get("/api/project").await.json()["project"].clone();
    assert_eq!(p["assets"][id]["proxy"], format!("cache/proxies/{id}.webm"));
    assert!(dir.join(format!("cache/proxies/{id}.webm")).exists());
}

/// A clip with a mask (a generated 16 fps video and the FFV1 mask a mask job makes at the project's rate) gives a
/// frame anywhere on it, and right after the mask lands, before any proxy of it exists.
#[tokio::test(flavor = "multi_thread")]
async fn a_masked_clip_gives_a_frame_anywhere_on_it() {
    let ffmpeg = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, seq, v1) = korean_project(&core, "Mask", json!({})).await;
    let vd = dir.join("generated").join("v");
    std::fs::create_dir_all(&vd).unwrap();
    let video = vd.join("video.mp4");
    let ok = std::process::Command::new(&ffmpeg)
        .args([
            "-nostdin",
            "-y",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=s=320x240:r=16",
            "-frames:v",
            "81",
        ])
        .args(["-c:v", "mpeg4", "-pix_fmt", "yuv420p"])
        .arg(&video)
        .status()
        .unwrap();
    assert!(ok.success());
    let imp = core
        .post("/api/import", json!({ "paths": ["generated/v/video.mp4"] }))
        .await;
    assert_eq!(imp.status, 200, "{}", imp.text());
    let a = imp.json()["assets"][0].clone();
    let aid = a["id"].as_str().unwrap().to_string();
    let len = a["durationFrames"].as_i64().unwrap();
    let add = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [clip(&seq, &v1, "c1", &aid, 0, len)] }),
        )
        .await;
    assert_eq!(add.status, 200, "{}", add.text());
    // The mask job's file: gray FFV1 at the project's rate over the clip's source range.
    let md = dir.join("generated").join("m");
    std::fs::create_dir_all(&md).unwrap();
    let n = len;
    let ok = std::process::Command::new(&ffmpeg)
        .args([
            "-nostdin",
            "-y",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=white:s=320x240:r=30",
        ])
        .args([
            "-frames:v",
            &n.to_string(),
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "gray",
        ])
        .arg(md.join("mask.mkv"))
        .status()
        .unwrap();
    assert!(ok.success());
    let to = n as f64 / 30.0;
    let mask = json!({
        "id": "amask", "path": "generated/m/mask.mkv", "kind": "video", "durationFrames": n, "srcFps": 30.0,
        "width": 320.0, "height": 240.0, "hasAudio": false, "vfr": false, "proxy": null, "meta": {},
        "role": "mask", "of": aid, "maskFromSec": 0.0, "maskToSec": to,
    });
    let put = core
        .post("/api/ops", json!({ "actor": human(), "ops": [
            { "op": "addAsset", "asset": mask },
            { "op": "setItem", "sequence": seq, "item": "c1", "patch": { "mask": { "asset": "amask", "invert": false, "feather": 0, "grow": 0 } } }
        ] }))
        .await;
    assert_eq!(put.status, 200, "{}", put.text());
    for at in [0, 1, 15, 30, 45, 75, 120, len - 2, len - 1] {
        let f = tokio::time::timeout(
            Duration::from_secs(30),
            core.get(&format!("/api/frame?sequence={seq}&at={at}&width=320")),
        )
        .await
        .unwrap_or_else(|_| panic!("frame {at} timed out"));
        assert_eq!(f.status, 200, "frame {at}: {}", f.text());
    }
}

/// A frame of a reversed clip with speed (clip speed, stage 2) is the one source frame its time map shows there, read
/// straight from the source: no reversed intermediate is made for one frame.
#[tokio::test(flavor = "multi_thread")]
async fn a_frame_of_a_reversed_clip_is_the_source_frame_its_map_shows() {
    let ffmpeg = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, seq, v1) = korean_project(&core, "Speed 속도", json!({})).await;
    let vd = dir.join("generated").join("v");
    std::fs::create_dir_all(&vd).unwrap();
    // Frame N is N in binary: six bands from the top, band b light when bit b is set.
    let ok = std::process::Command::new(&ffmpeg)
        .args(["-nostdin", "-y", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg("color=black:s=320x180:r=30,format=gray,geq=lum='if(bitand(N,pow(2,floor(Y/30))),235,40)'")
        .args(["-frames:v", "64", "-c:v", "mpeg4", "-q:v", "2", "-pix_fmt", "yuv420p"])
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
    // Backwards at 1x over source 0..64: timeline frame t shows source frame 63 - t.
    let mut item = clip(&seq, &v1, "rev", &aid, 0, 64);
    item["item"]["speed"] = json!(-1);
    item["item"]["speedFrom"] = json!(64);
    item["item"]["duration"] = json!(64);
    let add = core
        .post("/api/ops", json!({ "actor": human(), "ops": [item] }))
        .await;
    assert_eq!(add.status, 200, "{}", add.text());
    let tmp = core.tmp.path().join("frames");
    std::fs::create_dir_all(&tmp).unwrap();
    for at in [0i64, 5, 40, 63] {
        let f = core
            .get(&format!("/api/frame?sequence={seq}&at={at}&width=320"))
            .await;
        assert_eq!(f.status, 200, "frame {at}: {}", f.text());
        let png = tmp.join(format!("{at}.png"));
        std::fs::write(&png, &f.body).unwrap();
        let raw = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(&png)
            .args(["-f", "rawvideo", "-pix_fmt", "gray", "-"])
            .output()
            .unwrap()
            .stdout;
        assert_eq!(raw.len(), 320 * 180);
        let shown: i64 = (0..6)
            .filter(|b| {
                let rows = b * 30 + 8..b * 30 + 22;
                let sum: f64 = rows
                    .flat_map(|y| raw[y * 320 + 100..y * 320 + 220].iter().map(|&v| v as f64))
                    .sum();
                sum / (14.0 * 120.0) > 137.0
            })
            .map(|b| 1 << b)
            .sum();
        assert_eq!(shown, 63 - at, "frame {at}");
    }
    let speed_cache = dir.join("cache").join("speed");
    assert!(
        !speed_cache.exists() || std::fs::read_dir(&speed_cache).unwrap().next().is_none(),
        "no reversed intermediate for single frames"
    );
}

/// What an agent's level_audio sets clip volumes from: each clip's loudness over the part it plays (by item, or a
/// whole track), with its true peak and current volume; what has no sound is skipped with why.
#[tokio::test(flavor = "multi_thread")]
async fn measures_the_loudness_of_clips_by_item_or_by_track() {
    ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, seq, v1) = korean_project(&core, "LU", json!({})).await;
    let tone = |name: &str, peak_db: f64| {
        let p = dir.join(name);
        let amp = 10f64.powf(peak_db / 20.0);
        let st = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
            ])
            .arg(format!("aevalsrc='{amp}*sin(2*PI*440*t)':s=48000:d=3"))
            .args(["-c:a", "pcm_s16le"])
            .arg(&p)
            .status()
            .unwrap();
        assert!(st.success());
        p
    };
    let (q, l) = (tone("quiet line.wav", -30.0), tone("loud line.wav", -8.0));
    let ids: Vec<String> = core
        .post("/api/import", json!({ "paths": [q, l] }))
        .await
        .json()["assets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap().to_string())
        .collect();
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    let a1 = s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "audio")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    core.post(
        "/api/ops",
        json!({ "actor": human(), "ops": [clip(&seq, &a1, "q", &ids[0], 0, 60), clip(&seq, &a1, "l", &ids[1], 60, 60)] }),
    )
    .await;
    let r = core
        .post(
            "/api/audio/loudness",
            json!({ "items": ["q", "l", "nope"] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    let by = |id: &str| {
        j["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["item"] == id)
            .cloned()
            .unwrap()
    };
    let (lq, ll) = (by("q"), by("l"));
    let diff = ll["lufs"].as_f64().unwrap() - lq["lufs"].as_f64().unwrap();
    assert!((diff - 22.0).abs() < 0.6, "{j}");
    assert!((ll["truePeak"].as_f64().unwrap() - -8.0).abs() < 0.6, "{j}");
    assert_eq!(lq["volumeDb"], 0.0, "{j}");
    // The clip it measured: `level_audio` changes no later one.
    assert_eq!(lq["version"], 1, "{j}");
    assert_eq!(j["skipped"][0]["item"], "nope", "{j}");
    // A whole track: both clips; the video track (nothing on it) gives none.
    let t = core
        .post("/api/audio/loudness", json!({ "track": a1 }))
        .await
        .json();
    assert_eq!(t["items"].as_array().unwrap().len(), 2, "{t}");
    let v = core
        .post("/api/audio/loudness", json!({ "track": v1 }))
        .await
        .json();
    assert_eq!(v["items"].as_array().unwrap().len(), 0, "{v}");
}
