//! Proxies made before they were BT.709 with whole tags are made again when the preview plays them: not when a project
//! opens, one at a time, after the user's own work. Needs ffmpeg (`OVS_FFMPEG`).
use crate::common;

#[path = "../../ovs-media/tests/common/hdr_patches.rs"]
mod hdr_patches;
#[path = "../../ovs-media/tests/common/png.rs"]
pub mod png;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use ovs_core::JobSpec;
use serde_json::{Value, json};

fn ffmpeg(graph: &str, out: &Path) {
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let ok = std::process::Command::new(ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"))
        .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", graph])
        .args(["-frames:v", "15", "-c:v", "mpeg4", "-q:v", "2"])
        .arg(out)
        .status()
        .unwrap();
    assert!(ok.success(), "{graph}");
}

fn red(tag: &str) -> String {
    format!(
        "color=c=0xd02828:s=640x360:r=30,format=yuv420p,setparams=colorspace={tag}:color_primaries={tag}:color_trc={tag}"
    )
}

/// A project whose videos `ids` have proxies made before (no word of their colours in the project).
async fn project(core: &Core, ids: &[&str], proxy_says: &str) -> PathBuf {
    let dir = core.tmp.path().join("내 영상 프로젝트").join("예전 것");
    let r = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "예전", "width": 640, "height": 360 }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let ops: Vec<Value> = ids
        .iter()
        .map(|id| {
            ffmpeg(&red("unknown"), &dir.join(format!("media/{id}.mp4")));
            ffmpeg(&red(proxy_says), &dir.join(format!("cache/proxies/{id}.mp4")));
            json!({ "op": "addAsset", "asset": {
                "id": id, "path": format!("media/{id}.mp4"), "kind": "video", "durationFrames": 15, "srcFps": 30,
                "width": 640, "height": 360, "hasAudio": false, "vfr": false,
                "proxy": format!("cache/proxies/{id}.mp4"), "meta": { "proxyHeight": 360 }
            }})
        })
        .collect();
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": ops }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    dir
}

async fn play(core: &Core, id: &str) {
    let r = core.get(&format!("/media/asset/{id}?variant=proxy")).await;
    assert_eq!(r.status, 200, "{}", r.text());
}

fn proxies(core: &Core) -> Vec<ovs_core::Job> {
    let jobs = core.handle().service().jobs().list();
    jobs.into_iter().filter(|j| j.kind == "proxy").collect()
}

async fn colours(core: &Core, id: &str) -> Value {
    core.get("/api/project").await.json()["project"]["assets"][id]["meta"]["proxyColour"].clone()
}

