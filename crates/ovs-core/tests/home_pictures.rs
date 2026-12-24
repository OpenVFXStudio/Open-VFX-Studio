//! The pictures of the recent projects (`picture` of `GET /api/recent`): when they are made, what of, and who may read
//! them. Needs ffmpeg and Chrome, as `media_ffmpeg.rs`.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::common::{Boot, Core, Tmp, human, transform};
use crate::media_ffmpeg::{clip, korean_project};
use futures::SinkExt;
use ovs_core::home_pictures::Pace;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

const NEVER: Duration = Duration::from_secs(3600);

/// Nothing is made unless a test shortens a time.
fn never() -> Pace {
    Pace {
        start: Duration::ZERO,
        left: NEVER,
        open: NEVER,
        home: NEVER,
    }
}

async fn boot(pictures: Pace) -> Core {
    Core::boot_with(Boot {
        pictures: Some(pictures),
        ..Default::default()
    })
    .await
}

fn ffmpeg(args: &[&str], out: &Path) {
    let ok = Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-nostdin", "-y", "-loglevel", "error", "-f", "lavfi", "-i"])
        .args(args)
        .arg(out)
        .status()
        .unwrap();
    assert!(ok.success());
}

/// Imports `seconds` of a film (black for the first second) and puts it at the start of a new project's timeline.
async fn filmed(core: &Core, name: &str, seconds: u32) -> (PathBuf, String, String) {
    let size = json!({ "width": 640, "height": 360, "fps": 30 });
    let (dir, seq, v1) = korean_project(core, name, size).await;
    let film = core.tmp.path().join(format!("{name} 영상.mp4"));
    let src =
        format!("testsrc2=s=640x360:r=30:d={seconds},drawbox=t=fill:c=black:enable='lt(t,1)'");
    let code = [
        src.as_str(),
        "-c:v",
        "mpeg4",
        "-q:v",
        "3",
        "-pix_fmt",
        "yuv420p",
    ];
    ffmpeg(&code, &film);
    let r = core.post("/api/import", json!({ "paths": [film] })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let asset = r.json()["assets"][0]["id"].as_str().unwrap().to_string();
    let put = clip(&seq, &v1, "film", &asset, 0, i64::from(seconds) * 30);
    ops(core, json!([put])).await;
    (dir, seq, v1)
}

async fn ops(core: &Core, ops: Value) {
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": ops }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

/// Waits until no job runs, then closes the project.
async fn leave(core: &Core) {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let r = core.post("/api/project/close", json!({})).await;
        if r.status == 200 {
            return;
        }
        assert!(Instant::now() < until, "{}", r.text());
        tokio::time::sleep(ms(200)).await;
    }
}

/// The `picture` of the project in `dir`.
async fn picture(core: &Core, dir: &Path) -> Value {
    let list = core.get("/api/recent").await.json();
    let entry = (list["projects"].as_array().unwrap().iter())
        .find(|p| p["dir"] == dir.to_string_lossy().as_ref())
        .unwrap_or_else(|| panic!("{dir:?} is not in {list}"));
    assert!(entry.as_object().unwrap().contains_key("picture"));
    entry["picture"].clone()
}

/// The same once it is as `ready` wants it.
async fn made(core: &Core, dir: &Path, ready: impl Fn(&Value) -> bool) -> Value {
    let until = Instant::now() + Duration::from_secs(120);
    loop {
        let p = picture(core, dir).await;
        if ready(&p) {
            return p;
        }
        assert!(Instant::now() < until, "still {p}");
        tokio::time::sleep(ms(150)).await;
    }
}

async fn file(core: &Core, url: &Value, name: &str) -> PathBuf {
    let r = core.raw("GET", url.as_str().unwrap(), &[], None).await;
    assert_eq!(r.status, 200, "{url}: {}", r.text());
    let to = core.tmp.path().join(name);
    std::fs::write(&to, r.body).unwrap();
    to
}

/// How light a picture of this size is, 0..255.
fn light(file: &Path, w: usize, h: usize) -> f64 {
    let out = Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(file)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .output()
        .unwrap();
    assert_eq!(out.stdout.len(), w * h, "{file:?}");
    out.stdout.iter().map(|&b| f64::from(b)).sum::<f64>() / (w * h) as f64
}

/// Every file under `dir`, with its size and time.
fn files(dir: &Path) -> BTreeMap<PathBuf, (u64, std::time::SystemTime)> {
    let mut out = BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            // Asked of the file itself: a folder's list on Windows can tell the time before the last change.
            let m = std::fs::metadata(e.path()).unwrap();
            if m.is_dir() {
                todo.push(e.path());
            }
            out.insert(e.path(), (m.len(), m.modified().unwrap()));
        }
    }
    out
}

