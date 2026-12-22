//! Songs with cover art are sounds: when they come in, and in a project an older OVS took their cover for a video in.
use crate::common::{Core, fixtures, human};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// A song of 3 s with a picture as its cover.
fn song(at: &Path) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    let ok = std::process::Command::new(ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"))
        .args(["-y", "-v", "error", "-i"])
        .arg(fixtures().join("tone-3s.wav"))
        .args(["-f", "lavfi", "-i", "color=red:s=320x320:d=1,format=rgb24"])
        .args([
            "-map",
            "0:a",
            "-map",
            "1:v",
            "-frames:v",
            "1",
            "-c:a",
            "aac",
            "-c:v",
            "png",
        ])
        .args(["-disposition:v:0", "attached_pic"])
        .arg(at)
        .status()
        .unwrap();
    assert!(ok.success());
}

async fn asset(core: &Core, id: &str) -> Value {
    core.get("/api/project").await.json()["project"]["assets"][id].clone()
}

/// What an older OVS made of it.
fn taken_for_a_video(id: &str, path: &Path) -> Value {
    json!({ "op": "addAsset", "asset": { "id": id, "path": path, "kind": "video", "durationFrames": 90, "srcFps": 90000,
        "width": 320, "height": 320, "hasAudio": true, "vfr": false, "proxy": null, "meta": { "waveform": "cache/waveforms/x.json" } } })
}

async fn old_project(core: &Core, path: &Path) -> PathBuf {
    let (dir, seq, v1) = core.with_project().await;
    let clip = json!({ "op": "addItem", "sequence": seq, "track": v1, "item": { "id": "c1", "type": "clip", "start": 0,
        "asset": "s1", "in": 0, "out": 60, "volumeDb": 0, "transform": crate::common::transform() } });
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [taken_for_a_video("s1", path), clip] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    dir
}

fn is_sound(a: &Value) {
    assert_eq!(a["kind"], "audio", "{a}");
    for k in ["srcFps", "width", "height", "proxy"] {
        assert_eq!(a[k], Value::Null, "{k}: {a}");
    }
    assert_eq!(a["hasAudio"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_song_with_a_cover_comes_in_as_a_sound() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let file = dir.with_file_name("노래.m4a");
    song(&file);
    let r = core
        .post("/api/import", json!({ "paths": [file], "actor": human() }))
        .await
        .json();
    is_sound(&r["assets"][0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_projects_song_becomes_one_as_it_opens_and_its_clip_stays() {
    let core = Core::boot().await;
    let file = core.tmp.path().join("노래.m4a");
    song(&file);
    let dir = old_project(&core, &file).await;
    let mut ws = core.events().await;
    let r = core.post("/api/project/open", json!({ "dir": dir })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    ws.wait_for(|v| v["type"] == "ops").await;
    let a = asset(&core, "s1").await;
    is_sound(&a);
    assert_eq!(a["meta"]["waveform"], "cache/waveforms/x.json");
    let p = core.get("/api/project").await.json();
    let seq = p["project"]["mainSequence"].as_str().unwrap();
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    assert_eq!(s["tracks"][0]["items"][0]["id"], "c1", "{s}");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_was_moved_becomes_one_when_it_is_found() {
    let core = Core::boot().await;
    let file = core.tmp.path().join("다른 곳/노래.m4a");
    song(&file);
    old_project(&core, &core.tmp.path().join("노래.m4a")).await;
    let r = core
        .post(
            "/api/media/relink",
            json!({ "asset": "s1", "path": file, "apply": true, "actor": human() }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    is_sound(&asset(&core, "s1").await);
}