async fn until_colours(core: &Core, id: &str) {
    for _ in 0..600 {
        if colours(core, id).await == ovs_core::proxy_colour::NOW {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the proxy of {id} was not made again: {:?}", proxies(core));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_proxy_is_made_again_when_it_is_played() {
    let core = Core::boot().await;
    let dir = project(&core, &["one", "two"], "unknown").await;
    // Opening the project makes none.
    for (what, body) in [("close", json!({})), ("open", json!({ "dir": dir }))] {
        let r = core.post(&format!("/api/project/{what}"), body).await;
        assert_eq!(r.status, 200, "{}", r.text());
    }
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(proxies(&core).len(), 0);

    play(&core, "one").await;
    play(&core, "one").await;
    until_colours(&core, "one").await;
    let file = dir.join("cache/proxies/one.mp4");
    assert!(ovs_media::probe(&file).await.unwrap().says_709);
    // Played again it stays, and the one nobody looked at is as it was.
    play(&core, "one").await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(proxies(&core).len(), 1);
    assert_eq!(colours(&core, "two").await, Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn old_proxies_wait_for_the_users_work_and_come_one_at_a_time() {
    let core = Core::boot().await;
    let ids = ["a", "b", "c"];
    project(&core, &ids, "unknown").await;
    let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    let g = gate.clone();
    let render = JobSpec::new("render", "Render", true, move |_| async move {
        g.acquire().await.unwrap().forget();
        Ok(Value::Null)
    });
    core.handle().service().jobs().add(render);
    for id in ids {
        play(&core, id).await;
    }
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(proxies(&core).len(), 0, "none waits behind the render");

    let mut seen = core.handle().service().jobs().subscribe();
    gate.add_permits(1);
    for id in ids {
        until_colours(&core, id).await;
    }
    let (mut live, mut most) = (std::collections::HashSet::new(), 0);
    while let Ok(j) = seen.try_recv() {
        if j.kind == "proxy" {
            if j.state.is_live() {
                live.insert(j.id);
            } else {
                live.remove(&j.id);
            }
            most = most.max(live.len());
        }
    }
    assert_eq!(most, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_right_proxy_and_one_without_its_source_stay() {
    let core = Core::boot().await;
    let dir = project(&core, &["right"], "bt709").await;
    play(&core, "right").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(proxies(&core).len(), 0);

    let core = Core::boot().await;
    let gone = project(&core, &["gone"], "unknown").await;
    assert_eq!(dir.file_name(), gone.file_name());
    std::fs::remove_file(gone.join("media/gone.mp4")).unwrap();
    play(&core, "gone").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(proxies(&core).len(), 0);
}

/// A still of the timeline shows a clip's own colours, not two or three levels darker (the scaler's quick arithmetic), and
/// says nothing of them: a browser would show it darker than the preview.
#[tokio::test(flavor = "multi_thread")]
async fn a_still_shows_the_clips_own_colours() {
    let core = Core::boot().await;
    let dir = project(&core, &["one"], "smpte170m").await;
    let seq = core.get("/api/project").await.json()["project"]["mainSequence"].clone();
    let s = core
        .get(&format!("/api/sequence/{}", seq.as_str().unwrap()))
        .await
        .json();
    let track = s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "video")
        .unwrap()["id"]
        .clone();
    let ops = json!([{ "op": "addItem", "sequence": seq, "track": track, "item": {
        "id": "clip", "type": "clip", "start": 0, "asset": "one", "in": 0, "out": 15, "volumeDb": 0,
        "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 }
    }}]);
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": ops }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let f = core.get("/api/frame?at=5&width=640").await;
    assert_eq!(f.status, 200, "{}", f.text());
    assert_eq!(png::colour_words(&f.body), [""; 0]);
    let png = dir.join("still.png");
    std::fs::write(&png, &f.body).unwrap();
    let rgb = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(&png)
        .args([
            "-vf", "crop=1:1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-",
        ])
        .output()
        .unwrap()
        .stdout;
    for (got, want) in rgb.iter().zip([208, 40, 40]) {
        assert!(got.abs_diff(want) <= 2, "{rgb:?}");
    }
}

/// The first picture of `file` as RGB, read through `filter`.
fn rgb(file: &Path, filter: &str) -> Vec<u8> {
    std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(file)
        .args([
            "-vf",
            &format!("{filter},format=rgb24"),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap()
        .stdout
}

/// An HDR recording imported before OVS converted those: its still is right already while its old proxy, in the HDR
/// signal, is all there is; played, the proxy and the thumbnails are made again, also a proxy that says it is BT.709.
#[tokio::test(flavor = "multi_thread")]
async fn the_old_proxies_of_an_hdr_clip_are_made_again() {
    let core = Core::boot().await;
    let dir = core.tmp.path().join("폰 영상");
    let r = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "폰", "width": 160, "height": 90 }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    std::fs::create_dir_all(dir.join("media")).unwrap();
    std::fs::create_dir_all(dir.join("cache/proxies")).unwrap();
    let mut ops = vec![];
    for (id, transfer, says) in [("hlg", "arib-std-b67", ""), ("pq", "smpte2084", "bt709")] {
        let src = hdr_patches::recording(&dir.join("media"), id, transfer, true).await;
        let tag = if says.is_empty() {
            "null".to_string()
        } else {
            ovs_media::TAG_709.to_string()
        };
        let ok = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
            .args(["-y", "-v", "error", "-i"])
            .arg(&src)
            .args(["-vf", &format!("format=yuv420p,{tag}"), "-c:v", "ffv1"])
            .arg(dir.join(format!("cache/proxies/{id}.mkv")))
            .status()
            .unwrap();
        assert!(ok.success());
        let mut meta = json!({ "proxyHeight": 90 });
        if !says.is_empty() {
            meta["proxyColour"] = says.into();
        }
        ops.push(json!({ "op": "addAsset", "asset": {
            "id": id, "path": format!("media/{id}.mkv"), "kind": "video", "durationFrames": 15, "srcFps": 30,
            "width": 160, "height": 90, "hasAudio": false, "vfr": false,
            "proxy": format!("cache/proxies/{id}.mkv"), "meta": meta
        }}));
    }
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": ops }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());

    let seq = core.get("/api/project").await.json()["project"]["mainSequence"].clone();
    let s = core
        .get(&format!("/api/sequence/{}", seq.as_str().unwrap()))
        .await
        .json();
    let track = s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "video")
        .unwrap()["id"]
        .clone();
    let ops = json!([{ "op": "addItem", "sequence": seq, "track": track, "item": {
        "id": "clip", "type": "clip", "start": 0, "asset": "hlg", "in": 0, "out": 15, "volumeDb": 0,
        "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 }
    }}]);
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": ops }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let f = core.get("/api/frame?at=5&width=160").await;
    assert_eq!(f.status, 200, "{}", f.text());
    let png = dir.join("still.png");
    std::fs::write(&png, &f.body).unwrap();
    // Eight bits of an HDR signal are all the old proxy has.
    hdr_patches::right("still", &rgb(&png, "null"), 8);

    for id in ["hlg", "pq"] {
        play(&core, id).await;
        until_colours(&core, id).await;
        let proxy = dir.join(format!("cache/proxies/{id}.mp4"));
        hdr_patches::right(id, &rgb(&proxy, ovs_media::READ_AS_709), 8);
        let thumbs = dir.join(format!("cache/thumbs/{id}.jpg"));
        for _ in 0..100 {
            if thumbs.is_file() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(thumbs.is_file(), "{id}: no thumbnails");
    }
}