/// How many sets of pictures there are on disk, and work folders.
fn sets(home: &Tmp) -> usize {
    std::fs::read_dir(home.path().join("pictures")).map_or(0, |d| d.count())
}

/// A project that was left gets its pictures, with everything in it that a frame can need, and is not touched for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_that_was_left_has_a_cover_moments_and_a_silent_loop() {
    let core = boot(Pace {
        left: ms(50),
        ..never()
    })
    .await;
    let (dir, seq, _) = filmed(&core, "여행", 6).await;
    assert_eq!(picture(&core, &dir).await, Value::Null);
    let vignette =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../playbooks/effects/vignette.html");
    let page = std::fs::read_to_string(vignette).unwrap();
    let r = core
        .post(
            "/api/effects/write",
            json!({ "path": "effects/비네트.html", "source": page, "actor": human() }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let scene = "<!doctype html><body style='margin:0'><div style='width:200px;height:90px;background:#fff'></div>";
    let r = core
        .post(
            "/api/scenes",
            json!({ "path": "scenes/제목.html", "source": scene }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    std::fs::create_dir_all(dir.join("luts")).unwrap();
    std::fs::write(
        dir.join("luts/같은.cube"),
        "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
    )
    .unwrap();
    ops(&core, json!([
        { "op": "setItem", "sequence": seq, "item": "film", "patch": {
            "color": { "lut": "luts/같은.cube" },
            "effects": [{ "id": "v", "effect": "effects/비네트.html", "on": true, "settings": { "amount": 0.4 } }],
        }},
        { "op": "addTrack", "sequence": seq, "kind": "video", "name": "V2", "id": "over" },
        { "op": "addItem", "sequence": seq, "track": "over", "item": { "type": "scene", "id": "title", "start": 0,
            "src": "scenes/제목.html", "duration": 180, "props": {}, "transform": transform() }},
        { "op": "addTrack", "sequence": seq, "kind": "caption", "name": "C", "id": "words" },
        { "op": "addItem", "sequence": seq, "track": "words", "item": { "type": "caption", "id": "k", "start": 0,
            "duration": 180, "text": "안녕", "style": "default", "look": { "size": 40 } }},
    ])).await;
    let mut ws = core.events().await;
    leave(&core).await;
    let before = files(&dir);

    let p = made(&core, &dir, |p| !p["loop"].is_null()).await;
    // It was told meanwhile. (Drawn first: that takes longer than an event is waited for.)
    ws.wait_for(|e| e["type"] == "recent").await;
    assert_eq!(files(&dir), before, "the project was written to");
    assert_eq!(
        (&p["width"], &p["height"]),
        (&json!(640), &json!(360)),
        "{p}"
    );
    assert_eq!(p["seconds"], json!(6.0));
    assert!(p["stamp"].is_string());

    // The first second is black: nothing of it is shown. (The scene's white box is in every frame.)
    let cover = light(&file(&core, &p["cover"], "cover.jpg").await, 640, 360);
    assert!(cover > 60.0, "{cover}");
    let small = light(&file(&core, &p["small"], "small.jpg").await, 480, 270);
    assert!((small - cover).abs() < 4.0, "{small} {cover}");
    let moments = p["moments"].as_array().unwrap();
    assert_eq!(moments.len(), 3);
    for (i, m) in moments.iter().enumerate() {
        let l = light(&file(&core, m, &format!("{i}.jpg")).await, 480, 270);
        assert!(l > 60.0, "moment {i}: {l}");
    }

    let moving = file(&core, &p["loop"], "loop.webm").await;
    let said = ovs_media::probe(&moving).await.unwrap();
    assert!(!said.has_audio, "{said:?}");
    let out = Command::new(ovs_media::ffprobe_path().unwrap())
        .args(["-v", "error", "-count_frames", "-show_entries"])
        .args(["stream=width,height,nb_read_frames", "-of", "csv=p=0"])
        .arg(&moving)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "640,360,120");
    // Where the cover's frame is in it, the loop looks as the cover does.
    let from = p["loopFrom"].as_f64().unwrap();
    let still = core.tmp.path().join("still.png");
    let ok = Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-y", "-loglevel", "error", "-ss", &from.to_string(), "-i"])
        .arg(&moving)
        .args(["-frames:v", "1"])
        .arg(&still)
        .status()
        .unwrap();
    assert!(ok.success());
    let there = light(&still, 640, 360);
    assert!((there - cover).abs() < 3.0, "{there} {cover}");
    assert_eq!(sets(&core.home), 1, "a work folder stayed");
}

/// The frame the person was at is the cover; an unchanged project keeps its pictures, a changed one gets others.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_project_that_changed_gets_new_pictures() {
    let core = boot(Pace {
        left: ms(50),
        ..never()
    })
    .await;
    let (dir, seq, _) = filmed(&core, "바뀜", 6).await;
    let mut ws = core.events().await;
    let here = json!({ "type": "here", "sequence": seq, "at": 60 });
    ws.ws.send(Message::text(here.to_string())).await.unwrap();
    // Taken in before the project is left: this answers after it.
    core.get("/api/project").await;
    tokio::time::sleep(ms(100)).await;
    leave(&core).await;
    let p = made(&core, &dir, |p| !p["loop"].is_null()).await;
    // Frame 60 of 180: the whole loop fits after it.
    assert_eq!(p["loopFrom"], json!(0.0));
    let list = ovs_core::recent::load_recent(core.home.path());
    assert_eq!(list[0].pictures.as_ref().unwrap().at, 60);

    let open = json!({ "dir": dir });
    assert_eq!(
        core.post("/api/project/open", open.clone()).await.status,
        200
    );
    assert_eq!(picture(&core, &dir).await["stamp"], p["stamp"]);
    ops(&core, json!([{ "op": "addMarker", "sequence": seq, "marker": { "id": "m", "at": 3, "kind": "marker", "label": "x" } }])).await;
    leave(&core).await;
    tokio::time::sleep(ms(1500)).await;
    assert_eq!(picture(&core, &dir).await["stamp"], p["stamp"]);

    assert_eq!(core.post("/api/project/open", open).await.status, 200);
    ops(
        &core,
        json!([{ "op": "trimItem", "sequence": seq, "item": "film", "edge": "end", "to": 90 }]),
    )
    .await;
    leave(&core).await;
    // Between the old set and the new one there may be none for a moment.
    let q = made(&core, &dir, |q| !q.is_null() && q["stamp"] != p["stamp"]).await;
    assert_eq!(q["seconds"], json!(3.0));
    made(&core, &dir, |q| !q["loop"].is_null()).await;
    // The old set is gone.
    let old = core
        .raw("GET", p["cover"].as_str().unwrap(), &[], None)
        .await;
    assert_eq!(old.status, 404);
    assert_eq!(sets(&core.home), 1);

    // Off the list: its pictures too.
    core.post("/api/recent/remove", json!({ "dir": dir })).await;
    assert_eq!(sets(&core.home), 0);
}

/// Work in the studio keeps the pictures of the open project waiting; once it rests they are made.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_made_while_somebody_works() {
    let core = boot(Pace {
        open: ms(900),
        ..never()
    })
    .await;
    let (dir, seq, _) = filmed(&core, "일하는 중", 3).await;
    let mut ws = core.events().await;
    let until = Instant::now() + ms(4000);
    let mut at = 0;
    while Instant::now() < until {
        at += 6;
        let here = json!({ "type": "here", "sequence": seq, "at": at % 90 });
        ws.ws.send(Message::text(here.to_string())).await.unwrap();
        tokio::time::sleep(ms(150)).await;
        assert_eq!(picture(&core, &dir).await, Value::Null);
    }
    assert_eq!(sets(&core.home), 0);
    made(&core, &dir, |p| !p.is_null()).await;
}

