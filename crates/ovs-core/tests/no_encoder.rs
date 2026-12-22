//! A computer where nothing makes H.264 (Windows N and KN without Media Foundation and without a graphics card that
//! can): the preview gets VP9 proxies, a render is refused before it starts, with the way to Microsoft's pack.
//! ffmpeg stands behind a script that lists no encoder. The encoder detection is kept for the whole process, so the
//! checks run in a child copy of this test binary. Needs ffmpeg (`OVS_FFMPEG`).
#![cfg(windows)]
use crate::common::*;

use serde_json::json;

const MARK: &str = "OVS_NO_ENCODER_CHILD";

#[test]
fn without_an_h264_encoder_proxies_are_vp9_and_a_render_says_what_to_do() {
    let tmp = Tmp::new("ovs-no-encoder");
    let script = tmp.path().join("ffmpeg.cmd");
    std::fs::write(
        &script,
        "@echo off\r\nif \"%~2\"==\"-encoders\" exit /b 0\r\n\"%OVS_REAL_FFMPEG%\" %*\r\n",
    )
    .unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "no_encoder::child_checks", "--nocapture"])
        .arg("--include-ignored")
        .env(MARK, "1")
        .env(
            "OVS_REAL_FFMPEG",
            ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"),
        )
        .env(
            "OVS_FFPROBE",
            ovs_media::ffprobe_path().expect("ffprobe (set OVS_FFPROBE)"),
        )
        .env("OVS_FFMPEG", &script)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("CHILD_OK"),
        "child failed:\n{said}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "runs only inside the child process spawned above"]
async fn child_checks() {
    if std::env::var(MARK).is_err() {
        return;
    }
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    // As OVS records the screen: Matroska, not VP9.
    let src = dir.join("영상 클립.mkv");
    let made = std::process::Command::new(std::env::var_os("OVS_REAL_FFMPEG").unwrap())
        .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg("testsrc2=s=64x36:r=30:d=0.5")
        .args([
            "-f",
            "lavfi",
            "-i",
            "sine=d=0.5",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
        ])
        .arg(&src)
        .status()
        .unwrap();
    assert!(made.success());
    let imp = core.post("/api/import", json!({ "paths": [src] })).await;
    assert_eq!(imp.status, 200, "{}", imp.text());
    let id = imp.json()["assets"][0]["id"].as_str().unwrap().to_string();
    let rel = format!("cache/proxies/{id}.webm");
    let mut named = json!(null);
    for _ in 0..600 {
        named = core.get("/api/project").await.json()["project"]["assets"][&id]["proxy"].clone();
        if named.is_string() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(named, json!(rel), "{}", core.get("/api/jobs").await.text());
    let p = ovs_media::probe(&dir.join(&rel)).await.unwrap();
    assert!(!p.alpha && p.has_audio, "{p:?}");
    assert_eq!((p.fps, p.height), (Some(30.0), Some(36)));

    let r = core
        .post("/api/render", json!({ "outFile": "완성.mp4" }))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let e = r.json()["error"].clone();
    assert_eq!(e["code"], "NoEncoder", "{e}");
    assert_eq!(e["url"], ovs_media::MEDIA_FEATURE_PACK, "{e}");
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("Media Feature Pack"),
        "{e}"
    );
    let jobs = core.get("/api/jobs").await.json()["jobs"].clone();
    assert!(
        jobs.as_array()
            .unwrap()
            .iter()
            .all(|j| j["kind"] != "render"),
        "{jobs}"
    );
    println!("CHILD_OK");
}
