//! A picture out of the video, and a clip that stands still for a while.
use std::path::Path;
use std::process::Command;

use crate::common::{Core, agent, human};
use crate::media_ffmpeg::{clip, korean_project};
use serde_json::{Value, json};

/// Two seconds that move, 320x180, with a tone.
fn moving(out: &Path) {
    let ok = Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-nostdin", "-y", "-loglevel", "error"])
        .args(["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=2"])
        .args(["-f", "lavfi", "-i", "sine=f=440:r=48000:d=2"])
        .args([
            "-c:v", "mpeg4", "-q:v", "2", "-pix_fmt", "yuv420p", "-c:a", "aac",
        ])
        .arg(out)
        .status()
        .unwrap();
    assert!(ok.success());
}

/// The pixels of a picture, RGB.
fn pixels(file: &Path) -> Vec<u8> {
    let out = Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(file)
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// How far two pictures are apart: the mean over all values, of 255.
fn apart(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let sum: u64 = a
        .iter()
        .zip(b)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    sum as f64 / a.len() as f64
}

struct World {
    core: Core,
    dir: std::path::PathBuf,
    seq: String,
    v1: String,
    asset: String,
}

impl World {
    async fn new() -> World {
        let core = Core::boot().await;
        let size = json!({ "width": 640, "height": 360, "fps": 30 });
        let (dir, seq, v1) = korean_project(&core, "Stills", size).await;
        let film = core.tmp.path().join("내 영상.mp4");
        moving(&film);
        let r = core.post("/api/import", json!({ "paths": [film] })).await;
        assert_eq!(r.status, 200, "{}", r.text());
        let asset = r.json()["assets"][0]["id"].as_str().unwrap().to_string();
        World {
            core,
            dir,
            seq,
            v1,
            asset,
        }
    }

    async fn ops(&self, ops: Value) {
        let r = self
            .core
            .post("/api/ops", json!({ "ops": ops, "actor": human() }))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
    }

    async fn sequence(&self) -> Value {
        self.core
            .get(&format!("/api/sequence/{}", self.seq))
            .await
            .json()
    }

    /// `id start+length` of the clips of a track, in order; the ids OVS made up are `*`.
    async fn track(&self, id: &str) -> Vec<String> {
        let s = self.sequence().await;
        let t = s["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == id)
            .unwrap()
            .clone();
        let one = |i: &Value| {
            let id = i["id"].as_str().unwrap();
            let len = i["out"].as_i64().unwrap() - i["in"].as_i64().unwrap();
            format!(
                "{} {}+{len}",
                if id.len() > 2 { "*" } else { id },
                i["start"]
            )
        };
        t["items"].as_array().unwrap().iter().map(one).collect()
    }

    async fn item(&self, id: &str) -> Value {
        let s = self.sequence().await;
        let mut all = s["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|t| t["items"].as_array().unwrap());
        all.find(|i| i["id"] == id)
            .unwrap_or_else(|| panic!("no {id}"))
            .clone()
    }

    async fn save(&self, at: i64) -> Vec<u8> {
        let r = self
            .core
            .post("/api/frames/save", json!({ "at": at, "actor": human() }))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        pixels(&self.dir.join(r.json()["path"].as_str().unwrap()))
    }

    async fn hold(&self, item: &str, at: i64) -> Value {
        let body = json!({ "item": item, "at": at, "actor": human() });
        let r = self.core.post("/api/frames/hold", body).await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_frame_becomes_a_picture_of_the_project() {
    let w = World::new().await;
    w.ops(json!([clip(&w.seq, &w.v1, "c1", &w.asset, 0, 60)]))
        .await;
    let body = json!({ "at": 45, "actor": agent() });
    let r = w.core.post("/api/frames/save", body.clone()).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = r.json();
    assert_eq!(r["name"], "Stills 0m01s15.png");
    assert_eq!(r["path"], "media/frames/Stills 0m01s15.png");
    let p = w.core.get("/api/project").await.json();
    let a = &p["project"]["assets"][r["asset"].as_str().unwrap()];
    assert_eq!(
        (&a["kind"], a["width"].as_f64(), a["height"].as_f64()),
        (&json!("image"), Some(640.0), Some(360.0))
    );
    // The picture says nothing of its colours that a reader would take the wrong way.
    let info = ovs_media::probe(&w.dir.join("media/frames/Stills 0m01s15.png"))
        .await
        .unwrap();
    assert!(!info.alpha);
    // A second one lies beside the first.
    let again = w.core.post("/api/frames/save", body).await.json();
    assert_ne!(again["path"], r["path"]);
    // Past the end there is no picture.
    let past = w.core.post("/api/frames/save", json!({ "at": 60 })).await;
    assert_eq!(
        (past.status, past.json()["error"]["code"].clone()),
        (400, json!("NothingThere"))
    );
}

/// Someone asks for a frame and goes away while it is made: nothing of it stays in the project's cache.
#[tokio::test(flavor = "multi_thread")]
async fn a_frame_nobody_waits_for_leaves_nothing() {
    let w = World::new().await;
    w.ops(json!([clip(&w.seq, &w.v1, "c1", &w.asset, 0, 60)]))
        .await;
    let folder = w.dir.join("cache/frames");
    let left = || -> Vec<_> {
        let all = std::fs::read_dir(&folder).into_iter().flatten().flatten();
        all.map(|e| e.file_name()).collect()
    };
    for at in 0..5 {
        let url = format!("/api/frame?at={at}");
        let asked = w.core.get(&url);
        let begun = async {
            while left().is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
        };
        tokio::select! { _ = asked => {}, _ = begun => {} }
        // A folder ffmpeg still holds is tried again for a while.
        for _ in 0..100 {
            if left().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(left().is_empty(), "{:?}", left());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clip_stands_still_as_it_looked_there() {
    let w = World::new().await;
    // Placed, cropped, coloured and moving.
    let mut c = clip(&w.seq, &w.v1, "c1", &w.asset, 0, 60);
    c["item"]["transform"] = json!({ "x": { "keys": [{ "f": 0, "v": 0 }, { "f": 40, "v": 80 }] }, "y": 10, "scale": 0.7,
        "rotation": 5, "opacity": 1, "cropLeft": 0.1 });
    c["item"]["color"] = json!({ "exposure": 0.4, "saturation": 0.4 });
    w.ops(json!([c, clip(&w.seq, &w.v1, "c2", &w.asset, 60, 30)]))
        .await;
    let was = w.save(20).await;
    let next = w.save(21).await;
    let before = w.sequence().await["tracks"].clone();

    let r = w.hold("c1", 20).await;
    assert_eq!(
        w.track(&w.v1).await,
        ["c1 0+20", "* 20+60", "* 80+40", "c2 120+30"]
    );
    let held = w.item(r["item"].as_str().unwrap()).await;
    assert_eq!(held["asset"], r["asset"]);
    assert_eq!(
        held["transform"]["x"].as_f64(),
        Some(40.0),
        "where it was on that frame"
    );
    assert_eq!(held["color"], json!({ "exposure": 0.4, "saturation": 0.4 }));
    assert_eq!(w.item(r["right"].as_str().unwrap()).await["start"], 80);

    let moves = apart(&was, &next);
    for at in [20, 50, 79] {
        let d = apart(&was, &w.save(at).await);
        println!("frame {at}: {d:.3} apart, a frame on: {moves:.3}");
        assert!(d < 1.0, "frame {at} is {d} away from the one held");
    }
    assert!(
        apart(&next, &w.save(81).await) < 0.01,
        "it goes on where it stopped"
    );

    let undo = json!({ "entryId": r["entryId"], "actor": human() });
    let u = w.core.post("/api/undo", undo).await;
    assert_eq!(u.status, 200, "{}", u.text());
    let strip = |v: &Value| -> Vec<Value> {
        let items = v[0]["items"].as_array().unwrap().iter();
        items
            .map(|i| json!([i["id"], i["start"], i["in"], i["out"]]))
            .collect()
    };
    assert_eq!(
        strip(&w.sequence().await["tracks"]),
        strip(&before),
        "one undo"
    );
}

/// The picture kept of a clip is as big as its file; a frame of the timeline as the timeline is.
#[tokio::test(flavor = "multi_thread")]
async fn a_timeline_with_a_size_of_its_own() {
    let w = World::new().await;
    w.ops(json!([
        clip(&w.seq, &w.v1, "c1", &w.asset, 0, 60),
        { "op": "setSequence", "sequence": w.seq, "patch": { "size": { "width": 360, "height": 640 } } },
    ]))
    .await;
    let frame = json!({ "at": 20, "actor": human() });
    let frame = w.core.post("/api/frames/save", frame).await.json();
    let held = w.hold("c1", 20).await;
    let p = w.core.get("/api/project").await.json();
    let size = |id: &Value| {
        let a = &p["project"]["assets"][id.as_str().unwrap()];
        (a["width"].as_f64(), a["height"].as_f64())
    };
    assert_eq!(size(&frame["asset"]), (Some(360.0), Some(640.0)));
    assert_eq!(size(&held["asset"]), (Some(320.0), Some(180.0)));
}

/// A phone's upright video is stored lying down: the held picture is as large as the clip was, not a small one between bars.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_video_stands_still_as_large_as_it_was() {
    let w = World::new().await;
    let phone = w.core.tmp.path().join("세로 phone.mp4");
    let ok = Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-nostdin", "-v", "error", "-display_rotation", "90", "-i"])
        .arg(w.core.tmp.path().join("내 영상.mp4"))
        .args(["-c", "copy"])
        .arg(&phone)
        .status()
        .unwrap();
    assert!(ok.success());
    let r = w
        .core
        .post("/api/import", json!({ "paths": [phone] }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let asset = r.json()["assets"][0]["id"].as_str().unwrap().to_string();
    w.ops(json!([clip(&w.seq, &w.v1, "c1", &asset, 0, 60)]))
        .await;
    let was = w.save(20).await;
    let held = w.hold("c1", 20).await;
    let p = w.core.get("/api/project").await.json();
    let a = &p["project"]["assets"][held["asset"].as_str().unwrap()];
    assert_eq!(
        (a["width"].as_f64(), a["height"].as_f64()),
        (Some(180.0), Some(320.0)),
        "the size it is shown at"
    );
    let d = apart(&was, &w.save(50).await);
    assert!(d < 1.0, "{d} away from the frame held");
}

#[tokio::test(flavor = "multi_thread")]
async fn its_sound_pauses_and_the_rest_follows_the_cuts() {
    let w = World::new().await;
    let s = w.sequence().await;
    let sound = s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "audio");
    let a1 = sound.map(|t| t["id"].as_str().unwrap().to_string());
    let a1 = match a1 {
        Some(id) => id,
        None => {
            w.ops(json!([{ "op": "addTrack", "sequence": w.seq, "track": { "id": "a1", "kind": "audio", "name": "Sound" } }])).await;
            "a1".to_string()
        }
    };
    let mut picture = clip(&w.seq, &w.v1, "c1", &w.asset, 10, 60);
    let mut voice = clip(&w.seq, &a1, "s1", &w.asset, 10, 60);
    picture["item"]["link"] = json!("pair");
    picture["item"]["audio"] = json!(false);
    voice["item"]["link"] = json!("pair");
    w.ops(json!([picture, voice])).await;

    w.hold("c1", 40).await;
    assert_eq!(w.track(&w.v1).await, ["c1 10+30", "* 40+60", "* 100+30"]);
    assert_eq!(
        w.track(&a1).await,
        ["s1 10+30", "* 100+30"],
        "silent in between"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn on_its_first_frame_the_picture_stands_before_it() {
    let w = World::new().await;
    w.ops(json!([clip(&w.seq, &w.v1, "c1", &w.asset, 0, 60)]))
        .await;
    let r = w.hold("c1", 0).await;
    assert_eq!(w.track(&w.v1).await, ["* 0+60", "c1 60+60"]);
    assert_eq!(r["right"], "c1");
    // The held picture itself is no video.
    let body = json!({ "item": r["item"], "at": 5, "actor": human() });
    let no = w.core.post("/api/frames/hold", body).await;
    assert_eq!(
        (no.status, no.json()["error"]["code"].clone()),
        (400, json!("NothingToHold"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_track_is_left_as_it_is_and_no_file_stays() {
    let w = World::new().await;
    w.ops(json!([
        clip(&w.seq, &w.v1, "c1", &w.asset, 0, 60),
        { "op": "setTrack", "sequence": w.seq, "track": w.v1, "patch": { "locked": true } },
    ]))
    .await;
    let r = w
        .core
        .post(
            "/api/frames/hold",
            json!({ "item": "c1", "at": 20, "actor": human() }),
        )
        .await;
    assert_ne!(r.status, 200);
    assert_eq!(w.track(&w.v1).await, ["c1 0+60"]);
    let left = std::fs::read_dir(w.dir.join("media/frames")).map_or(0, |d| d.count());
    assert_eq!(left, 0);
}

/// A recording of slides that has its preview copy: a kept frame comes from the file itself, and shows what stands there.
#[tokio::test(flavor = "multi_thread")]
async fn a_frame_of_a_slide_that_stands_for_long_is_that_slide() {
    let w = World::new().await;
    // Dark for a second, grey and still for twenty, then bright.
    let film = w.core.tmp.path().join("슬라이드.mkv");
    let vf = "drawbox=enable='between(t,0.99,20.99)':color=0x787878:t=fill,drawbox=enable='gte(t,20.99)':color=0xE0E0E0:t=fill,select='lte(n,30)+gte(n,630)'";
    let ok = Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-nostdin", "-y", "-loglevel", "error", "-f", "lavfi", "-i"])
        .args(["color=0x202020:s=640x360:r=30:d=23", "-vf", vf])
        .args(["-fps_mode", "vfr", "-c:v", "mpeg4", "-g", "15"])
        .arg(&film)
        .status()
        .unwrap();
    assert!(ok.success());
    let r = w.core.post("/api/import", json!({ "paths": [film] })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let asset = r.json()["assets"][0]["id"].as_str().unwrap().to_string();
    let mut proxy = Value::Null;
    for _ in 0..600 {
        let p = w.core.get("/api/project").await.json();
        proxy = p["project"]["assets"][&asset]["proxy"].clone();
        if proxy.is_string() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(proxy.is_string(), "no preview copy");
    let mut c = clip(&w.seq, &w.v1, "c1", &asset, 0, 390);
    c["item"]["in"] = json!(330);
    w.ops(json!([c])).await;
    for at in [0, 59] {
        let grey = pixels_mean(&w.save(at).await);
        assert!((100.0..140.0).contains(&grey), "frame {at}: {grey}");
        // The whole picture, as the reframing panel shows it.
        let url = format!("/media/source-frame?item=c1&at={at}");
        let r = w.core.get(&url).await;
        assert_eq!(r.status, 200, "{}", r.text());
        let whole = w.core.tmp.path().join("whole.jpg");
        std::fs::write(&whole, &r.body).unwrap();
        let grey = pixels_mean(&pixels(&whole));
        assert!((100.0..140.0).contains(&grey), "frame {at}, whole: {grey}");
    }
}

fn pixels_mean(p: &[u8]) -> f64 {
    p.iter().map(|v| f64::from(*v)).sum::<f64>() / p.len() as f64
}