/// A project of an earlier OVS has no pictures: it gets them when the home screen rests, but not right after the start.
#[tokio::test(flavor = "multi_thread")]
async fn projects_without_pictures_get_them_on_the_home_screen_in_time() {
    let core = boot(never()).await;
    let (dir, _, _) = filmed(&core, "옛날", 2).await;
    let empty = core.tmp.path().join("비었음");
    leave(&core).await;
    core.post(
        "/api/project/create",
        json!({ "dir": empty, "name": "Empty" }),
    )
    .await;
    leave(&core).await;
    let mut core = core;
    core.close().await;
    // The list as OVS 0.1.9 wrote it.
    let list = json!([
        { "dir": core.tmp.path().join("없음"), "name": "Gone", "openedAt": "2026-12-03T00:00:00.000Z" },
        { "dir": empty, "name": "Empty", "openedAt": "2026-12-02T00:00:00.000Z" },
        { "dir": dir, "name": "Old", "openedAt": "2026-12-01T00:00:00.000Z" },
    ]);
    let home = Tmp::new("ovs-home-");
    std::fs::write(home.path().join("recent.json"), list.to_string()).unwrap();
    let next = Core::boot_with(Boot {
        home: Some(home),
        pictures: Some(Pace {
            start: ms(2500),
            home: ms(50),
            ..never()
        }),
        ..Default::default()
    })
    .await;
    let began = Instant::now();
    let before = files(&dir);
    while began.elapsed() < ms(2000) {
        assert_eq!(picture(&next, &dir).await, Value::Null);
        tokio::time::sleep(ms(200)).await;
    }
    made(&next, &dir, |p| !p["loop"].is_null()).await;
    assert_eq!(files(&dir), before);
    assert_eq!(picture(&next, &empty).await, Value::Null);
}

