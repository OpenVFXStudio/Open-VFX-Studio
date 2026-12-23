//! A project that comes without what was made for its preview (copied without `cache/`, or closed while the import still
//! worked) gets it when it opens. Needs ffmpeg (`OVS_FFMPEG`).
use crate::common;

use std::path::Path;
use std::time::Duration;

use common::*;
use serde_json::{Value, json};

const KINDS: [&str; 3] = ["proxy", "thumbs", "waveform"];

fn short_video(out: &Path) {
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let ok = std::process::Command::new(ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"))
        .args(["-nostdin", "-y", "-loglevel", "error"])
        .args(["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=1"])
        .args(["-f", "lavfi", "-i", "sine=f=440:r=48000:d=1"])
        .args(["-c:v", "mpeg4", "-pix_fmt", "yuv420p", "-c:a", "aac"])
        .arg(out)
        .status()
        .unwrap();
    assert!(ok.success());
}

/// The project's one file.
async fn asset(core: &Core) -> Value {
    let p = core.get("/api/project").await.json()["project"]["assets"].clone();
    p.as_object().unwrap().values().next().unwrap().clone()
}

/// What the project says was made of its file: proxy, thumbnails, waveform.
fn made(a: &Value) -> [Option<String>; 3] {
    [&a["proxy"], &a["meta"]["thumbs"], &a["meta"]["waveform"]].map(|v| v.as_str().map(Into::into))
}

/// How many jobs of each of [`KINDS`] there were.
fn jobs(core: &Core) -> [usize; 3] {
    let all = core.handle().service().jobs().list();
    KINDS.map(|k| all.iter().filter(|j| j.kind == k).count())
}

/// Until everything is made and on the disk of the project in `dir`.
async fn until_made(core: &Core, dir: &Path) {
    for _ in 0..300 {
        let m = made(&asset(core).await);
        if m.iter()
            .all(|f| f.as_deref().is_some_and(|f| dir.join(f).is_file()))
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("not made: {:?}, jobs {:?}", asset(core).await, jobs(core));
}

/// A project with one imported video, everything made.
async fn imported(core: &Core) -> std::path::PathBuf {
    let (dir, ..) = crate::media_ffmpeg::korean_project(core, "옮긴 것", json!({})).await;
    let file = dir.join("media/첫 영상.mp4");
    short_video(&file);
    let r = core.post("/api/import", json!({ "paths": [file] })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    until_made(core, &dir).await;
    core.hold_the_queue().await.let_go();
    dir
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_without_its_cache_gets_its_previews_again() {
    let core = Core::boot().await;
    let dir = imported(&core).await;
    // All there: opening it makes nothing.
    let before = jobs(&core);
    core.open(&dir).await;
    core.hold_the_queue().await.let_go();
    assert_eq!(jobs(&core), before);

    std::fs::remove_dir_all(dir.join("cache")).unwrap();
    let held = core.hold_the_queue().await;
    core.open(&dir).await;
    // Until its proxy is there the project names none, so the preview plays the file itself.
    until("the lost proxy is not named", || {
        let (_, s) = core.handle().service().require().unwrap();
        s.project.assets.values().all(|a| a.proxy.is_none())
    })
    .await;
    held.let_go();
    until_made(&core, &dir).await;
    let id = asset(&core).await["id"].as_str().unwrap().to_string();
    let r = core.get(&format!("/media/asset/{id}?variant=proxy")).await;
    assert_eq!(r.status, 200, "{}", r.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_cut_off_by_closing_is_finished_at_the_next_opening() {
    let core = Core::boot().await;
    let dir = imported(&core).await;
    // As the project is when OVS closes before the import's jobs are done.
    let a = asset(&core).await;
    let id = a["id"].as_str().unwrap();
    (core.handle().service()).update_asset(&dir, id, |_| json!({ "proxy": null, "meta": {} }));
    assert_eq!(made(&asset(&core).await), [None, None, None]);
    core.open(&dir).await;
    until_made(&core, &dir).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_made_of_a_file_that_is_not_there() {
    let core = Core::boot().await;
    let dir = imported(&core).await;
    let (was, before) = (asset(&core).await, jobs(&core));
    std::fs::remove_dir_all(dir.join("cache")).unwrap();
    std::fs::rename(dir.join("media/첫 영상.mp4"), dir.join("away.mp4")).unwrap();
    core.open(&dir).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(jobs(&core), before, "no job that can only fail");
    assert_eq!(made(&asset(&core).await), made(&was));
}