/// They are pictures of other projects than the open one: only OVS's own page reads them.
/// The wall of the home screen stands without a picture until the cover is there; a loop takes far longer.
#[tokio::test(flavor = "multi_thread")]
async fn every_project_has_its_cover_before_the_first_loop_is_made() {
    let core = boot(never()).await;
    let mut dirs = Vec::new();
    for name in ["하나", "둘", "셋"] {
        dirs.push(filmed(&core, name, 3).await.0);
        leave(&core).await;
    }
    let mut core = core;
    core.close().await;
    let list: Vec<Value> = (dirs.iter())
        .map(|d| json!({ "dir": d, "name": "Old", "openedAt": "2026-12-01T00:00:00.000Z" }))
        .collect();
    let home = Tmp::new("ovs-home-");
    std::fs::write(home.path().join("recent.json"), json!(list).to_string()).unwrap();
    let next = Core::boot_with(Boot {
        home: Some(home),
        pictures: Some(Pace {
            home: ms(50),
            ..never()
        }),
        ..Default::default()
    })
    .await;
    made(&next, &dirs[2], |p| !p.is_null()).await;
    for d in &dirs {
        let p = picture(&next, d).await;
        assert!(!p.is_null() && p["loop"].is_null(), "{p}");
    }
    for d in &dirs {
        made(&next, d, |p| !p["loop"].is_null()).await;
    }
}

/// Somebody who opens OVS waits for the covers of an older one: they come while the first screen is looked at.
#[test]
fn covers_do_not_wait_long() {
    let pace = Pace::default();
    assert!(pace.start <= Duration::from_secs(8) && pace.home <= Duration::from_secs(3));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_our_own_page_reads_them() {
    let core = boot(Pace {
        left: ms(50),
        ..never()
    })
    .await;
    let (dir, _, _) = filmed(&core, "닫힘", 2).await;
    leave(&core).await;
    let p = made(&core, &dir, |p| !p.is_null()).await;
    let url = p["cover"].as_str().unwrap();
    let own = format!("http://127.0.0.1:{}", core.port);
    let ask = |h: Vec<(&'static str, String)>| {
        let core = &core;
        async move {
            let h: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
            core.raw("GET", url, &h, None).await
        }
    };
    for ok in [
        vec![],
        vec![("origin", own.clone())],
        vec![("sec-fetch-site", "same-origin".into())],
    ] {
        let r = ask(ok).await;
        assert_eq!(r.status, 200);
        assert_eq!(r.header("content-type").unwrap(), "image/jpeg");
        assert_eq!(r.header("access-control-allow-origin"), None);
    }
    for no in [
        vec![("origin", "null".to_string())],
        vec![("origin", "https://example.com".into())],
        vec![("sec-fetch-site", "cross-site".into())],
    ] {
        assert_eq!(ask(no).await.status, 403);
    }
    let bare = url.split('?').next().unwrap();
    assert_ne!(core.raw("GET", bare, &[], None).await.status, 200);
    let key = p["stamp"].as_str().unwrap();
    for other in [
        format!("/media/project-picture/{key}/..%2F..%2Frecent.json"),
        format!("/media/project-picture/{key}/recent.json"),
        "/media/project-picture/../recent.json".into(),
    ] {
        let r = core.get(&other).await;
        assert!(r.status >= 400, "{other}: {}", r.status);
    }
}
